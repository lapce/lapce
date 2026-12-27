//! The tabs with unsaved text of the windows that have no folder. A folder has a session of its
//! own; these windows share one list, which the first of them that opens takes.

use std::collections::{HashMap, HashSet};

use crate::{
    app::AppData,
    doc::DocContent,
    editor_tab::{EditorTabChildInfo, EditorTabInfo},
    main_split::{MainSplitData, SplitContentInfo, SplitDirection, SplitInfo},
    window_tab::WindowTabData,
};

pub type Tabs = Vec<EditorTabChildInfo>;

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
pub fn of(tab: &WindowTabData) -> Tabs {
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
pub fn add(tabs: &mut Tabs, mut more: Tabs) {
    let mut names = |tabs: &mut Tabs| -> HashSet<String> {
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

/// The whole list: what no window has taken, and the tabs of the windows of `app`.
pub fn all(app: &AppData, waiting: Tabs) -> Tabs {
    use floem::reactive::SignalGet;

    let mut tabs = waiting;
    let windows = app.windows.get_untracked();
    let mut windows: Vec<_> = windows.iter().collect();
    windows.sort_by_key(|(id, _)| id.into_raw());
    for (_, window) in windows {
        for (_, tab) in window.window_tabs.get_untracked() {
            add(&mut tabs, of(&tab));
        }
    }
    tabs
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
