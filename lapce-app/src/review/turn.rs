//! While review is on, a file that differs from the base is shown as its difference, in the tab
//! that it is open in. The tab turns back as review ends.

use std::{path::Path, rc::Rc, sync::Arc};

use floem::reactive::{Effect, RwSignal, SignalGet, SignalUpdate, SignalWith};
use lapce_rpc::source_control::Review;
use serde::{Deserialize, Serialize};

use super::{compared_with, find};
use crate::{
    doc::{Doc, DocContent, DocHistory},
    editor::{diff::DiffEditorData, location::EditorLocation, unified::DiffView},
    editor_tab::{EditorTabChild, EditorTabData},
    id::DiffEditorId,
    main_split::MainSplitData,
};

/// How a diff came to be open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffOrigin {
    /// Without review, from elsewhere than its list.
    #[default]
    Elsewhere,
    /// From Review's list, or by going on from one file of it to the next.
    List,
    /// In the place of the file, by review.
    File,
}

impl DiffOrigin {
    pub fn is_elsewhere(&self) -> bool {
        *self == DiffOrigin::Elsewhere
    }
}

/// What a file is compared with.
#[derive(Clone)]
pub struct Compared {
    pub old: DocHistory,
    /// A sparse checkout leaves the file out of the disk.
    pub is_left_out: bool,
}

fn compared(review: &Review, path: &Path) -> Option<Compared> {
    compared_with(review, &review.files[find(&review.files, path).ok()?])
}

type Tab = RwSignal<EditorTabData>;

impl MainSplitData {
    fn compared(&self, path: &Path) -> Option<Compared> {
        if !self.common.is_reviewing_untracked() {
            return None;
        }
        self.reviewed
            .with_untracked(|review| compared(review.as_deref()?, path))
    }

    /// Goes to a place of a file in its difference with the base. False if it opens as itself.
    pub fn go_to_location_in_review(&self, location: &EditorLocation) -> bool {
        let Some(compared) = self.compared(&location.path) else {
            return false;
        };
        let opened = self.open_difference(
            &location.path,
            compared,
            DiffOrigin::File,
            (location.ignore_unconfirmed, location.same_editor_tab),
        );
        let Some(diff) = opened else {
            return false;
        };
        if location.position.is_some() {
            // The height is of the file's own rows, or of another diff's.
            diff.go_to_location(EditorLocation {
                scroll_offset: None,
                ..location.clone()
            });
        }
        true
    }

    /// Opens what was asked for as a difference: while review is on the one with the base, if the
    /// file has one.
    pub fn open_changes(
        &self,
        path: &Path,
        since: Compared,
        origin: DiffOrigin,
    ) -> Option<DiffEditorData> {
        let (compared, origin) = match self.compared(path) {
            Some(compared) if origin == DiffOrigin::Elsewhere => {
                (compared, DiffOrigin::File)
            }
            Some(compared) => (compared, origin),
            None => {
                return self.open_file_changes(path, since, origin, (false, false));
            }
        };
        self.open_difference(path, compared, origin, (false, false))
    }

    /// None if the file is open as itself and has no text yet: it turns once that has come.
    fn open_difference(
        &self,
        path: &Path,
        compared: Compared,
        origin: DiffOrigin,
        flags: (bool, bool),
    ) -> Option<DiffEditorData> {
        let (ignore_unconfirmed, same_editor_tab) = flags;
        let show_tab = self
            .common
            .config
            .with_untracked(|config| config.editor.show_tab);
        let is_elsewhere = show_tab && !ignore_unconfirmed && !same_editor_tab;
        let active = self.active_editor_tab.get_untracked();
        let mut tabs = Effect::untrack(|| self.editor_tabs_in_layout_order());
        tabs.sort_by_key(|(id, _)| Some(*id) != active);
        tabs.retain(|(id, _)| Some(*id) == active || is_elsewhere);
        for (id, tab) in tabs {
            let Some(at) = self.place_of(tab, path, &compared) else {
                continue;
            };
            let child = tab.with_untracked(|tab| tab.children[at].2.clone());
            let diff = match child {
                EditorTabChild::DiffEditor(id) => self
                    .diff_editors
                    .with_untracked(|diffs| diffs.get(&id).cloned()),
                _ => self.turn_into_difference(tab, at, compared),
            };
            Effect::batch(|| {
                self.active_editor_tab.set(Some(id));
                tab.update(|tab| tab.active = at);
            });
            return diff;
        }
        self.open_file_changes(path, compared, origin, flags)
    }

    /// The tab that shows a file, as this difference or as itself.
    fn place_of(&self, tab: Tab, path: &Path, compared: &Compared) -> Option<usize> {
        let is_same_diff = |id: &DiffEditorId| {
            self.diff_editors.with_untracked(|diffs| {
                diffs.get(id).is_some_and(|diff| {
                    let [old, new] = [&diff.left, &diff.right]
                        .map(|side| side.doc().content.get_untracked());
                    new.path_now().is_some_and(|new| new == path)
                        && matches!(old, DocContent::History(old) if old == compared.old)
                })
            })
        };
        tab.with_untracked(|tab| {
            let mut children = tab.children.iter();
            let diff = children.position(|(_, _, child)| {
                matches!(child, EditorTabChild::DiffEditor(id) if is_same_diff(id))
            });
            diff.or_else(|| {
                let is_there = !compared.is_left_out;
                is_there
                    .then(|| tab.get_editor(self.editors, path))
                    .flatten()
                    .map(|(at, _)| at)
            })
        })
    }

    /// Shows a file as its difference with the base from now on. None before its text is there.
    fn turn_into_difference(
        &self,
        tab: Tab,
        at: usize,
        compared: Compared,
    ) -> Option<DiffEditorData> {
        let (tab_id, child) = tab
            .with_untracked(|tab| (tab.editor_tab_id, tab.children[at].2.clone()));
        let EditorTabChild::Editor(editor_id) = child else {
            return None;
        };
        let file = self.editors.editor_untracked(editor_id)?;
        if !file.doc().loaded() {
            return None;
        }
        Some(Effect::batch(|| {
            let old = Doc::of_a_commit(
                self.scope,
                compared.old,
                self.editors,
                self.common.clone(),
            );
            let diff = DiffEditorData::new(
                self.scope,
                DiffEditorId::next(),
                tab_id,
                old,
                file.doc(),
                self.editors,
                self.common.clone(),
            );
            diff.origin.set(DiffOrigin::File);
            diff.go_on_from(&file);
            diff.take_comment_of(&file);
            self.diff_editors.update(|diffs| {
                diffs.insert(diff.id, diff.clone());
            });
            tab.update(|tab| {
                tab.children[at].2 = EditorTabChild::DiffEditor(diff.id);
            });
            self.remove_editor(editor_id);
            diff
        }))
    }

    /// Has the files in sight that differ turn, once what asks for it has been carried out.
    pub fn turn_what_is_in_sight(&self) {
        let main_split = self.clone();
        self.scope.create_effect(move |_| {
            if main_split.in_sight_as_themselves().is_empty() {
                return;
            }
            let to_turn = main_split.clone();
            let turn = main_split.scope.create_sender(move |()| {
                let files = Effect::untrack(|| to_turn.in_sight_as_themselves());
                for (tab, at, compared) in files {
                    to_turn.turn_into_difference(tab, at, compared);
                }
            });
            turn(());
        });
    }

    /// The active tabs that show a file as itself which has a difference, tracked.
    fn in_sight_as_themselves(&self) -> Vec<(Tab, usize, Compared)> {
        if !self.common.is_reviewing() {
            return Vec::new();
        }
        let Some(review): Option<Arc<Review>> = self.reviewed.get() else {
            return Vec::new();
        };
        let tabs = self.editor_tabs.get();
        let in_sight = tabs.values().filter_map(|tab| {
            let (at, id) =
                tab.with(|tab| match tab.children.get(tab.active)? {
                    (_, _, EditorTabChild::Editor(id)) => Some((tab.active, *id)),
                    _ => None,
                })?;
            let doc: Rc<Doc> = self.editors.editor(id)?.doc_signal().get();
            let compared = doc
                .content
                .with(|content| compared(&review, content.path()?))?;
            (doc.loaded.get() && !compared.is_left_out)
                .then_some((*tab, at, compared))
        });
        in_sight.collect()
    }

    /// Review is over: its differences become the files, but for those from the list if that is
    /// still in front, and for files that are not on the disk. A list's own difference stays as it
    /// was opened, side by side.
    pub fn turn_back(&self, list_is_in_front: bool) {
        let diffs = self.diff_editors.get_untracked();
        let view = self.common.diff_view.get_untracked();
        let is_one_column = view != DiffView::SideBySide;
        for diff in diffs.values() {
            let turns = match diff.origin.get_untracked() {
                DiffOrigin::Elsewhere => false,
                DiffOrigin::List => !list_is_in_front || is_one_column,
                DiffOrigin::File => true,
            };
            if !turns {
                continue;
            }
            let main_split = self.clone();
            let id = diff.id;
            diff.right.doc().when_loaded(diff.scope, move || {
                if !main_split.common.is_reviewing_untracked() {
                    main_split.turn_into_file(id);
                }
            });
        }
    }

    /// Has the difference that is the active tab become the file, at the caret's line.
    pub fn open_active_as_file(&self) {
        let Some(diff) = Effect::untrack(|| self.active_diff()) else {
            return;
        };
        let main_split = self.clone();
        let id = diff.id;
        let doc = Effect::untrack(|| diff.editor_in_front().doc());
        doc.when_both_are_current(diff.scope, move || {
            main_split.turn_into_file(id);
        });
    }

    fn turn_into_file(&self, id: DiffEditorId) {
        let Some(diff) = self
            .diff_editors
            .with_untracked(|diffs| diffs.get(&id).cloned())
        else {
            return;
        };
        let doc = diff.right.doc();
        let is_file = doc.content.with_untracked(DocContent::is_file);
        if !is_file || !doc.was_on_disk.get() || doc.deleted.get_untracked() {
            return;
        }
        let place = self.editor_tabs.with_untracked(|tabs| {
            tabs.values().find_map(|tab| {
                tab.with_untracked(|of| {
                    let is_it = |child: &EditorTabChild| {
                        *child == EditorTabChild::DiffEditor(id)
                    };
                    let at = of.children.iter().position(|(_, _, c)| is_it(c))?;
                    Some((*tab, at, of.editor_tab_id))
                })
            })
        });
        let Some((tab, at, tab_id)) = place else {
            return;
        };
        Effect::batch(|| {
            let file = self.editors.make_from_doc(
                self.scope,
                doc,
                Some(tab_id),
                None,
                None,
                self.common.clone(),
            );
            diff.go_on_as(&file);
            tab.update(|tab| {
                tab.children[at].2 = EditorTabChild::Editor(file.id());
            });
            self.remove_diff_editor(id);
        });
    }
}
