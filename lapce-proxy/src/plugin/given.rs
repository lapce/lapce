use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

use lapce_rpc::{core::CoreRpcHandler, plugin::PluginId};
use lsp_types::{
    ProgressParams, ProgressParamsValue, ProgressToken, PublishDiagnosticsParams,
    WorkDoneProgress, WorkDoneProgressEnd,
};

/// What plugins and their servers have given that stays until they take it back, kept apart for
/// each, so that one that ends takes its own along.
pub struct Given {
    core_rpc: CoreRpcHandler,
    diagnostics: HashMap<PathBuf, Vec<(PluginId, PublishDiagnosticsParams)>>,
    progress: HashSet<(PluginId, ProgressToken)>,
    ended: HashSet<PluginId>,
}

impl Given {
    pub fn new(core_rpc: CoreRpcHandler) -> Self {
        Self {
            core_rpc,
            diagnostics: HashMap::new(),
            progress: HashSet::new(),
            ended: HashSet::new(),
        }
    }

    /// Takes the place of what `plugin` has published for the file before.
    pub fn publish(
        &mut self,
        plugin: PluginId,
        diagnostics: PublishDiagnosticsParams,
    ) {
        if self.ended.contains(&plugin) {
            return;
        }
        let uri = &diagnostics.uri;
        let path = uri
            .to_file_path()
            .unwrap_or_else(|()| PathBuf::from(uri.as_str()));
        let all = self.diagnostics.entry(path.clone()).or_default();
        match all.iter_mut().find(|(of, _)| *of == plugin) {
            Some((_, before)) => *before = diagnostics,
            None => all.push((plugin, diagnostics)),
        }
        self.tell_of(&path);
    }

    /// Tells of all that is left for `path`, in one list.
    fn tell_of(&mut self, path: &PathBuf) {
        let Some(all) = self.diagnostics.get_mut(path) else {
            return;
        };
        let Some((_, last)) = all.last() else {
            return;
        };
        let mut together = last.clone();
        together.diagnostics = all
            .iter()
            .flat_map(|(_, of_one)| of_one.diagnostics.iter().cloned())
            .collect();
        all.retain(|(_, of_one)| !of_one.diagnostics.is_empty());
        if all.is_empty() {
            self.diagnostics.remove(path);
        }
        self.core_rpc.publish_diagnostics(together);
    }

    pub fn progress(&mut self, plugin: PluginId, progress: ProgressParams) {
        if self.ended.contains(&plugin) {
            return;
        }
        let ProgressParamsValue::WorkDone(value) = &progress.value;
        let key = (plugin, progress.token.clone());
        match value {
            WorkDoneProgress::Begin(_) => self.progress.insert(key),
            WorkDoneProgress::Report(_) => false,
            WorkDoneProgress::End(_) => self.progress.remove(&key),
        };
        self.core_rpc.work_done_progress(progress);
    }

    /// Takes back all that `plugin` has given, and takes nothing more from it.
    pub fn take_back(&mut self, plugin: PluginId) {
        self.ended.insert(plugin);
        let of_plugin: Vec<_> =
            self.progress.extract_if(|(of, _)| *of == plugin).collect();
        for (_, token) in of_plugin {
            let end = WorkDoneProgress::End(WorkDoneProgressEnd { message: None });
            self.core_rpc.work_done_progress(ProgressParams {
                token,
                value: ProgressParamsValue::WorkDone(end),
            });
        }
        let mut paths = Vec::new();
        for (path, all) in &mut self.diagnostics {
            for (_, of_one) in all.iter_mut().filter(|(of, _)| *of == plugin) {
                of_one.diagnostics.clear();
                paths.push(path.clone());
            }
        }
        for path in paths {
            self.tell_of(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use lapce_rpc::{
        core::{CoreNotification, CoreRpc, CoreRpcHandler},
        plugin::PluginId,
    };
    use lsp_types::{
        Diagnostic, ProgressParamsValue, ProgressToken, PublishDiagnosticsParams,
        Range, Url, WorkDoneProgress,
    };
    use serde_json::json;

    use super::Given;

    const ONE: PluginId = PluginId(1);
    const TWO: PluginId = PluginId(2);

    fn publish(given: &mut Given, plugin: PluginId, file: &str, errors: &[&str]) {
        let errors = errors.iter().map(|error| {
            Diagnostic::new_simple(Range::default(), error.to_string())
        });
        let uri = Url::parse(&format!("file:///C:/{file}")).unwrap();
        given.publish(
            plugin,
            PublishDiagnosticsParams::new(uri, errors.collect(), None),
        );
    }

    /// The files told of since the last time, each with its errors.
    fn told(core_rpc: &CoreRpcHandler) -> Vec<(String, Vec<String>)> {
        let mut told: Vec<_> = core_rpc
            .rx()
            .try_iter()
            .filter_map(|rpc| match rpc {
                CoreRpc::Notification(notification) => match *notification {
                    CoreNotification::PublishDiagnostics { diagnostics } => {
                        let file = diagnostics.uri.path_segments()?.next_back()?;
                        let errors = diagnostics.diagnostics.iter();
                        Some((
                            file.to_string(),
                            errors.map(|error| error.message.clone()).collect(),
                        ))
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect();
        told.sort();
        told
    }

    fn file(name: &str, errors: &[&str]) -> (String, Vec<String>) {
        let errors = errors.iter().map(|error| error.to_string());
        (name.to_string(), errors.collect())
    }

    #[test]
    fn each_servers_new_list_replaces_its_own_alone() {
        let core_rpc = CoreRpcHandler::new();
        let mut given = Given::new(core_rpc.clone());
        publish(&mut given, ONE, "a.rs", &["type", "borrow"]);
        publish(&mut given, TWO, "a.rs", &["spelling"]);
        assert_eq!(
            told(&core_rpc),
            [
                file("a.rs", &["type", "borrow"]),
                file("a.rs", &["type", "borrow", "spelling"]),
            ]
        );
        publish(&mut given, ONE, "a.rs", &["type"]);
        assert_eq!(told(&core_rpc), [file("a.rs", &["type", "spelling"])]);
        publish(&mut given, TWO, "a.rs", &[]);
        assert_eq!(told(&core_rpc), [file("a.rs", &["type"])]);
        publish(&mut given, ONE, "a.rs", &[]);
        assert_eq!(told(&core_rpc), [file("a.rs", &[])]);
    }

    #[test]
    fn one_that_ends_takes_its_own_along_and_gives_no_more() {
        let core_rpc = CoreRpcHandler::new();
        let mut given = Given::new(core_rpc.clone());
        publish(&mut given, ONE, "a.rs", &["type"]);
        publish(&mut given, TWO, "a.rs", &["spelling"]);
        publish(&mut given, ONE, "b.rs", &["type"]);
        publish(&mut given, TWO, "c.rs", &["spelling"]);
        told(&core_rpc);
        given.take_back(ONE);
        assert_eq!(
            told(&core_rpc),
            [file("a.rs", &["spelling"]), file("b.rs", &[])]
        );
        // What was on its way when it ended.
        publish(&mut given, ONE, "a.rs", &["type"]);
        assert_eq!(told(&core_rpc), []);
        given.take_back(ONE);
        assert_eq!(told(&core_rpc), [], "once");
    }

    #[test]
    fn what_one_that_ends_was_at_is_done() {
        let core_rpc = CoreRpcHandler::new();
        let mut given = Given::new(core_rpc.clone());
        let begin = |given: &mut Given, plugin, token: &str| {
            let value = json!({ "kind": "begin", "title": "Indexing" });
            let progress = json!({ "token": token, "value": value });
            given.progress(plugin, serde_json::from_value(progress).unwrap());
        };
        // Each token, and whether it has begun.
        let told = || -> Vec<(ProgressToken, bool)> {
            let of = |rpc| match rpc {
                CoreRpc::Notification(notification) => match *notification {
                    CoreNotification::WorkDoneProgress { progress } => {
                        let ProgressParamsValue::WorkDone(value) = progress.value;
                        let begins = matches!(value, WorkDoneProgress::Begin(_));
                        Some((progress.token, begins))
                    }
                    _ => None,
                },
                _ => None,
            };
            core_rpc.rx().try_iter().filter_map(of).collect()
        };
        let token = |token: &str| ProgressToken::String(token.to_string());
        begin(&mut given, ONE, "one");
        begin(&mut given, TWO, "two");
        assert_eq!(told(), [(token("one"), true), (token("two"), true)]);
        given.take_back(ONE);
        assert_eq!(told(), [(token("one"), false)]);
        // What was on its way when it ended.
        begin(&mut given, ONE, "late");
        assert_eq!(told(), []);
    }
}
