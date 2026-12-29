use std::{ops::Range, path::PathBuf, rc::Rc};

use floem::{
    reactive::{Memo, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
    ui_events::keyboard::Modifiers,
    views::VirtualVector,
};
use floem_rope::Rope;
use indexmap::IndexMap;
use lapce_core::{
    buffer::rope_text::RopeText, command::EditCommand, mode::Mode,
    selection::Selection,
};
use lapce_rpc::proxy::{ProxyResponse, SearchMatch};

use crate::{
    command::{CommandExecuted, CommandKind, InternalCommand},
    editor::{
        EditorData,
        location::{EditorLocation, EditorPosition},
    },
    keypress::{KeyPressFocus, condition::Condition},
    main_split::MainSplitData,
    window_tab::CommonData,
};

#[derive(Clone)]
pub struct SearchMatchData {
    pub expanded: RwSignal<bool>,
    pub matches: RwSignal<im::Vector<SearchMatch>>,
    pub line_height: Memo<f64>,
}

impl SearchMatchData {
    pub fn height(&self) -> f64 {
        let line_height = self.line_height.get();
        let count = if self.expanded.get() {
            self.matches.with(|m| m.len()) + 1
        } else {
            1
        };
        line_height * count as f64
    }
}

/// A row of the results: a file, or a match in it by its line and where it starts there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResultRow {
    pub path: PathBuf,
    pub found: Option<(usize, usize)>,
}

#[derive(Clone, Debug)]
pub struct GlobalSearchData {
    pub editor: EditorData,
    pub search_result: RwSignal<IndexMap<PathBuf, SearchMatchData>>,
    /// The row that the keys of the results act on, which can have gone since.
    pub selected: RwSignal<Option<ResultRow>>,
    pub main_split: MainSplitData,
    pub common: Rc<CommonData>,
}

impl KeyPressFocus for GlobalSearchData {
    fn get_mode(&self) -> Mode {
        Mode::Insert
    }

    fn check_condition(&self, condition: Condition) -> bool {
        matches!(
            condition,
            Condition::PanelFocus | Condition::SearchPanelFocus
        )
    }

    fn run_command(
        &self,
        command: &crate::command::LapceCommand,
        count: Option<usize>,
        mods: Modifiers,
    ) -> CommandExecuted {
        match &command.kind {
            CommandKind::Workbench(_) => {}
            CommandKind::Scroll(_) => {}
            CommandKind::Focus(_) => {}
            // The field has one line.
            CommandKind::Edit(EditCommand::InsertNewLine) => {
                return CommandExecuted::Yes;
            }
            CommandKind::Edit(_)
            | CommandKind::Move(_)
            | CommandKind::MultiSelection(_) => {
                return self.editor.run_command(command, count, mods);
            }
            CommandKind::MotionMode(_) => {}
        }
        CommandExecuted::No
    }

    fn receive_char(&self, c: &str) {
        self.editor.receive_char(c);
    }

    fn ime_preedit(&self, text: &str, cursor: Option<(usize, usize)>) {
        self.editor.ime_preedit(text, cursor);
    }

    fn ime_commit(&self, text: &str) {
        self.editor.ime_commit(text);
    }
}

impl VirtualVector<(PathBuf, SearchMatchData)> for GlobalSearchData {
    fn total_len(&self) -> usize {
        self.search_result.with(|result| result.len())
    }

    fn slice(
        &self,
        range: Range<usize>,
    ) -> impl Iterator<Item = (PathBuf, SearchMatchData)> {
        let files: Vec<_> = self.search_result.with(|result| {
            let files = result.iter().skip(range.start).take(range.len());
            files
                .map(|(path, data)| (path.clone(), data.clone()))
                .collect()
        });
        files.into_iter()
    }
}

/// How many rows a file has that show, with its own.
fn rows_of(file: &SearchMatchData) -> usize {
    match file.expanded.get_untracked() {
        true => 1 + file.matches.with_untracked(|matches| matches.len()),
        false => 1,
    }
}

impl GlobalSearchData {
    pub fn new(cx: Scope, main_split: MainSplitData) -> Self {
        let common = main_split.common.clone();
        let editor = main_split.editors.make_local(cx, common.clone());
        let search_result = cx.create_rw_signal(IndexMap::new());

        let global_search = Self {
            editor,
            search_result,
            selected: cx.create_rw_signal(None),
            main_split,
            common,
        };

        {
            let global_search = global_search.clone();
            let buffer = global_search.editor.doc().buffer;
            cx.create_effect(move |_| {
                let pattern = buffer.with(|buffer| buffer.to_string());
                if pattern.is_empty() {
                    global_search.search_result.update(|r| r.clear());
                    return;
                }
                let case_sensitive = global_search.common.find.case_sensitive(true);
                let whole_word = global_search.common.find.whole_words.get();
                let is_regex = global_search.common.find.is_regex.get();
                let send = {
                    let global_search = global_search.clone();
                    cx.create_sender(move |result| {
                        if let Ok(ProxyResponse::GlobalSearchResponse { matches }) =
                            result
                        {
                            global_search.update_matches(matches);
                        }
                    })
                };
                global_search.common.proxy.global_search(
                    pattern,
                    case_sensitive,
                    whole_word,
                    is_regex,
                    move |result| {
                        send(result);
                    },
                );
            });
        }

        {
            let buffer = global_search.editor.doc().buffer;
            let main_split = global_search.main_split.clone();
            cx.create_effect(move |_| {
                let content = buffer.with(|buffer| buffer.to_string());
                main_split.set_find_pattern(Some(content));
            });
        }

        global_search
    }

    fn update_matches(&self, matches: IndexMap<PathBuf, Vec<SearchMatch>>) {
        let current = self.search_result.get_untracked();

        self.search_result.set(
            matches
                .into_iter()
                .map(|(path, matches)| {
                    let match_data =
                        current.get(&path).cloned().unwrap_or_else(|| {
                            SearchMatchData {
                                expanded: self.common.scope.create_rw_signal(true),
                                matches: self
                                    .common
                                    .scope
                                    .create_rw_signal(im::Vector::new()),
                                line_height: self.common.ui_line_height,
                            }
                        });

                    match_data.matches.set(matches.into());

                    (path, match_data)
                })
                .collect(),
        );
    }

    /// The place of the selected row among those that show, untracked.
    pub fn selected_index(&self) -> Option<usize> {
        let selected = self.selected.get_untracked()?;
        self.search_result.with_untracked(|files| {
            let at = files.get_index_of(&selected.path)?;
            let before: usize = files.values().take(at).map(rows_of).sum();
            let Some(found) = selected.found else {
                return Some(before);
            };
            let file = &files[at];
            if !file.expanded.get_untracked() {
                return None;
            }
            let place = file.matches.with_untracked(|matches| {
                matches.iter().position(|m| (m.line, m.start) == found)
            })?;
            Some(before + 1 + place)
        })
    }

    /// The row at `index` of those that show, or the last one, untracked.
    fn row_at(&self, mut index: usize) -> Option<ResultRow> {
        self.search_result.with_untracked(|files| {
            let mut last = None;
            for (path, file) in files {
                let rows = rows_of(file);
                last = Some((path, file, index.min(rows - 1)));
                if index < rows {
                    break;
                }
                index -= rows;
            }
            let (path, file, at) = last?;
            let found = at.checked_sub(1).map(|at| {
                file.matches.with_untracked(|m| (m[at].line, m[at].start))
            });
            Some(ResultRow {
                path: path.clone(),
                found,
            })
        })
    }

    /// Selects the row below the selected one, or above it, and the first where none is.
    pub fn select_beside(&self, below: bool) {
        let index = match (self.selected_index(), below) {
            (None, _) => 0,
            (Some(index), true) => index + 1,
            (Some(index), false) => index.saturating_sub(1),
        };
        self.selected.set(self.row_at(index));
    }

    /// Does what a click on the row does: goes to a match, and shows or hides a file's.
    pub fn press(&self, row: &ResultRow) {
        self.selected.set(Some(row.clone()));
        let Some((line, _)) = row.found else {
            let file = self
                .search_result
                .with_untracked(|files| files.get(&row.path).cloned());
            if let Some(file) = file {
                file.expanded.update(|expanded| *expanded = !*expanded);
            }
            return;
        };
        self.common
            .internal_command
            .send(InternalCommand::JumpToLocation {
                location: EditorLocation {
                    path: row.path.clone(),
                    position: Some(EditorPosition::Line(line.saturating_sub(1))),
                    scroll_offset: None,
                    ignore_unconfirmed: false,
                    same_editor_tab: false,
                },
            });
    }

    pub fn set_pattern(&self, pattern: String) {
        self.editor.doc().reload(Rope::from(pattern), true);
        self.select_pattern();
    }

    pub fn select_pattern(&self) {
        let buffer = self.editor.doc().buffer;
        let len = buffer.with_untracked(|buffer| buffer.len());
        self.editor.cursor().update(|cursor| {
            cursor.set_insert(Selection::region(0, len, cursor.affinity()))
        });
    }
}
