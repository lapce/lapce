//! How the tabs with unsaved text of one or more window tabs come into the layout of another.

use std::{
    cmp::Reverse,
    collections::HashMap,
    path::{Path, PathBuf},
};

use floem_rope::Rope;
use lapce_rpc::buffer::BufferId;
use serde::{Deserialize, Serialize};

use crate::{
    doc::DocContent,
    editor::EditorInfo,
    editor_tab::{EditorTabChildInfo, EditorTabInfo},
    main_split::{SplitContentInfo, SplitDirection, SplitInfo, UnsavedText},
};

pub type Tabs = Vec<EditorTabChildInfo>;

const COMMIT_MESSAGE: &str = "Commit message";

/// What a window tab has that is not saved.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Unsaved {
    pub tabs: Tabs,
    /// That of the field in the panel.
    pub commit_message: String,
    /// When it was last another, in milliseconds since 1970 by the clock of this machine. Zero if
    /// that is not known.
    #[serde(default)]
    pub written: u64,
}

impl Unsaved {
    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty() && self.commit_message.trim().is_empty()
    }

    /// Where each text of it is to go, and whether that is its file. One without a file has the folder
    /// that it was written for, which is `folder` if nothing else is known.
    pub fn places(&self, folder: Option<&Path>) -> Vec<(PathBuf, bool)> {
        let sides = self.tabs.iter().flat_map(EditorTabChildInfo::sides);
        let texts = sides.filter_map(|(content, text)| text.map(|_| content));
        let place = |content: &DocContent| match content {
            DocContent::File { path, .. } => Some((path.clone(), true)),
            DocContent::Scratch { folder: of, .. } => {
                let folder = of.as_deref().or(folder);
                Some((folder?.to_path_buf(), false))
            }
            DocContent::Local | DocContent::History(_) | DocContent::Both { .. } => {
                None
            }
        };
        texts.filter_map(place).collect()
    }

    /// Puts `all` into `split`, and gives the commit message there is then. Of two that are at odds
    /// the one that was written last has its place, and the other comes as an untitled file.
    pub fn open_in(mut all: Vec<Self>, split: &mut SplitInfo) -> String {
        all.sort_by_key(|one| Reverse(one.written));
        let mut commit_message = String::new();
        for one in all {
            split.add_unsaved(one.tabs);
            let message = one.commit_message;
            if commit_message.trim().is_empty() {
                commit_message = message;
            } else if !message.trim().is_empty() && message != commit_message {
                // Beside its own tabs too: one can be an earlier message.
                split.add_unsaved(vec![untitled(COMMIT_MESSAGE, message.into())]);
            }
        }
        split.leave_out_untitled_without_text();
        commit_message
    }
}

impl SplitInfo {
    pub fn empty() -> Self {
        Self {
            children: Vec::new(),
            direction: SplitDirection::Horizontal,
        }
    }

    fn groups(&mut self) -> Vec<&mut EditorTabInfo> {
        fn collect<'a>(
            split: &'a mut SplitInfo,
            all: &mut Vec<&'a mut EditorTabInfo>,
        ) {
            for child in &mut split.children {
                match child {
                    SplitContentInfo::EditorTab(group) => all.push(group),
                    SplitContentInfo::Split(split) => collect(split, all),
                }
            }
        }
        let mut all = Vec::new();
        collect(self, &mut all);
        all
    }

    fn tabs(&mut self) -> impl Iterator<Item = &mut EditorTabChildInfo> {
        self.groups()
            .into_iter()
            .flat_map(|group| group.children.iter_mut())
    }

    /// Takes the unsaved texts out, and gives the tabs that had any with them.
    pub fn take_unsaved(&mut self) -> Tabs {
        let with_text = self.tabs().filter(|tab| tab.is_unsaved());
        with_text
            .map(|tab| {
                let before = tab.clone();
                tab.leave_without_text();
                before
            })
            .collect()
    }

    /// Adds `tabs`. A text goes to where its document is without one, and else comes in a tab of
    /// its own, in the group that has the keys or in a new one if there is no group.
    fn add_unsaved(&mut self, tabs: Tabs) {
        let mut others = Tabs::new();
        for tab in beside(self.tabs(), tabs) {
            let texts = tab.sides().into_iter().filter_map(|(content, text)| {
                Some((Called::from_content(content)?, text?))
            });
            let mut is_there = true;
            for (called, text) in texts {
                let mut has_it = false;
                for own in self.tabs() {
                    has_it |= own.take_text(&called, &text);
                }
                is_there &= has_it;
            }
            if !is_there {
                others.push(tab);
            }
        }
        if others.is_empty() {
            return;
        }
        let mut groups = self.groups();
        let with_keys = groups.iter().position(|group| group.is_focus);
        match groups.get_mut(with_keys.unwrap_or(0)) {
            Some(group) => group.children.append(&mut others),
            None => self
                .children
                .push(SplitContentInfo::EditorTab(EditorTabInfo {
                    active: 0,
                    is_focus: true,
                    children: others,
                })),
        }
    }

    /// An untitled file whose text another window tab has.
    fn leave_out_untitled_without_text(&mut self) {
        self.children.retain_mut(|child| match child {
            SplitContentInfo::Split(split) => {
                split.leave_out_untitled_without_text();
                !split.children.is_empty()
            }
            SplitContentInfo::EditorTab(group) => {
                let active = group.active;
                let gone = |tab: &EditorTabChildInfo| {
                    matches!(tab, EditorTabChildInfo::Editor(info) if info.text_is_apart)
                };
                let before = group.children.iter().take(active);
                group.active -= before.filter(|tab| gone(tab)).count();
                group.children.retain(|tab| !gone(tab));
                let last = group.children.len().saturating_sub(1);
                group.active = group.active.min(last);
                !group.children.is_empty()
            }
        });
    }
}

impl EditorTabChildInfo {
    /// The documents, and what is not saved of them.
    fn sides(&self) -> Vec<(&DocContent, Option<UnsavedText>)> {
        match self {
            EditorTabChildInfo::Editor(info) => {
                vec![(&info.content, info.unsaved_text())]
            }
            EditorTabChildInfo::DiffEditor(info) => vec![
                (&info.left_content, info.left_unsaved.clone()),
                (&info.right_content, info.right_unsaved.clone()),
            ],
            _ => Vec::new(),
        }
    }

    fn contents(&mut self) -> Vec<&mut DocContent> {
        match self {
            EditorTabChildInfo::Editor(info) => vec![&mut info.content],
            EditorTabChildInfo::DiffEditor(info) => {
                vec![&mut info.left_content, &mut info.right_content]
            }
            _ => Vec::new(),
        }
    }

    /// The unsaved texts themselves.
    pub fn texts(&mut self) -> Vec<&mut Rope> {
        match self {
            EditorTabChildInfo::Editor(info) => info.unsaved.iter_mut().collect(),
            EditorTabChildInfo::DiffEditor(info) => {
                let both = [&mut info.left_unsaved, &mut info.right_unsaved];
                both.into_iter()
                    .flatten()
                    .map(|unsaved| &mut unsaved.text)
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    /// Leaves out the texts that `is_to_stay` is not said of.
    pub fn retain_texts(&mut self, mut is_to_stay: impl FnMut(&mut Rope) -> bool) {
        match self {
            EditorTabChildInfo::Editor(info) => {
                info.unsaved.take_if(|text| !is_to_stay(text));
            }
            EditorTabChildInfo::DiffEditor(info) => {
                for unsaved in [&mut info.left_unsaved, &mut info.right_unsaved] {
                    unsaved.take_if(|unsaved| !is_to_stay(&mut unsaved.text));
                }
            }
            _ => {}
        }
    }

    pub fn is_unsaved(&self) -> bool {
        match self {
            EditorTabChildInfo::Editor(info) => info.unsaved.is_some(),
            EditorTabChildInfo::DiffEditor(info) => {
                info.left_unsaved.is_some() || info.right_unsaved.is_some()
            }
            _ => false,
        }
    }

    fn leave_without_text(&mut self) {
        match self {
            EditorTabChildInfo::Editor(info) => {
                info.unsaved = None;
                info.text_is_apart =
                    matches!(info.content, DocContent::Scratch { .. });
            }
            EditorTabChildInfo::DiffEditor(info) => {
                info.left_unsaved = None;
                info.right_unsaved = None;
            }
            _ => {}
        }
    }

    /// Whether it shows the document `called`, and has `text` for it now.
    fn take_text(&mut self, called: &Called, text: &UnsavedText) -> bool {
        let is_it = |content: &DocContent| {
            Called::from_content(content).as_ref() == Some(called)
        };
        match self {
            EditorTabChildInfo::Editor(info) if is_it(&info.content) => {
                info.unsaved = Some(text.text.clone());
                info.was_on_disk = text.was_on_disk;
                info.text_from = text.text_from.clone();
                info.text_is_apart = false;
                true
            }
            EditorTabChildInfo::DiffEditor(info) => {
                let is_left = is_it(&info.left_content);
                let is_right = is_it(&info.right_content);
                if is_left {
                    info.left_unsaved = Some(text.clone());
                }
                if is_right {
                    info.right_unsaved = Some(text.clone());
                }
                is_left || is_right
            }
            _ => false,
        }
    }
}

pub fn untitled(name: &str, text: Rope) -> EditorTabChildInfo {
    EditorTabChildInfo::Editor(EditorInfo {
        content: DocContent::Scratch {
            id: BufferId::next(),
            name: name.to_string(),
            folder: None,
        },
        unsaved: Some(text),
        text_is_apart: false,
        was_on_disk: false,
        text_from: None,
        offset: 0,
        scroll_offset: (0.0, 0.0),
        first_row: None,
        confirmed: Some(true),
    })
}

/// A document by what no two can have.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Called {
    File(PathBuf),
    Untitled(String),
}

impl Called {
    fn from_content(content: &DocContent) -> Option<Self> {
        match content {
            DocContent::File { path, .. } => Some(Self::File(path.clone())),
            DocContent::Scratch { name, .. } => Some(Self::Untitled(name.clone())),
            _ => None,
        }
    }

    /// The names of an untitled file to go through for one that is free.
    fn next_names(&self) -> Box<dyn Iterator<Item = String>> {
        let name = match self {
            Self::Untitled(name) if name.starts_with("Untitled-") => {
                return Box::new((1..).map(|n| format!("Untitled-{n}")));
            }
            Self::Untitled(name) => without_number(name).to_string(),
            Self::File(path) => file_name(path),
        };
        Box::new((2..).map(move |n| format!("{name} ({n})")))
    }
}

fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

/// "a.rs" of "a.rs (2)".
fn without_number(name: &str) -> &str {
    let numbered = name
        .strip_suffix(')')
        .and_then(|name| name.rsplit_once(" ("));
    match numbered {
        Some((name, n)) if n.parse::<u32>().is_ok() => name,
        _ => name,
    }
}

/// The tabs of another window, `more`, as they can be beside `own`. An untitled file whose name is
/// taken by another text gets the next free name, and a file of which `own` has another unsaved
/// text becomes an untitled file.
fn beside<'a>(
    own: impl Iterator<Item = &'a mut EditorTabChildInfo>,
    mut more: Tabs,
) -> Tabs {
    // The one text of each document that has any.
    let mut texts = HashMap::new();
    let mut taken = Vec::new();
    for tab in own {
        for (content, text) in tab.sides() {
            let Some(called) = Called::from_content(content) else {
                continue;
            };
            taken.push(called.clone());
            let is_empty_untitled = matches!(&*tab, EditorTabChildInfo::Editor(info) if !info.text_is_apart)
                && matches!(called, Called::Untitled(_));
            match text {
                Some(text) => {
                    texts.insert(called, text.text.to_string());
                }
                None if is_empty_untitled => {
                    texts.entry(called).or_default();
                }
                None => {}
            }
        }
    }
    for tab in &more {
        let contents = tab.sides().into_iter().map(|(content, _)| content);
        taken.extend(contents.filter_map(Called::from_content));
    }

    let mut given = HashMap::new();
    for tab in &mut more {
        let clashes: Vec<_> = tab
            .sides()
            .into_iter()
            .map(|(content, text)| {
                let called = Called::from_content(content)?;
                let own = texts.get(&called)?;
                let text = text?.text.to_string();
                (*own != text).then_some((called, text))
            })
            .collect();
        let mut is_another_file = false;
        for (content, called) in tab.contents().into_iter().zip(clashes) {
            let Some((called, text)) = called else {
                continue;
            };
            is_another_file |= matches!(called, Called::File(_));
            // The same document in two tabs keeps one name.
            let name = given.entry(called).or_insert_with_key(|called| {
                // Or that of the same text, which a Lapce that was killed can have kept twice.
                let is_free = |name: &String| {
                    let called = Called::Untitled(name.clone());
                    !taken.contains(&called) || texts.get(&called) == Some(&text)
                };
                let free = called.next_names().find(is_free);
                let free = free.expect("there is always a next number");
                taken.push(Called::Untitled(free.clone()));
                free
            });
            let folder = match &*content {
                DocContent::File { path, .. } => {
                    path.parent().map(Path::to_path_buf)
                }
                DocContent::Scratch { folder, .. } => folder.clone(),
                _ => None,
            };
            *content = DocContent::Scratch {
                id: BufferId::next(),
                name: name.clone(),
                folder,
            };
        }
        // Its place among the changes is that of the file, and no more its own.
        if is_another_file && let EditorTabChildInfo::DiffEditor(info) = tab {
            info.origin = Default::default();
            info.file = None;
        }
    }
    more
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::diff::DiffEditorInfo;

    fn file(path: &str) -> DocContent {
        DocContent::File {
            path: path.into(),
            read_only: false,
        }
    }

    /// An editor of the file at a path, or of an untitled file by its name.
    fn tab(name: &str, text: Option<&str>) -> EditorTabChildInfo {
        let EditorTabChildInfo::Editor(info) = untitled(name, Rope::default())
        else {
            unreachable!();
        };
        EditorTabChildInfo::Editor(EditorInfo {
            unsaved: text.map(Rope::from),
            content: match name.starts_with('/') {
                true => file(name),
                false => info.content,
            },
            ..info
        })
    }

    /// Tabs as "name", or "name=text" where that is not saved, with "_" for a space.
    fn tabs(all: &str) -> Tabs {
        let of = |one: &str| {
            let one = one.replace('_', " ");
            match one.split_once('=') {
                Some((name, text)) => tab(name, Some(text)),
                None => tab(&one, None),
            }
        };
        all.split_whitespace().map(of).collect()
    }

    fn unsaved(all: &str) -> Unsaved {
        Unsaved {
            tabs: tabs(all),
            ..Default::default()
        }
    }

    fn split(groups: &[&str]) -> SplitInfo {
        let group = |tabs: Tabs| {
            SplitContentInfo::EditorTab(EditorTabInfo {
                active: 0,
                is_focus: false,
                children: tabs,
            })
        };
        SplitInfo {
            children: groups.iter().map(|all| group(tabs(all))).collect(),
            ..SplitInfo::empty()
        }
    }

    /// The groups as [`tabs`] has them.
    fn shown(split: &mut SplitInfo) -> Vec<String> {
        let side = |(content, text): (&DocContent, Option<UnsavedText>)| {
            let name = match content {
                DocContent::File { path, .. } => path.display().to_string(),
                DocContent::Scratch { name, .. } => name.clone(),
                _ => "?".to_string(),
            };
            match text {
                Some(text) => format!("{name}={}", text.text),
                None => name,
            }
        };
        let tab = |tab: &EditorTabChildInfo| {
            let sides = tab.sides().into_iter().map(side);
            sides.collect::<Vec<_>>().join("|")
        };
        let groups = split.groups().into_iter();
        groups
            .map(|group| {
                group.children.iter().map(tab).collect::<Vec<_>>().join(" ")
            })
            .collect()
    }

    fn opened(groups: &[&str], all: &[&str]) -> Vec<String> {
        let mut split = split(groups);
        Unsaved::open_in(all.iter().map(|all| unsaved(all)).collect(), &mut split);
        shown(&mut split)
    }

    #[test]
    fn a_text_goes_to_its_place_in_the_layout() {
        let mut split = split(&["/a=A /b", "Untitled-1=U /a=A Untitled-2"]);
        let taken = split.take_unsaved();
        assert_eq!(taken.len(), 3);
        assert_eq!(shown(&mut split), ["/a /b", "Untitled-1 /a Untitled-2"]);
        let mut of_another = split.clone();
        let own = Unsaved {
            tabs: taken,
            ..Default::default()
        };
        Unsaved::open_in(vec![own], &mut split);
        assert_eq!(
            shown(&mut split),
            ["/a=A /b", "Untitled-1=U /a=A Untitled-2"]
        );
        // One that does not get the texts has no empty file in their place.
        of_another.groups()[1].active = 2;
        Unsaved::open_in(Vec::new(), &mut of_another);
        assert_eq!(shown(&mut of_another), ["/a /b", "/a Untitled-2"]);
        assert_eq!(of_another.groups()[1].active, 1);
    }

    #[test]
    fn what_has_no_place_comes_in_the_group_with_the_keys() {
        assert_eq!(opened(&[], &["/a=A"]), ["/a=A"]);
        assert_eq!(opened(&["/b", "/c"], &["/a=A"]), ["/b /a=A", "/c"]);
        let mut split = split(&["/b", "/c"]);
        split.groups()[1].is_focus = true;
        Unsaved::open_in(vec![unsaved("/a=A")], &mut split);
        assert_eq!(shown(&mut split), ["/b", "/c /a=A"]);
    }

    #[test]
    fn two_texts_of_a_file_are_both_there_and_one_is_there_once() {
        assert_eq!(opened(&["/a"], &["/a=A", "/a=A"]), ["/a=A"]);
        assert_eq!(opened(&[], &["/a=A", "/a=A"]), ["/a=A"]);
        let three = ["/a=A", "/a=B", "/a=C"];
        assert_eq!(opened(&["/a"], &three), ["/a=A a (2)=B a (3)=C"]);
        // The names stay at the next start, and are not given twice.
        let next = opened(&[], &["/a=A a_(2)=B", "/a=D"]);
        assert_eq!(next, ["/a=A a (2)=B a (3)=D"]);
    }

    #[test]
    fn what_is_kept_twice_comes_once() {
        let of = |tabs: &str, message: &str, written| Unsaved {
            commit_message: message.to_string(),
            written,
            ..unsaved(tabs)
        };
        let one = of("/a=A Untitled-1=X", "one", 1);
        let two = of("/a=B Untitled-1=Y", "two", 2);
        let three = of("/a=C Untitled-1=Z", "three", 3);
        let mut own = vec![one, two, three];
        // As it is where Lapce was killed before the old ones were removed.
        own.extend(own.clone());
        let mut split = split(&["/a"]);
        assert_eq!(Unsaved::open_in(own, &mut split), "three");
        let expected = "/a=C Untitled-1=Z a (2)=B Untitled-2=Y Commit message=two \
                        a (3)=A Untitled-3=X Commit message (2)=one";
        assert_eq!(shown(&mut split), [expected], "the last one has the file");
    }

    #[test]
    fn untitled_files_of_one_name_get_the_next_free_one() {
        let two = [
            "Untitled-1=A Untitled-3=C",
            "Untitled-1=D Untitled-2=B Untitled-1=D",
        ];
        let expected =
            "Untitled-1=A Untitled-3=C Untitled-4=D Untitled-2=B Untitled-4=D";
        assert_eq!(opened(&[], &two), [expected]);
        assert_eq!(
            opened(&[], &["Untitled-1=A", "Untitled-1=A"]),
            ["Untitled-1=A"]
        );
        let open = opened(&["Untitled-1"], &["Untitled-1=A"]);
        assert_eq!(
            open,
            ["Untitled-1 Untitled-2=A"],
            "an empty one is open there"
        );
    }

    #[test]
    fn each_side_of_a_difference_has_its_text() {
        let diff = |left: Option<&str>, right: Option<&str>| {
            let text = |text: &str| UnsavedText {
                text: text.into(),
                was_on_disk: true,
                text_from: None,
            };
            EditorTabChildInfo::DiffEditor(DiffEditorInfo {
                left_content: file("/left"),
                right_content: file("/right"),
                left_unsaved: left.map(text),
                right_unsaved: right.map(text),
                origin: Default::default(),
                file: None,
            })
        };
        let of = |tab: EditorTabChildInfo| Unsaved {
            tabs: vec![tab],
            ..Default::default()
        };
        let mut split = split(&["/right"]);
        let all = vec![of(diff(None, Some("R"))), of(diff(Some("L"), Some("S")))];
        Unsaved::open_in(all, &mut split);
        // The first has its place, and the second is a difference with another right side.
        assert_eq!(shown(&mut split), ["/right=R /left=L|right (2)=S"]);
    }

    #[test]
    fn a_second_commit_message_comes_as_a_file() {
        let of = |message: &str| Unsaved {
            commit_message: message.to_string(),
            ..Default::default()
        };
        let mut split = split(&[]);
        let all = ["", "one", "one", "two", " ", "three"].map(of);
        assert_eq!(Unsaved::open_in(all.into(), &mut split), "one");
        let expected = "Commit message=two Commit message (2)=three";
        assert_eq!(shown(&mut split), [expected]);
    }

    #[test]
    fn a_commit_message_beside_one_that_is_a_file_already_gets_another_name() {
        let of = |message: &str, files: &str| Unsaved {
            commit_message: message.to_string(),
            tabs: tabs(files),
            ..Default::default()
        };
        let all = vec![of("three", ""), of("two", "Commit_message=one")];
        let mut split = split(&[]);
        assert_eq!(Unsaved::open_in(all, &mut split), "three");
        let expected = "Commit message=one Commit message (2)=two";
        assert_eq!(shown(&mut split), [expected]);
    }
}
