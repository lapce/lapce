mod pipe;
#[cfg(test)]
pub mod tests;

use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process,
    sync::Arc,
    thread,
};

use anyhow::{Result, anyhow};
use floem_rope::{Rope, RopeDelta};
use jsonrpc_lite::{Id, Params};
use lapce_core::directory::Directory;
use lapce_rpc::{
    RpcError,
    core::CoreRpcHandler,
    plugin::{PluginId, VoltID, VoltInfo, VoltMetadata},
    style::LineStyle,
};
use lsp_types::{
    DocumentFilter, InitializeParams, InitializedParams, MessageType,
    ShowMessageParams, TextDocumentContentChangeEvent, TextDocumentIdentifier, Url,
    VersionedTextDocumentIdentifier, WorkDoneProgressParams, WorkspaceFolder,
    notification::{Initialized, ShowMessage},
    request::Initialize,
};
use parking_lot::Mutex;
use psp_types::{Notification, Request};
use wasi_experimental_http_wasmtime::{HttpCtx, HttpState};
use wasmtime_wasi::{FsPerms, I32Exit, WasiCtxBuilder, p0, p1};

use self::pipe::WasiPipe;
use super::{
    PluginCatalogRpcHandler, client_capabilities,
    psp::{
        PluginHandlerNotification, PluginHostHandler, PluginServerHandler,
        PluginServerRpc, ResponseSender, RpcCallback, handle_plugin_server_message,
    },
    volt_icon,
};
use crate::plugin::psp::PluginServerRpcHandler;

pub struct Plugin {
    #[allow(dead_code)]
    id: PluginId,
    host: PluginHostHandler,
    configurations: Option<HashMap<String, serde_json::Value>>,
}

impl PluginServerHandler for Plugin {
    fn method_registered(&mut self, method: &str) -> bool {
        self.host.method_registered(method)
    }

    fn document_supported(
        &mut self,
        language_id: Option<&str>,
        path: Option<&Path>,
    ) -> bool {
        self.host.document_supported(language_id, path)
    }

    fn handle_handler_notification(
        &mut self,
        notification: PluginHandlerNotification,
    ) {
        use PluginHandlerNotification::*;
        match notification {
            Initialize => {
                self.initialize();
            }
            InitializeResult(result) => {
                self.host.server_capabilities = result.capabilities;
            }
            Shutdown => {
                self.shutdown();
            }
            SpawnedPluginLoaded { plugin_id } => {
                self.host.handle_spawned_plugin_loaded(plugin_id);
            }
            SpawnedPluginFailed { plugin_id, why } => {
                self.host.handle_spawned_plugin_failed(plugin_id, &why);
            }
        }
    }

    fn handle_host_notification(
        &mut self,
        method: String,
        params: Params,
        from: String,
    ) {
        if let Err(err) = self.host.handle_notification(method, params, from) {
            tracing::error!("{:?}", err);
        }
    }

    fn handle_host_request(
        &mut self,
        id: Id,
        method: String,
        params: Params,
        resp: ResponseSender,
    ) {
        self.host.handle_request(id, method, params, resp);
    }

    fn handle_did_save_text_document(
        &self,
        language_id: String,
        path: PathBuf,
        text_document: TextDocumentIdentifier,
        text: Rope,
    ) {
        self.host.handle_did_save_text_document(
            language_id,
            path,
            text_document,
            text,
        );
    }

    fn handle_did_change_text_document(
        &mut self,
        language_id: String,
        document: VersionedTextDocumentIdentifier,
        delta: RopeDelta,
        text: Rope,
        new_text: Rope,
        change: Arc<
            Mutex<(
                Option<TextDocumentContentChangeEvent>,
                Option<TextDocumentContentChangeEvent>,
            )>,
        >,
    ) {
        self.host.handle_did_change_text_document(
            language_id,
            document,
            delta,
            text,
            new_text,
            change,
        );
    }

    fn format_semantic_tokens(
        &self,
        tokens: lsp_types::SemanticTokens,
        text: Rope,
        f: Box<dyn RpcCallback<Vec<LineStyle>, RpcError>>,
    ) {
        self.host.format_semantic_tokens(tokens, text, f);
    }
}

impl Plugin {
    fn initialize(&mut self) {
        let workspace = self.host.workspace.clone();
        let configurations = self.configurations.as_ref().map(unflatten_map);
        let root_uri = workspace.map(|p| Url::from_directory_path(p).unwrap());
        let server_rpc = self.host.server_rpc.clone();
        self.host.server_rpc.server_request_async(
            Initialize::METHOD,
            #[allow(deprecated)]
            InitializeParams {
                process_id: Some(process::id()),
                root_path: None,
                root_uri: root_uri.clone(),
                capabilities: client_capabilities(),
                trace: None,
                client_info: None,
                locale: None,
                initialization_options: configurations,
                workspace_folders: root_uri.map(|uri| {
                    vec![WorkspaceFolder {
                        name: uri.as_str().to_string(),
                        uri,
                    }]
                }),
                work_done_progress_params: WorkDoneProgressParams::default(),
            },
            None,
            None,
            false,
            move |value| match value {
                Ok(value) => {
                    if let Ok(result) = serde_json::from_value(value) {
                        server_rpc.handle_rpc(PluginServerRpc::Handler(
                            PluginHandlerNotification::InitializeResult(result),
                        ));
                        server_rpc.server_notification(
                            Initialized::METHOD,
                            InitializedParams {},
                            None,
                            None,
                            false,
                        );
                    }
                }
                Err(err) => {
                    tracing::error!("{:?}", err);
                }
            },
        );
    }

    fn shutdown(&self) {}
}

pub fn load_all_volts(
    plugin_rpc: PluginCatalogRpcHandler,
    extra_plugin_paths: &[PathBuf],
    disabled_volts: Vec<VoltID>,
) {
    let all_volts = find_all_volts(extra_plugin_paths);
    let volts = all_volts
        .into_iter()
        .filter_map(|meta| {
            meta.wasm.as_ref()?;
            let icon = volt_icon(&meta);
            plugin_rpc.core_rpc.volt_installed(meta.clone(), icon);
            if disabled_volts.contains(&meta.id()) {
                return None;
            }
            Some(meta)
        })
        .collect();
    if let Err(err) = plugin_rpc.unactivated_volts(volts) {
        tracing::error!("{:?}", err);
    }
}

/// Find all installed volts.  
/// `plugin_dev_path` allows launching Lapce with a plugin on your local system for testing
/// purposes.  
/// As well, this function skips any volt in the typical plugin directory that match the name
/// of the dev plugin so as to support developing a plugin you actively use.
pub fn find_all_volts(extra_plugin_paths: &[PathBuf]) -> Vec<VoltMetadata> {
    find_volts(
        PLUGINS_DISABLED.load(std::sync::atomic::Ordering::Relaxed),
        Directory::plugins_directory(),
        extra_plugin_paths,
    )
}

static PLUGINS_DISABLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Makes Lapce find no plugin in this process: none is loaded or activated, and no plugin
/// theme is read.
pub fn set_plugins_disabled() {
    PLUGINS_DISABLED.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Whether plugins are disabled in this process.
pub fn plugins_disabled() -> bool {
    PLUGINS_DISABLED.load(std::sync::atomic::Ordering::Relaxed)
}

fn find_volts(
    disabled: bool,
    plugin_dir: Option<PathBuf>,
    extra_plugin_paths: &[PathBuf],
) -> Vec<VoltMetadata> {
    let Some(plugin_dir) = plugin_dir.filter(|_| !disabled) else {
        return Vec::new();
    };

    let mut plugins: Vec<VoltMetadata> = plugin_dir
        .read_dir()
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|result| {
            let entry = result.ok()?;
            let metadata = entry.metadata().ok()?;

            // Ignore any loose files or '.' prefixed hidden directories
            if metadata.is_file() || entry.file_name().to_str()?.starts_with('.') {
                return None;
            }

            Some(entry.path())
        })
        .filter_map(|path| match load_volt(&path) {
            Ok(metadata) => Some(metadata),
            Err(e) => {
                tracing::error!("Failed to load plugin: {:?}", e);
                None
            }
        })
        .collect();

    for plugin_path in extra_plugin_paths {
        let mut metadata = match load_volt(plugin_path) {
            Ok(metadata) => metadata,
            Err(e) => {
                tracing::error!("Failed to load extra plugin: {:?}", e);
                continue;
            }
        };

        let pos = plugins.iter().position(|meta| {
            meta.name == metadata.name && meta.author == metadata.author
        });

        if let Some(pos) = pos {
            std::mem::swap(&mut plugins[pos], &mut metadata);
        } else {
            plugins.push(metadata);
        }
    }

    plugins
}

/// Returns an instance of "VoltMetadata" or an error if there is no file in the path,
/// the contents of the file cannot be read into a string, or the content read cannot
/// be converted to an instance of "VoltMetadata".
///
/// # Examples
///
/// ```
/// use std::fs::File;
/// use std::io::Write;
/// use lapce_proxy::plugin::wasi::load_volt;
/// use lapce_rpc::plugin::VoltMetadata;
///
/// let parent_path = std::env::current_dir().unwrap();
/// let mut file = File::create(parent_path.join("volt.toml")).unwrap();
/// let _ = writeln!(file, "name = \"plugin\" \n version = \"0.1\"");
/// let _ = writeln!(file, "display-name = \"Plugin\" \n author = \"Author\"");
/// let _ = writeln!(file, "description = \"Useful plugin\"");///
/// let volt_metadata = match load_volt(&parent_path) {
///     Ok(volt_metadata) => volt_metadata,
///     Err(error) => panic!("{}", error),
/// };
/// assert_eq!(
///     volt_metadata,
///     VoltMetadata {
///         name: "plugin".to_string(),
///         version: "0.1".to_string(),
///         display_name: "Plugin".to_string(),
///         author: "Author".to_string(),
///         description: "Useful plugin".to_string(),
///         icon: None,
///         repository: None,
///         wasm: None,
///         color_themes: None,
///         icon_themes: None,
///         dir: parent_path.canonicalize().ok(),
///         activation: None,
///         config: None
///     }
/// );
/// let _ = std::fs::remove_file(parent_path.join("volt.toml"));
/// ```
pub fn load_volt(path: &Path) -> Result<VoltMetadata> {
    let path = path.canonicalize()?;
    let mut file = fs::File::open(path.join("volt.toml"))?;
    let mut contents = String::new();
    file.read_to_string(&mut contents)?;
    let mut meta: VoltMetadata = toml::from_str(&contents)?;

    meta.dir = Some(path.clone());
    // One whose file is missing keeps it, to be told apart from a theme.
    meta.wasm = meta.wasm.as_ref().and_then(|wasm| {
        let wasm = path.join(wasm);
        let wasm = wasm.canonicalize().unwrap_or(wasm);
        Some(wasm.to_str()?.to_string())
    });
    // FIXME: This does `meta.color_themes = Some([])` in case, for example,
    // it cannot find matching files, but in that case it should do `meta.color_themes = None`
    meta.color_themes = meta.color_themes.as_ref().map(|themes| {
        themes
            .iter()
            .filter_map(|theme| {
                Some(path.join(theme).canonicalize().ok()?.to_str()?.to_string())
            })
            .collect()
    });
    // FIXME: This does `meta.icon_themes = Some([])` in case, for example,
    // it cannot find matching files, but in that case it should do `meta.icon_themes = None`
    meta.icon_themes = meta.icon_themes.as_ref().map(|themes| {
        themes
            .iter()
            .filter_map(|theme| {
                Some(path.join(theme).canonicalize().ok()?.to_str()?.to_string())
            })
            .collect()
    });

    Ok(meta)
}

pub fn enable_volt(
    plugin_rpc: PluginCatalogRpcHandler,
    extra_plugin_paths: &[PathBuf],
    volt: VoltInfo,
) -> Result<()> {
    let id = volt.id();
    let meta = find_all_volts(extra_plugin_paths)
        .into_iter()
        .find(|meta| meta.id() == id)
        .ok_or_else(|| anyhow!("there is no plugin {id}"))?;
    plugin_rpc.unactivated_volts(vec![meta])?;
    Ok(())
}

/// Starts `meta` and tells the person if it does not start.
pub fn start_or_tell(
    workspace: Option<PathBuf>,
    configurations: Option<HashMap<String, serde_json::Value>>,
    plugin_rpc: PluginCatalogRpcHandler,
    meta: VoltMetadata,
) {
    // A theme, which has nothing to start.
    if meta.wasm.is_none() {
        return;
    }
    let (core_rpc, name) = (plugin_rpc.core_rpc.clone(), meta.display_name.clone());
    if let Err(err) = start_volt(workspace, configurations, plugin_rpc, meta) {
        tell_not_started(&core_rpc, &name, &err);
    }
}

pub fn tell_not_started(core_rpc: &CoreRpcHandler, name: &str, err: &anyhow::Error) {
    tracing::error!("{name} did not start: {err:?}");
    let message = format!(
        "{name} did not start: {}. Reload Plugin tries it again.",
        reason(err)
    );
    core_rpc.show_error(&format!("Plugin: {name}"), message);
}

/// Why `err` came about, in one line for a message.
pub fn reason(err: &anyhow::Error) -> String {
    match err.downcast_ref::<I32Exit>() {
        Some(exit) => format!("it exited with code {}", exit.0),
        None => one_line(&err.root_cause().to_string()),
    }
}

fn one_line(text: &str) -> String {
    const LONGEST: usize = 200;
    let words: Vec<_> = text.split_whitespace().collect();
    let line = words.join(" ");
    let line = line.trim_end_matches('.');
    match line.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}...", &line[..end]),
        None => line.to_string(),
    }
}

/// What a panic says of itself in `stderr`, in Rust's words or Go's.
fn panic_text(stderr: &str) -> Option<String> {
    let lines: Vec<_> = stderr
        .lines()
        .skip_while(|line| {
            !line.contains(" panicked at ") && !line.starts_with("panic: ")
        })
        .take_while(|line| {
            !line.starts_with("note: ") && !line.starts_with("goroutine ")
        })
        .collect();
    (!lines.is_empty()).then(|| one_line(&lines.join(" ")))
}

/// Ends what waits for a volt, and what it has given itself, once its thread ends.
struct EndsIo {
    volt: PluginServerRpcHandler,
    catalog: PluginCatalogRpcHandler,
}

impl Drop for EndsIo {
    fn drop(&mut self) {
        self.volt.end_io();
        self.catalog.given.lock().take_back(self.volt.plugin_id);
        self.catalog.core_rpc.servers_changed();
    }
}

pub fn start_volt(
    workspace: Option<PathBuf>,
    configurations: Option<HashMap<String, serde_json::Value>>,
    plugin_rpc: PluginCatalogRpcHandler,
    meta: VoltMetadata,
) -> Result<()> {
    let engine = wasmtime::Engine::default();
    let module = wasmtime::Module::from_file(
        &engine,
        meta.wasm
            .as_ref()
            .ok_or_else(|| anyhow!("no wasm in plugin"))?,
    )?;
    let mut linker = wasmtime::Linker::new(&engine);
    p1::add_to_linker_sync(&mut linker, |s| s)?;
    p0::add_to_linker_sync(&mut linker, |s| s)?;
    HttpState::new()?.add_to_linker(&mut linker, |_| HttpCtx {
        allowed_hosts: Some(vec!["insecure:allow-all".to_string()]),
        max_concurrent_requests: Some(100),
    })?;

    let volt_path = meta
        .dir
        .as_ref()
        .ok_or_else(|| anyhow!("plugin meta doesn't have dir"))?;

    #[cfg(target_os = "linux")]
    let volt_libc = {
        use lapce_core::process::Start as _;

        match std::process::Command::new("ldd")
            .arg("--version")
            .start_for_output()
        {
            Ok(cmd) => {
                if String::from_utf8_lossy(&cmd.stdout)
                    .to_lowercase()
                    .split_terminator('\n')
                    .next()
                    .unwrap_or("")
                    .contains("musl")
                {
                    "musl"
                } else {
                    "glibc"
                }
            }
            _ => "glibc",
        }
    };

    #[cfg(not(target_os = "linux"))]
    let volt_libc = "";

    let volt_uri = Url::from_directory_path(volt_path)
        .map_err(|_| anyhow!("can't convert folder path to uri"))?;
    let (stdin, stdout, stderr) = (
        WasiPipe::default(),
        WasiPipe::default(),
        WasiPipe::default(),
    );
    let wasi = WasiCtxBuilder::new()
        .inherit_env()
        .env("VOLT_OS", std::env::consts::OS)
        .env("VOLT_ARCH", std::env::consts::ARCH)
        .env("VOLT_LIBC", volt_libc)
        .env("VOLT_URI", volt_uri)
        .stdin(stdin.clone())
        .stdout(stdout.clone())
        .stderr(stderr.clone())
        // The volt's thread is its own. Without this each call on a file goes to another and back.
        .allow_blocking_current_thread(true)
        .preopened_dir(volt_path, "/", FsPerms::ReadWrite)?
        .build_p1();
    let mut store = wasmtime::Store::new(&engine, wasi);
    // What a volt can hand over in one call, such as a file it writes at once, has no limit.
    store.set_hostcall_fuel(usize::MAX);

    let (io_tx, io_rx) = crossbeam_channel::unbounded();
    let rpc = PluginServerRpcHandler::new(meta.id(), None, None, io_tx);

    let local_rpc = rpc.clone();
    let local_stdin = stdin.clone();
    let volt_name = format!("volt {}", meta.name);
    linker.func_wrap("lapce", "host_handle_rpc", move || {
        if let Ok(msg) = String::from_utf8(stdout.read_all()) {
            if let Some(resp) =
                handle_plugin_server_message(&local_rpc, &msg, &volt_name)
            {
                if let Ok(msg) = serde_json::to_string(&resp) {
                    local_stdin.write(format!("{msg}\n").as_bytes());
                }
            }
        }
    })?;
    let log_target =
        format!("lapce_proxy::plugin::wasi::{}::{}", meta.author, meta.name);
    let log_stderr = move || {
        let msg = String::from_utf8(stderr.read_all()).unwrap_or_default();
        if !msg.is_empty() {
            tracing_log::log::log!(target: &log_target, tracing_log::log::Level::Debug, "{msg}");
        }
        msg
    };
    let to_log = log_stderr.clone();
    linker.func_wrap("lapce", "host_handle_stderr", move || {
        to_log();
    })?;
    linker.module(&mut store, "", &module)?;
    let (local_rpc, catalog) = (rpc.clone(), plugin_rpc.clone());
    let (fits_tx, fits_rx) = std::sync::mpsc::channel();
    let volt_id = meta.id();
    let name = meta.display_name.clone();
    thread::spawn(move || {
        // Also when a function of the host panics, which goes on through the volt.
        let ends = EndsIo {
            volt: local_rpc,
            catalog,
        };
        let handle_rpc =
            linker
                .instantiate(&mut store, &module)
                .and_then(|instance| {
                    instance.get_typed_func::<(), ()>(&mut store, "handle_rpc")
                });
        let handle_rpc = match handle_rpc {
            Ok(handle_rpc) => {
                let _ = fits_tx.send(Ok(()));
                handle_rpc
            }
            Err(err) => {
                let _ = fits_tx.send(Err(err));
                return;
            }
        };
        for msg in io_rx {
            if msg.get_method() == Some(lsp_types::request::Shutdown::METHOD) {
                return;
            }
            if let Ok(msg) = serde_json::to_string(&msg) {
                stdin.write(format!("{msg}\n").as_bytes());
            }
            // After an exit or a panic its memory is in no state to go on with.
            if let Err(err) = handle_rpc.call(&mut store, ()) {
                tracing::error!("the plugin {volt_id} has stopped: {err:?}");
                let why =
                    panic_text(&log_stderr()).unwrap_or_else(|| reason(&err.into()));
                let message = ShowMessageParams {
                    typ: MessageType::ERROR,
                    message: format!(
                        "{name} has stopped: {why}. Reload Plugin starts it again."
                    ),
                };
                // After what it has still sent itself.
                ends.volt.handle_rpc(PluginServerRpc::HostNotification {
                    method: ShowMessage::METHOD.to_string(),
                    params: Params::from(serde_json::to_value(message).unwrap()),
                    from: String::new(),
                });
                return;
            }
            // So that what it writes later is told from this.
            log_stderr();
        }
    });

    let id = PluginId::next();
    let mut plugin = Plugin {
        id,
        host: PluginHostHandler::new(
            workspace,
            meta.dir.clone(),
            meta.id(),
            meta.display_name.clone(),
            meta.activation
                .iter()
                .flat_map(|m| m.language.iter().flatten())
                .cloned()
                .map(|s| DocumentFilter {
                    language: Some(s),
                    pattern: None,
                    scheme: None,
                })
                .chain(
                    meta.activation
                        .iter()
                        .flat_map(|m| m.workspace_contains.iter().flatten())
                        .cloned()
                        .map(|s| DocumentFilter {
                            language: None,
                            pattern: Some(s),
                            scheme: None,
                        }),
                )
                .collect(),
            plugin_rpc.core_rpc.clone(),
            rpc.clone(),
            plugin_rpc.clone(),
        ),
        configurations,
    };
    let local_rpc = rpc.clone();
    thread::spawn(move || {
        local_rpc.mainloop(&mut plugin);
    });

    // Asked only now, since the wasm's start can wait for the main loop's answer.
    if let Err(err) = fits_rx.recv().unwrap_or_else(|err| Err(err.into())) {
        rpc.shutdown();
        return Err(anyhow::Error::from(err)
            .context(format!("the plugin {} does not start", meta.id())));
    }

    if plugin_rpc.plugin_server_loaded(rpc.clone()).is_err() {
        rpc.shutdown();
    }
    Ok(())
}

fn unflatten_map(map: &HashMap<String, serde_json::Value>) -> serde_json::Value {
    let mut new = serde_json::json!({});
    for (key, value) in map.iter() {
        let mut current = new.as_object_mut().unwrap();
        let parts: Vec<&str> = key.split('.').collect();
        let total_parts = parts.len();
        for (i, part) in parts.into_iter().enumerate() {
            if i + 1 < total_parts {
                if !current.get(part).map(|v| v.is_object()).unwrap_or(false) {
                    current.insert(part.to_string(), serde_json::json!({}));
                }
                current = current.get_mut(part).unwrap().as_object_mut().unwrap();
            } else {
                current.insert(part.to_string(), value.clone());
            }
        }
    }
    new
}
