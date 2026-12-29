//! The tabs with unsaved text of the windows that have no folder. A folder has a session of its
//! own; these windows share one list for each machine, which the first of them that opens there
//! takes.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use serde::{Deserialize, Serialize};

use floem::reactive::SignalGet;

use crate::{
    app::AppData,
    doc::DocContent,
    editor_tab::{EditorTabChildInfo, EditorTabInfo},
    main_split::{MainSplitData, SplitContentInfo, SplitDirection, SplitInfo},
    window_tab::WindowTabData,
    workspace::LapceWorkspaceType,
};

pub type Tabs = Vec<EditorTabChildInfo>;

/// The tabs of each machine: a path is another file on another host.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct UnsavedTabs(Vec<(LapceWorkspaceType, Tabs)>);

impl UnsavedTabs {
    /// Adds the unsaved tabs of `tab`, if it has no folder.
    pub fn add_of(&mut self, tab: &WindowTabData) {
        self.add(&tab.workspace.kind, of(tab));
    }

    fn add(&mut self, machine: &LapceWorkspaceType, more: Tabs) {
        if more.is_empty() {
            return;
        }
        match self.0.iter_mut().find(|(own, _)| own == machine) {
            Some((_, tabs)) => add(tabs, more),
            None => self.0.push((machine.clone(), more)),
        }
    }

    pub fn take(&mut self, machine: &LapceWorkspaceType) -> Tabs {
        let index = self.0.iter().position(|(own, _)| own == machine);
        index.map_or_else(Tabs::new, |index| self.0.remove(index).1)
    }

    /// Whether there is an unsaved text of the file at `path`.
    pub fn has_text_of(&self, machine: &LapceWorkspaceType, path: &Path) -> bool {
        let tabs = self.0.iter().filter(|(own, _)| own == machine);
        tabs.flat_map(|(_, tabs)| tabs)
            .any(|tab| tab.unsaved_paths().contains(&path))
    }

    /// With the tabs of the windows of `app` after these.
    pub fn with_all_of(mut self, app: &AppData) -> Self {
        let windows = app.windows.get_untracked();
        let mut windows: Vec<_> = windows.iter().collect();
        windows.sort_by_key(|(id, _)| id.into_raw());
        for (_, window) in windows {
            for (_, tab) in window.window_tabs.get_untracked() {
                self.add_of(&tab);
            }
        }
        self
    }
}

impl EditorTabChildInfo {
    fn is_unsaved(&self) -> bool {
        match self {
            EditorTabChildInfo::Editor(info) => info.unsaved.is_some(),
            EditorTabChildInfo::DiffEditor(info) => {
                info.left_unsaved.is_some() || info.right_unsaved.is_some()
            }
            _ => false,
        }
    }

    fn unsaved_paths(&self) -> Vec<&Path> {
        let sides = match self {
            EditorTabChildInfo::Editor(info) => {
                vec![(&info.content, info.unsaved.is_some())]
            }
            EditorTabChildInfo::DiffEditor(info) => vec![
                (&info.left_content, info.left_unsaved.is_some()),
                (&info.right_content, info.right_unsaved.is_some()),
            ],
            _ => Vec::new(),
        };
        let unsaved = sides.into_iter().filter(|(_, is_unsaved)| *is_unsaved);
        unsaved
            .filter_map(|(content, _)| content.path().map(|path| path.as_path()))
            .collect()
    }

    fn untitled(&mut self) -> Vec<&mut String> {
        let contents = match self {
            EditorTabChildInfo::Editor(info) => vec![&mut info.content],
            EditorTabChildInfo::DiffEditor(info) => {
                vec![&mut info.left_content, &mut info.right_content]
            }
            _ => Vec::new(),
        };
        let name = |content| match content {
            &mut DocContent::Scratch { ref mut name, .. } => Some(name),
            _ => None,
        };
        contents.into_iter().filter_map(name).collect()
    }
}

/// The tabs of `tab` with unsaved text, or none if it has a folder.
fn of(tab: &WindowTabData) -> Tabs {
    fn collect(split: SplitInfo, tabs: &mut Tabs) {
        for child in split.children {
            match child {
                SplitContentInfo::EditorTab(info) => {
                    let unsaved = |child: &EditorTabChildInfo| child.is_unsaved();
                    tabs.extend(info.children.into_iter().filter(unsaved));
                }
                SplitContentInfo::Split(split) => collect(split, tabs),
            }
        }
    }
    let mut tabs = Tabs::new();
    if tab.workspace.path.is_none() {
        collect(tab.workspace_info().split, &mut tabs);
    }
    tabs
}

/// Adds the tabs of another window. Its untitled files whose names `tabs` has get the next free.
fn add(tabs: &mut Tabs, mut more: Tabs) {
    let names = |tabs: &mut Tabs| -> HashSet<String> {
        let names = tabs.iter_mut().flat_map(|tab| tab.untitled());
        names.map(|name| name.clone()).collect()
    };
    let taken = names(tabs);
    let mut all: HashSet<String> = taken.union(&names(&mut more)).cloned().collect();
    let mut called = HashMap::new();
    for name in more.iter_mut().flat_map(|tab| tab.untitled()) {
        if taken.contains(name) {
            let new = called.entry(name.clone()).or_insert_with(|| {
                let mut names = (1..).map(|n| format!("Untitled-{n}"));
                let free = names.find(|name| !all.contains(name));
                let free = free.expect("there is always a next number");
                all.insert(free.clone());
                free
            });
            name.clone_from(new);
        }
    }
    tabs.append(&mut more);
}

/// Opens `tabs` in one group of the window tab's main split.
pub fn open(tabs: Tabs, main_split: &MainSplitData) {
    let children = match tabs.is_empty() {
        true => Vec::new(),
        false => vec![SplitContentInfo::EditorTab(EditorTabInfo {
            active: 0,
            is_focus: true,
            children: tabs,
        })],
    };
    let split = SplitInfo {
        children,
        direction: SplitDirection::Horizontal,
    };
    split.to_data(main_split.clone(), None, main_split.root_split);
}

#[cfg(test)]
mod tests {
    use lapce_rpc::buffer::BufferId;

    use super::*;
    use crate::{
        editor::diff::DiffEditorInfo, main_split::UnsavedText, workspace::SshHost,
    };

    fn tab(content: DocContent) -> EditorTabChildInfo {
        let info = serde_json::json!({
            "content": content,
            "unsaved": "MINE",
            "was_on_disk": true,
            "offset": 0,
            "scroll_offset": [0.0, 0.0],
        });
        EditorTabChildInfo::Editor(serde_json::from_value(info).unwrap())
    }

    fn hosts() -> EditorTabChildInfo {
        tab(DocContent::File {
            path: "/etc/hosts".into(),
            read_only: false,
        })
    }

    fn untitled(name: &str) -> EditorTabChildInfo {
        tab(DocContent::Scratch {
            id: BufferId::next(),
            name: name.to_string(),
        })
    }

    fn names(mut tabs: Tabs) -> Vec<String> {
        let names = tabs.iter_mut().flat_map(|tab| tab.untitled());
        names.map(|name| name.clone()).collect()
    }

    fn ssh(host: &str) -> LapceWorkspaceType {
        LapceWorkspaceType::RemoteSSH(SshHost {
            user: None,
            host: host.to_string(),
            port: None,
        })
    }

    #[test]
    fn a_machine_gets_its_own_tabs_alone() {
        let local = LapceWorkspaceType::Local;
        let path = Path::new("/etc/hosts");
        let mut tabs = UnsavedTabs::default();
        tabs.add(&ssh("one"), vec![hosts()]);
        assert!(!tabs.has_text_of(&local, path));
        assert!(tabs.take(&local).is_empty() && tabs.take(&ssh("two")).is_empty());
        assert!(tabs.has_text_of(&ssh("one"), path));
        let stored = serde_json::to_string(&tabs).unwrap();
        let mut tabs: UnsavedTabs = serde_json::from_str(&stored).unwrap();
        assert_eq!(tabs.take(&ssh("one")).len(), 1);
        assert!(tabs.take(&ssh("one")).is_empty(), "taken");
    }

    #[test]
    fn each_of_two_machines_gets_its_own_tabs() {
        let mut tabs = UnsavedTabs::default();
        tabs.add(&ssh("one"), vec![untitled("Untitled-1")]);
        tabs.add(&ssh("two"), vec![untitled("Untitled-2")]);
        assert_eq!(names(tabs.take(&ssh("two"))), ["Untitled-2"]);
        assert_eq!(names(tabs.take(&ssh("one"))), ["Untitled-1"]);
    }

    #[test]
    fn a_diff_has_unsaved_text_of_the_side_that_changed() {
        let file = |path: &str| DocContent::File {
            path: path.into(),
            read_only: false,
        };
        let diff = EditorTabChildInfo::DiffEditor(DiffEditorInfo {
            left_content: file("/left"),
            right_content: file("/right"),
            left_unsaved: None,
            right_unsaved: Some(UnsavedText {
                text: "MINE".to_string(),
                was_on_disk: true,
                text_from: None,
            }),
            origin: Default::default(),
            file: None,
        });
        assert!(diff.is_unsaved());
        let local = LapceWorkspaceType::Local;
        let mut tabs = UnsavedTabs::default();
        tabs.add(&local, vec![diff]);
        assert!(tabs.has_text_of(&local, Path::new("/right")));
        assert!(!tabs.has_text_of(&local, Path::new("/left")));
    }

    #[test]
    fn untitled_files_of_one_name_get_the_next_free_one() {
        let local = LapceWorkspaceType::Local;
        let mut tabs = UnsavedTabs::default();
        tabs.add(&local, vec![untitled("Untitled-1"), untitled("Untitled-3")]);
        // The same document in two tabs keeps one name.
        let more = ["Untitled-1", "Untitled-2", "Untitled-1"].map(untitled);
        tabs.add(&local, more.into());
        let expected = [1, 3, 4, 2, 4].map(|n| format!("Untitled-{n}"));
        assert_eq!(names(tabs.take(&local)), expected);
    }

    #[test]
    fn two_untitled_files_whose_names_are_taken_get_one_each() {
        let local = LapceWorkspaceType::Local;
        let mut tabs = UnsavedTabs::default();
        for _ in 0..2 {
            let two = ["Untitled-1", "Untitled-2"].map(untitled);
            tabs.add(&local, two.into());
        }
        let expected = [1, 2, 3, 4].map(|n| format!("Untitled-{n}"));
        assert_eq!(names(tabs.take(&local)), expected);
    }
}
