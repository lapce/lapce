use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

use lapce_rpc::{
    RpcError,
    dap_types::{self, DapId, DapServer, SetBreakpointsResponse},
    plugin::{PluginId, VoltID, VoltMetadata},
    proxy::ProxyResponse,
    style::LineStyle,
};
use lapce_xi_rope::{Rope, RopeDelta};
use lsp_types::{
    DidCloseTextDocumentParams, DidOpenTextDocumentParams, MessageType,
    SemanticTokens, ShowMessageParams, TextDocumentIdentifier, TextDocumentItem,
    VersionedTextDocumentIdentifier,
    notification::{DidCloseTextDocument, DidOpenTextDocument},
    request::Request,
};
use parking_lot::Mutex;
use psp_types::Notification;
use serde_json::Value;

use super::{
    PluginCatalogNotification, PluginCatalogRpcHandler,
    dap::{DapClient, DapRpcHandler, DebuggerData},
    psp::{CloneableCallback, PluginServerRpc, PluginServerRpcHandler, RpcCallback},
    wasi::{load_all_volts, start_volt},
};
use crate::plugin::{
    install_volt, psp::PluginHandlerNotification, remove_volt, wasi::enable_volt,
};

pub struct PluginCatalog {
    workspace: Option<PathBuf>,
    plugin_rpc: PluginCatalogRpcHandler,
    plugins: HashMap<PluginId, PluginServerRpcHandler>,
    daps: HashMap<DapId, DapRpcHandler>,
    debuggers: HashMap<String, DebuggerData>,
    plugin_configurations: HashMap<String, HashMap<String, serde_json::Value>>,
    unactivated_volts: HashMap<VoltID, VoltMetadata>,
    /// The volts turned off or removed since the start. One can still be on its way to start.
    stopped: HashSet<VoltID>,
    /// The plugins that were ended. One can still have a server on its way to start.
    ended: HashSet<PluginId>,
    open_files: HashMap<PathBuf, String>,
}

impl PluginCatalog {
    pub fn new(
        workspace: Option<PathBuf>,
        disabled_volts: Vec<VoltID>,
        extra_plugin_paths: Vec<PathBuf>,
        plugin_configurations: HashMap<String, HashMap<String, serde_json::Value>>,
        plugin_rpc: PluginCatalogRpcHandler,
    ) -> Self {
        let plugin = Self {
            workspace,
            plugin_rpc: plugin_rpc.clone(),
            plugin_configurations,
            plugins: HashMap::new(),
            daps: HashMap::new(),
            debuggers: HashMap::new(),
            unactivated_volts: HashMap::new(),
            stopped: HashSet::new(),
            ended: HashSet::new(),
            open_files: HashMap::new(),
        };

        thread::spawn(move || {
            load_all_volts(plugin_rpc, &extra_plugin_paths, disabled_volts);
        });

        plugin
    }

    #[allow(clippy::too_many_arguments)]
    pub fn handle_server_request(
        &mut self,
        plugin_id: Option<PluginId>,
        request_sent: Option<Arc<AtomicUsize>>,
        method: Cow<'static, str>,
        params: Value,
        language_id: Option<String>,
        path: Option<PathBuf>,
        check: bool,
        f: Box<dyn CloneableCallback<Value, RpcError>>,
    ) {
        if let Some(plugin_id) = plugin_id {
            if let Some(plugin) = self.plugins.get(&plugin_id) {
                plugin.server_request_async(
                    method,
                    params,
                    language_id,
                    path,
                    check,
                    move |result| {
                        f(plugin_id, result);
                    },
                );
            } else {
                f(
                    plugin_id,
                    Err(RpcError {
                        code: 0,
                        message: "plugin doesn't exist".to_string(),
                    }),
                );
            }
            return;
        }

        if let Some(request_sent) = request_sent {
            // if there are no plugins installed the callback of the client is not called
            // so check if plugins list is empty
            if self.plugins.is_empty() {
                // Add a request
                request_sent.fetch_add(1, Ordering::Relaxed);

                // make a direct callback with an "error"
                f(
                    lapce_rpc::plugin::PluginId(0),
                    Err(RpcError {
                        code: 0,
                        message: "no available plugin could make a callback, because the plugins list is empty".to_string(),
                    }),
                );
                return;
            } else {
                request_sent.fetch_add(self.plugins.len(), Ordering::Relaxed);
            }
        }
        for (plugin_id, plugin) in self.plugins.iter() {
            let f = dyn_clone::clone_box(&*f);
            let plugin_id = *plugin_id;
            plugin.server_request_async(
                method.clone(),
                params.clone(),
                language_id.clone(),
                path.clone(),
                check,
                move |result| {
                    f(plugin_id, result);
                },
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn handle_server_notification(
        &mut self,
        plugin_id: Option<PluginId>,
        method: impl Into<Cow<'static, str>>,
        params: Value,
        language_id: Option<String>,
        path: Option<PathBuf>,
        check: bool,
    ) {
        if let Some(plugin_id) = plugin_id {
            if let Some(plugin) = self.plugins.get(&plugin_id) {
                plugin.server_notification(method, params, language_id, path, check);
            }

            return;
        }

        // Otherwise send it to all plugins
        let method = method.into();
        for (_, plugin) in self.plugins.iter() {
            plugin.server_notification(
                method.clone(),
                params.clone(),
                language_id.clone(),
                path.clone(),
                check,
            );
        }
    }

    /// Ends `volt_id`, whatever it has got to, and lets it start no more until it is let again.
    fn stop_volt(&mut self, volt_id: &VoltID) {
        self.stopped.insert(volt_id.clone());
        self.unactivated_volts.remove(volt_id);
        self.end_plugins(volt_id);
    }

    /// Ends what runs of `volt_id`: the plugin and the servers it has started.
    fn end_plugins(&mut self, volt_id: &VoltID) {
        let of_volt = |_: &PluginId, plugin: &mut PluginServerRpcHandler| {
            plugin.volt_id == *volt_id
        };
        let plugins: Vec<_> = self.plugins.extract_if(of_volt).collect();
        for (_, plugin) in plugins {
            self.end(plugin);
        }
    }

    fn end(&mut self, plugin: PluginServerRpcHandler) {
        self.ended.insert(plugin.plugin_id);
        // Without this request the thread that a plugin runs on would wait for the next message.
        plugin.server_request_async(
            lsp_types::request::Shutdown::METHOD,
            Value::Null,
            None,
            None,
            false,
            |_| {},
        );
        plugin.shutdown();
    }

    fn start_unactivated_volts(&mut self, to_be_activated: Vec<VoltID>) {
        for id in to_be_activated.iter() {
            let workspace = self.workspace.clone();
            if let Some(meta) = self.unactivated_volts.remove(id) {
                let configurations =
                    self.plugin_configurations.get(&meta.name).cloned();
                tracing::debug!("{:?} {:?}", id, configurations);
                let plugin_rpc = self.plugin_rpc.clone();
                thread::spawn(move || {
                    if let Err(err) =
                        start_volt(workspace, configurations, plugin_rpc, meta)
                    {
                        tracing::error!("{:?}", err);
                    }
                });
            }
        }
    }

    fn check_unactivated_volts(&mut self) {
        let to_be_activated: Vec<VoltID> = self
            .unactivated_volts
            .iter()
            .filter_map(|(id, meta)| {
                let contains = meta
                    .activation
                    .as_ref()
                    .and_then(|a| a.language.as_ref())
                    .map(|l| {
                        self.open_files
                            .iter()
                            .any(|(_, language_id)| l.contains(language_id))
                    })
                    .unwrap_or(false);
                if contains {
                    return Some(id.clone());
                }

                if let Some(workspace) = self.workspace.as_ref() {
                    if let Some(globs) = meta
                        .activation
                        .as_ref()
                        .and_then(|a| a.workspace_contains.as_ref())
                    {
                        let mut builder = globset::GlobSetBuilder::new();
                        for glob in globs {
                            match globset::Glob::new(glob) {
                                Ok(glob) => {
                                    builder.add(glob);
                                }
                                Err(err) => {
                                    tracing::error!("{:?}", err);
                                }
                            }
                        }
                        match builder.build() {
                            Ok(matcher) => {
                                if !matcher.is_empty() {
                                    for entry in walkdir::WalkDir::new(workspace)
                                        .into_iter()
                                        .flatten()
                                    {
                                        if matcher.is_match(entry.path()) {
                                            return Some(id.clone());
                                        }
                                    }
                                }
                            }
                            Err(err) => {
                                tracing::error!("{:?}", err);
                            }
                        }
                    }
                }

                None
            })
            .collect();
        self.start_unactivated_volts(to_be_activated);
    }

    pub fn handle_did_open_text_document(&mut self, document: TextDocumentItem) {
        match document.uri.to_file_path() {
            Ok(path) => {
                self.open_files.insert(path, document.language_id.clone());
            }
            Err(err) => {
                tracing::error!("{:?}", err);
            }
        }

        let to_be_activated: Vec<VoltID> = self
            .unactivated_volts
            .iter()
            .filter_map(|(id, meta)| {
                let contains = meta
                    .activation
                    .as_ref()
                    .and_then(|a| a.language.as_ref())
                    .map(|l| l.contains(&document.language_id))?;
                if contains { Some(id.clone()) } else { None }
            })
            .collect();
        self.start_unactivated_volts(to_be_activated);

        let path = document.uri.to_file_path().ok();
        for (_, plugin) in self.plugins.iter() {
            plugin.server_notification(
                DidOpenTextDocument::METHOD,
                DidOpenTextDocumentParams {
                    text_document: document.clone(),
                },
                Some(document.language_id.clone()),
                path.clone(),
                true,
            );
        }
    }

    pub fn handle_did_close_text_document(
        &mut self,
        language_id: String,
        document: TextDocumentIdentifier,
    ) {
        let path = document.uri.to_file_path().ok();
        if let Some(path) = &path {
            self.open_files.remove(path);
        }
        for plugin in self.plugins.values() {
            plugin.server_notification(
                DidCloseTextDocument::METHOD,
                DidCloseTextDocumentParams {
                    text_document: document.clone(),
                },
                Some(language_id.clone()),
                path.clone(),
                true,
            );
        }
    }

    pub fn handle_did_save_text_document(
        &mut self,
        language_id: String,
        path: PathBuf,
        text_document: TextDocumentIdentifier,
        text: Rope,
    ) {
        for (_, plugin) in self.plugins.iter() {
            plugin.handle_rpc(PluginServerRpc::DidSaveTextDocument {
                language_id: language_id.clone(),
                path: path.clone(),
                text_document: text_document.clone(),
                text: text.clone(),
            });
        }
    }

    pub fn handle_did_change_text_document(
        &mut self,
        language_id: String,
        document: VersionedTextDocumentIdentifier,
        delta: RopeDelta,
        text: Rope,
        new_text: Rope,
    ) {
        let change = Arc::new(Mutex::new((None, None)));
        for (_, plugin) in self.plugins.iter() {
            plugin.handle_rpc(PluginServerRpc::DidChangeTextDocument {
                language_id: language_id.clone(),
                document: document.clone(),
                delta: delta.clone(),
                text: text.clone(),
                new_text: new_text.clone(),
                change: change.clone(),
            });
        }
    }

    pub fn format_semantic_tokens(
        &self,
        plugin_id: PluginId,
        tokens: SemanticTokens,
        text: Rope,
        f: Box<dyn RpcCallback<Vec<LineStyle>, RpcError>>,
    ) {
        if let Some(plugin) = self.plugins.get(&plugin_id) {
            plugin.handle_rpc(PluginServerRpc::FormatSemanticTokens {
                tokens,
                text,
                f,
            });
        } else {
            f.call(Err(RpcError {
                code: 0,
                message: "plugin doesn't exist".to_string(),
            }));
        }
    }

    pub fn dap_variable(
        &self,
        dap_id: DapId,
        reference: usize,
        f: Box<dyn RpcCallback<Vec<dap_types::Variable>, RpcError>>,
    ) {
        if let Some(dap) = self.daps.get(&dap_id) {
            dap.variables_async(
                reference,
                |result: Result<dap_types::VariablesResponse, RpcError>| {
                    f.call(result.map(|resp| resp.variables))
                },
            );
        } else {
            f.call(Err(RpcError {
                code: 0,
                message: "plugin doesn't exist".to_string(),
            }));
        }
    }

    pub fn dap_get_scopes(
        &self,
        dap_id: DapId,
        frame_id: usize,
        f: Box<
            dyn RpcCallback<
                    Vec<(dap_types::Scope, Vec<dap_types::Variable>)>,
                    RpcError,
                >,
        >,
    ) {
        if let Some(dap) = self.daps.get(&dap_id) {
            let local_dap = dap.clone();
            dap.scopes_async(
                frame_id,
                move |result: Result<dap_types::ScopesResponse, RpcError>| {
                    match result {
                        Ok(resp) => {
                            let scopes = resp.scopes.clone();
                            if let Some(scope) = resp.scopes.first() {
                                let scope = scope.to_owned();
                                thread::spawn(move || {
                                    local_dap.variables_async(
                                        scope.variables_reference,
                                        move |result: Result<
                                            dap_types::VariablesResponse,
                                            RpcError,
                                        >| {
                                            let resp: Vec<(
                                                dap_types::Scope,
                                                Vec<dap_types::Variable>,
                                            )> = scopes
                                                .iter()
                                                .enumerate()
                                                .map(|(index, s)| {
                                                    (
                                                        s.clone(),
                                                        if index == 0 {
                                                            result
                                                                .as_ref()
                                                                .map(|resp| {
                                                                    resp.variables
                                                                        .clone()
                                                                })
                                                                .unwrap_or_default()
                                                        } else {
                                                            Vec::new()
                                                        },
                                                    )
                                                })
                                                .collect();
                                            f.call(Ok(resp));
                                        },
                                    );
                                });
                            } else {
                                f.call(Ok(Vec::new()));
                            }
                        }
                        Err(e) => {
                            f.call(Err(e));
                        }
                    }
                },
            );
        } else {
            f.call(Err(RpcError {
                code: 0,
                message: "plugin doesn't exist".to_string(),
            }));
        }
    }

    pub fn handle_notification(&mut self, notification: PluginCatalogNotification) {
        use PluginCatalogNotification::*;
        match notification {
            UnactivatedVolts(volts) => {
                tracing::debug!("UnactivatedVolts {:?}", volts);
                for volt in volts {
                    let id = volt.id();
                    if !self.stopped.contains(&id) {
                        self.unactivated_volts.insert(id, volt);
                    }
                }
                self.check_unactivated_volts();
            }
            UpdatePluginConfigs(configs) => {
                tracing::debug!("UpdatePluginConfigs {:?}", configs);
                self.plugin_configurations = configs;
            }
            PluginServerLoaded(plugin) => {
                let is_ended = match plugin.spawned_by {
                    Some(spawned_by) => self.ended.contains(&spawned_by),
                    None => self.stopped.contains(&plugin.volt_id),
                };
                if is_ended {
                    self.end(plugin);
                    return;
                }
                if plugin.spawned_by.is_none() {
                    // Turned off and on while it started, it comes twice.
                    self.end_plugins(&plugin.volt_id);
                }

                // TODO: check if the server has did open registered
                match self.plugin_rpc.proxy_rpc.get_open_files_content() {
                    Ok(ProxyResponse::GetOpenFilesContentResponse { items }) => {
                        for item in items {
                            let language_id = Some(item.language_id.clone());
                            let path = item.uri.to_file_path().ok();
                            plugin.server_notification(
                                DidOpenTextDocument::METHOD,
                                DidOpenTextDocumentParams {
                                    text_document: item,
                                },
                                language_id,
                                path,
                                true,
                            );
                        }
                    }
                    Ok(_) => {}
                    Err(err) => {
                        tracing::error!("{:?}", err);
                    }
                }

                let plugin_id = plugin.plugin_id;
                let spawned_by = plugin.spawned_by;

                self.plugins.insert(plugin.plugin_id, plugin);

                if let Some(spawned_by) = spawned_by {
                    if let Some(plugin) = self.plugins.get(&spawned_by) {
                        plugin.handle_rpc(PluginServerRpc::Handler(
                            PluginHandlerNotification::SpawnedPluginLoaded {
                                plugin_id,
                            },
                        ));
                    }
                }
            }
            InstallVolt(volt) => {
                tracing::debug!("InstallVolt {:?}", volt);
                let workspace = self.workspace.clone();
                let configurations =
                    self.plugin_configurations.get(&volt.name).cloned();
                let catalog_rpc = self.plugin_rpc.clone();
                let volt_id = volt.id();
                self.stop_volt(&volt_id);
                self.stopped.remove(&volt_id);
                thread::spawn(move || {
                    if let Err(err) =
                        install_volt(catalog_rpc, workspace, configurations, volt)
                    {
                        tracing::error!("{:?}", err);
                    }
                });
            }
            ReloadVolt(volt) => {
                tracing::debug!("ReloadVolt {:?}", volt);
                let volt_id = volt.id();
                self.stop_volt(&volt_id);
                self.stopped.remove(&volt_id);
                if let Err(err) = self.plugin_rpc.unactivated_volts(vec![volt]) {
                    tracing::error!("{:?}", err);
                }
            }
            StopVolt(volt) => {
                tracing::debug!("StopVolt {:?}", volt);
                self.stop_volt(&volt.id());
            }
            RemoveVolt(volt) => {
                tracing::debug!("RemoveVolt {:?}", volt);
                self.stop_volt(&volt.id());
                let core_rpc = self.plugin_rpc.core_rpc.clone();
                thread::spawn(move || remove_volt(&core_rpc, volt));
            }
            EnableVolt(volt) => {
                tracing::debug!("EnableVolt {:?}", volt);
                let volt_id = volt.id();
                self.stopped.remove(&volt_id);
                for (_, volt) in self.plugins.iter() {
                    if volt.volt_id == volt_id {
                        return;
                    }
                }
                let plugin_rpc = self.plugin_rpc.clone();
                thread::spawn(move || {
                    if let Err(err) = enable_volt(plugin_rpc, volt) {
                        tracing::error!("{:?}", err);
                    }
                });
            }
            DapLoaded(dap_rpc) => {
                self.daps.insert(dap_rpc.dap_id, dap_rpc);
            }
            DapDisconnected(dap_id) => {
                self.daps.remove(&dap_id);
            }
            DapStart {
                config,
                breakpoints,
            } => {
                let workspace = self.workspace.clone();
                let plugin_rpc = self.plugin_rpc.clone();
                if let Some(debugger) = config
                    .ty
                    .as_ref()
                    .and_then(|ty| self.debuggers.get(ty).cloned())
                {
                    thread::spawn(move || {
                        match DapClient::start(
                            DapServer {
                                program: debugger.program,
                                args: debugger.args.unwrap_or_default(),
                                cwd: workspace,
                            },
                            config.clone(),
                            breakpoints,
                            plugin_rpc.clone(),
                        ) {
                            Ok(dap_rpc) => {
                                if let Err(err) =
                                    plugin_rpc.dap_loaded(dap_rpc.clone())
                                {
                                    tracing::error!("{:?}", err);
                                }

                                if let Err(err) = dap_rpc.launch(&config) {
                                    tracing::error!("{:?}", err);
                                }
                            }
                            Err(err) => {
                                tracing::error!("{:?}", err);
                            }
                        }
                    });
                } else {
                    self.plugin_rpc.core_rpc.show_message(
                        "debug fail".to_owned(),
                        ShowMessageParams {
                            typ: MessageType::ERROR,
                            message: "Debugger not found. Please install the appropriate plugin.".to_owned(),
                        },
                    )
                }
            }
            DapProcessId {
                dap_id,
                process_id,
                term_id,
            } => {
                if let Some(dap) = self.daps.get(&dap_id) {
                    if let Err(err) =
                        dap.termain_process_tx.send((term_id, process_id))
                    {
                        tracing::error!("{:?}", err);
                    }
                }
            }
            DapContinue { dap_id, thread_id } => {
                if let Some(dap) = self.daps.get(&dap_id).cloned() {
                    let plugin_rpc = self.plugin_rpc.clone();
                    thread::spawn(move || {
                        if dap.continue_thread(thread_id).is_ok() {
                            plugin_rpc.core_rpc.dap_continued(dap_id);
                        }
                    });
                }
            }
            DapPause { dap_id, thread_id } => {
                if let Some(dap) = self.daps.get(&dap_id).cloned() {
                    thread::spawn(move || {
                        if let Err(err) = dap.pause_thread(thread_id) {
                            tracing::error!("{:?}", err);
                        }
                    });
                }
            }
            DapStepOver { dap_id, thread_id } => {
                if let Some(dap) = self.daps.get(&dap_id).cloned() {
                    dap.next(thread_id);
                }
            }
            DapStepInto { dap_id, thread_id } => {
                if let Some(dap) = self.daps.get(&dap_id).cloned() {
                    dap.step_in(thread_id);
                }
            }
            DapStepOut { dap_id, thread_id } => {
                if let Some(dap) = self.daps.get(&dap_id).cloned() {
                    dap.step_out(thread_id);
                }
            }
            DapStop { dap_id } => {
                if let Some(dap) = self.daps.get(&dap_id) {
                    dap.stop();
                }
            }
            DapDisconnect { dap_id } => {
                if let Some(dap) = self.daps.get(&dap_id).cloned() {
                    thread::spawn(move || {
                        if let Err(err) = dap.disconnect() {
                            tracing::error!("{:?}", err);
                        }
                    });
                }
            }
            DapRestart {
                dap_id,
                breakpoints,
            } => {
                if let Some(dap) = self.daps.get(&dap_id) {
                    dap.restart(breakpoints);
                }
            }
            DapSetBreakpoints {
                dap_id,
                path,
                breakpoints,
            } => {
                if let Some(dap) = self.daps.get(&dap_id) {
                    let core_rpc = self.plugin_rpc.core_rpc.clone();
                    dap.set_breakpoints_async(
                        path.clone(),
                        breakpoints,
                        move |result: Result<SetBreakpointsResponse, RpcError>| {
                            match result {
                                Ok(resp) => {
                                    core_rpc.dap_breakpoints_resp(
                                        dap_id,
                                        path,
                                        resp.breakpoints.unwrap_or_default(),
                                    );
                                }
                                Err(err) => {
                                    tracing::error!("{:?}", err);
                                }
                            }
                        },
                    );
                }
            }
            RegisterDebuggerType {
                debugger_type,
                program,
                args,
            } => {
                self.debuggers.insert(
                    debugger_type.clone(),
                    DebuggerData {
                        debugger_type,
                        program,
                        args,
                    },
                );
            }
            Shutdown => {
                for (_, plugin) in self.plugins.iter() {
                    plugin.shutdown();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{HashMap, HashSet},
        fs,
        path::{Path, PathBuf},
        thread,
        time::Duration,
    };

    use jsonrpc_lite::JsonRpc;

    use lapce_core::directory::Directory;
    use lapce_rpc::{
        buffer::BufferId,
        core::{CoreNotification, CoreRpc, CoreRpcHandler},
        plugin::{VoltActivation, VoltMetadata},
        proxy::ProxyRpcHandler,
    };
    use lsp_types::request::{Request, Shutdown};

    use super::PluginCatalog;
    use crate::{
        dispatch::Dispatcher,
        plugin::{
            PluginCatalogNotification, PluginCatalogRpcHandler, PluginId,
            empty_folder,
            psp::PluginServerRpcHandler,
            wasi::{
                load_volt,
                tests::{is_alone, volt},
            },
        },
    };

    /// A proxy whose workspace has a.rs, with a volt installed that tells of its first message.
    struct Proxy {
        _folder: tempfile::TempDir,
        file: PathBuf,
        volt: VoltMetadata,
        proxy: ProxyRpcHandler,
        core: CoreRpcHandler,
    }

    impl Proxy {
        fn start(activation: &str, is_off: bool) -> Self {
            let folder = tempfile::tempdir().unwrap();
            assert!(Directory::set_profile_dir(folder.path().join("profile")));
            let file = folder.path().join("workspace/a.rs");
            fs::create_dir(file.parent().unwrap()).unwrap();
            fs::write(&file, "").unwrap();
            let plugin = Directory::plugins_directory().unwrap().join("test.volt");
            fs::create_dir(&plugin).unwrap();
            let about = format!(
                "name = \"volt\"\nversion = \"0.1.0\"\nauthor = \"test\"\n\
                 display-name = \"Volt\"\ndescription = \"\"\n\
                 wasm = \"volt.wat\"\n[activation]\n{activation}\n"
            );
            fs::write(plugin.join("volt.toml"), about).unwrap();
            fs::write(plugin.join("volt.wat"), volt("")).unwrap();
            let volt = load_volt(&plugin).unwrap();

            let (core, proxy) = (CoreRpcHandler::new(), ProxyRpcHandler::new());
            let mut dispatcher = Dispatcher::new(core.clone(), proxy.clone());
            let rpc = proxy.clone();
            thread::spawn(move || rpc.mainloop(&mut dispatcher));
            let workspace = file.parent().map(|path| path.to_path_buf());
            let off = if is_off { vec![volt.id()] } else { Vec::new() };
            proxy.initialize(workspace, off, Vec::new(), HashMap::new(), 0, 0);
            Self {
                _folder: folder,
                file,
                volt,
                proxy,
                core,
            }
        }

        /// The next thing the person is told of the volt, if it comes within `seconds`.
        fn told_within(&self, seconds: u64) -> Option<String> {
            let end = std::time::Instant::now() + Duration::from_secs(seconds);
            while let Ok(rpc) = self.core.rx().recv_deadline(end) {
                let CoreRpc::Notification(rpc) = rpc else {
                    continue;
                };
                match *rpc {
                    CoreNotification::ShowMessage { message, .. } => {
                        return Some(message.message);
                    }
                    CoreNotification::VoltRemoved { .. } => {
                        return Some("removed".to_string());
                    }
                    _ => {}
                }
            }
            None
        }

        fn told(&self) -> String {
            self.told_within(60).expect("the volt is told of")
        }

        /// Until the volt has started and been given both of its first messages.
        fn wait_started(&self) {
            assert_eq!(self.told(), "message 1");
            assert_eq!(self.told(), "message 2");
        }

        fn uninstall(&self) {
            self.proxy.remove_volt(self.volt.clone());
            assert_eq!(self.told(), "removed");
            assert!(!self.volt.dir.as_ref().unwrap().exists());
            assert_eq!(self.told_within(2), None);
        }
    }

    const AT_ONCE: &str = "workspace-contains = [\"**/*.rs\"]";
    const WITH_RUST: &str = "language = [\"rust\"]";

    #[test]
    fn a_plugin_turned_off_starts_when_it_is_turned_on() {
        if !is_alone(
            "plugin::catalog::tests::a_plugin_turned_off_starts_when_it_is_turned_on",
        ) {
            return;
        }
        let proxy = Proxy::start(AT_ONCE, false);
        proxy.wait_started();
        for _ in 0..2 {
            proxy.proxy.disable_volt(proxy.volt.info());
            proxy.proxy.enable_volt(proxy.volt.info());
            proxy.wait_started();
        }
        assert_eq!(proxy.told_within(2), None, "it started once each time");
    }

    #[test]
    fn a_plugin_turned_off_before_its_language_comes_does_not_start() {
        if !is_alone(
            "plugin::catalog::tests::a_plugin_turned_off_before_its_language_comes_does_not_start",
        ) {
            return;
        }
        let proxy = Proxy::start(WITH_RUST, false);
        loop {
            let rpc = proxy.core.rx().recv_timeout(Duration::from_secs(60));
            if let CoreRpc::Notification(rpc) = rpc.unwrap()
                && let CoreNotification::VoltInstalled { .. } = *rpc
            {
                break;
            }
        }
        // It is told as installed right before it is told to the catalog.
        assert_eq!(proxy.told_within(1), None);
        proxy.proxy.disable_volt(proxy.volt.info());
        let file = proxy.file.clone();
        proxy.proxy.new_buffer(BufferId::next(), file, |_| {});
        assert_eq!(proxy.told_within(2), None, "it is off");
        proxy.proxy.enable_volt(proxy.volt.info());
        proxy.wait_started();
    }

    #[test]
    fn a_plugin_can_be_uninstalled_while_it_runs() {
        if !is_alone(
            "plugin::catalog::tests::a_plugin_can_be_uninstalled_while_it_runs",
        ) {
            return;
        }
        let proxy = Proxy::start(AT_ONCE, false);
        proxy.wait_started();
        proxy.uninstall();
    }

    #[test]
    fn a_plugin_that_cannot_be_uninstalled_is_told() {
        if !is_alone(
            "plugin::catalog::tests::a_plugin_that_cannot_be_uninstalled_is_told",
        ) {
            return;
        }
        let proxy = Proxy::start(WITH_RUST, true);
        // Nothing can be written into a file as into a folder, nor be removed from it.
        let dir = proxy.volt.dir.clone().unwrap();
        fs::remove_dir_all(&dir).unwrap();
        fs::write(&dir, "").unwrap();
        proxy.proxy.remove_volt(proxy.volt.clone());
        let told = proxy.told();
        assert!(told.contains("Volt"), "{told}");
        assert_eq!(proxy.told_within(2), None);
    }

    #[test]
    fn a_plugin_that_was_turned_off_can_be_uninstalled() {
        if !is_alone(
            "plugin::catalog::tests::a_plugin_that_was_turned_off_can_be_uninstalled",
        ) {
            return;
        }
        let proxy = Proxy::start(AT_ONCE, false);
        proxy.wait_started();
        proxy.proxy.disable_volt(proxy.volt.info());
        proxy.uninstall();
    }

    #[test]
    fn a_plugin_that_has_not_started_can_be_uninstalled() {
        if !is_alone(
            "plugin::catalog::tests::a_plugin_that_has_not_started_can_be_uninstalled",
        ) {
            return;
        }
        let proxy = Proxy::start(WITH_RUST, true);
        proxy.uninstall();
    }

    /// A plugin under development, in its own folder: named to Lapce by its path, or linked.
    #[test]
    fn a_plugin_that_lapce_did_not_install_keeps_its_folder() {
        if !is_alone(
            "plugin::catalog::tests::a_plugin_that_lapce_did_not_install_keeps_its_folder",
        ) {
            return;
        }
        let mut proxy = Proxy::start(WITH_RUST, true);
        let installed = Directory::plugins_directory().unwrap().join("test.volt");
        let own = proxy.file.with_file_name("own");
        fs::rename(&installed, &own).unwrap();
        proxy.volt.dir = Some(own.canonicalize().unwrap());
        proxy.proxy.remove_volt(proxy.volt.clone());
        let told = proxy.told();
        assert!(told.contains("did not install"), "{told}");
        assert!(own.join("volt.toml").exists());

        link(&own, &installed);
        proxy.proxy.remove_volt(proxy.volt.clone());
        assert_eq!(proxy.told(), "removed");
        assert!(installed.symlink_metadata().is_err(), "the link is gone");
        assert!(own.join("volt.toml").exists());

        // An update writes the plugin anew in its folder of plugins.
        link(&own, &installed);
        empty_folder(&installed).unwrap();
        assert!(installed.symlink_metadata().unwrap().is_dir());
        assert_eq!(installed.read_dir().unwrap().count(), 0);
        assert!(own.join("volt.toml").exists());
    }

    /// A junction on Windows, which needs no right that a symbolic link needs there.
    fn link(folder: &Path, link: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(folder, link).unwrap();
        #[cfg(windows)]
        {
            let mut command = std::process::Command::new("cmd");
            command.args(["/C", "mklink", "/J"]).arg(link).arg(folder);
            assert!(command.output().unwrap().status.success());
        }
    }

    /// The catalog hears of a plugin when it has started, which can be after it was turned off.
    #[test]
    fn what_starts_after_it_was_turned_off_is_ended() {
        let (core_rpc, proxy_rpc) = (CoreRpcHandler::new(), ProxyRpcHandler::new());
        let mut dispatcher = Dispatcher::new(core_rpc.clone(), proxy_rpc.clone());
        let rpc = proxy_rpc.clone();
        thread::spawn(move || rpc.mainloop(&mut dispatcher));
        let mut catalog = PluginCatalog {
            workspace: None,
            plugin_rpc: PluginCatalogRpcHandler::new(core_rpc, proxy_rpc.clone()),
            plugins: HashMap::new(),
            daps: HashMap::new(),
            debuggers: HashMap::new(),
            plugin_configurations: HashMap::new(),
            unactivated_volts: HashMap::new(),
            stopped: HashSet::new(),
            ended: HashSet::new(),
            open_files: HashMap::new(),
        };
        let volt = VoltMetadata {
            name: "volt".to_string(),
            version: "0.1.0".to_string(),
            display_name: "Volt".to_string(),
            author: "test".to_string(),
            description: String::new(),
            icon: None,
            repository: None,
            wasm: None,
            color_themes: None,
            icon_themes: None,
            dir: None,
            activation: Some(VoltActivation {
                language: Some(vec!["rust".to_string()]),
                workspace_contains: None,
            }),
            config: None,
        };
        let started = |spawned_by: Option<PluginId>| {
            let (sender, messages) = crossbeam_channel::unbounded();
            let id = volt.id();
            (
                PluginServerRpcHandler::new(id, spawned_by, None, sender),
                messages,
            )
        };
        let is_told_to_end = |messages: &crossbeam_channel::Receiver<JsonRpc>| {
            messages
                .try_iter()
                .any(|m| m.get_method() == Some(Shutdown::METHOD))
        };
        let stop = || PluginCatalogNotification::StopVolt(volt.info());
        let enable = || PluginCatalogNotification::EnableVolt(volt.info());
        let loaded = PluginCatalogNotification::PluginServerLoaded;

        // Turned off while it waits for its language, and before it was found.
        let found =
            || PluginCatalogNotification::UnactivatedVolts(vec![volt.clone()]);
        catalog.handle_notification(found());
        assert_eq!(catalog.unactivated_volts.len(), 1);
        catalog.handle_notification(stop());
        assert!(catalog.unactivated_volts.is_empty());
        catalog.handle_notification(found());
        assert!(catalog.unactivated_volts.is_empty());

        // Turned off while it starts.
        let (late, messages) = started(None);
        catalog.handle_notification(loaded(late));
        assert!(catalog.plugins.is_empty() && is_told_to_end(&messages));

        // Turned on again, with a server on its way when it is turned off and on.
        catalog.handle_notification(enable());
        let (first, first_messages) = started(None);
        let (server, server_messages) = started(Some(first.plugin_id));
        catalog.handle_notification(loaded(first));
        assert_eq!(catalog.plugins.len(), 1);
        catalog.handle_notification(stop());
        assert!(catalog.plugins.is_empty() && is_told_to_end(&first_messages));
        catalog.handle_notification(enable());
        catalog.handle_notification(loaded(server));
        assert!(catalog.plugins.is_empty() && is_told_to_end(&server_messages));

        // Both starts of a plugin turned off and on while it started.
        let (earlier, earlier_messages) = started(None);
        let (later, later_messages) = started(None);
        let (its_server, _server_messages) = started(Some(later.plugin_id));
        let ids = [later.plugin_id, its_server.plugin_id];
        catalog.handle_notification(loaded(earlier));
        catalog.handle_notification(loaded(later));
        catalog.handle_notification(loaded(its_server));
        assert!(
            is_told_to_end(&earlier_messages) && !is_told_to_end(&later_messages)
        );
        assert_eq!(
            catalog.plugins.keys().copied().collect::<HashSet<_>>(),
            ids.into()
        );
        proxy_rpc.shutdown();
    }
}
