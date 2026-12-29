//! What the tabs of a window are called.

use std::{collections::HashMap, rc::Rc, sync::Arc};

use floem::{
    AnyView, IntoView, ParentView,
    reactive::{Memo, ReadSignal, SignalGet, SignalWith},
    views::{Decorators, Label, Stack},
};
use lapce_rpc::source_control::WorkName;

use crate::{
    app::tooltip_label,
    config::{LapceConfig, color::LapceColor},
    id::WindowTabId,
    window_tab::WindowTabData,
    workspace::{LapceWorkspace, LapceWorkspaceType},
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabName {
    /// The branch that is checked out, or else the folder.
    pub name: String,
    /// The folder of a branch, where another tab has the same name.
    pub folder: Option<String>,
}

impl TabName {
    /// Those of tabs by their folder and their branch, tracked.
    pub fn all(tabs: &[Rc<WindowTabData>]) -> HashMap<WindowTabId, TabName> {
        let of = |tab: &Rc<WindowTabData>| {
            let folder = folder_of(&tab.workspace);
            let branch = tab.review.work().flatten().and_then(|work| {
                let WorkName::Branch(name) = work.name else {
                    return None;
                };
                let name = name.strip_prefix("refs/heads/").unwrap_or(&name);
                Some(with_machine(&tab.workspace, name))
            });
            (folder.unwrap_or_else(|| "New Tab".to_string()), branch)
        };
        let names = Self::of_each(tabs.iter().map(of).collect());
        tabs.iter()
            .map(|tab| tab.window_tab_id)
            .zip(names)
            .collect()
    }

    fn of_each(tabs: Vec<(String, Option<String>)>) -> Vec<TabName> {
        let mut times = HashMap::new();
        for (folder, branch) in &tabs {
            *times
                .entry(branch.as_ref().unwrap_or(folder).clone())
                .or_insert(0) += 1;
        }
        let name = |(folder, branch): (String, Option<String>)| match branch {
            Some(name) => TabName {
                folder: (times[&name] > 1).then_some(folder),
                name,
            },
            None => TabName {
                name: folder,
                folder: None,
            },
        };
        tabs.into_iter().map(name).collect()
    }

    /// For a screen reader.
    pub fn said(&self) -> String {
        match &self.folder {
            Some(folder) => format!("{}, {folder}", self.name),
            None => self.name.clone(),
        }
    }
}

fn folder_of(workspace: &LapceWorkspace) -> Option<String> {
    let path = workspace.path.as_ref()?;
    let folder = path.file_name().unwrap_or(path.as_os_str());
    Some(with_machine(workspace, &folder.to_string_lossy()))
}

fn with_machine(workspace: &LapceWorkspace, name: &str) -> String {
    match &workspace.kind {
        LapceWorkspaceType::Local => name.to_string(),
        LapceWorkspaceType::RemoteSSH(remote) => format!("{name} [{remote}]"),
        #[cfg(windows)]
        LapceWorkspaceType::RemoteWSL(remote) => format!("{name} [{remote}]"),
    }
}

/// The whole path of the folder of a tab.
pub fn path_of(workspace: &LapceWorkspace) -> Option<String> {
    let path = workspace.path.as_ref()?;
    Some(with_machine(workspace, &path.to_string_lossy()))
}

/// The name of a tab, with the whole path of its folder under the pointer.
pub struct TabNameView {
    name: Memo<TabName>,
    path: String,
    config: ReadSignal<Arc<LapceConfig>>,
}

impl TabNameView {
    pub fn new(
        name: Memo<TabName>,
        workspace: &LapceWorkspace,
        config: ReadSignal<Arc<LapceConfig>>,
    ) -> Self {
        Self {
            name,
            path: path_of(workspace).unwrap_or_default(),
            config,
        }
    }
}

impl IntoView for TabNameView {
    type V = AnyView;
    type Intermediate = AnyView;

    fn into_intermediate(self) -> AnyView {
        let Self { name, path, config } = self;
        let has_folder = move || name.with(|name| name.folder.is_some());
        let words = Stack::horizontal()
            .children((
                Label::new(move || name.with(|name| name.name.clone()))
                    .style(|s| s.min_width(0.0).selectable(false).text_ellipsis()),
                Label::new(move || {
                    name.with(|name| name.folder.clone().unwrap_or_default())
                })
                .style(move |s| {
                    let color = config.get().color(LapceColor::EDITOR_DIM);
                    // The branch is cut before it is.
                    s.flex_shrink(0.0f32)
                        .max_width_pct(50.0)
                        .margin_left(6.0)
                        .color(color)
                        .selectable(false)
                        .text_ellipsis()
                        .apply_if(!has_folder(), |s| s.hide())
                }),
            ))
            .style(|s| s.min_width(0.0).width_full());
        let words = match path.is_empty() {
            true => words.into_any(),
            false => tooltip_label(config, words, move || path.clone())
                .style(|s| s.min_width(0.0).width_full())
                .into_any(),
        };
        words
    }
}

#[cfg(test)]
mod tests {
    use super::TabName;

    #[test]
    fn a_tab_has_the_name_of_its_branch_and_the_folder_where_two_are_the_same() {
        let names = |tabs: &[(&str, &str)]| -> Vec<String> {
            let of = |(folder, branch): &(&str, &str)| {
                let branch = Some(branch.to_string()).filter(|b| !b.is_empty());
                (folder.to_string(), branch)
            };
            let names = TabName::of_each(tabs.iter().map(of).collect());
            names.iter().map(TabName::said).collect()
        };
        assert_eq!(names(&[("lapce", "main")]), ["main"]);
        let two = [("lapce", "main"), ("work", "fix")];
        assert_eq!(names(&two), ["main", "fix"]);
        let same = [("lapce", "main"), ("work", "fix"), ("floem", "main")];
        assert_eq!(names(&same), ["main, lapce", "fix", "main, floem"]);
        // On no branch, and in no repository.
        let none = [("lapce", ""), ("floem", "main"), ("main", "")];
        assert_eq!(names(&none), ["lapce", "main, floem", "main"]);
    }
}
