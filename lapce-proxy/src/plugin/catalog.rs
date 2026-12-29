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

use floem_rope::{Rope, RopeDelta};
use lapce_core::directory::Directory;
use lapce_rpc::{
    RpcError,
    dap_types::{self, DapId, DapServer, SetBreakpointsResponse},
    plugin::{PluginId, VoltID, VoltInfo, VoltMetadata},
    proxy::ProxyResponse,
    style::LineStyle,
};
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
    volt_icon,
    wasi::{load_all_volts, reason, start_or_tell, tell_not_started},
};
use crate::plugin::{
    CHANGES_PLUGINS, FetchedVolt, installed_folder,
    psp::{PluginHandlerNotification, STOPPED_EARLY},
    remove_volt, tell_not_uninstalled,
    wasi::enable_volt,
};

pub struct PluginCatalog {
    workspace: Option<PathBuf>,
    plugin_rpc: PluginCatalogRpcHandler,
    plugins: HashMap<PluginId, PluginServerRpcHandler>,
    daps: HashMap<DapId, DapRpcHandler>,
    debuggers: HashMap<String, DebuggerData>,
    plugin_configurations: HashMap<String, HashMap<String, serde_json::Value>>,
    unactivated_volts: HashMap<VoltID, VoltMetadata>,
    /// The volts that are turned off, and those removed since the start. One can still be on its way to start.
    stopped: HashSet<VoltID>,
    /// The volts removed since the start: one that is installed again is a new one.
    removed: HashSet<VoltID>,
    /// The volts that are being fetched or put in their place, each with the number of its last
    /// install.
    installing: HashMap<VoltID, u64>,
    installs: u64,
    /// The plugins that were ended. One can still have a server on its way to start.
    ended: HashSet<PluginId>,
    /// The servers that ended before the plugin that waits for each was there, by the plugin.
    ended_early: HashMap<PluginId, Vec<PluginId>>,
    open_files: HashMap<PathBuf, String>,
    extra_plugin_paths: Vec<PathBuf>,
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
            stopped: disabled_volts.iter().cloned().collect(),
            removed: HashSet::new(),
            installing: HashMap::new(),
            installs: 0,
            ended: HashSet::new(),
            ended_early: HashMap::new(),
            open_files: HashMap::new(),
            extra_plugin_paths: extra_plugin_paths.clone(),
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
        self.end_plugins(volt_id, None);
    }

    /// Ends what runs of `volt_id`, the plugin and the servers it has started, but not the servers
    /// that `but_by` has started.
    fn end_plugins(&mut self, volt_id: &VoltID, but_by: Option<PluginId>) {
        let of_volt = |_: &PluginId, plugin: &mut PluginServerRpcHandler| {
            plugin.volt_id == *volt_id
                && (but_by.is_none() || plugin.spawned_by != but_by)
        };
        let plugins: Vec<_> = self.plugins.extract_if(of_volt).collect();
        for (_, plugin) in plugins {
            self.end(plugin);
        }
    }

    /// Tells the plugin `to` that `server`, which it has asked for, runs.
    fn tell_loaded(&self, to: PluginId, server: PluginId) {
        if let Some(plugin) = self.plugins.get(&to) {
            plugin.handle_rpc(PluginServerRpc::Handler(
                PluginHandlerNotification::SpawnedPluginLoaded { plugin_id: server },
            ));
        }
    }

    /// Tells the plugin `to` that `server`, which it has asked for, does not run.
    fn tell_failed(&self, to: PluginId, server: PluginId) {
        if let Some(plugin) = self.plugins.get(&to) {
            plugin.handle_rpc(PluginServerRpc::Handler(
                PluginHandlerNotification::SpawnedPluginFailed {
                    plugin_id: server,
                    why: STOPPED_EARLY.to_string(),
                },
            ));
        }
    }

    fn end(&mut self, plugin: PluginServerRpcHandler) {
        self.ended.insert(plugin.plugin_id);
        if let Some(spawned_by) = plugin.spawned_by
            && !self.plugins.contains_key(&spawned_by)
            && !self.ended.contains(&spawned_by)
        {
            let early = self.ended_early.entry(spawned_by).or_default();
            early.push(plugin.plugin_id);
        }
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
        self.plugin_rpc.given.lock().take_back(plugin.plugin_id);
        self.plugin_rpc.core_rpc.servers_changed();
    }

    fn start_unactivated_volts(&mut self, to_be_activated: Vec<VoltID>) {
        for id in to_be_activated.iter() {
            if let Some(meta) = self.unactivated_volts.remove(id) {
                self.start(meta);
            }
        }
    }

    fn start(&self, meta: VoltMetadata) {
        let workspace = self.workspace.clone();
        let configurations = self.plugin_configurations.get(&meta.name).cloned();
        tracing::debug!("{:?} {:?}", meta.id(), configurations);
        let plugin_rpc = self.plugin_rpc.clone();
        thread::spawn(move || {
            start_or_tell(workspace, configurations, plugin_rpc, meta);
        });
    }

    fn tell_not_installed(&self, volt: VoltInfo, err: &anyhow::Error) {
        tracing::error!("{} is not installed: {err:?}", volt.id());
        self.plugin_rpc.core_rpc.volt_installing(volt, reason(err));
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
                if is_ended || self.ended.contains(&plugin.plugin_id) {
                    if let Some(spawned_by) = plugin.spawned_by {
                        self.tell_failed(spawned_by, plugin.plugin_id);
                    }
                    self.end(plugin);
                    return;
                }
                if plugin.spawned_by.is_none() {
                    // Turned off and on while it started, it comes twice. A server of its own can
                    // have come before it.
                    self.end_plugins(&plugin.volt_id, Some(plugin.plugin_id));
                }

                // TODO: check if the server has did open registered
                match self.plugin_rpc.proxy_rpc.get_open_files_content() {
                    Ok(ProxyResponse::GetOpenFilesContentResponse { items }) => {
                        for item in items {
                            let language_id = Some(item.language_id.clone());
                            let path = item.uri.to_file_path().ok();
                            let kept = path.as_deref();
                            if kept
                                .is_some_and(|of| self.plugin_rpc.is_kept_away(of))
                            {
                                continue;
                            }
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

                self.plugins.insert(plugin_id, plugin);
                self.plugin_rpc.core_rpc.servers_changed();

                if let Some(spawned_by) = spawned_by {
                    self.tell_loaded(spawned_by, plugin_id);
                }
                // Its own servers can have come before it, and it waits for the word of them.
                for (server, of) in &self.plugins {
                    if of.spawned_by == Some(plugin_id) {
                        self.tell_loaded(plugin_id, *server);
                    }
                }
                for server in self.ended_early.remove(&plugin_id).unwrap_or_default()
                {
                    self.tell_failed(plugin_id, server);
                }
            }
            ServerStopped(server) => match self.plugins.remove(&server) {
                Some(server) => self.end(server),
                None => {
                    // It can have died before the word that it runs is here.
                    self.ended.insert(server);
                }
            },
            InstallVolt(volt) => {
                tracing::debug!("InstallVolt {:?}", volt);
                let volt_id = volt.id();
                if self.removed.remove(&volt_id) {
                    self.stopped.remove(&volt_id);
                }
                self.installs += 1;
                let install = self.installs;
                self.installing.insert(volt_id, install);
                let plugin_rpc = self.plugin_rpc.clone();
                thread::spawn(move || {
                    let fetched = FetchedVolt::fetch(&volt);
                    plugin_rpc.tell(VoltFetched(volt, install, fetched));
                });
            }
            VoltFetched(volt, install, fetched) => {
                let volt_id = volt.id();
                // It was uninstalled since, or is being installed once more.
                if self.installing.get(&volt_id) != Some(&install) {
                    return;
                }
                let fetched = match fetched {
                    Ok(fetched) => fetched,
                    Err(err) => {
                        self.installing.remove(&volt_id);
                        self.tell_not_installed(volt, &err);
                        return;
                    }
                };
                self.unactivated_volts.remove(&volt_id);
                self.end_plugins(&volt_id, None);
                let plugin_rpc = self.plugin_rpc.clone();
                thread::spawn(move || {
                    let _alone = CHANGES_PLUGINS.lock();
                    let in_place = fetched.put_in_place();
                    plugin_rpc.tell(VoltInPlace(volt, install, in_place));
                });
            }
            VoltInPlace(volt, install, in_place) => {
                let volt_id = volt.id();
                let current = self.installing.get(&volt_id).copied();
                if current == Some(install) {
                    self.installing.remove(&volt_id);
                }
                let is_off = self.stopped.contains(&volt_id);
                match in_place {
                    // It was uninstalled while it was put there.
                    Ok(meta) if current.is_none() => {
                        self.handle_notification(RemoveVolt(meta));
                    }
                    Ok(meta) => {
                        let core_rpc = &self.plugin_rpc.core_rpc;
                        core_rpc.volt_installed(meta.clone(), volt_icon(&meta));
                        if !is_off {
                            self.start(meta);
                        }
                    }
                    Err(err) => {
                        self.tell_not_installed(volt.clone(), &err);
                        // The version from before, if there is one.
                        let id = volt_id.to_string();
                        let is_there = Directory::plugins_directory()
                            .is_some_and(|plugins| plugins.join(id).exists());
                        if is_there && !is_off {
                            self.handle_notification(EnableVolt(volt));
                        }
                    }
                }
            }
            InstallDropped(volt) => {
                // One that was asked for since goes on.
                if !self.installing.contains_key(&volt.id()) {
                    self.tell_not_installed(
                        volt,
                        &anyhow::anyhow!("it was being uninstalled"),
                    );
                }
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
                let core_rpc = self.plugin_rpc.core_rpc.clone();
                match installed_folder(&volt) {
                    Ok(installed) => {
                        self.stop_volt(&volt.id());
                        self.removed.insert(volt.id());
                        let dropped = self.installing.remove(&volt.id()).is_some();
                        let plugin_rpc = self.plugin_rpc.clone();
                        thread::spawn(move || {
                            if !remove_volt(&core_rpc, &volt, installed) && dropped {
                                plugin_rpc.tell(InstallDropped(volt.info()));
                            }
                        });
                    }
                    Err(err) => tell_not_uninstalled(&core_rpc, &volt, &err),
                }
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
                let extra_plugin_paths = self.extra_plugin_paths.clone();
                thread::spawn(move || {
                    let core_rpc = plugin_rpc.core_rpc.clone();
                    let name = volt.display_name.clone();
                    if let Err(err) =
                        enable_volt(plugin_rpc, &extra_plugin_paths, volt)
                    {
                        tell_not_started(&core_rpc, &name, &err);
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
        io::{Read, Write},
        path::{Path, PathBuf},
        thread,
        time::Duration,
    };

    use jsonrpc_lite::JsonRpc;

    use floem_rope::{Rope, RopeDelta};
    use lapce_core::directory::Directory;
    use lapce_rpc::{
        buffer::BufferId,
        core::{CoreNotification, CoreRpc, CoreRpcHandler},
        disk::Overwrite,
        plugin::{VoltActivation, VoltMetadata},
        proxy::{ProxyNotification, ProxyRequest, ProxyResponse, ProxyRpcHandler},
    };
    use lsp_types::request::{Request, Shutdown};

    use super::{FetchedVolt, PluginCatalog};
    use crate::{
        dispatch::{Dispatcher, git_without_upkeep, leave_out_settings_of_the_user},
        plugin::{
            PluginCatalogNotification, PluginCatalogRpcHandler, PluginId,
            install_theme,
            psp::{
                PluginHandlerNotification, PluginServerRpc, PluginServerRpcHandler,
            },
            remove_left_installs, uninstall_theme,
            wasi::{
                load_volt, reason,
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

    #[derive(Clone, Copy, PartialEq)]
    enum Place {
        Installed,
        /// Under development, in its own folder that Lapce is given the path of.
        ExtraPath,
        /// The same, with a link to it in the plugins folder.
        Linked,
    }

    impl Proxy {
        fn start(activation: &str, is_off: bool) -> Self {
            Self::start_volt(Place::Installed, activation, is_off, |_| volt(""))
        }

        /// Starts it with a volt at `place`, of the text that `wat` gives for its folder.
        fn start_volt(
            place: Place,
            activation: &str,
            is_off: bool,
            wat: impl FnOnce(&Path) -> String,
        ) -> Self {
            let folder = tempfile::tempdir().unwrap();
            assert!(Directory::set_profile_dir(folder.path().join("profile")));
            let file = folder.path().join("workspace/a.rs");
            fs::create_dir(file.parent().unwrap()).unwrap();
            fs::write(&file, "").unwrap();
            let plugins = Directory::plugins_directory().unwrap();
            let own = folder.path().join("own");
            let plugin = match place {
                Place::Installed => plugins.join("test.volt"),
                Place::ExtraPath | Place::Linked => own.clone(),
            };
            fs::create_dir(&plugin).unwrap();
            if place == Place::Linked {
                link(&own, &plugins.join("linked"));
            }
            let about = format!(
                "name = \"volt\"\nversion = \"0.1.0\"\nauthor = \"test\"\n\
                 display-name = \"Volt\"\ndescription = \"\"\n\
                 wasm = \"volt.wat\"\n[activation]\n{activation}\n"
            );
            fs::write(plugin.join("volt.toml"), about).unwrap();
            fs::write(plugin.join("volt.wat"), wat(&plugin)).unwrap();
            let volt = load_volt(&plugin).unwrap();

            let (core, proxy) = (CoreRpcHandler::new(), ProxyRpcHandler::new());
            let mut dispatcher = Dispatcher::new(core.clone(), proxy.clone());
            let rpc = proxy.clone();
            thread::spawn(move || rpc.mainloop(&mut dispatcher));
            let workspace = file.parent().map(|path| path.to_path_buf());
            let off = if is_off { vec![volt.id()] } else { Vec::new() };
            let extra = if place == Place::ExtraPath {
                vec![own]
            } else {
                Vec::new()
            };
            proxy.initialize(workspace, off, extra, HashMap::new(), 0, 0);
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
            self.titled_within(seconds).map(|(_, text)| text)
        }

        /// The same, with the title of a message.
        fn titled_within(&self, seconds: u64) -> Option<(String, String)> {
            let end = std::time::Instant::now() + Duration::from_secs(seconds);
            while let Ok(rpc) = self.core.rx().recv_deadline(end) {
                let CoreRpc::Notification(rpc) = rpc else {
                    continue;
                };
                match *rpc {
                    CoreNotification::ShowMessage { title, message } => {
                        return Some((title, message.message));
                    }
                    CoreNotification::VoltRemoved { .. } => {
                        return Some((String::new(), "removed".to_string()));
                    }
                    CoreNotification::VoltInstalling { error, .. } => {
                        return Some((
                            String::new(),
                            format!("not installed: {error}"),
                        ));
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

        #[cfg(unix)]
        fn wait_until(&self, what: &str, is_so: impl Fn() -> bool) {
            for _ in 0..200 {
                if is_so() {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
            panic!("{what}: not in 20 seconds");
        }

        /// The names of the servers "one" and "two" whose process runs.
        #[cfg(unix)]
        fn running(&self) -> Vec<&'static str> {
            let runs = |name: &&str| runs(&self.pid(name));
            ["one", "two"].into_iter().filter(runs).collect()
        }

        #[cfg(unix)]
        fn hover(&self) -> Result<ProxyResponse, lapce_rpc::RpcError> {
            let (sender, answers) = std::sync::mpsc::channel();
            let position = lsp_types::Position::new(0, 0);
            self.proxy
                .get_hover(1, self.file.clone(), position, move |answer| {
                    sender.send(answer).unwrap();
                });
            let answer = answers.recv_timeout(Duration::from_secs(20));
            answer.expect("the hover is answered")
        }

        #[cfg(unix)]
        fn pid(&self, name: &str) -> String {
            let folder = self.volt.dir.as_ref().unwrap();
            fs::read_to_string(folder.join(name)).unwrap()
        }

        fn turn_off_and_on(&self) {
            self.proxy.disable_volt(self.volt.info());
            self.proxy.enable_volt(self.volt.info());
            self.wait_started();
        }

        fn uninstall(&self) {
            self.proxy.remove_volt(self.volt.clone());
            assert_eq!(self.told(), "removed");
            assert!(!self.volt.dir.as_ref().unwrap().exists());
            assert_eq!(self.told_within(2), None);
        }
    }

    #[cfg(unix)]
    fn runs(pid: &str) -> bool {
        let mut kill = std::process::Command::new("kill");
        let output = kill.args(["-0", pid.trim()]).output().unwrap();
        output.status.success()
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
            proxy.turn_off_and_on();
        }
        assert_eq!(proxy.told_within(2), None, "it started once each time");
    }

    /// `folder` as the registry has it.
    fn archive(folder: &Path) -> Vec<u8> {
        let mut archive = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        archive.append_dir_all(".", folder).unwrap();
        archive.into_inner().unwrap().finish().unwrap()
    }

    fn ok(len: usize) -> Vec<u8> {
        format!(
            "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {len}\r\n\r\n"
        )
        .into_bytes()
    }

    /// Makes a server of the test's own the registry of plugins. For any plugin it sends `answer`,
    /// head and all, and the last half of that only when `go_on` says so.
    fn serve(answer: Vec<u8>, go_on: impl Fn() + Send + 'static) {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", server.local_addr().unwrap());
        // SAFETY: the test is alone in its process, and nothing else reads the environment now.
        unsafe { std::env::set_var(crate::plugin::TEST_REGISTRY, &address) };
        let at = format!("{address}/archive").into_bytes();
        thread::spawn(move || {
            for client in server.incoming() {
                let mut client = client.unwrap();
                let (mut request, mut byte) = (Vec::new(), [0]);
                while !request.ends_with(b"\r\n\r\n") {
                    client.read_exact(&mut byte).unwrap();
                    request.extend(byte);
                }
                if request.starts_with(b"GET /archive ") {
                    let (first, last) = answer.split_at(answer.len() / 2);
                    client.write_all(first).unwrap();
                    go_on();
                    client.write_all(last).unwrap();
                } else {
                    client
                        .write_all(&[ok(at.len()), at.clone()].concat())
                        .unwrap();
                }
            }
        });
    }

    /// The answer with version 0.2.0 of `volt`, in place of its 0.1.0.
    fn next_version(volt: &VoltMetadata) -> Vec<u8> {
        let folder = tempfile::tempdir().unwrap();
        for name in ["volt.toml", "volt.wat"] {
            let text = fs::read_to_string(volt.dir.as_ref().unwrap().join(name));
            // A theme has no code.
            let Ok(text) = text else { continue };
            let text = text.replace("0.1.0", "0.2.0");
            fs::write(folder.path().join(name), text).unwrap();
        }
        let archive = archive(folder.path());
        [ok(archive.len()), archive].concat()
    }

    fn list(folder: &Path) -> Vec<PathBuf> {
        let entries = folder.read_dir().unwrap().flatten();
        let mut paths: Vec<_> = entries.map(|entry| entry.path()).collect();
        paths.sort();
        paths
    }

    /// The names and texts in `folder`, and what the folder of plugins has.
    fn files(folder: &Path) -> (Vec<(PathBuf, Vec<u8>)>, Vec<PathBuf>) {
        let files = list(folder).into_iter();
        (
            files
                .map(|path| (path.clone(), fs::read(path).unwrap()))
                .collect(),
            list(&Directory::plugins_directory().unwrap()),
        )
    }

    /// An update that gets `answer` leaves the plugin as it was, running, and is told.
    fn a_failed_update_changes_nothing(answer: Vec<u8>) {
        let proxy = Proxy::start(AT_ONCE, false);
        proxy.wait_started();
        let folder = proxy.volt.dir.clone().unwrap();
        let before = files(&folder);
        serve(answer, || {});
        proxy.proxy.install_volt(proxy.volt.info());
        let told = proxy.told();
        assert!(told.starts_with("not installed: "), "{told}");
        assert_eq!(proxy.told_within(1), None, "nothing is started or ended");
        assert_eq!(files(&folder), before);
        // One that does not run would start.
        proxy.proxy.enable_volt(proxy.volt.info());
        assert_eq!(proxy.told_within(2), None, "it has run on");
    }

    #[test]
    fn an_update_that_is_refused_changes_nothing() {
        if is_alone(
            "plugin::catalog::tests::an_update_that_is_refused_changes_nothing",
        ) {
            a_failed_update_changes_nothing(
                b"HTTP/1.1 500 No\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
                    .to_vec(),
            );
        }
    }

    #[test]
    fn an_update_that_breaks_off_changes_nothing() {
        if is_alone(
            "plugin::catalog::tests::an_update_that_breaks_off_changes_nothing",
        ) {
            let folder = tempfile::tempdir().unwrap();
            fs::write(folder.path().join("volt.toml"), "name = \"volt\"").unwrap();
            let noise: Vec<_> = (0..100_000u32)
                .flat_map(|n| n.wrapping_mul(2_654_435_761).to_le_bytes())
                .collect();
            fs::write(folder.path().join("volt.wat"), noise).unwrap();
            let archive = archive(folder.path());
            let half = &archive[..archive.len() / 2];
            a_failed_update_changes_nothing([&ok(archive.len()), half].concat());
        }
    }

    #[test]
    fn an_update_without_a_volt_toml_changes_nothing() {
        if is_alone(
            "plugin::catalog::tests::an_update_without_a_volt_toml_changes_nothing",
        ) {
            let folder = tempfile::tempdir().unwrap();
            fs::write(folder.path().join("other"), "").unwrap();
            let archive = archive(folder.path());
            a_failed_update_changes_nothing([ok(archive.len()), archive].concat());
        }
    }

    /// The plugin as it is installed.
    fn installed(proxy: &Proxy) -> Option<VoltMetadata> {
        load_volt(proxy.volt.dir.as_ref().unwrap()).ok()
    }

    /// Updates a plugin that runs, and does `meanwhile` with it when half of the update is here.
    fn update_and(meanwhile: impl FnOnce(&Proxy)) -> Proxy {
        let proxy = Proxy::start(AT_ONCE, false);
        proxy.wait_started();
        let (half, is_half) = std::sync::mpsc::channel();
        let (go_on, goes_on) = std::sync::mpsc::channel();
        serve(next_version(&proxy.volt), move || {
            half.send(()).unwrap();
            goes_on.recv().unwrap();
        });
        proxy.proxy.install_volt(proxy.volt.info());
        is_half.recv_timeout(Duration::from_secs(60)).unwrap();
        assert_eq!(proxy.told_within(1), None, "the old one runs");
        let found = crate::plugin::wasi::find_all_volts(&[]);
        assert_eq!(found.len(), 1, "what is here of the new one is no plugin");
        assert_eq!(installed(&proxy).unwrap().version, "0.1.0");
        meanwhile(&proxy);
        go_on.send(()).unwrap();
        proxy
    }

    fn only_plugin_is(proxy: &Proxy, version: Option<&str>) {
        for _ in 0..100 {
            let of_plugin = installed(proxy).map(|volt| volt.version);
            let folder = Directory::plugins_directory().unwrap();
            let count = folder.read_dir().unwrap().count();
            if of_plugin.as_deref() == version && count == version.iter().count() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!(
            "{:?} {:?}",
            installed(proxy),
            list(&Directory::plugins_directory().unwrap())
        );
    }

    #[test]
    fn an_update_takes_the_place_of_the_old_version() {
        if is_alone(
            "plugin::catalog::tests::an_update_takes_the_place_of_the_old_version",
        ) {
            let proxy = update_and(|_| {});
            proxy.wait_started();
            assert_eq!(proxy.told_within(1), None, "once");
            only_plugin_is(&proxy, Some("0.2.0"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_update_ends_the_servers_of_the_old_version() {
        if !is_alone(
            "plugin::catalog::tests::an_update_ends_the_servers_of_the_old_version",
        ) {
            return;
        }
        let proxy = with_two_servers(true, "");
        let pids = ["one", "two"].map(|name| proxy.pid(name));
        serve(
            b"HTTP/1.1 404 No\r\nConnection: close\r\n\r\n".to_vec(),
            || {},
        );
        proxy.proxy.install_volt(proxy.volt.info());
        assert!(proxy.told().starts_with("not installed: "));
        thread::sleep(Duration::from_secs(1));
        assert_eq!(proxy.running(), ["one", "two"], "of one that failed");

        serve(next_version(&proxy.volt), || {});
        proxy.proxy.install_volt(proxy.volt.info());
        proxy.wait_until("both are ended", || !pids.iter().any(|pid| runs(pid)));
        only_plugin_is(&proxy, Some("0.2.0"));
    }

    #[test]
    fn a_plugin_turned_off_during_its_update_stays_off() {
        if is_alone(
            "plugin::catalog::tests::a_plugin_turned_off_during_its_update_stays_off",
        ) {
            let proxy =
                update_and(|proxy| proxy.proxy.disable_volt(proxy.volt.info()));
            assert_eq!(proxy.told_within(2), None);
            only_plugin_is(&proxy, Some("0.2.0"));
            proxy.proxy.enable_volt(proxy.volt.info());
            proxy.wait_started();
        }
    }

    #[test]
    fn a_plugin_uninstalled_during_its_update_stays_away() {
        if is_alone(
            "plugin::catalog::tests::a_plugin_uninstalled_during_its_update_stays_away",
        ) {
            let proxy = update_and(|proxy| proxy.uninstall());
            assert_eq!(proxy.told_within(2), None);
            only_plugin_is(&proxy, None);
        }
    }

    /// Makes the removal of the folder of a plugin that runs fail, on Windows as long as the file is
    /// held.
    #[cfg(windows)]
    fn keep_from_removal(folder: &Path) -> fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        let mut open = fs::OpenOptions::new();
        // FILE_SHARE_READ | FILE_SHARE_WRITE, without FILE_SHARE_DELETE
        open.read(true).share_mode(0x1 | 0x2);
        open.open(folder.join("volt.toml")).unwrap()
    }

    #[cfg(not(windows))]
    fn keep_from_removal(folder: &Path) {
        fs::remove_dir_all(folder).unwrap();
        fs::write(folder, "").unwrap();
    }

    #[test]
    fn an_update_that_a_failed_uninstall_has_dropped_is_told() {
        if !is_alone(
            "plugin::catalog::tests::an_update_that_a_failed_uninstall_has_dropped_is_told",
        ) {
            return;
        }
        let proxy = update_and(|proxy| {
            let _held = keep_from_removal(proxy.volt.dir.as_ref().unwrap());
            proxy.proxy.remove_volt(proxy.volt.clone());
            let told = proxy.told();
            assert!(told.starts_with("Could not uninstall Volt"), "{told}");
            let told = proxy.told_within(5).expect("the update's end");
            assert!(told.starts_with("not installed: "), "{told}");
        });
        assert_eq!(proxy.told_within(2), None);
    }

    #[test]
    fn an_update_that_cannot_take_the_place_leaves_the_old_version_running() {
        if !is_alone(
            "plugin::catalog::tests::an_update_that_cannot_take_the_place_leaves_the_old_version_running",
        ) {
            return;
        }
        let proxy = update_and(|_| {
            // Where the old version would be moved to.
            let plugins = list(&Directory::plugins_directory().unwrap());
            let is_new = |path: &&PathBuf| !path.ends_with("test.volt");
            let new = plugins.iter().find(is_new).unwrap();
            fs::create_dir_all(new.join("old/in the way")).unwrap();
        });
        let told = proxy.told();
        assert!(told.starts_with("not installed: "), "{told}");
        proxy.wait_started();
        only_plugin_is(&proxy, Some("0.1.0"));
    }

    fn make_old(folder: &Path, days: u64) {
        let age = Duration::from_secs(days * 25 * 60 * 60);
        let then = std::time::SystemTime::now() - age;
        #[cfg(unix)]
        fs::File::open(folder).unwrap().set_modified(then).unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // FILE_WRITE_ATTRIBUTES, FILE_FLAG_BACKUP_SEMANTICS
            let mut open = fs::OpenOptions::new();
            open.access_mode(0x100).custom_flags(0x0200_0000);
            open.open(folder).unwrap().set_modified(then).unwrap();
        }
    }

    #[test]
    fn what_an_install_left_that_was_cut_short_goes_a_day_later() {
        let plugins = tempfile::tempdir().unwrap();
        let of = |name: &str, days: u64| {
            let folder = plugins.path().join(name);
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("file"), "").unwrap();
            make_old(&folder, days);
            folder
        };
        let (left, young) = (of(".install-a", 1), of(".install-b", 0));
        let plugin = of("test.volt", 1);
        remove_left_installs(plugins.path());
        assert!(!left.exists() && young.exists() && plugin.exists());
    }

    #[test]
    fn an_update_of_a_plugin_that_is_off_leaves_it_off() {
        if !is_alone(
            "plugin::catalog::tests::an_update_of_a_plugin_that_is_off_leaves_it_off",
        ) {
            return;
        }
        let proxy = Proxy::start(AT_ONCE, true);
        serve(next_version(&proxy.volt), || {});
        proxy.proxy.install_volt(proxy.volt.info());
        assert_eq!(proxy.told_within(3), None);
        only_plugin_is(&proxy, Some("0.2.0"));
        proxy.proxy.enable_volt(proxy.volt.info());
        proxy.wait_started();
        // After an uninstall it is a new one.
        proxy.proxy.disable_volt(proxy.volt.info());
        proxy.uninstall();
        proxy.proxy.install_volt(proxy.volt.info());
        proxy.wait_started();
    }

    /// Does with a plugin that does `end` after its first message all that can be done with one,
    /// where each start of it tells `starts`.
    fn all_can_be_done(end: &str, starts: [&str; 2]) {
        let proxy =
            Proxy::start_volt(Place::Installed, AT_ONCE, false, |_| volt(end));
        let started = |what: &str| {
            assert_eq!([proxy.told(), proxy.told()], starts, "{what}");
            assert_eq!(proxy.told_within(1), None, "{what}: once");
        };
        started("the start");
        proxy.proxy.disable_volt(proxy.volt.info());
        assert_eq!(proxy.told_within(1), None, "off");
        proxy.proxy.enable_volt(proxy.volt.info());
        started("on");
        proxy.proxy.reload_volt(proxy.volt.clone());
        started("reloaded");
        serve(next_version(&proxy.volt), || {});
        proxy.proxy.install_volt(proxy.volt.info());
        started("updated");
        proxy.uninstall();
    }

    #[test]
    fn all_can_be_done_with_a_plugin_that_runs() {
        if is_alone(
            "plugin::catalog::tests::all_can_be_done_with_a_plugin_that_runs",
        ) {
            all_can_be_done("", ["message 1", "message 2"]);
        }
    }

    #[test]
    fn all_can_be_done_with_a_plugin_that_has_stopped() {
        if is_alone(
            "plugin::catalog::tests::all_can_be_done_with_a_plugin_that_has_stopped",
        ) {
            let stopped = "Volt has stopped: it exited with code 3. \
                           Reload Plugin starts it again.";
            let end = "(call $proc_exit (i32.const 3))";
            all_can_be_done(end, ["message 1", stopped]);
        }
    }

    #[test]
    fn a_plugin_that_does_not_start_is_told() {
        if !is_alone("plugin::catalog::tests::a_plugin_that_does_not_start_is_told")
        {
            return;
        }
        let proxy = Proxy::start_volt(Place::Installed, AT_ONCE, false, |_| {
            "(module (import \"lapce\" \"no_such\" (func)))".to_string()
        });
        let starts = || {
            let told = proxy.told();
            assert!(told.starts_with("Volt did not start: "), "{told}");
            assert!(told.contains("lapce::no_such"), "{told}");
            assert!(told.ends_with(". Reload Plugin tries it again."), "{told}");
            assert_eq!(proxy.told_within(1), None, "once");
        };
        starts();
        proxy.proxy.reload_volt(proxy.volt.clone());
        starts();
        proxy.uninstall();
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

    /// Has a file by its name for its process, and one more once it is initialized. It answers
    /// `initialize`, and any other request as if it were for a hover.
    #[cfg(unix)]
    const SERVER: &str = r#"#!/bin/sh
file="$(dirname "$0")/$1"
echo $$ > "$file"
while read -r header; do
  length=$(printf %s "$header" | tr -dc 0-9)
  read -r blank
  message=$(dd bs=1 count="$length" 2> /dev/null)
  echo "$message" >> "$file.heard"
  method=$(printf %s "$message" | sed -n 's/.*"method":"\([^"]*\)".*/\1/p')
  if [ "$method" = "$(cat "$(dirname "$0")/dies-at" 2> /dev/null)" ]; then
    exit 1
  fi
  if [ "$method" = "$(cat "$(dirname "$0")/hangs-at" 2> /dev/null)" ]; then
    exec sleep 600
  fi
  id=$(printf %s "$message" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  if [ -z "$id" ]; then
    touch "$file.initialized"
    continue
  fi
  refusal="$(dirname "$0")/refusal"
  if [ -e "$refusal" ]; then
    answer="{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":$(cat "$refusal")}"
    printf 'Content-Length: %s\r\n\r\n%s' "${#answer}" "$answer"
    exit 1
  fi
  more=$(cat "$(dirname "$0")/capabilities" 2> /dev/null)
  result="{\"capabilities\":{\"hoverProvider\":true$more},\"contents\":\"from the server\"}"
  answer="{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":$result}"
  printf 'Content-Length: %s\r\n\r\n%s' "${#answer}" "$answer"
  if [ "$method" = "$(cat "$(dirname "$0")/dies-after" 2> /dev/null)" ]; then
    exit 1
  fi
done
"#;

    /// Starts a volt that starts the servers "one" and "two", by a request or in the older way,
    /// by a notification, does what `then` says, and waits for them.
    #[cfg(unix)]
    fn with_two_servers(by_request: bool, then: &str) -> Proxy {
        let proxy = starting_two_servers(by_request, then, |_| {});
        assert_eq!(proxy.told(), "started");
        proxy.wait_until("both are initialized", || {
            ["one", "two"].iter().all(|name| {
                let file = format!("{name}.initialized");
                proxy.volt.dir.as_ref().unwrap().join(file).exists()
            })
        });
        proxy
    }

    /// The same, where `prepare` is given the folder with the program "server" before the start.
    /// The volt writes what it is answered to "answer-one" and "answer-two".
    #[cfg(unix)]
    fn starting_two_servers(
        by_request: bool,
        then: &str,
        prepare: impl FnOnce(&Path),
    ) -> Proxy {
        let proxy = Proxy::start_volt(Place::Installed, AT_ONCE, false, |folder| {
            let path = folder.join("server");
            fs::write(&path, SERVER).unwrap();
            prepare(folder);
            let start = |name: &str| {
                let mut start = serde_json::json!({
                    "jsonrpc": "2.0",
                    "method": "host/startLspServer",
                    "params": {
                        "serverUri": lsp_types::Url::from_file_path(&path).unwrap(),
                        "serverArgs": [name],
                        "documentSelector": [{ "language": "rust" }],
                        "options": null,
                    },
                });
                if by_request {
                    start["id"] = 7.into();
                }
                start.to_string()
            };
            let (one, two) = (start("one"), start("two"));
            let then = format!(
                "(call $write (i32.const 1) (i32.const 5000) (i32.const {}))
                (call $host_handle_rpc)
                (call $write_file (i32.const 6600) (i32.const 10) (i32.const 2097152)
                  (call $read_all (i32.const 0) (i32.const 2097152)))
                (call $write (i32.const 1) (i32.const 7000) (i32.const {}))
                (call $host_handle_rpc)
                (call $write_file (i32.const 6700) (i32.const 10) (i32.const 2097152)
                  (call $read_all (i32.const 0) (i32.const 2097152)))
                (call $tell (i32.const 6500) (i32.const 7))
                {then}",
                one.len(),
                two.len()
            );
            let texts = [
                (5000, one.as_str()),
                (7000, two.as_str()),
                (6500, "started"),
                (6600, "answer-one"),
                (6700, "answer-two"),
            ];
            crate::plugin::wasi::tests::volt_that(
                "wasi_snapshot_preview1",
                1,
                &texts,
                &then,
            )
        });
        proxy
    }

    #[cfg(unix)]
    fn both_run_until_the_plugin_is_turned_off(by_request: bool) {
        let proxy = with_two_servers(by_request, "");
        thread::sleep(Duration::from_secs(1));
        assert_eq!(proxy.running(), ["one", "two"]);
        proxy.proxy.disable_volt(proxy.volt.info());
        proxy.wait_until("both are ended", || proxy.running().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn both_servers_of_a_plugin_run_until_it_is_turned_off() {
        if is_alone(
            "plugin::catalog::tests::both_servers_of_a_plugin_run_until_it_is_turned_off",
        ) {
            both_run_until_the_plugin_is_turned_off(true);
        }
    }

    #[cfg(unix)]
    #[test]
    fn so_do_servers_that_were_started_by_a_notification() {
        if is_alone(
            "plugin::catalog::tests::so_do_servers_that_were_started_by_a_notification",
        ) {
            both_run_until_the_plugin_is_turned_off(false);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_language_server_outlives_its_plugin_until_that_is_turned_off() {
        if !is_alone(
            "plugin::catalog::tests::a_language_server_outlives_its_plugin_until_that_is_turned_off",
        ) {
            return;
        }
        let proxy = with_two_servers(true, "unreachable");
        let hover = || proxy.hover();
        for _ in 0..2 {
            let Ok(ProxyResponse::HoverResponse { hover, .. }) = hover() else {
                panic!("a server answers");
            };
            let text = serde_json::to_string(&hover.contents).unwrap();
            assert_eq!(text, "\"from the server\"");
        }
        assert_eq!(proxy.running(), ["one", "two"]);
        proxy.proxy.disable_volt(proxy.volt.info());
        assert!(hover().is_err(), "nothing is there to answer");
        proxy.wait_until("both are ended", || proxy.running().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn servers_hear_nothing_of_a_file_in_another_worktree() {
        if !is_alone(
            "plugin::catalog::tests::servers_hear_nothing_of_a_file_in_another_worktree",
        ) {
            return;
        }
        leave_out_settings_of_the_user();
        let proxy = starting_two_servers(true, "", |folder| {
            let more = r#","definitionProvider":true,"documentHighlightProvider":true,"textDocumentSync":{"openClose":true,"change":1,"save":true}"#;
            fs::write(folder.join("capabilities"), more).unwrap();
        });
        assert_eq!(proxy.told(), "started");
        let own = proxy.file.parent().unwrap().to_path_buf();
        let git = |args: &str| {
            let mut git = git_without_upkeep();
            git.args(["-c", "user.name=Fixture"])
                .args(["-c", "user.email=fixture@example.invalid"])
                .args(args.split(' '))
                .current_dir(&own);
            assert!(git.output().unwrap().status.success(), "git {args}");
        };
        git("init -q -b main");
        git("add a.rs");
        git("commit -q -m first");
        // One beside the window's folder and one in it, where agents have theirs.
        git("worktree add -q ../low -b low");
        git("worktree add -q .worktrees/high -b high");
        let folder = proxy.volt.dir.as_ref().unwrap();
        let heard = |name: &str| {
            let heard = folder.join(format!("{name}.heard"));
            fs::read_to_string(heard).unwrap_or_default()
        };
        let ask = |request| {
            let (sender, answers) = std::sync::mpsc::channel();
            proxy.proxy.request_async(request, move |answer| {
                sender.send(answer).unwrap();
            });
            let answer = answers.recv_timeout(Duration::from_secs(20));
            answer.expect("an answer")
        };
        let use_file = |path: &Path| {
            let position = lsp_types::Position::new(0, 0);
            let path = path.to_path_buf();
            let buffer_id = BufferId::next();
            ask(ProxyRequest::NewBuffer {
                buffer_id,
                path: path.clone(),
            })
            .unwrap();
            let len = fs::read_to_string(&path).unwrap().len();
            let delta = RopeDelta::simple_edit(0..0, Rope::from("// "), len);
            proxy.proxy.notification(ProxyNotification::Update {
                path: path.clone(),
                delta,
                rev: 1,
            });
            ask(ProxyRequest::Save {
                rev: 1,
                path: path.clone(),
                create_parents: false,
                autosave: false,
                over: Overwrite::Nothing,
            })
            .unwrap();
            let definition = ask(ProxyRequest::GetDefinition {
                request_id: 1,
                path: path.clone(),
                position,
            });
            let highlights = ask(ProxyRequest::GetDocumentHighlights {
                path: path.clone(),
                position,
            });
            let hover = ask(ProxyRequest::GetHover {
                request_id: 1,
                path,
                position,
            });
            (hover.is_ok(), definition.is_ok(), highlights.is_ok())
        };
        let is_ready = |times: usize| {
            move || {
                let is_ready = |name| {
                    let heard = heard(name);
                    let asks = heard.matches(r#""initialized""#);
                    asks.count() == times
                };
                ["one", "two"].into_iter().all(is_ready)
            }
        };
        proxy.wait_until("both are initialized", is_ready(1));
        let others = [
            own.with_file_name("low/a.rs"),
            own.join(".worktrees/high/a.rs"),
        ];
        let assert_heard = || {
            for name in ["one", "two"] {
                let heard = heard(name);
                for other in ["low/a.rs", "high/a.rs"] {
                    assert!(!heard.contains(other), "{name}: {heard}");
                }
                for method in
                    ["didOpen", "didChange", "didSave", "hover", "definition"]
                {
                    let method = format!(r#""textDocument/{method}""#);
                    assert!(heard.contains(&method), "{method}: {heard}");
                }
            }
        };
        for other in &others {
            assert_eq!(use_file(other), (false, false, false), "{other:?}");
        }
        assert!(use_file(&proxy.file).0);
        assert_heard();
        // One that starts later is given the files that are open.
        proxy.proxy.disable_volt(proxy.volt.info());
        proxy.wait_until("both are ended", || proxy.running().is_empty());
        proxy.proxy.enable_volt(proxy.volt.info());
        assert_eq!(proxy.told(), "started");
        proxy.wait_until("both are initialized", is_ready(2));
        assert!(proxy.hover().is_ok());
        assert_heard();
        // A file goes from one worktree to the other.
        let moved = own.join("moved.rs");
        for (from, to) in [(&others[0], &moved), (&proxy.file, &others[0])] {
            ask(ProxyRequest::RenamePath {
                from: from.clone(),
                to: to.clone(),
            })
            .unwrap();
        }
        let hover = ask(ProxyRequest::GetHover {
            request_id: 1,
            path: others[0].clone(),
            position: lsp_types::Position::new(0, 0),
        });
        assert!(hover.is_err(), "it is another worktree's now");
        proxy.wait_until("the one that came here is heard of", || {
            let is_heard = |name| heard(name).contains("workspace/moved.rs");
            ["one", "two"].into_iter().all(is_heard)
        });
        assert_heard();
    }

    #[cfg(unix)]
    #[test]
    fn a_request_is_answered_when_the_servers_die_of_it() {
        if !is_alone(
            "plugin::catalog::tests::a_request_is_answered_when_the_servers_die_of_it",
        ) {
            return;
        }
        let proxy = with_two_servers(true, "");
        let folder = proxy.volt.dir.as_ref().unwrap();
        fs::write(folder.join("dies-at"), "textDocument/hover").unwrap();
        assert!(proxy.hover().is_err());
        proxy.wait_until("both are ended", || proxy.running().is_empty());
        assert!(proxy.hover().is_err(), "of servers that are gone");
    }

    #[cfg(unix)]
    #[test]
    fn a_server_that_dies_before_it_has_started_is_done_with() {
        if !is_alone(
            "plugin::catalog::tests::a_server_that_dies_before_it_has_started_is_done_with",
        ) {
            return;
        }
        let proxy = starting_two_servers(false, "", |folder| {
            fs::write(folder.join("dies-at"), "initialize").unwrap();
        });
        // One that nobody has waited for counts as running still.
        proxy.wait_until("both are done with", || {
            let folder = proxy.volt.dir.as_ref().unwrap();
            let has_started = |name| folder.join(name).exists();
            ["one", "two"].into_iter().all(has_started) && proxy.running().is_empty()
        });
        assert!(proxy.hover().is_err());
    }

    /// The person is told once of each server that did not start, and a volt that has asked for
    /// them by a request is answered with the same reason and goes on.
    #[cfg(unix)]
    fn servers_that_do_not_start_are_told(
        by_request: bool,
        why: &str,
        prepare: impl FnOnce(&Path),
    ) {
        // As the volt asks for it: the folder that the proxy has can be spelled in another way.
        let mut program = PathBuf::new();
        let proxy = starting_two_servers(by_request, "", |folder| {
            program = folder.join("server");
            prepare(folder);
        });
        let folder = proxy.volt.dir.as_ref().unwrap();
        let not_started =
            format!("{} could not be started: {why}", program.display());
        let mut told: Vec<_> =
            (0..3).filter_map(|_| proxy.titled_within(60)).collect();
        if !by_request {
            told.sort_by_key(|(_, text)| text == "started");
        }
        let expected = [&not_started, &not_started, "started"];
        assert_eq!(
            told,
            expected.map(|text| ("Plugin: Volt".to_string(), text.to_string()))
        );
        assert_eq!(proxy.told_within(1), None, "once");
        for name in ["answer-one", "answer-two"] {
            let answer = fs::read_to_string(folder.join(name)).unwrap();
            if !by_request {
                assert_eq!(answer, "");
                continue;
            }
            let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
            assert_eq!(answer["id"], 7);
            assert_eq!(answer["error"]["message"], *not_started);
        }
    }

    #[cfg(unix)]
    const NO_PROGRAM: &str = "No such file or directory (os error 2)";

    #[cfg(unix)]
    fn without_a_program(folder: &Path) {
        fs::remove_file(folder.join("server")).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_server_whose_program_is_missing_is_told() {
        if is_alone(
            "plugin::catalog::tests::a_server_whose_program_is_missing_is_told",
        ) {
            servers_that_do_not_start_are_told(true, NO_PROGRAM, without_a_program);
        }
    }

    #[cfg(unix)]
    #[test]
    fn so_is_one_that_was_to_start_by_a_notification() {
        if is_alone(
            "plugin::catalog::tests::so_is_one_that_was_to_start_by_a_notification",
        ) {
            servers_that_do_not_start_are_told(false, NO_PROGRAM, without_a_program);
        }
    }

    #[cfg(unix)]
    #[test]
    fn so_is_one_that_stops_before_it_is_ready() {
        if is_alone(
            "plugin::catalog::tests::so_is_one_that_stops_before_it_is_ready",
        ) {
            let why = "it stopped before it was ready";
            servers_that_do_not_start_are_told(true, why, |folder| {
                fs::write(folder.join("dies-at"), "initialize").unwrap();
            });
        }
    }

    /// It stops right after its answer, and that is no reason in place of its own.
    #[cfg(unix)]
    #[test]
    fn a_server_that_refuses_to_start_is_told_in_its_own_words() {
        if is_alone(
            "plugin::catalog::tests::a_server_that_refuses_to_start_is_told_in_its_own_words",
        ) {
            let words = "no licence\n".repeat(40);
            let refusal = serde_json::json!({ "code": -32600, "message": words });
            let line = words.split_whitespace().collect::<Vec<_>>().join(" ");
            let why = format!("{}...", &line[..200]);
            servers_that_do_not_start_are_told(true, &why, |folder| {
                fs::write(folder.join("refusal"), refusal.to_string()).unwrap();
            });
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_plugin_goes_on_when_its_server_stops_as_soon_as_it_is_ready() {
        if !is_alone(
            "plugin::catalog::tests::a_plugin_goes_on_when_its_server_stops_as_soon_as_it_is_ready",
        ) {
            return;
        }
        let proxy = starting_two_servers(true, "", |folder| {
            fs::write(folder.join("dies-after"), "initialize").unwrap();
        });
        let folder = proxy.volt.dir.as_ref().unwrap();
        proxy.wait_until("the volt has gone on with two answers", || {
            ["answer-one", "answer-two"].iter().all(|name| {
                fs::read_to_string(folder.join(name))
                    .is_ok_and(|text| !text.is_empty())
            })
        });
    }

    /// A volt that waits for a server that does not answer `initialize` goes on when `end` ends it,
    /// and the server ends too. Nobody is told of either.
    #[cfg(unix)]
    fn a_volt_that_waits_ends(end: impl FnOnce(&Proxy)) -> Proxy {
        let proxy = starting_two_servers(true, "", |folder| {
            fs::write(folder.join("hangs-at"), "initialize").unwrap();
        });
        let folder = proxy.volt.dir.as_ref().unwrap();
        let has_pid = || {
            fs::read_to_string(folder.join("one"))
                .is_ok_and(|pid| pid.ends_with('\n'))
        };
        proxy.wait_until("the first is on its way", has_pid);
        let pid = proxy.pid("one");
        assert_eq!(proxy.told_within(1), None);
        assert!(runs(&pid) && !folder.join("answer-one").exists());
        end(&proxy);
        proxy.wait_until("the server is ended", || !runs(&pid));
        proxy
    }

    #[cfg(unix)]
    #[test]
    fn a_plugin_that_waits_for_its_server_can_be_turned_off() {
        if !is_alone(
            "plugin::catalog::tests::a_plugin_that_waits_for_its_server_can_be_turned_off",
        ) {
            return;
        }
        let proxy = a_volt_that_waits_ends(|proxy| {
            proxy.proxy.disable_volt(proxy.volt.info())
        });
        let answer = proxy.volt.dir.as_ref().unwrap().join("answer-one");
        proxy.wait_until("the volt has gone on", || answer.exists());
        assert_eq!(proxy.told_within(1), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_plugin_that_waits_for_its_server_can_be_reloaded() {
        if !is_alone(
            "plugin::catalog::tests::a_plugin_that_waits_for_its_server_can_be_reloaded",
        ) {
            return;
        }
        let proxy = a_volt_that_waits_ends(|proxy| {
            let folder = proxy.volt.dir.as_ref().unwrap();
            fs::remove_file(folder.join("hangs-at")).unwrap();
            proxy.proxy.reload_volt(proxy.volt.clone());
        });
        assert_eq!(proxy.told(), "started");
        assert_eq!(proxy.told_within(1), None);
        assert_eq!(proxy.running(), ["one", "two"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_plugin_that_waits_for_its_server_can_be_updated() {
        if !is_alone(
            "plugin::catalog::tests::a_plugin_that_waits_for_its_server_can_be_updated",
        ) {
            return;
        }
        let proxy = a_volt_that_waits_ends(|proxy| {
            serve(next_version(&proxy.volt), || {});
            proxy.proxy.install_volt(proxy.volt.info());
        });
        // The new version comes without the program.
        for _ in 0..2 {
            assert!(proxy.told().ends_with(NO_PROGRAM));
        }
        assert_eq!(proxy.told(), "started");
        assert_eq!(proxy.told_within(1), None);
        only_plugin_is(&proxy, Some("0.2.0"));
    }

    #[test]
    fn the_errors_of_a_plugin_go_when_it_stops() {
        if !is_alone(
            "plugin::catalog::tests::the_errors_of_a_plugin_go_when_it_stops",
        ) {
            return;
        }
        let errors = serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": {
                "uri": "file:///C:/a.rs",
                "diagnostics": [{
                    "range": {
                        "start": { "line": 0, "character": 0 },
                        "end": { "line": 0, "character": 1 },
                    },
                    "message": "an error",
                }],
            },
        })
        .to_string();
        let proxy = Proxy::start_volt(Place::Installed, AT_ONCE, false, |_| {
            let then = format!(
                "(call $write (i32.const 1) (i32.const 5000) (i32.const {}))
                (call $host_handle_rpc)
                unreachable",
                errors.len()
            );
            let texts = [(5000, errors.as_str())];
            let wasi = "wasi_snapshot_preview1";
            crate::plugin::wasi::tests::volt_that(wasi, 1, &texts, &then)
        });
        let mut left = 0;
        let mut has_stopped = false;
        while let Ok(rpc) = proxy
            .core
            .rx()
            .recv_timeout(Duration::from_secs(if has_stopped { 2 } else { 60 }))
        {
            let CoreRpc::Notification(rpc) = rpc else {
                continue;
            };
            match *rpc {
                CoreNotification::PublishDiagnostics { diagnostics } => {
                    left = diagnostics.diagnostics.len();
                }
                CoreNotification::ShowMessage { .. } => has_stopped = true,
                _ => {}
            }
        }
        assert!(has_stopped);
        assert_eq!(left, 0, "errors of a plugin that has stopped");
    }

    #[test]
    fn a_plugin_that_lapce_did_not_install_keeps_its_folder() {
        if !is_alone(
            "plugin::catalog::tests::a_plugin_that_lapce_did_not_install_keeps_its_folder",
        ) {
            return;
        }
        let proxy =
            Proxy::start_volt(Place::ExtraPath, AT_ONCE, false, |_| volt(""));
        proxy.wait_started();
        proxy.turn_off_and_on();
        proxy.proxy.remove_volt(proxy.volt.clone());
        let told = proxy.told();
        assert!(told.contains("did not install"), "{told}");
        assert!(proxy.volt.dir.as_ref().unwrap().join("volt.toml").exists());
        // One that does not run would start.
        proxy.proxy.enable_volt(proxy.volt.info());
        assert_eq!(proxy.told_within(2), None, "it has run on");
    }

    #[test]
    fn of_a_linked_plugin_only_the_link_is_uninstalled() {
        if !is_alone(
            "plugin::catalog::tests::of_a_linked_plugin_only_the_link_is_uninstalled",
        ) {
            return;
        }
        let proxy = Proxy::start_volt(Place::Linked, AT_ONCE, false, |_| volt(""));
        proxy.wait_started();
        proxy.turn_off_and_on();
        let own = proxy.volt.dir.clone().unwrap();
        let linked = Directory::plugins_directory().unwrap().join("linked");
        proxy.proxy.remove_volt(proxy.volt.clone());
        assert_eq!(proxy.told(), "removed");
        assert!(linked.symlink_metadata().is_err(), "the link is gone");
        assert!(own.join("volt.toml").exists());

        // An update takes the place of the link, not of what it leads to.
        let place = Directory::plugins_directory().unwrap().join("test.volt");
        link(&own, &place);
        serve(next_version(&proxy.volt), || {});
        install_theme(proxy.volt.info())().unwrap().unwrap();
        assert!(place.symlink_metadata().unwrap().is_dir());
        assert_eq!(load_volt(&place).unwrap().version, "0.2.0");
        assert_eq!(load_volt(&own).unwrap().version, "0.1.0");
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

    /// A catalog that a test gives its notifications itself.
    fn catalog() -> (PluginCatalog, ProxyRpcHandler) {
        let (core_rpc, proxy_rpc) = (CoreRpcHandler::new(), ProxyRpcHandler::new());
        let mut dispatcher = Dispatcher::new(core_rpc.clone(), proxy_rpc.clone());
        let rpc = proxy_rpc.clone();
        thread::spawn(move || rpc.mainloop(&mut dispatcher));
        let catalog = PluginCatalog {
            workspace: None,
            plugin_rpc: PluginCatalogRpcHandler::new(core_rpc, proxy_rpc.clone()),
            plugins: HashMap::new(),
            daps: HashMap::new(),
            debuggers: HashMap::new(),
            plugin_configurations: HashMap::new(),
            unactivated_volts: HashMap::new(),
            stopped: HashSet::new(),
            removed: HashSet::new(),
            installing: HashMap::new(),
            installs: 0,
            ended: HashSet::new(),
            ended_early: HashMap::new(),
            open_files: HashMap::new(),
            extra_plugin_paths: Vec::new(),
        };
        (catalog, proxy_rpc)
    }

    /// The plugin of `version`, in the folder of plugins.
    fn installed_volt(version: &str) -> VoltMetadata {
        let plugins = Directory::plugins_directory().unwrap();
        let folder = plugins.join("test.volt");
        fs::create_dir(&folder).unwrap();
        let about = format!(
            "name = \"volt\"\nversion = \"{version}\"\nauthor = \"test\"\n\
             display-name = \"Volt\"\ndescription = \"\"\n"
        );
        fs::write(folder.join("volt.toml"), about).unwrap();
        load_volt(&folder).unwrap()
    }

    #[test]
    fn one_uninstalled_while_it_takes_its_place_goes_again() {
        if !is_alone(
            "plugin::catalog::tests::one_uninstalled_while_it_takes_its_place_goes_again",
        ) {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        assert!(Directory::set_profile_dir(folder.path().join("profile")));
        let (mut catalog, proxy_rpc) = catalog();
        let volt = installed_volt("0.2.0");
        let place = volt.dir.clone().unwrap();
        // The install it is of is no longer known, as the uninstall came after its fetch.
        catalog.handle_notification(PluginCatalogNotification::VoltInPlace(
            volt.info(),
            1,
            Ok(volt),
        ));
        for _ in 0..100 {
            if !place.exists() {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        assert!(!place.exists());
        proxy_rpc.shutdown();
    }

    #[test]
    fn a_dropped_update_is_not_told_once_another_goes_on() {
        if !is_alone(
            "plugin::catalog::tests::a_dropped_update_is_not_told_once_another_goes_on",
        ) {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        assert!(Directory::set_profile_dir(folder.path().join("profile")));
        let (mut catalog, proxy_rpc) = catalog();
        let info = installed_volt("0.1.0").info();
        let mut told = |installing: Option<u64>| {
            catalog.installing = installing
                .map(|install| (info.id(), install))
                .into_iter()
                .collect();
            let dropped = PluginCatalogNotification::InstallDropped(info.clone());
            catalog.handle_notification(dropped);
            catalog.plugin_rpc.core_rpc.rx().try_iter().count()
        };
        assert_eq!([told(Some(2)), told(None)], [0, 1]);
        proxy_rpc.shutdown();
    }

    #[test]
    fn a_swap_that_fails_half_way_is_undone() {
        if !is_alone("plugin::catalog::tests::a_swap_that_fails_half_way_is_undone")
        {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        assert!(Directory::set_profile_dir(folder.path().join("profile")));
        let volt = installed_volt("0.1.0");
        let plugins = Directory::plugins_directory().unwrap();
        // There is nothing in it to take the place.
        let fetched = FetchedVolt {
            id: volt.id(),
            folder: tempfile::tempdir_in(plugins).unwrap(),
        };
        assert!(fetched.put_in_place().is_err());
        assert_eq!(load_volt(volt.dir.as_ref().unwrap()).unwrap(), volt);
    }

    /// Swaps 0.1.0 for a version that cannot take its place yet, and does `meanwhile` with the
    /// place and the folder of the new one once the old one has left. Gives the place too.
    fn swap_and(
        folder: &Path,
        meanwhile: impl FnOnce(&Path, &Path),
    ) -> (PathBuf, anyhow::Result<VoltMetadata>) {
        assert!(Directory::set_profile_dir(folder.join("profile")));
        let volt = installed_volt("0.1.0");
        let place = volt.dir.clone().unwrap();
        let plugins = Directory::plugins_directory().unwrap();
        let mut builder = tempfile::Builder::new();
        let fetched = FetchedVolt {
            id: volt.id(),
            folder: builder.prefix(".install-").tempdir_in(plugins).unwrap(),
        };
        let new = fetched.new_folder();
        let swap = thread::spawn(move || fetched.put_in_place());
        for _ in 0..100 {
            if !place.exists() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        meanwhile(&place, &new);
        (place, swap.join().unwrap())
    }

    #[test]
    fn a_new_version_that_is_held_for_a_moment_is_tried_again() {
        if !is_alone(
            "plugin::catalog::tests::a_new_version_that_is_held_for_a_moment_is_tried_again",
        ) {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let (place, swapped) = swap_and(folder.path(), |_, new| {
            let about = "name = \"volt\"\nversion = \"0.2.0\"\nauthor = \"test\"\n\
                         display-name = \"Volt\"\ndescription = \"\"\n";
            let written = new.with_file_name("written");
            fs::create_dir(&written).unwrap();
            fs::write(written.join("volt.toml"), about).unwrap();
            fs::rename(written, new).unwrap();
        });
        assert_eq!(swapped.unwrap().version, "0.2.0");
        let left = list(&Directory::plugins_directory().unwrap());
        assert_eq!(left.len(), 1, "{left:?} and not only {place:?}");
    }

    #[test]
    fn an_old_version_that_cannot_be_put_back_is_kept() {
        if !is_alone(
            "plugin::catalog::tests::an_old_version_that_cannot_be_put_back_is_kept",
        ) {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let (_, swapped) = swap_and(folder.path(), |place, new| {
            fs::create_dir(place).unwrap();
            fs::write(place.join("other"), "").unwrap();
            fs::create_dir(new).unwrap();
        });
        let told = reason(&swapped.unwrap_err());
        let kept = told.split("the old version is in ").nth(1);
        let kept = kept.and_then(|told| told.split(", and").next());
        let kept = Path::new(kept.expect(&told));
        assert_eq!(load_volt(kept).unwrap().version, "0.1.0");

        // Windows has long reasons, and what is told is cut.
        let long = std::io::Error::other("long ".repeat(50));
        let told = reason(&crate::plugin::not_put_back(kept, &long));
        assert!(told.contains(&format!("{},", kept.display())), "{told}");

        // Nor does a later install remove it, as it does with others of that age.
        let plugins = Directory::plugins_directory().unwrap();
        let other = plugins.join(".install-other");
        fs::create_dir_all(other.join("new")).unwrap();
        for folder in [&other, kept.parent().unwrap()] {
            make_old(folder, 1);
        }
        remove_left_installs(&plugins);
        assert!(!other.exists());
        assert!(kept.join("volt.toml").exists());
    }

    #[test]
    fn a_theme_uninstalled_during_its_update_stays_away() {
        if !is_alone(
            "plugin::catalog::tests::a_theme_uninstalled_during_its_update_stays_away",
        ) {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        assert!(Directory::set_profile_dir(folder.path().join("profile")));
        let volt = installed_volt("0.1.0");
        let (half, is_half) = std::sync::mpsc::channel();
        let (go_on, goes_on) = std::sync::mpsc::channel();
        serve(next_version(&volt), move || {
            half.send(()).unwrap();
            goes_on.recv().unwrap();
        });
        let update = thread::spawn(install_theme(volt.info()));
        is_half.recv_timeout(Duration::from_secs(60)).unwrap();
        uninstall_theme(volt)().unwrap();
        go_on.send(()).unwrap();
        assert_eq!(update.join().unwrap().unwrap(), None);
        let left = list(&Directory::plugins_directory().unwrap());
        assert_eq!(left, [PathBuf::new(); 0]);
    }

    /// The catalog hears of a plugin when it has started, which can be after it was turned off.
    #[test]
    fn what_starts_after_it_was_turned_off_is_ended() {
        let (mut catalog, proxy_rpc) = catalog();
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

        // A server that dies before the word that it runs is here.
        let (dead, dead_messages) = started(None);
        let died = PluginCatalogNotification::ServerStopped(dead.plugin_id);
        catalog.handle_notification(died);
        catalog.handle_notification(loaded(dead));
        assert!(catalog.plugins.is_empty() && is_told_to_end(&dead_messages));

        // Both starts of a plugin turned off and on while it started.
        let (earlier, earlier_messages) = started(None);
        let (later, later_messages) = started(None);
        let (its_server, _server_messages) = started(Some(later.plugin_id));
        let ids = [later.plugin_id, its_server.plugin_id];
        catalog.handle_notification(loaded(earlier));
        // Its server can be heard of before the plugin itself.
        catalog.handle_notification(loaded(its_server));
        catalog.handle_notification(loaded(later));
        assert!(
            is_told_to_end(&earlier_messages) && !is_told_to_end(&later_messages)
        );
        assert_eq!(
            catalog.plugins.keys().copied().collect::<HashSet<_>>(),
            ids.into()
        );

        // The plugin has asked for it and waits for the answer.
        let is_told = |plugin: &PluginServerRpcHandler, server| {
            plugin.queued().iter().any(|message| {
                use PluginHandlerNotification::SpawnedPluginLoaded;
                matches!(
                    message,
                    PluginServerRpc::Handler(SpawnedPluginLoaded { plugin_id })
                        if *plugin_id == server
                )
            })
        };
        assert!(is_told(&catalog.plugins[&ids[0]], ids[1]));

        // The same of a server that the plugin waits for.
        let (dead, _dead_messages) = started(Some(ids[0]));
        let dead_id = dead.plugin_id;
        let died = PluginCatalogNotification::ServerStopped(dead_id);
        catalog.handle_notification(died);
        catalog.handle_notification(loaded(dead));
        let failed = |catalog: &PluginCatalog, plugin: &PluginId| -> Vec<_> {
            let messages = catalog.plugins[plugin].queued().into_iter();
            let failed = messages.filter_map(|message| match message {
                PluginServerRpc::Handler(
                    PluginHandlerNotification::SpawnedPluginFailed {
                        plugin_id, ..
                    },
                ) => Some(plugin_id),
                _ => None,
            });
            failed.collect()
        };
        assert_eq!(failed(&catalog, &ids[0]), [dead_id]);

        // It has come and gone by the time that the plugin is here.
        for is_loaded_first in [true, false] {
            let (plugin, _messages) = started(None);
            let plugin_id = plugin.plugin_id;
            let (dead, dead_messages) = started(Some(plugin_id));
            let dead_id = dead.plugin_id;
            let died = PluginCatalogNotification::ServerStopped(dead_id);
            let mut orders = [loaded(dead), died];
            if !is_loaded_first {
                orders.reverse();
            }
            for order in orders {
                catalog.handle_notification(order);
            }
            assert!(is_told_to_end(&dead_messages));
            catalog.handle_notification(loaded(plugin));
            assert_eq!(failed(&catalog, &plugin_id), [dead_id]);
        }
        proxy_rpc.shutdown();
    }
}
