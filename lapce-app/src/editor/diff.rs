use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::HashMap,
    ops::Range,
    path::PathBuf,
    rc::Rc,
    sync::atomic,
};

use floem::{
    ParentView, View,
    event::listener,
    kurbo::{Rect, Vec2},
    reactive::{
        Effect, Memo, ReadSignal, RwSignal, Scope, SignalGet, SignalTrack,
        SignalUpdate, SignalWith,
    },
    style::CursorStyle,
    views::{
        Clip, Decorators, Empty, Label, Stack, Svg,
        editor::{
            Editor,
            id::EditorId,
            text::{Document, WrapMethod},
            visual_line::ResolvedWrap,
        },
    },
};
use floem_rope::Rope;
use lapce_core::{
    buffer::{
        diff::{DiffExpand, DiffLines, expand_diff_lines},
        rope_text::RopeText,
    },
    cursor::{Cursor, CursorAffinity, CursorMode},
    selection::Selection,
};
use serde::{Deserialize, Serialize};

use super::{
    DocSignal, EditorData, EditorViewKind,
    changes::{self, Change},
    diff_counts::Counts,
    diff_lines::{
        Moved, diff_lines, hide_far_lines, hide_what_was_hidden, moved_line,
        show_line, show_lines,
    },
    diff_rows::{BoxUnder, DiffRows, Difference, Place, Side},
    diff_scroll::{DiffScroll, Moves, Row, RowOfLine},
    location::{EditorLocation, EditorPosition},
    unified::{Both, DiffView, Unified},
    view::{MIN_WRAPPED_WIDTH, after_layout},
};
use crate::{
    command::InternalCommand,
    config::{color::LapceColor, icon::LapceIcons},
    doc::{Doc, DocContent, offset_within},
    id::{DiffEditorId, EditorTabId},
    keyed_stack::keyed_stack,
    main_split::{Editors, MainSplitData, UnsavedText, dispose_after_update},
    review::{
        Step,
        acts::OneAct,
        comment_box::{box_rows, text_rows},
        commented::{CommentsShown, OpenComment, ShownComment},
        diff_marks::{DiffMarks, OfDiff, ShownOf},
        mark::{Reviewed, ShownLines, lines_now},
        mark_boxes::all_lines,
        reviewed::Whole,
        seen::Stamp,
        turn::DiffOrigin,
    },
    wave::wave_box,
    window_tab::CommonData,
};

/// What an editor knows of the diff it is a side of.
#[derive(Clone)]
pub struct DiffInfo {
    pub is_right: bool,
    /// Whether it is a file by itself, which has no other side and differs from one without rows
    /// of comments in nothing else.
    pub is_file: bool,
    pub changes: ReadSignal<Vec<DiffLines>>,
    pub rows: Memo<Rc<DiffRows>>,
    /// The lines of this text that a change begins at within a run of changed lines.
    pub starts: Rc<dyn Fn() -> Vec<usize>>,
    /// The marks of the lines, if the difference is one of Review's.
    pub marks: RwSignal<Option<DiffMarks>>,
}

/// The lines of the two sides that a change begins at within a run of changed lines.
pub type ChangeStarts = Rc<dyn Fn() -> [Vec<usize>; 2]>;

impl DiffInfo {
    pub fn side(&self) -> Side {
        Side::right(self.is_right)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct DiffEditorInfo {
    pub left_content: DocContent,
    pub right_content: DocContent,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_unsaved: Option<UnsavedText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_unsaved: Option<UnsavedText>,
    #[serde(default, skip_serializing_if = "DiffOrigin::is_elsewhere")]
    pub origin: DiffOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) file: Option<OpenFile>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct OpenFile {
    confirmed: bool,
    /// The caret of the new side.
    caret: usize,
    /// None for one that is not compared yet, and opens at its first difference then.
    place: Option<FilePlace>,
    /// The caret of the old side, if that one is in front.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    old_side: Option<usize>,
}

impl DiffEditorInfo {
    pub fn to_data(
        &self,
        data: MainSplitData,
        editor_tab_id: EditorTabId,
    ) -> DiffEditorData {
        let cx = data.scope;

        let diff_editor_id = DiffEditorId::next();

        let new_doc = {
            let data = data.clone();
            let common = data.common.clone();
            move |content: &DocContent, unsaved: &Option<UnsavedText>| match content
            {
                DocContent::File { path, .. } => {
                    let (doc, _) = data.get_doc(path.clone(), unsaved.clone());
                    doc
                }
                DocContent::Local | DocContent::Both { .. } => {
                    Rc::new(Doc::new_local(cx, data.editors, common.clone()))
                }
                DocContent::History(history) => Doc::of_a_commit(
                    cx,
                    history.clone(),
                    data.editors,
                    common.clone(),
                ),
                DocContent::Scratch { name, folder, .. } => {
                    data.get_scratch_doc(name, folder.as_deref(), unsaved.clone())
                }
            }
        };

        let left_doc = new_doc(&self.left_content, &self.left_unsaved);
        let right_doc = new_doc(&self.right_content, &self.right_unsaved);

        let diff_editor_data = DiffEditorData::new(
            cx,
            diff_editor_id,
            editor_tab_id,
            left_doc,
            right_doc,
            data.editors,
            data.common.clone(),
        );
        diff_editor_data.origin.set(self.origin);
        if let Some(file) = &self.file {
            diff_editor_data.go_on_from_a_session(file);
        }
        if self.left_unsaved.is_some() || self.right_unsaved.is_some() {
            diff_editor_data.confirmed.set(true);
        }

        data.diff_editors.update(|diff_editors| {
            diff_editors.insert(diff_editor_id, diff_editor_data.clone());
        });

        diff_editor_data
    }
}

#[derive(Clone)]
pub struct DiffEditorData {
    pub id: DiffEditorId,
    pub editor_tab_id: RwSignal<EditorTabId>,
    pub scope: Scope,
    pub left: EditorData,
    pub right: EditorData,
    pub confirmed: RwSignal<bool>,
    pub focus_right: RwSignal<bool>,
    changes: RwSignal<Vec<DiffLines>>,
    rows: Memo<Rc<DiffRows>>,
    starts: ChangeStarts,
    comments: CommentsShown,
    /// The texts that `changes` is of, once both have been loaded.
    shown_of: Rc<RefCell<Option<[Text; 2]>>>,
    scroll: DiffScroll,
    front: RwSignal<Front>,
    /// Whether the rows of the one column are counted, and not those of the sides.
    counts_both: RwSignal<bool>,
    /// Why there is one view of it alone.
    pub only_view: RwSignal<Option<OnlyView>>,
    unified: Rc<OnceCell<Unified>>,
    /// What it shows once its differences are known, if not the first one.
    starts_at: Rc<Cell<Option<Start>>>,
    /// The line of a side that it is to go to once it is compared.
    goes_to: Rc<Cell<Option<(Side, usize)>>>,
    /// Set till that line is in view. The first lines can be laid out before.
    is_on_its_way: Rc<Cell<bool>>,
    /// The caret of the new side, while the one of the old side is to be in front once the
    /// differences are known. One column has the new side alone before.
    old_side_waits: Rc<Cell<Option<usize>>>,
    pub origin: RwSignal<DiffOrigin>,
    /// The marks of its lines, if it is one of Review's.
    marks: RwSignal<Option<DiffMarks>>,
    /// Set till the marks of a difference that opens are known.
    to_open: RwSignal<Option<ToOpen>>,
}

/// Has a difference go to one of its changes, the first that is not reviewed if it does not say.
#[derive(Clone)]
enum ToOpen {
    /// If the caret is still there.
    From((Side, usize)),
    /// And on to another file if it has none.
    GoesOn,
    /// To the first that has one of these lines, if the person has done nothing since.
    At(Rc<ShownLines>, OneAct),
}

/// What of a difference is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Front {
    /// The two sides beside each other.
    Sides,
    /// One side, where the other has no such file, or till the other has been read.
    One(Side),
    /// One column of both.
    Both,
}

#[derive(Clone, Copy, PartialEq)]
enum Start {
    /// The one that is come to first with a step.
    Difference(Step),
    /// The caret of the new side.
    Caret,
    /// This place of the new side. The sides scroll as one before it is there, and the old one can
    /// be short.
    Place(FilePlace),
    /// Where it is by then, as it has begun beside an empty text: at this place, or at the caret
    /// without one.
    Here(Option<FilePlace>),
}

/// What an editor shows of a file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FilePlace {
    /// As [`EditorData::row_that_stays`] tells it, or the top without one.
    row: Option<(usize, f64)>,
    /// The start of the first row in view.
    first: Option<usize>,
    /// How far it is scrolled sideways.
    #[serde(default)]
    across: f64,
}

impl FilePlace {
    fn of(file: &EditorData) -> FilePlace {
        FilePlace {
            row: file.row_that_stays(),
            first: file.first_row().map(|(offset, _)| offset),
            across: file.viewport().with_untracked(|view| view.x0),
        }
    }

    /// Held within the text, which can be another than it was.
    fn within(self, text: &Rope) -> FilePlace {
        let within = |offset| offset_within(text, offset);
        FilePlace {
            row: self
                .row
                .map(|(offset, into_row)| (within(offset), into_row)),
            first: self.first.map(within),
            across: self.across,
        }
    }
}

/// A comment, by the last of its lines on each side that has some, and the rows of its box.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commented {
    pub lasts: Vec<(Side, usize)>,
    pub height: usize,
}

impl Commented {
    /// The line that the box stands under: the lowest one of the text of both, or beside each other
    /// that of the new side, if there is one.
    pub fn under(
        lasts: &[(Side, usize)],
        both: Option<&Both>,
    ) -> Option<(Side, usize)> {
        let Some(both) = both else {
            return lasts.iter().max().copied();
        };
        let lines = lasts.iter();
        let lines =
            lines.filter_map(|(side, line)| both.table.line_of(*side, *line));
        lines.max().map(|line| (Side::Right, line))
    }

    /// Those of a difference, for the text of `sides`. Without layouts: by the width alone.
    pub(super) fn of(
        cx: Scope,
        comments: &CommentsShown,
        sides: [&EditorData; 2],
    ) -> Memo<Vec<Commented>> {
        let shown = comments.shown();
        let is_one = sides[0] == sides[1];
        let config = sides[0].common.config;
        let widths = sides.map(|side| {
            let viewport = side.viewport();
            cx.create_memo(move |_| viewport.with(|viewport| viewport.width()))
        });
        let work = sides[0].common.commented;
        // Each text by itself, so that a letter in one counts the rows of no other.
        let of_text: RefCell<HashMap<(String, bool, usize), (Scope, Memo<usize>)>> =
            RefCell::default();
        cx.create_memo(move |_| {
            shown.with(|shown| {
                let mut of_text = of_text.borrow_mut();
                of_text.retain(|(id, is_open, _), (cx, _)| {
                    let mut now = shown.iter();
                    let is_there =
                        now.any(|of| of.id == *id && of.is_open == *is_open);
                    if !is_there {
                        cx.dispose();
                    }
                    is_there
                });
                let of = |of: &ShownComment| {
                    let lasts =
                        of.about().map(|(side, lines)| (side, lines.end - 1));
                    let lasts: Vec<_> = lasts.collect();
                    let side = match is_one {
                        true => Side::Right,
                        false => Commented::under(&lasts, None)
                            .map_or(Side::Right, |(side, _)| side),
                    };
                    let width = widths[side as usize];
                    let height = box_rows(of, || {
                        let key = (of.id.clone(), of.is_open, side as usize);
                        let (_, rows) = of_text.entry(key).or_insert_with(|| {
                            let (cx, id) = (cx.create_child(), of.id.clone());
                            let is_open = of.is_open;
                            let rows = cx.create_memo(move |_| {
                                let (width, config) = (width.get(), config.get());
                                let rows =
                                    |text: &str| text_rows(text, width, &config);
                                match is_open {
                                    true => work.with_text_in_box(&id, rows),
                                    false => work.with_text(&id, rows),
                                }
                            });
                            (cx, rows)
                        });
                        rows.get()
                    });
                    Commented { lasts, height }
                };
                shown.iter().map(of).collect()
            })
        })
    }
}

/// A text, and the document and the revision it is of.
#[derive(Clone)]
struct Text {
    rope: Rope,
    of: Stamp,
}

impl DiffEditorData {
    pub fn new(
        cx: Scope,
        id: DiffEditorId,
        editor_tab_id: EditorTabId,
        left_doc: Rc<Doc>,
        right_doc: Rc<Doc>,
        editors: Editors,
        common: Rc<CommonData>,
    ) -> Self {
        let cx = cx.create_child();
        let confirmed = cx.create_rw_signal(false);

        let [left, right] = [left_doc, right_doc].map(|doc| {
            editors.make_from_doc(
                cx,
                doc,
                None,
                Some((editor_tab_id, id)),
                Some(confirmed),
                common.clone(),
            )
        });

        Self::make(cx, id, editor_tab_id, [left, right], confirmed, None)
    }

    /// `of` is the diff that this one is a copy of, which goes on showing what that one shows.
    fn make(
        cx: Scope,
        id: DiffEditorId,
        editor_tab_id: EditorTabId,
        sides: [EditorData; 2],
        confirmed: RwSignal<bool>,
        of: Option<&DiffEditorData>,
    ) -> Self {
        let changes = of.map(|of| of.changes.get_untracked());
        let changes = cx.create_rw_signal(changes.unwrap_or_default());
        let shown_of = of.and_then(|of| of.shown_of.borrow().clone());
        let shown_of = Rc::new(RefCell::new(shown_of));
        let right_in_front = of.is_none_or(|of| of.focus_right.get_untracked());
        let counts_both = cx.create_rw_signal(false);
        let only_view = cx.create_rw_signal(None);
        let marks = cx.create_rw_signal(None);
        let docs = [&sides[0], &sides[1]].map(|side| side.doc_signal());
        for side in &sides {
            side.sides.set(Some(docs));
        }
        let comments = {
            let right = sides[1].clone();
            let shown_of = shown_of.clone();
            CommentsShown::new(
                cx,
                right.id(),
                right.common.commented,
                docs,
                move |side| match only_view.get() {
                    None => true,
                    Some(OnlyView::New) => side == Side::Right,
                    Some(OnlyView::Deleted) => side == Side::Left,
                    Some(OnlyView::NoText) => false,
                },
                move |side, stamp| {
                    changes.track();
                    let shown_of = shown_of.borrow();
                    shown_of
                        .as_ref()
                        .is_some_and(|texts| texts[side as usize].of == stamp)
                },
            )
        };
        if let Some(of) = of {
            comments.take_places_of(&of.comments);
        }
        for side in &sides {
            side.comments.set(Some(comments.clone()));
        }
        let commented = Commented::of(cx, &comments, [&sides[0], &sides[1]]);
        let rows = rows(
            cx,
            changes.read_only(),
            commented,
            [&sides[0], &sides[1]],
            move || !counts_both.get(),
        );
        let starts = change_starts(changes, shown_of.clone(), docs);
        if shown_of.borrow().is_some() {
            show_as_diff(&sides, changes, rows, &starts, marks);
        }
        let scroll = {
            let shown_of = shown_of.clone();
            let docs = sides.clone();
            DiffScroll::new(cx, sides.clone(), rows, comments.clone(), move || {
                shown_of.borrow().as_ref().is_none_or(|texts| {
                    texts.iter().zip(&docs).all(|(text, side)| {
                        let doc = side.doc();
                        text.of == (doc.buffer_id, doc.rev())
                    })
                })
            })
        };
        if let Some(of) = of {
            scroll.copy_place(&of.scroll);
        }
        let [left, right] = sides;
        let data = Self {
            id,
            editor_tab_id: cx.create_rw_signal(editor_tab_id),
            scope: cx,
            changes,
            rows,
            starts,
            comments,
            shown_of,
            scroll,
            front: cx.create_rw_signal(Front::Sides),
            counts_both,
            only_view,
            unified: Rc::default(),
            left,
            right,
            confirmed,
            focus_right: cx.create_rw_signal(right_in_front),
            starts_at: Rc::default(),
            goes_to: Rc::default(),
            is_on_its_way: Rc::default(),
            old_side_waits: Rc::default(),
            origin: cx.create_rw_signal(
                of.map_or_else(DiffOrigin::default, |of| of.origin.get_untracked()),
            ),
            marks,
            to_open: cx.create_rw_signal(None),
        };
        match of {
            Some(of) => data.take_front_of(of),
            None => data.set_front(data.wanted_front()),
        }
        data.listen_diff_changes();
        data.keep_hidden_lines_alike();
        data.keep_commented_shown();
        data.follow_marks();
        data.light_one_line();
        data.follow_start_at_open();
        data
    }

    /// A line with a comment is never hidden, nor those around it.
    fn keep_commented_shown(&self) {
        let (changes, shown) = (self.changes, self.comments.shown());
        self.scope.create_effect(move |_| {
            let shown = shown.with(|shown| {
                changes.with(|changes| {
                    let about = shown.iter().flat_map(ShownComment::about);
                    about.fold(changes.clone(), |changes, (side, lines)| {
                        show_lines(&changes, side == Side::Right, lines)
                    })
                })
            });
            if changes.with_untracked(|before| *before != shown) {
                changes.set(shown);
            }
        });
    }

    /// The name of the file in the review, if this is one of Review's differences, tracked.
    pub fn name_in_review(&self) -> Option<String> {
        if self.origin.get().is_elsewhere() {
            return None;
        }
        let [old, new] = [&self.left, &self.right]
            .map(|side| side.doc_signal().get().content.get());
        self.right.common.commented.name_in_review([&old, &new])
    }

    /// Has the marks of its lines be there while it is one of Review's.
    fn follow_marks(&self) {
        let cx = self.scope;
        let common = self.right.common.clone();
        let docs = [&self.left, &self.right].map(|side| side.doc_signal());
        let (changes, only_view) = (self.changes, self.only_view);
        let shown_of = self.shown_of.clone();
        let shown: ShownOf = Rc::new(move || {
            changes.track();
            let without = match only_view.get() {
                Some(OnlyView::New) => Some(Side::Left),
                Some(OnlyView::Deleted) => Some(Side::Right),
                _ => None,
            };
            let texts = shown_of.borrow().clone();
            Side::BOTH.map(|side| {
                let Text { rope, of } = texts.as_ref()?[side as usize].clone();
                (without != Some(side)).then_some((of, rope))
            })
        });
        let diff = self.clone();
        let name = cx.create_memo(move |_| {
            changes.track();
            let name = diff.name_in_review()?;
            diff.is_compared().then_some(name)
        });
        let (marks, starts) = (self.marks, self.starts.clone());
        cx.create_effect(move |before: Option<Option<Scope>>| {
            let now = name.get().and_then(|name| {
                let scope = cx.create_child();
                let of = OfDiff {
                    shown: shown.clone(),
                    changes,
                    starts: starts.clone(),
                    docs,
                    reviewing: common.reviewing,
                    work: common.commented,
                };
                let of = DiffMarks::new(scope, &common.marking, name, of)?;
                marks.set(Some(of));
                Some(scope)
            });
            if now.is_none() && marks.with_untracked(Option::is_some) {
                marks.set(None);
            }
            if let Some(before) = before.flatten() {
                dispose_after_update(before);
            }
            now
        });
    }

    /// The marks of its lines, if it is one of Review's, tracked.
    pub fn marks(&self) -> Option<DiffMarks> {
        self.marks.get()
    }

    /// The views of the two sides are about to be made, for the first time or again.
    pub fn views_are_new(&self) {
        self.scroll.views_are_new();
        if let Some(unified) = self.unified.get() {
            unified.scroll.views_are_new();
        }
    }

    /// What is shown of it, tracked.
    pub fn front(&self) -> Front {
        self.front.get()
    }

    /// The one column, while that is shown, tracked.
    pub fn unified(&self) -> Option<&Unified> {
        (self.front.get() == Front::Both)
            .then(|| self.unified.get())
            .flatten()
    }

    /// The editor that has the focus while the difference has it, tracked.
    pub fn editor_in_front(&self) -> &EditorData {
        match self.unified() {
            Some(unified) => &unified.editor,
            None if self.focus_right.get() => &self.right,
            None => &self.left,
        }
    }

    /// The editors that are there for it.
    pub fn editors(&self) -> impl Iterator<Item = &EditorData> {
        let unified = self.unified.get().map(|unified| &unified.editor);
        [&self.left, &self.right].into_iter().chain(unified)
    }

    /// Why there is one view of it alone, as far as is known.
    fn known_only_view(&self) -> Option<OnlyView> {
        let sides = [&self.left, &self.right];
        if sides.iter().any(|side| side.doc().has_no_text()) {
            return Some(OnlyView::NoText);
        }
        if !self.is_compared() {
            return None;
        }
        if self.left.doc().is_absent.get() {
            Some(OnlyView::New)
        } else if self.right.is_of_a_deleted_file()
            || self.right.doc().is_absent.get()
        {
            Some(OnlyView::Deleted)
        } else {
            None
        }
    }

    /// Where one side has a text both are there. Else it is the side that has a file, the new one
    /// first.
    fn front_without_text(&self) -> Front {
        let [old, new] = [&self.left, &self.right].map(|side| side.doc());
        let is_new_gone = self.right.is_of_a_deleted_file() || new.is_absent.get();
        match (old.has_no_text() || old.is_absent.get(), new.has_no_text()) {
            (true, true) => Front::One(Side::Right),
            (true, false) if is_new_gone => Front::One(Side::Left),
            _ => Front::Sides,
        }
    }

    /// Whether neither side has a text, tracked.
    pub fn shows_no_text(&self) -> bool {
        self.only_view.get() == Some(OnlyView::NoText)
            && self.front.get() != Front::Sides
    }

    fn view(&self) -> DiffView {
        self.right.common.diff_view.get_untracked()
    }

    fn wanted_front(&self) -> Front {
        let is_one_column = self.view() != DiffView::SideBySide;
        match self.known_only_view() {
            Some(OnlyView::New) => Front::One(Side::Right),
            Some(OnlyView::Deleted) => Front::One(Side::Left),
            Some(OnlyView::NoText) => self.front_without_text(),
            None if !is_one_column => Front::Sides,
            None if !self.is_compared() => Front::One(Side::Right),
            None => Front::Both,
        }
    }

    /// Counts the rows of what is about to come to the front, and no others.
    fn count_rows_of(&self, front: Front) {
        let is_both = front == Front::Both;
        if self.counts_both.get_untracked() != is_both {
            self.counts_both.set(is_both);
        }
    }

    fn set_front(&self, front: Front) {
        self.count_rows_of(front);
        let only_view = self.known_only_view();
        if self.only_view.get_untracked() != only_view {
            self.only_view.set(only_view);
        }
        let before = self.front.get_untracked();
        if before == front {
            return;
        }
        Effect::batch(|| {
            // Those of a view that is made anew are told once it is there.
            for editor in self.editors() {
                let width = editor.viewport().get_untracked().width();
                editor.viewport().set(Rect::new(0.0, 0.0, width, 0.0));
            }
            let alone = match front {
                Front::One(side) => Some(side),
                Front::Sides | Front::Both => None,
            };
            self.scroll.show_alone(alone);
            if let Some(side) = alone {
                self.focus_right.set(side == Side::Right);
            } else if before == Front::One(Side::Left) {
                // The deleted file is back.
                self.focus_right.set(true);
            }
            self.front.set(front);
        });
    }

    /// The one column, which has the text of the comparison that is shown.
    fn renewed_unified(&self) -> Option<&Unified> {
        let both = self.compared()?;
        self.count_rows_of(Front::Both);
        let unified = self.unified.get_or_init(|| self.new_unified());
        self.changes.with_untracked(|changes| {
            unified.show(both, None, changes);
        });
        Some(unified)
    }

    fn path(&self) -> PathBuf {
        let right = self.right.doc();
        let path = right.content.with_untracked(|now| now.path_now().cloned());
        path.unwrap_or_default()
    }

    fn new_unified(&self) -> Unified {
        let unified = Unified::new(
            self.scope,
            (self.editor_tab_id.get_untracked(), self.id),
            (&self.comments, self.starts.clone(), self.marks),
            (self.confirmed, self.counts_both),
            self.path(),
            self.right.doc().editors,
            self.right.common.clone(),
        );
        unified.follow_sides(self.scope, [self.left.clone(), self.right.clone()]);
        self.keep_unified_caret_shown(&unified);
        unified
    }

    /// Shows the same as `of`, which this one is a copy of.
    fn take_front_of(&self, of: &DiffEditorData) {
        let front = of.front.get_untracked();
        if front == Front::Both
            && let Some(before) = of.unified.get()
            && let Some(unified) = self.renewed_unified()
        {
            self.changes.with_untracked(|changes| {
                unified.show_lines(changes, before.shows_all())
            });
            unified.editor.take_caret_of(&before.editor);
            unified.scroll.copy_place(&before.scroll);
        }
        self.set_front(front);
    }

    /// Goes on in the view that is chosen, now and for each new choice, while its tab is in front.
    pub fn follow_view(&self, is_in_front: impl Fn() -> bool + 'static) {
        let diff = self.clone();
        let view = self.right.common.diff_view;
        Effect::new(move |_| {
            view.track();
            if is_in_front() {
                Effect::untrack(|| diff.change_view());
            }
        });
    }

    /// Notes which lines a person has in sight while review is on and `is_in_front`.
    pub fn follow_sight(&self, is_in_front: impl Fn() -> bool + 'static) {
        let diff = self.clone();
        Effect::new(move |_| {
            if !is_in_front() || !diff.right.common.is_reviewing() {
                return;
            }
            let Some(marks) = diff.marks.get() else {
                return;
            };
            for editor in diff.shown_editors() {
                editor.viewport().track();
                editor.track_diff_rows();
            }
            diff.right.common.config.track();
            // A line can be written anew without a row more or less.
            diff.changes.track();
            diff.scroll_in_front().track_going();
            diff.note_sight(marks);
        });
    }

    /// The first row of a change that a person has not had in sight, by its line and its row there.
    pub fn first_unseen(
        &self,
        marks: &DiffMarks,
        change: &Change,
    ) -> Option<(Side, usize, usize)> {
        let unseen = marks.with_seen(|seen| seen.first_unseen(&change.lines));
        let editor = Effect::untrack(|| self.editor_in_front().clone());
        let sides = Side::BOTH.into_iter().zip(unseen);
        let of_sides = sides.filter_map(|(side, of)| {
            let (line, row) = of?;
            let mut one = change.clone();
            one.lines = [0..0, 0..0];
            one.lines[side as usize] = line..line + 1;
            let top = editor.rows_of_change(&one)?.start + row;
            Some((top, (side, line, row)))
        });
        of_sides.min().map(|(_, of)| of)
    }

    /// Marks the whole file, or takes its marks off.
    pub fn mark_file(&self, what: Whole) {
        self.act_on_file(what, |_| {});
    }

    /// `done` hears whether it was done: not to a file without text that is another by now than the
    /// list was told.
    pub fn act_on_file(&self, what: Whole, done: impl FnOnce(bool) + 'static) {
        let remember = self.right.common.commented.to_remember();
        if let Some(marks) = self.marks.get_untracked() {
            return marks.act(all_lines(), what, move |way_back| {
                remember(way_back);
                done(true);
            });
        }
        // It has no text.
        let files = self.right.common.marking.files.get_untracked();
        let name = Effect::untrack(|| self.name_in_review());
        if let (Some(files), Some(name)) = (files, name) {
            files.act_on_files(&[name], what, move |came| {
                remember(came.way_back);
                done(came.others.is_empty());
            });
        }
    }

    /// Goes to the first change that is not reviewed, once that is known. Without one it goes on to
    /// another file.
    pub fn start_at_open(&self) {
        self.to_open.set(Some(ToOpen::GoesOn));
    }

    /// Goes to the first change that has one of `lines`, which can be of texts from before.
    pub fn start_at_lines(&self, lines: ShownLines, by: OneAct) {
        self.to_open.set(Some(ToOpen::At(Rc::new(lines), by)));
    }

    fn light_one_line(&self) {
        for (side, editor) in [(Side::Left, &self.left), (Side::Right, &self.right)]
        {
            // One that is shown alone has the keys by this too.
            let focus_right = self.focus_right;
            let is_beside = self
                .scope
                .create_memo(move |_| focus_right.get() != (side == Side::Right));
            editor.is_beside_keys.set(Some(is_beside));
        }
    }

    fn follow_start_at_open(&self) {
        let diff = self.clone();
        self.scope.create_effect(move |_| {
            let (Some(to_open), Some(marks)) =
                (diff.to_open.get(), diff.marks.get())
            else {
                return;
            };
            if !marks.is_known() {
                return;
            }
            for editor in diff.shown_editors() {
                editor.viewport().track();
            }
            diff.scroll_in_front().track_going();
            diff.show_first_open(to_open, marks);
        });
    }

    /// If the view is still on its way to a place, or not on screen, it is shown after that.
    fn show_first_open(&self, to_open: ToOpen, marks: DiffMarks) {
        let diff = self.clone();
        let editor = Effect::untrack(|| self.editor_in_front().clone());
        let show = move || {
            let scroll = diff.scroll_in_front();
            let is_there =
                !scroll.is_going_to_a_place() && !scroll.view().is_empty();
            if !is_there || diff.to_open.get_untracked().is_none() {
                return;
            }
            diff.to_open.set(None);
            let (changes, reviewed) =
                Effect::untrack(|| (marks.changes(), marks.reviewed()));
            let open = reviewed.iter().position(|of| *of != Reviewed::All);
            match (open, to_open) {
                (Some(n), ToOpen::GoesOn) => diff.show_change(&changes.all()[n]),
                (Some(n), ToOpen::From(caret))
                    if n > 0 && caret == diff.line_of_caret() =>
                {
                    diff.show_change(&changes.all()[n]);
                }
                // It has no changed line, and is marked as a whole.
                (None, ToOpen::GoesOn) if changes.all().is_empty() => {}
                (None, ToOpen::GoesOn) => {
                    let name = marks.name().to_string();
                    let commands = diff.right.common.internal_command;
                    commands.send(InternalCommand::LeaveReviewedFile { name });
                }
                (_, ToOpen::At(lines, act)) if act.is_last() => {
                    let texts = [&diff.left, &diff.right].map(|side| {
                        let doc = side.doc();
                        doc.buffer.with_untracked(|buffer| buffer.text().clone())
                    });
                    let lines = lines_now(&lines, texts.each_ref());
                    let has_one = |change: &&Change| {
                        let mut sides = change.lines.iter().zip(&lines);
                        sides.any(|(of, lines)| {
                            of.clone().any(|line| lines.contains(line))
                        })
                    };
                    if let Some(change) = changes.all().iter().find(has_one) {
                        diff.show_change(change);
                    }
                }
                _ => {}
            }
        };
        after_layout(&editor, show);
    }

    /// Whether it is told which of its changes are reviewed, or that it has none to tell of,
    /// tracked.
    pub fn is_told(&self) -> bool {
        self.changes.track();
        let sides = [&self.left, &self.right].map(|side| side.doc_signal().get());
        let has_no_text = sides.iter().any(|doc| {
            doc.content.track();
            doc.has_no_text()
        });
        let marks = self.marks.get();
        self.name_in_review().is_none()
            || has_no_text
            || self.is_compared() && marks.is_some_and(|marks| marks.is_known())
    }

    /// Whether it is told and has no changed line, untracked.
    pub fn is_without_lines(&self) -> bool {
        Effect::untrack(|| {
            let marks = self.marks.get();
            let has_lines = marks.is_some_and(|marks| !marks.reviewed().is_empty());
            self.is_told() && !has_lines
        })
    }

    /// Runs `f` once it is told and shown, with what is in view noted. False if that is still to
    /// come, tracked.
    pub fn once_shown(&self, f: impl FnOnce() + 'static) -> bool {
        if !self.is_told() {
            return false;
        }
        if self.marks.get().is_none() {
            // Nothing of it is laid out that it could wait for.
            f();
            return true;
        }
        for editor in self.shown_editors() {
            editor.viewport().track();
        }
        let scroll = self.scroll_in_front();
        scroll.track_going();
        let is_there = self.to_open.get().is_none()
            && !scroll.is_going_to_a_place()
            && !Effect::untrack(|| scroll.view()).is_empty();
        is_there && after_layout(&self.editor_in_front().clone(), f)
    }

    /// The editors that are shown, tracked.
    fn shown_editors(&self) -> Vec<&EditorData> {
        match self.front() {
            Front::Sides => vec![&self.left, &self.right],
            Front::One(Side::Left) => vec![&self.left],
            Front::One(Side::Right) => vec![&self.right],
            Front::Both => self.unified().map(|of| &of.editor).into_iter().collect(),
        }
    }

    /// The scroll of what is shown, untracked.
    fn scroll_in_front(&self) -> DiffScroll {
        let unified = Effect::untrack(|| self.unified().cloned());
        unified.map_or_else(|| self.scroll.clone(), |unified| unified.scroll)
    }

    /// Whether the line that it opened for is not in view yet.
    fn is_to_arrive(&self) -> bool {
        if self.is_on_its_way.get() {
            self.is_on_its_way.set(!self.has_caret_in_view());
        }
        self.is_on_its_way.get()
    }

    fn has_caret_in_view(&self) -> bool {
        let editor = Effect::untrack(|| self.editor_in_front().clone());
        let view = editor.viewport().get_untracked();
        let is_in_view = |top: f64| view.y0 <= top && top < view.y1;
        editor.top_of_caret().is_some_and(is_in_view)
    }

    /// Notes the changed lines in view, unless the view is on its way to a place. One that is alike on
    /// both sides can be removed later, and nobody has seen that then.
    fn note_sight(&self, marks: DiffMarks) {
        let editor = Effect::untrack(|| self.editor_in_front().clone());
        let diff = self.clone();
        after_layout(&editor, move || {
            let scroll = diff.scroll_in_front();
            if scroll.is_going_to_a_place() || diff.is_to_arrive() {
                return;
            }
            // A caret that is moved again and again is in view all the way.
            if scroll.is_going_to_a_caret() && !diff.has_caret_in_view() {
                return;
            }
            let changes = Effect::untrack(|| marks.changes());
            for editor in Effect::untrack(|| diff.shown_editors()) {
                let Some((rows, side)) = editor.diff_rows() else {
                    continue;
                };
                let rows = rows.get_untracked();
                let height = editor.line_height();
                let view = editor.viewport().get_untracked();
                // The view can be off a row's top by what the scroll view rounds.
                let first = ((view.y0 - 1.0) / height).ceil().max(0.0) as usize;
                let end = ((view.y1 + 1.0) / height).floor().max(0.0) as usize;
                marks.with_seen(|seen| {
                    for row in first..end {
                        let Place::Line { line, index } = rows.at(side, row) else {
                            continue;
                        };
                        let of_line = rows.rows_or_bar(side, line);
                        if let Some(of_line) = of_line
                            && let Some((side, line)) = editor.line_on_a_side(line)
                            && !changes.at(side, line, false).is_empty()
                        {
                            seen.see(side, line, index, of_line.len());
                        }
                    }
                });
            }
        });
    }

    /// The rows of a change in the editor in front.
    fn rows_of_change(&self, change: &Change) -> Option<Range<usize>> {
        let editor = Effect::untrack(|| self.editor_in_front().clone());
        editor.rows_of_change(change)
    }

    /// Puts the caret on the first line of a change, beside each other that of the side it is on if
    /// there is one, and shows the change: the whole of it if it fits.
    pub fn show_change(&self, change: &Change) {
        let now = match Effect::untrack(|| self.front()) {
            Front::Sides => self.line_of_caret().0,
            _ => Side::Left,
        };
        let has_lines = |side: Side| !change.lines[side as usize].is_empty();
        let side = if has_lines(now) { now } else { now.other() };
        let line = change.lines[side as usize].start;
        let Some((editor, line)) = self.editor_of_line(side, line) else {
            return;
        };
        if let Some(rows) = self.rows_of_change(change) {
            let lines = (line, line);
            editor.show_difference(&Difference { lines, rows });
        }
    }

    /// Puts the caret on a row of a line, and that near the top.
    pub fn show_row(&self, side: Side, line: usize, row: usize) {
        /// What stays in view of what was there.
        const STAYS: usize = 2;

        let Some((editor, line)) = self.editor_of_line(side, line) else {
            return;
        };
        let Some((rows, side)) = editor.diff_rows() else {
            return;
        };
        let rows = rows.get_untracked();
        let Some(of_line) = rows.rows_or_bar(side, line) else {
            return;
        };
        editor.put_caret_on_row(line, row);
        let top = (of_line.start + row).saturating_sub(STAYS);
        let view = editor.viewport().get_untracked();
        let top = Vec2::new(view.x0, top as f64 * editor.line_height());
        editor.scroll_to().set(Some(top));
    }

    /// The editor that shows a line of a side, which has the focus then, and the line there.
    fn editor_of_line(
        &self,
        side: Side,
        line: usize,
    ) -> Option<(EditorData, usize)> {
        let front = Effect::untrack(|| self.front());
        if front == Front::Sides {
            self.focus_right.set(side == Side::Right);
        }
        let editor = Effect::untrack(|| self.editor_in_front().clone());
        let line = match editor.doc().both() {
            Some(both) => both.table.line_of(side, line)?,
            None => line,
        };
        Some((editor, line))
    }

    fn keep_hidden_lines_alike(&self) {
        // What is shown of hidden lines is the same in each view that hides any.
        let diff = self.clone();
        self.scope.create_effect(move |_| {
            diff.changes.with(|changes| {
                let unified = Effect::untrack(|| diff.unified());
                if let Some(unified) = unified {
                    unified.show_lines(changes, unified.shows_all());
                }
            });
        });
    }

    /// Goes to the view that is chosen, with the caret on its line at the same height.
    fn change_view(&self) {
        let front = self.wanted_front();
        let shows_all = self.view() == DiffView::FullFile;
        let is_there = match self.unified() {
            Some(unified) => {
                front == Front::Both && unified.shows_all() == shows_all
            }
            None => self.front.get_untracked() == front,
        };
        if is_there {
            return;
        }
        self.right.common.commented.close();
        let from = self.editor_in_front().clone();
        let row = self.row_that_stays(shows_all);
        let across = self.across();
        let caret = self.caret_on_a_side();
        self.count_rows_of(front);
        Effect::batch(|| {
            let (side, line, _) = caret;
            if !shows_all && self.rows.with_untracked(|rows| rows.hides(side, line))
            {
                self.changes.update(|changes| {
                    *changes = show_line(changes, side == Side::Right, line);
                });
            }
            if front == Front::Both {
                let unified = match self.unified() {
                    Some(unified) => unified,
                    None => {
                        let Some(unified) = self.renewed_unified() else {
                            return;
                        };
                        self.put_caret(&from, caret);
                        unified
                    }
                };
                self.changes.with_untracked(|changes| {
                    unified.show_lines(changes, shows_all);
                });
                let row = row.and_then(|row| self.row_of_both(row));
                unified.scroll.open_at_row(row, across);
            } else {
                self.put_caret(&from, caret);
                self.scroll.open_at_row(row, across);
            }
            self.set_front(front);
            self.go_on_in_front(&from);
        });
    }

    /// Has the keys go on in front as they did in `from`, and nothing wait in the other editors.
    fn go_on_in_front(&self, from: &EditorData) {
        let front = self.editor_in_front();
        if front != from {
            front.take_keys_of(from);
        }
        for editor in self.editors().filter(|editor| *editor != front) {
            editor.wait_for_nothing();
        }
    }

    /// The side that the caret is on and its line there, untracked.
    pub fn line_of_caret(&self) -> (Side, usize) {
        let (side, line, _) = Effect::untrack(|| self.caret_on_a_side());
        (side, line)
    }

    /// The caret's place, by a line of one of the sides.
    fn caret_on_a_side(&self) -> (Side, usize, usize) {
        let editor = self.editor_in_front();
        let offset = editor.cursor().with_untracked(Cursor::offset);
        let (line, col) = editor.editor.offset_to_line_col(offset);
        match self.unified().and_then(Unified::both) {
            Some(both) => {
                let place = both.table.place(line);
                let (side, line) = place.unwrap_or((Side::Right, 0));
                (side, line, col)
            }
            None => (Side::right(self.focus_right.get_untracked()), line, col),
        }
    }

    /// Puts the caret of a view that comes to the front on a line of a side, with the mode that it
    /// has in `from`.
    fn put_caret(&self, from: &EditorData, (side, line, col): (Side, usize, usize)) {
        let affinity = from.cursor().with_untracked(Cursor::affinity);
        let put = |editor: &EditorData, line: usize| {
            let offset = editor.editor.offset_of_line_col(line, col);
            let last = editor.editor.rope_text().offset_line_end(offset, false);
            let is_insert =
                !from.is_modal() || from.cursor().with_untracked(Cursor::is_insert);
            let mode = match is_insert {
                true => CursorMode::Insert(Selection::caret(offset, affinity)),
                false => CursorMode::Normal {
                    offset: offset.min(last),
                    affinity,
                },
            };
            editor.move_caret_along(Cursor::new(mode, None, None));
        };
        if self.view() != DiffView::SideBySide
            && let Some(unified) = self.unified.get()
            && let Some(both) = unified.both()
        {
            return put(
                &unified.editor,
                both.table.line_of(side, line).unwrap_or(0),
            );
        }
        let sides = [&self.left, &self.right];
        put(sides[side as usize], line);
        self.focus_right.set(side == Side::Right);
        let rows = self.rows.get_untracked();
        let other = sides[side.other() as usize];
        if let Some(offset) = beside_caret(&rows, side, sides[side as usize], other)
        {
            put(other, other.editor.line_of_offset(offset));
        }
    }

    /// The row that a change of the view leaves at its height, by a line of a side: the caret's if
    /// it is in view, and the first one else. That can be of hidden lines, but not `for_all_lines`.
    fn row_that_stays(&self, for_all_lines: bool) -> Option<Row> {
        let both = self.unified().and_then(Unified::both);
        let on_a_side = |row: Row| match &both {
            Some(both) => {
                let (side, line) = both.table.place(row.line)?;
                Some(Row { side, line, ..row })
            }
            None => Some(row),
        };
        let editor = self.editor_in_front();
        let side = Side::right(self.focus_right.get_untracked());
        let row_at = |(offset, into_row)| {
            let (line, col) = editor.editor.offset_to_line_col(offset);
            Row {
                side,
                line,
                within: RowOfLine::With(col),
                into_row,
            }
        };
        if editor.kind.with_untracked(EditorViewKind::is_normal) {
            return editor.row_that_stays().map(row_at);
        }
        let scroll = match self.unified() {
            Some(unified) => &unified.scroll,
            None => &self.scroll,
        };
        let (caret, affinity) = editor
            .cursor()
            .with_untracked(|cursor| (cursor.offset(), cursor.affinity()));
        let caret = editor.row_in_view(caret, affinity, scroll.view());
        let first = || match for_all_lines {
            true => scroll.first_line_in_view(),
            false => scroll.first_row(),
        };
        on_a_side(caret.map(row_at).or_else(first)?)
    }

    /// How far what is shown is scrolled sideways.
    fn across(&self) -> f64 {
        match self.unified() {
            Some(unified) => unified.scroll.across(),
            None => self.scroll.across(),
        }
    }

    /// A row of a side as it is in the one column.
    fn row_of_both(&self, row: Row) -> Option<Row> {
        let both = self.unified.get()?.both()?;
        let line = both.table.line_of(row.side, row.line)?;
        let side = Side::Right;
        Some(Row { side, line, ..row })
    }

    /// Has the new side go on with the caret of the one column, if that is shown.
    fn take_caret_of_both(&self) {
        if self.unified().is_none() {
            return;
        }
        let offset = self.caret_in_the_file();
        let mut cursor = self.editor_in_front().cursor().get_untracked();
        cursor.set_offset(offset, cursor.affinity(), false, false);
        self.right.move_caret_along(cursor);
        self.focus_right.set(true);
    }

    /// Shows the line of the one column's caret if it has gone to a hidden one.
    fn keep_unified_caret_shown(&self, unified: &Unified) {
        let changes = self.changes;
        let Unified {
            editor,
            rows,
            scroll,
            ..
        } = unified.clone();
        self.scope.create_effect(move |_| {
            let cursor = editor.cursor().get();
            rows.track();
            let Some(both) = editor.doc().both() else {
                return;
            };
            for offset in carets(&cursor) {
                let line = editor.editor.line_of_offset(offset);
                if rows.with_untracked(|rows| rows.hides(Side::Right, line))
                    && let Some((side, line)) = both.table.place(line)
                {
                    scroll.leaves_view.set(true);
                    changes.update(|changes| {
                        *changes = show_line(changes, side == Side::Right, line);
                    });
                }
            }
        });
    }

    /// Goes to the difference that one comes to first with `step`, now or once they are known.
    pub fn start_at(&self, step: Step) {
        if self.is_compared() {
            let editor = Effect::untrack(|| self.editor_in_front().clone());
            go_to_first_once_laid_out(editor, step);
        } else {
            self.starts_at.set(Some(Start::Difference(step)));
        }
    }

    /// Goes to a place of the new side, now and once the differences are known.
    pub fn go_to_location(&self, location: EditorLocation) {
        if !self.is_compared() {
            self.starts_at.set(Some(Start::Caret));
        }
        match Effect::untrack(|| self.front()) {
            Front::Sides => self.focus_right.set(true),
            Front::One(_) | Front::Both => {}
        }
        let editor = Effect::untrack(|| self.editor_in_front().clone());
        editor.go_to_location(location, None);
    }

    /// Goes to a line of a side, now or once the differences are known.
    pub fn go_to_line(&self, side: Side, line: usize) {
        if !self.is_compared() {
            self.starts_at.set(Some(Start::Caret));
            self.goes_to.set(Some((side, line)));
            return;
        }
        let front = Effect::untrack(|| self.front());
        if front == Front::Sides {
            self.focus_right.set(side == Side::Right);
        }
        let editor = Effect::untrack(|| self.editor_in_front().clone());
        let both = self.unified().and_then(Unified::both);
        let line = match both.filter(|_| front == Front::Both) {
            Some(both) => both.table.line_of(side, line).unwrap_or(0),
            None => line,
        };
        editor.go_to_shown_line(line);
    }

    /// Shows what `file`, an editor of the new side's text, has shown till now.
    pub fn go_on_from(&self, file: &EditorData) {
        self.confirmed.set(file.confirmed.get_untracked());
        self.right.take_caret_of(file);
        self.right.take_first_line_of(file);
        let start = match self.right.first_line.is_to_show_caret() {
            true if is_at_the_start(file) => None,
            true => Some(Start::Caret),
            false => Some(Start::Place(FilePlace::of(file))),
        };
        self.starts_at.set(start);
    }

    /// Goes on with the comments of `file`, and with the open one if that is there.
    pub fn take_comment_of(&self, file: &EditorData) {
        let Some(comments) = file.comments.get_untracked() else {
            return;
        };
        self.comments.take_places_of(&comments);
        self.comments.take_open_of(&comments, self.id_in_front());
    }

    /// Has an open comment of this difference go on in the editor in front. False for another's.
    pub fn go_on_with(&self, open: &OpenComment) -> bool {
        let is_of_this = self.comments.has_open(open);
        if is_of_this {
            self.comments
                .take_open_of(&self.comments, self.id_in_front());
        }
        is_of_this
    }

    fn id_in_front(&self) -> EditorId {
        Effect::untrack(|| self.editor_in_front().id())
    }

    /// Whether an editor of it is shown, untracked.
    pub fn shows(&self, editor: EditorId) -> bool {
        Effect::untrack(|| match self.front() {
            Front::Sides => {
                [&self.left, &self.right].iter().any(|of| of.id() == editor)
            }
            Front::One(Side::Left) => self.left.id() == editor,
            Front::One(Side::Right) => self.right.id() == editor,
            Front::Both => self.unified().is_some_and(|of| of.editor.id() == editor),
        })
    }

    fn go_on_from_a_session(&self, file: &OpenFile) {
        self.confirmed.set(file.confirmed);
        let Some(place) = file.place else {
            return;
        };
        self.starts_at.set(Some(Start::Place(place)));
        self.focus_right.set(file.old_side.is_none());
        let carets = [(&self.left, file.old_side), (&self.right, Some(file.caret))];
        for (side, caret) in carets {
            let Some(caret) = caret else {
                continue;
            };
            let editor = side.clone();
            side.doc().when_loaded(side.scope, move || {
                editor.go_to_position(EditorPosition::Offset(caret), None, None);
            });
        }
        if file.old_side.is_some() {
            let right = self.right.clone();
            let waits = self.old_side_waits.clone();
            self.right.doc().when_loaded(self.right.scope, move || {
                waits.set(Some(right.cursor().with_untracked(Cursor::offset)));
            });
        }
    }

    /// Whether the caret of the old side is to be the one in front once that side is shown.
    fn waits_for_old_side(&self) -> bool {
        let caret = self.right.cursor().with_untracked(Cursor::offset);
        self.old_side_waits.get() == Some(caret)
    }

    /// Has `file`, a new editor of the new side's text, show what is shown here.
    pub fn go_on_as(&self, file: &EditorData) {
        file.confirmed.set(self.confirmed.get_untracked());
        let across = match self.starts_at.get() {
            Some(Start::Place(place)) if self.is_to_be_compared() => place.across,
            _ => Effect::untrack(|| self.across()),
        };
        let front = Effect::untrack(|| self.editor_in_front().clone());
        Effect::untrack(|| self.take_caret_of_both());
        if !self.focus_right.get_untracked() {
            self.go_to_other_side();
        }
        file.take_caret_of(&self.right);
        file.take_keys_of(&front);
        file.first_line.begin_across(across);
        let caret = self.caret_in_the_file();
        // What it was to show is not there before it is compared.
        let start = self.start().filter(|_| self.is_to_be_compared());
        match start {
            Some(Start::Place(place)) => file.begin_with(place.row),
            Some(Start::Caret) => file.first_line.caret_is_to_be_shown(true),
            _ if self.right.kind.with_untracked(EditorViewKind::is_normal) => {
                file.take_first_line_of(&self.right)
            }
            _ => file.begin_with(self.file_place(caret).row),
        }
    }

    /// What it is to show first once it is compared.
    fn start(&self) -> Option<Start> {
        match self.starts_at.get() {
            // Nobody has seen it, and its rows are not known.
            Some(Start::Here(place)) if self.scroll.view().is_empty() => {
                Some(place.map_or(Start::Caret, Start::Place))
            }
            Some(Start::Here(_)) => {
                let caret = self.right.cursor().with_untracked(Cursor::offset);
                Some(Start::Place(self.file_place(caret)))
            }
            start => start,
        }
    }

    /// The caret of the new side, or the place there beside the one of the old side.
    fn caret_in_the_file(&self) -> usize {
        if let Some(both) = self.unified().and_then(Unified::both) {
            let (side, line, col) = self.caret_on_a_side();
            let line = both.line_in_the_file(side, line);
            return self.right.editor.offset_of_line_col(line, col);
        }
        let own = self.right.cursor().with_untracked(Cursor::offset);
        if self.focus_right.get_untracked() || !self.is_compared() {
            return own;
        }
        let rows = self.rows.get_untracked();
        beside_caret(&rows, Side::Left, &self.left, &self.right).unwrap_or(own)
    }

    /// What is shown of the new side with the caret there. Its rows are to be known.
    fn file_place(&self, caret: usize) -> FilePlace {
        let place_of = |row: Row| self.right.place_of_row(row);
        if let Some(unified) = self.unified()
            && let Some(both) = unified.both()
        {
            let of_the_file = |row: Row| {
                let line = both.line_in_the_file(row.side, row.line);
                place_of(Row { line, ..row })
            };
            let first = unified.scroll.first_line_in_view().and_then(|row| {
                let (side, line) = both.table.place(row.line)?;
                Some(of_the_file(Row { side, line, ..row }))
            });
            return FilePlace {
                row: self.row_that_stays(true).map(of_the_file),
                first: first.map(|(offset, _)| offset),
                across: unified.scroll.across(),
            };
        }
        if self.right.kind.with_untracked(EditorViewKind::is_normal) {
            return FilePlace::of(&self.right);
        }
        let first = self.scroll.first_row_of_the_file().map(place_of);
        let own = self
            .right
            .cursor()
            .with_untracked(|c| (c.offset(), c.affinity()));
        let affinity = match own {
            (offset, affinity) if offset == caret => affinity,
            _ => CursorAffinity::Backward,
        };
        let view = self.scroll.view();
        FilePlace {
            row: self.right.row_in_view(caret, affinity, view).or(first),
            first: first.map(|(offset, _)| offset),
            across: self.scroll.across(),
        }
    }

    /// Shows other texts in its tab.
    pub fn update_docs(&self, docs: [Rc<Doc>; 2], modal: bool) {
        self.starts_at.set(None);
        self.is_on_its_way.set(false);
        self.old_side_waits.set(None);
        self.scroll.texts_are_new();
        if let Some(unified) = self.unified.get() {
            unified.clear();
            unified.scroll.texts_are_new();
        }
        let sides = [&self.left, &self.right];
        // The rows are of the texts before, and must not be taken for those of the new ones.
        for side in sides {
            side.kind.set(EditorViewKind::Normal);
        }
        for (side, doc) in sides.into_iter().zip(docs) {
            side.quit_on_screen_find();
            side.cursor().set(Cursor::origin(modal));
            side.update_doc(doc);
        }
        if let Some(unified) = self.unified.get() {
            unified.set_path(self.path());
        }
        // Nothing asks for the lines of an editor that is not on screen, nor for the marks that are
        // about to go, which go on hanging on the signals of the documents before. Those can be closed next.
        let unified = self.unified.get().map(|unified| &unified.editor);
        for editor in sides.into_iter().chain(unified) {
            editor.screen_lines().with_untracked(|_| {});
        }
        if let Some(marks) = self.marks.get_untracked() {
            Effect::untrack(|| marks.changes());
        }
    }

    pub fn save_doc_position(&self) {
        let across = Effect::untrack(|| self.across());
        Effect::untrack(|| self.take_caret_of_both());
        let is_known = !self.right.kind.with_untracked(EditorViewKind::is_normal);
        if self.origin.get_untracked() == DiffOrigin::File && is_known {
            // The file can open as itself next.
            let caret = self.right.cursor().with_untracked(Cursor::offset);
            let row = self.file_place(caret).row;
            let y = row.map_or(0.0, |(offset, into_row)| {
                let line = self.right.editor.line_of_offset(offset);
                line as f64 * self.right.line_height() + into_row
            });
            self.right
                .save_doc_position_at(Vec2::new(across, y.max(0.0)));
        } else {
            self.right.save_doc_position();
        }
    }

    /// Whether its differences are still to come. They never do for a text that cannot be read.
    pub fn is_to_be_compared(&self) -> bool {
        let sides = [&self.left, &self.right];
        !self.is_compared() && !sides.iter().any(|side| side.doc().has_no_text())
    }

    /// Whether its differences are those of its two files. Before one of them has been read the
    /// other stands beside an empty text.
    fn is_compared(&self) -> bool {
        let sides = [&self.left, &self.right];
        self.shown_of.borrow().as_ref().is_some_and(|texts| {
            texts
                .iter()
                .zip(sides)
                .all(|(text, side)| text.of.0 == side.doc().buffer_id)
        })
    }

    /// Has the caret on the other side, beside the line it is in. Not where that side has no line.
    pub fn go_to_other_side(&self) {
        if self.front.get_untracked() != Front::Sides {
            return;
        }
        let is_right = self.focus_right.get_untracked();
        let side = Side::right(is_right);
        let from = if is_right { &self.right } else { &self.left };
        let to = if is_right { &self.left } else { &self.right };
        if from.kind.with_untracked(EditorViewKind::is_normal) {
            return;
        }
        let rows = self.rows.get_untracked();
        let Some(offset) = beside_caret(&rows, side, from, to) else {
            return;
        };
        let last = to.editor.rope_text().offset_line_end(offset, false);
        self.focus_right.set(!is_right);
        to.cursor().update(|cursor| {
            let offset = if cursor.is_insert() {
                offset
            } else {
                offset.min(last)
            };
            cursor.set_offset(offset, CursorAffinity::Backward, false, false)
        });
        to.end_visual_mode();
    }

    pub fn diff_editor_info(&self) -> DiffEditorInfo {
        DiffEditorInfo {
            left_content: self.left.doc().content.get_untracked(),
            right_content: self.right.doc().content.get_untracked(),
            left_unsaved: self.left.doc().unsaved_text(),
            right_unsaved: self.right.doc().unsaved_text(),
            origin: self.origin.get_untracked(),
            file: Some(self.open_file()),
        }
    }

    fn open_file(&self) -> OpenFile {
        let caret = self.caret_in_the_file();
        let old_side = match self.caret_on_a_side() {
            (Side::Left, line, col) => {
                Some(self.left.editor.offset_of_line_col(line, col))
            }
            _ => self
                .waits_for_old_side()
                .then(|| self.left.cursor().with_untracked(Cursor::offset)),
        };
        OpenFile {
            confirmed: self.confirmed.get_untracked(),
            caret,
            place: match self.start() {
                Some(Start::Place(place)) => Some(place),
                Some(Start::Difference(_)) => None,
                None if self.is_to_be_compared() => None,
                _ => Some(self.file_place(caret)),
            },
            old_side,
        }
    }

    pub fn copy(
        &self,
        cx: Scope,
        editor_tab_id: EditorTabId,
        diff_editor_id: EditorId,
        editors: Editors,
    ) -> Self {
        let cx = cx.create_child();
        let confirmed = cx.create_rw_signal(true);

        let sides = [&self.left, &self.right].map(|editor_data| {
            editors
                .make_copy(
                    editor_data.id(),
                    cx,
                    None,
                    Some((editor_tab_id, diff_editor_id)),
                    Some(confirmed),
                )
                .unwrap()
        });

        Self::make(
            cx,
            diff_editor_id,
            editor_tab_id,
            sides,
            confirmed,
            Some(self),
        )
    }

    fn listen_diff_changes(&self) {
        let cx = self.scope;
        let diff = self.clone();
        let shown = self.changes;
        let rows = self.rows;
        let sides = [self.left.clone(), self.right.clone()];

        let revs = sides.clone().map(|side| {
            cx.create_memo(move |_| {
                let doc = side.doc_signal().get();
                (
                    doc.content.get(),
                    doc.loaded.get(),
                    doc.buffer.with(|b| b.rev()),
                )
            })
        });

        let shown_of = self.shown_of.clone();
        let starts_at = self.starts_at.clone();
        let latest = Rc::new(Cell::new(0_u64));
        let scroll = self.scroll.clone();
        self.keep_caret_shown(shown_of.clone(), scroll.leaves_view.clone());

        cx.create_effect(move |_| {
            revs.iter().for_each(|rev| rev.track());
            let docs = sides.each_ref().map(|side| side.doc());
            if docs.iter().any(|doc| doc.has_no_text()) {
                latest.set(latest.get() + 1);
                shown_of.replace(None);
                scroll.stop();
                Effect::batch(|| {
                    shown.set(Vec::new());
                    for side in &sides {
                        side.kind.set(EditorViewKind::Normal);
                    }
                    diff.set_front(diff.front_without_text());
                });
                return;
            }
            let both_loaded = docs.iter().all(|doc| doc.loaded());
            let [
                (left, left_rev, left_atomic),
                (right, right_rev, right_atomic),
            ] = docs.map(|doc| {
                doc.buffer.with_untracked(|buffer| {
                    (buffer.text().clone(), buffer.rev(), buffer.atomic_rev())
                })
            });
            let texts = [(left, left_rev), (right, right_rev)];
            let texts = [0, 1].map(|i| Text {
                rope: texts[i].0.clone(),
                of: (sides[i].doc().buffer_id, texts[i].1),
            });

            latest.set(latest.get() + 1);
            let request = latest.get();
            // Other documents than before are a diff that opens, and not an edit.
            let same_docs =
                |shown: &[Text; 2]| (0..2).all(|i| shown[i].of.0 == texts[i].of.0);
            let before = shown_of.borrow().clone().filter(same_docs);
            if before.is_none() {
                diff.set_front(diff.wanted_front());
            }

            let send = {
                let (left_atomic, right_atomic) =
                    (left_atomic.clone(), right_atomic.clone());
                let latest = latest.clone();
                let shown_of = shown_of.clone();
                let starts_at = starts_at.clone();
                let scroll = scroll.clone();
                let sides = sides.clone();
                let texts = texts.clone();
                let right_text = texts[1].rope.clone();
                let diff = diff.clone();
                cx.create_sender(
                    move |new: Option<(Vec<DiffLines>, Option<[Moved; 2]>)>| {
                        let Some((mut changes, lines_moved)) = new else {
                            return;
                        };
                        if latest.get() != request
                            || left_atomic.load(atomic::Ordering::Acquire)
                                != left_rev
                            || right_atomic.load(atomic::Ordering::Acquire)
                                != right_rev
                        {
                            return;
                        }

                        let is_first = lines_moved.is_none();
                        let edits = lines_moved.clone();
                        let moved = lines_moved.clone().unwrap_or_default();
                        let opens = both_loaded && is_first;
                        if let Some(lines_moved) = lines_moved {
                            changes = shown.with_untracked(|old| {
                                hide_what_was_hidden(old, &lines_moved, &changes)
                            });
                            let moves = |moved: Moved| -> Moves {
                                let moved = Some(moved?);
                                Some(Rc::new(move |line| moved_line(&moved, line)))
                            };
                            scroll.moved.replace(lines_moved.map(moves));
                        }
                        if both_loaded {
                            shown_of.replace(Some(texts));
                        }
                        // Beside an empty text, till the old one is there, the file is at its
                        // place too, and a person can go on from there.
                        let start = match diff.start() {
                            at @ Some(Start::Caret | Start::Place(_))
                                if is_first =>
                            {
                                at
                            }
                            at if opens => at,
                            _ => None,
                        };
                        let start = match start {
                            Some(Start::Place(place)) => {
                                Some(Start::Place(place.within(&right_text)))
                            }
                            start => start,
                        };
                        if opens {
                            starts_at.set(None);
                            if diff.wanted_front() == Front::Both
                                && diff.waits_for_old_side()
                            {
                                diff.focus_right.set(false);
                            }
                            diff.old_side_waits.set(None);
                        } else if start.is_some() && sides[1].doc().loaded() {
                            let place = match start {
                                Some(Start::Place(place)) => Some(place),
                                _ => None,
                            };
                            starts_at.set(Some(Start::Here(place)));
                        }
                        if opens && !matches!(start, Some(Start::Place(_))) {
                            scroll.leaves_view.set(true);
                        }
                        let opens_at_difference = opens
                            && matches!(
                                start,
                                None | Some(Start::Difference(Step::Next))
                            )
                            && sides.iter().all(is_at_the_start);
                        let [left, right] = &sides;
                        // Hidden lines that are shown later, for a caret in them, take the view
                        // from where it opens.
                        let keeps_caret =
                            matches!(start, Some(Start::Caret | Start::Place(_)));
                        let first = match start {
                            Some(Start::Place(place)) => place.first,
                            _ => None,
                        };
                        let caret = keeps_caret
                            .then(|| right.cursor().with_untracked(Cursor::offset));
                        // The bar takes the row of the last line that it hides.
                        let first = first.map(|at| (at, 1));
                        for (offset, below) in
                            first.into_iter().chain(caret.map(|at| (at, 0)))
                        {
                            let line = right.editor.line_of_offset(offset);
                            let mut lines = line..=line + below;
                            if lines.all(|line| {
                                super::diff_lines::is_hidden(&changes, true, line)
                            }) {
                                changes = show_line(&changes, true, line);
                            }
                        }
                        diff.count_rows_of(diff.wanted_front());
                        Effect::batch(|| {
                            if let Some(moved) = &edits {
                                diff.comments.move_along(moved);
                            }
                            shown.set(changes);
                            show_as_diff(
                                &sides,
                                shown,
                                rows,
                                &diff.starts,
                                diff.marks,
                            );
                            if keeps_caret {
                                let rows = rows.get_untracked();
                                let beside =
                                    beside_caret(&rows, Side::Right, right, left)
                                        .filter(|_| {
                                            diff.focus_right.get_untracked()
                                        });
                                if let Some(offset) = beside {
                                    let mut cursor = left.cursor().get_untracked();
                                    let affinity = CursorAffinity::Backward;
                                    cursor
                                        .set_offset(offset, affinity, false, false);
                                    left.move_caret_along(cursor);
                                }
                            } else if let Some(Start::Difference(step)) = start
                                && !opens_at_difference
                            {
                                for editor in &sides {
                                    put_caret_on_difference(editor, step);
                                }
                            } else if opens_at_difference || opens && start.is_none()
                            {
                                let rows = rows.get_untracked();
                                let shows_caret = !opens_at_difference;
                                for (editor, side) in sides.iter().zip(Side::BOTH) {
                                    go_to_first_change(
                                        editor,
                                        &rows,
                                        side,
                                        shows_caret,
                                    );
                                }
                            }
                            if !opens
                                && let Some(unified) = diff.unified()
                                && let Some(both) = diff.compared()
                            {
                                shown.with_untracked(|changes| {
                                    unified.show(both, Some(moved), changes);
                                });
                            }
                        });
                        scroll.changes_have_come();
                        if opens_at_difference {
                            scroll.open_at_difference(Step::Next);
                        }
                        match start {
                            Some(Start::Difference(step))
                                if !opens_at_difference =>
                            {
                                scroll.open_at_difference(step);
                            }
                            Some(Start::Caret) => scroll.open_at_caret(Side::Right),
                            Some(Start::Place(place)) => {
                                let right = &sides[1].editor;
                                let row = place.row.map(|(offset, into_row)| {
                                    let (line, col) =
                                        right.offset_to_line_col(offset);
                                    Row {
                                        side: Side::Right,
                                        line,
                                        within: RowOfLine::With(col),
                                        into_row,
                                    }
                                });
                                scroll.open_at_row(row, place.across);
                            }
                            _ => {}
                        }
                        if opens {
                            diff.open_view(start, opens_at_difference);
                            // One without marks has not used its own up.
                            if !matches!(
                                diff.to_open.get_untracked(),
                                Some(ToOpen::GoesOn | ToOpen::At(..))
                            ) {
                                let caret = diff.line_of_caret();
                                let from = start.is_none();
                                diff.to_open
                                    .set(from.then_some(ToOpen::From(caret)));
                            }
                            if let Some((side, line)) = diff.goes_to.take() {
                                diff.is_on_its_way.set(true);
                                diff.go_to_line(side, line);
                            }
                        } else {
                            // A deleted file can be back.
                            Effect::untrack(|| diff.change_view());
                        }
                    },
                )
            };

            rayon::spawn(move || {
                let diff =
                    |texts: [&Rope; 2]| diff_lines(texts, right_rev, &right_atomic);
                let new = diff([&texts[0].rope, &texts[1].rope]).and_then(
                    |mut changes| {
                        hide_far_lines(&mut changes);
                        let Some(before) = before else {
                            return Some((changes, None));
                        };
                        let mut moved = [None, None];
                        for (i, moved) in moved.iter_mut().enumerate() {
                            if before[i].of != texts[i].of {
                                let texts = [&before[i].rope, &texts[i].rope];
                                *moved = Some(diff(texts)?);
                            }
                        }
                        Some((changes, Some(moved)))
                    },
                );
                send(new);
            });
        });
    }

    /// The texts that are shown, as the one column takes them.
    fn compared(&self) -> Option<Both> {
        let texts = self.shown_of.borrow().clone()?;
        let texts = texts.map(|text| (text.rope, text.of.1));
        let docs = [self.left.doc(), self.right.doc()];
        let new = |changes: &Vec<_>| Both::new(changes, docs, texts);
        Some(self.changes.with_untracked(new))
    }

    /// Comes to the view that is chosen, now that the differences are known. The sides are where
    /// they begin.
    fn open_view(&self, start: Option<Start>, opens_at_difference: bool) {
        let front = self.wanted_front();
        if front != Front::Both {
            return self.set_front(front);
        }
        let from = Effect::untrack(|| self.editor_in_front().clone());
        let caret = Effect::untrack(|| self.caret_on_a_side());
        let Some(unified) = self.renewed_unified() else {
            return;
        };
        Effect::batch(|| {
            let shows_all = self.view() == DiffView::FullFile;
            self.changes.with_untracked(|changes| {
                unified.show_lines(changes, shows_all);
            });
            self.put_caret(&from, caret);
            self.set_front(front);
            self.go_on_in_front(&from);
        });
        let difference = match start {
            Some(Start::Difference(step)) => Some(step),
            _ => opens_at_difference.then_some(Step::Next),
        };
        if let Some(step) = difference {
            // The caret of a side can be below more removed lines than are in view.
            put_caret_on_difference(&unified.editor, step);
            return unified.scroll.open_at_difference(step);
        }
        match start {
            Some(Start::Place(place)) => {
                let right = &self.right.editor;
                let line_of_caret =
                    right.line_of_offset(right.cursor.get_untracked().offset());
                let row = place.row.and_then(|(offset, into_row)| {
                    let (side, line, col) = match caret {
                        // The file has the line above a removed one for it.
                        (Side::Left, ..)
                            if right.line_of_offset(offset) == line_of_caret =>
                        {
                            caret
                        }
                        _ => {
                            let (line, col) = right.offset_to_line_col(offset);
                            (Side::Right, line, col)
                        }
                    };
                    self.row_of_both(Row {
                        side,
                        line,
                        within: RowOfLine::With(col),
                        into_row,
                    })
                });
                unified.scroll.open_at_row(row, place.across);
            }
            _ => unified.scroll.open_at_caret(Side::Right),
        }
    }

    /// Shows the line of a caret that has gone to a hidden one.
    fn keep_caret_shown(
        &self,
        shown_of: Rc<RefCell<Option<[Text; 2]>>>,
        leaves_view: Rc<Cell<bool>>,
    ) {
        let changes = self.changes;
        let rows = self.rows;
        for (editor, side) in [&self.left, &self.right].into_iter().zip(Side::BOTH) {
            let editor = editor.clone();
            let shown_of = shown_of.clone();
            let leaves_view = leaves_view.clone();
            self.scope.create_effect(move |_| {
                let cursor = editor.cursor().get();
                changes.track();
                // The blocks can be those of the text before an edit.
                let is_current = shown_of.borrow().as_ref().is_some_and(|texts| {
                    let doc = editor.doc();
                    texts[side as usize].of == (doc.buffer_id, doc.rev())
                });
                if !is_current {
                    return;
                }
                for offset in carets(&cursor) {
                    let line = editor.editor.line_of_offset(offset);
                    if rows.with_untracked(|rows| rows.hides(side, line)) {
                        leaves_view.set(true);
                        let is_right = side == Side::Right;
                        changes.update(|changes| {
                            *changes = show_line(changes, is_right, line);
                        });
                    }
                }
            });
        }
    }
}

fn carets(cursor: &Cursor) -> Vec<usize> {
    match &cursor.mode {
        CursorMode::Insert(selection) => {
            let regions = selection.regions().iter();
            regions.map(|region| region.end).collect()
        }
        _ => vec![cursor.offset()],
    }
}

/// Has the two sides draw the rows of their diff, if they do not yet.
fn show_as_diff(
    sides: &[EditorData; 2],
    changes: RwSignal<Vec<DiffLines>>,
    rows: Memo<Rc<DiffRows>>,
    starts: &ChangeStarts,
    marks: RwSignal<Option<DiffMarks>>,
) {
    for (side, is_right) in sides.iter().zip([false, true]) {
        if side.kind.with_untracked(EditorViewKind::is_normal) {
            side.kind.set(EditorViewKind::Diff(DiffInfo {
                is_file: false,
                is_right,
                changes: changes.read_only(),
                rows,
                starts: {
                    let starts = starts.clone();
                    Rc::new(move || {
                        let [left, right] = starts();
                        if is_right { right } else { left }
                    })
                },
                marks,
            }));
        }
    }
}

/// Asked for with each step and not kept: the caret stays where it is as a syntax tree comes.
fn change_starts(
    changes: RwSignal<Vec<DiffLines>>,
    shown_of: Rc<RefCell<Option<[Text; 2]>>>,
    docs: [DocSignal; 2],
) -> ChangeStarts {
    Rc::new(move || {
        let Some(texts) = shown_of.borrow().clone() else {
            return Default::default();
        };
        let runs = changes.with_untracked(|changes| changes::runs(changes));
        Side::BOTH.map(|side| {
            let Text { rope, of } = &texts[side as usize];
            let doc = docs[side as usize].get_untracked();
            if doc.buffer_id != of.0 {
                return Vec::new();
            }
            let runs = runs.iter().filter(|run| changes::side_of(run) == side);
            let runs: Vec<_> = runs.collect();
            let lines: Vec<_> =
                runs.iter().map(|run| run[side as usize].clone()).collect();
            let cuts = doc.cuts(of.1, &lines);
            let has_word = |line| changes::is_word(&rope.line_content(line));
            let starts = runs.iter().zip(lines).flat_map(|(run, lines)| {
                let first = cuts.partition_point(|cut| cut.line < lines.start);
                let end = cuts.partition_point(|cut| cut.line < lines.end);
                changes::starts(run, &cuts[first..end], has_word)
            });
            starts.collect()
        })
    })
}

fn is_at_the_start(editor: &EditorData) -> bool {
    let is_at_the_start =
        |cursor: &Cursor| cursor.offset() == 0 && cursor.start_offset() == 0;
    editor.cursor().with_untracked(is_at_the_start)
}

/// What is in view can only be told of a diff that is laid out.
fn go_to_first_once_laid_out(editor: EditorData, step: Step) {
    let to = editor.clone();
    if !after_layout(&editor, move || to.go_to_first_difference(step)) {
        editor.go_to_first_difference(step);
    }
}

/// The place on the side `to` beside the caret of `side`, which is that of `from`.
fn beside_caret(
    rows: &DiffRows,
    side: Side,
    from: &EditorData,
    to: &EditorData,
) -> Option<usize> {
    let offset = from.cursor().with_untracked(Cursor::offset);
    let (line, col) = from.editor.offset_to_line_col(offset);
    let line = match rows.at(side.other(), rows.row_of_line(side, line)?) {
        Place::Line { line, .. } => line,
        Place::Hatch { line } | Place::Beside { line } | Place::Comment { line } => {
            line?
        }
        _ => return None,
    };
    Some(to.editor.offset_of_line_col(line, col))
}

/// Puts the caret on the difference that one comes to first with `step`. The view is left to others.
fn put_caret_on_difference(editor: &EditorData, step: Step) {
    if let Some(difference) = editor.first_difference(step) {
        let line = difference.lines.0.min(editor.editor.last_line());
        let offset = editor.editor.offset_of_line(line);
        let mut cursor = editor.cursor().get_untracked();
        cursor.set_offset(offset, CursorAffinity::Backward, false, false);
        editor.move_caret_along(cursor);
    }
}

/// Puts the caret of a diff that has just opened on the first change, if it was not put anywhere.
/// With `shows_caret` the view goes there.
fn go_to_first_change(
    editor: &EditorData,
    rows: &DiffRows,
    side: Side,
    shows_caret: bool,
) {
    if !is_at_the_start(editor) {
        return;
    }
    let Some(Range { start: row, .. }) = rows.changes().next() else {
        return;
    };
    let line = match rows.at(side, row) {
        Place::Line { line, .. } => Some(line),
        Place::Hatch { line } | Place::Comment { line } => line,
        _ => None,
    };
    if let Some(line) = line.filter(|line| *line > 0) {
        let offset = editor.editor.offset_of_line(line);
        let mut cursor = editor.cursor().get_untracked();
        cursor.set_offset(offset, CursorAffinity::Backward, false, false);
        if shows_caret {
            editor.cursor().set(cursor);
        } else {
            editor.move_caret_along(cursor);
        }
    }
}

/// Why a difference has one view whatever is chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnlyView {
    /// The old side has no such file.
    New,
    /// The new side has none.
    Deleted,
    /// A side cannot be read as text.
    NoText,
}

impl OnlyView {
    pub const fn words(self) -> &'static str {
        match self {
            OnlyView::New => "A new file has one column.",
            OnlyView::Deleted => "A deleted file has one column.",
            OnlyView::NoText => "There is no text to compare.",
        }
    }
}

/// Where the lines of a diff stand, counted from the layouts of the lines it shows. For one column
/// both sides are one editor. While the lines are not on screen each is one row.
pub(super) fn rows(
    cx: Scope,
    changes: ReadSignal<Vec<DiffLines>>,
    commented: Memo<Vec<Commented>>,
    sides: [&EditorData; 2],
    is_shown: impl Fn() -> bool + 'static,
) -> Memo<Rc<DiffRows>> {
    let is_one = sides[0] == sides[1];
    let doc = sides[1].doc_signal();
    // The text of both sides is another only together with the rows that are read before.
    let boxes = move || {
        let both = doc.with_untracked(|doc| doc.both());
        let under = |of: &Commented| {
            let (side, line) = Commented::under(&of.lasts, both.as_deref())?;
            let height = of.height;
            Some(BoxUnder { side, line, height })
        };
        commented.with(|commented| {
            // Each goes by its number in `commented`, also after one that has no line now.
            let nowhere = BoxUnder {
                side: Side::Right,
                line: usize::MAX,
                height: 1,
            };
            let boxes = commented.iter().map(|of| under(of).unwrap_or(nowhere));
            boxes.collect::<Vec<_>>()
        })
    };
    let sides = sides.map(|side| {
        let side = side.clone();
        let editor = side.editor.clone();
        let doc = side.doc_signal();
        let config = side.common.config;
        // The table does not change with the scroll offset.
        let wrap = {
            let editor = editor.clone();
            cx.create_memo(move |_| Wrap(resolved_wrap(&editor)))
        };
        let has_width = {
            let viewport = editor.viewport;
            cx.create_memo(move |_| viewport.with(|viewport| viewport.width() > 0.0))
        };
        let counts = Rc::new(RefCell::new(Counts::default()));
        move || {
            doc.get().cache_rev().track();
            config.track();
            editor.floem_style_id.track();
            // floem's own effect may come after this.
            editor.lines().set_wrap(wrap.get().0);
            let editor = editor.clone();
            let counts = counts.clone();
            // Nothing is seen until the first layout has told the editor its width.
            let has_width = has_width.get();
            if has_width {
                counts.borrow_mut().begin(&editor, wrap.get().0);
                side.lay_out_carets(&side.cursor().get_untracked(), 0);
            }
            let last_line = editor.last_line();
            move |line: usize| {
                // Until the changes of an edit are there, those before it can name lines that
                // are gone.
                if !has_width || line > last_line {
                    return 1;
                }
                counts.borrow_mut().rows(&editor, line)
            }
        }
    });
    cx.create_memo(move |_| {
        if !is_shown() {
            return Rc::new(
                changes.with(|changes| DiffRows::new(changes, |_, _| 1)),
            );
        }
        let [left, right] = &sides;
        let left = (!is_one).then(left);
        let right = right();
        Rc::new(changes.with(|changes| {
            DiffRows::with_boxes(changes, &boxes(), |side, line| match side {
                Side::Left => left.as_ref().map_or(0, |rows| rows(line)),
                Side::Right => right(line),
            })
        }))
    })
}

#[derive(Clone, Copy)]
struct Wrap(ResolvedWrap);

impl PartialEq for Wrap {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

/// The wrap floem gives `editor`'s lines, from what it is made of.
pub(super) fn resolved_wrap(editor: &Editor) -> ResolvedWrap {
    match editor.es.with(|es| es.wrap_method()) {
        WrapMethod::WrapWidth { width } => ResolvedWrap::Width(width),
        WrapMethod::EditorWidth => ResolvedWrap::Width(
            (editor.viewport.with(|viewport| viewport.width()) as f32)
                .max(MIN_WRAPPED_WIDTH),
        ),
        _ => ResolvedWrap::None,
    }
}

/// Shows more of the lines hidden from the left side's line `hidden` on.
fn expand(changes: &mut [DiffLines], hidden: usize, more: DiffExpand) {
    let block = changes.iter().find_map(|change| match change {
        DiffLines::Both(both) => {
            let skip = both.skip.as_ref()?;
            (both.left.start + skip.start == hidden).then_some(both.left.start)
        }
        _ => None,
    });
    if let Some(block) = block {
        expand_diff_lines(changes, block, more, false);
    }
}

/// The lines a bar stands for.
#[derive(Clone, PartialEq)]
struct HiddenLines {
    left: usize,
    right: usize,
    lines: usize,
}

pub fn diff_show_more_section_view(diff: &DiffEditorData) -> impl View + use<> {
    let changes = diff.changes;
    let unified = Effect::untrack(|| diff.unified());
    let (rows, right_editor) = match unified {
        Some(unified) => (unified.rows, &unified.editor),
        None => (diff.rows, &diff.right),
    };
    let doc = right_editor.doc_signal();
    let expand = move |hidden: usize, more: DiffExpand| {
        let both = doc.with_untracked(|doc| doc.both());
        let hidden = match both {
            Some(both) => both.table.numbers(hidden)[0],
            None => Some(hidden),
        };
        if let Some(hidden) = hidden {
            changes.update(|changes| expand(changes, hidden, more));
        }
    };
    let right_text = right_editor.editor.clone();
    let viewport = right_editor.viewport();
    let config = right_editor.common.config;

    let each_fn = move || {
        rows.with(|rows| {
            rows.bars()
                .map(|(_, [left, right], lines)| HiddenLines { left, right, lines })
                .collect::<Vec<_>>()
        })
    };

    let key_fn =
        move |hidden: &HiddenLines| (hidden.left, hidden.right, hidden.lines);

    let view_fn = move |section: HiddenLines| {
        Stack::new()
            .children((
                wave_box().style(move |s| {
                    s.absolute()
                        .size_full()
                        .color(config.get().color(LapceColor::PANEL_BACKGROUND))
                }),
                Label::new(move || format!("{} Hidden Lines", section.lines)),
                Label::new(|| "|".to_string()).style(|s| s.margin_left(10.0)),
                Stack::new()
                    .children((
                        Svg::new(move || config.get().ui_svg(LapceIcons::FOLD))
                            .style(move |s| {
                                let config = config.get();
                                let size = config.ui.icon_size() as f32;
                                s.size(size, size).color(
                                    config.color(LapceColor::EDITOR_FOREGROUND),
                                )
                            }),
                        Label::new(|| "Expand All".to_string())
                            .style(|s| s.margin_left(6.0)),
                    ))
                    .on_event_stop(listener::PointerDown, move |_, _| {})
                    .on_event_stop(listener::Click, move |_event, _| {
                        expand(section.left, DiffExpand::All);
                    })
                    .style(|s| {
                        s.margin_left(10.0)
                            .height_full()
                            .items_center()
                            .hover(|s| s.cursor(CursorStyle::Pointer))
                    }),
                Label::new(|| "|".to_string()).style(|s| s.margin_left(10.0)),
                Stack::new()
                    .children((
                        Svg::new(move || config.get().ui_svg(LapceIcons::FOLD_UP))
                            .style(move |s| {
                                let config = config.get();
                                let size = config.ui.icon_size() as f32;
                                s.size(size, size).color(
                                    config.color(LapceColor::EDITOR_FOREGROUND),
                                )
                            }),
                        Label::new(|| "Expand Up".to_string())
                            .style(|s| s.margin_left(6.0)),
                    ))
                    .on_event_stop(listener::PointerDown, move |_, _| {})
                    .on_event_stop(listener::Click, move |_event, _| {
                        expand(section.left, DiffExpand::Up(10));
                    })
                    .style(move |s| {
                        s.margin_left(10.0)
                            .height_full()
                            .items_center()
                            .hover(|s| s.cursor(CursorStyle::Pointer))
                    }),
                Label::new(|| "|".to_string()).style(|s| s.margin_left(10.0)),
                Stack::new()
                    .children((
                        Svg::new(move || config.get().ui_svg(LapceIcons::FOLD_DOWN))
                            .style(move |s| {
                                let config = config.get();
                                let size = config.ui.icon_size() as f32;
                                s.size(size, size).color(
                                    config.color(LapceColor::EDITOR_FOREGROUND),
                                )
                            }),
                        Label::new(|| "Expand Down".to_string())
                            .style(|s| s.margin_left(6.0)),
                    ))
                    .on_event_stop(listener::PointerDown, move |_, _| {})
                    .on_event_stop(listener::Click, move |_event, _| {
                        expand(section.left, DiffExpand::Down(10));
                    })
                    .style(move |s| {
                        s.margin_left(10.0)
                            .height_full()
                            .items_center()
                            .hover(|s| s.cursor(CursorStyle::Pointer))
                    }),
            ))
            .on_event(listener::PointerWheel, {
                let right_text = right_text.clone();
                move |cx, _| crate::pointer::wheel_to_text(cx, &right_text)
            })
            .style(move |s| {
                let line_height = config.get().editor.line_height();
                let row = rows.with(|rows| {
                    let here =
                        |bar: &(usize, [usize; 2], usize)| bar.1[1] == section.right;
                    rows.bars().find(here).map(|bar| bar.0)
                });
                let viewport = viewport.get();
                let y = row.map(|row| (row * line_height) as f64);
                let Some(y) = y.filter(|y| {
                    y + line_height as f64 > viewport.y0 && *y < viewport.y1
                }) else {
                    return s.hide();
                };
                let y = y - viewport.y0;

                s.absolute()
                    .width_full()
                    .height(line_height as f32)
                    .justify_center()
                    .items_center()
                    .margin_top(y)
                    .pointer_events_auto()
                    .hover(|s| s.cursor(CursorStyle::Default))
            })
    };

    Stack::new()
        .children((
            Empty::new().style(move |s| {
                s.height(config.get().editor.line_height() as f32 + 1.0)
            }),
            Clip::new()
                .children(
                    keyed_stack(each_fn, key_fn, view_fn)
                        .style(|s| s.flex_col().size_full()),
                )
                .style(|s| s.size_full()),
        ))
        .style(|s| s.absolute().flex_col().size_full().pointer_events_none())
        .debug_name("Diff Show More Section")
}
