//! A file by itself that shows comments, while review is on. It is a file like any other until it
//! has one: from then on its rows are those of a difference without a change.

use std::{
    cell::{Cell, RefCell},
    fmt,
    rc::Rc,
};

use floem::reactive::{Effect, Scope, SignalGet, SignalUpdate, SignalWith};
use lapce_core::buffer::{
    diff::{DiffBothInfo, DiffLines},
    rope_text::RopeText,
};

use super::{
    EditorData, EditorViewKind,
    diff::{Commented, DiffInfo, rows},
    diff_rows::Side,
    diff_scroll::{DiffScroll, Row, RowOfLine},
};
use crate::{main_split::dispose_after_update, review::commented::CommentsShown};
use lapce_rpc::buffer::BufferId;

#[derive(Clone, Default)]
pub struct CommentedFile(Rc<Commentable>);

#[derive(Default)]
struct Commentable {
    follows_review: Cell<bool>,
    /// What there is while review is on.
    cx: Cell<Option<Scope>>,
    /// What there is while it shows some.
    shown: RefCell<Option<Shown>>,
}

struct Shown {
    cx: Scope,
    /// The text that the rows are of.
    of: BufferId,
    scroll: DiffScroll,
}

impl fmt::Debug for CommentedFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CommentedFile")
    }
}

impl EditorData {
    /// Has a file show the comments on it, unless it is a side of a difference, which does so
    /// itself.
    pub fn show_comments(&self) {
        if self
            .doc()
            .content
            .with_untracked(|content| content.is_local())
            || self.diff_editor_id.get_untracked().is_some()
            || self.commented_file.0.follows_review.replace(true)
        {
            return;
        }
        let editor = self.clone();
        self.scope.create_effect(move |was_on: Option<bool>| {
            let is_on = editor.common.is_reviewing();
            if is_on != was_on.unwrap_or_default() {
                Effect::untrack(|| match is_on {
                    true => editor.take_comments(),
                    false => editor.leave_comments(),
                });
            }
            is_on
        });
    }

    fn leave_comments(&self) {
        self.leave_rows_of_comments();
        self.comments.set(None);
        if let Some(cx) = self.commented_file.0.cx.take() {
            dispose_after_update(cx);
        }
    }

    fn take_comments(&self) {
        let cx = self.scope.create_child();
        self.commented_file.0.cx.set(Some(cx));
        let doc = self.doc_signal();
        let comments = CommentsShown::new(
            cx,
            self.id(),
            self.common.commented,
            [doc, doc],
            |side| side == Side::Right,
            move |_, stamp| {
                let doc = doc.get();
                stamp == (doc.buffer_id, doc.buffer.with(|buffer| buffer.rev()))
            },
        );
        self.comments.set(Some(comments.clone()));
        let shown = comments.shown();
        let has_any = cx.create_memo(move |_| {
            shown.with(|shown| (!shown.is_empty()).then(|| doc.get().buffer_id))
        });
        let editor = self.clone();
        cx.create_effect(move |_| {
            let has_any = has_any.get();
            Effect::untrack(|| {
                editor.leave_rows_of_comments();
                if has_any.is_some() {
                    editor.take_rows_of_comments(&comments);
                }
            });
        });
    }

    fn take_rows_of_comments(&self, comments: &CommentsShown) {
        let row = self.row_to_go_on_with();
        let cx = self.scope.create_child();
        let doc = self.doc_signal();
        let lines = move || doc.get().buffer.with(|buffer| buffer.last_line() + 1);
        let lines = cx.create_memo(move |_| lines());
        let changes = cx.create_rw_signal(Vec::new());
        cx.create_effect(move |_| {
            changes.set(vec![DiffLines::Both(DiffBothInfo {
                left: 0..lines.get(),
                right: 0..lines.get(),
                skip: None,
            })]);
        });
        let sides = [self, self];
        let commented = Commented::follow(cx, comments, sides);
        let rows = rows(cx, changes.read_only(), commented, sides, || true);
        let sides = sides.map(EditorData::clone);
        let scroll = DiffScroll::new(cx, sides, rows, comments.clone(), || true);
        self.commented_file.0.shown.replace(Some(Shown {
            cx,
            of: self.doc().buffer_id,
            scroll: scroll.clone(),
        }));
        self.kind.set(EditorViewKind::Diff(DiffInfo {
            marks: self.scope.create_rw_signal(None),
            is_right: true,
            is_file: true,
            changes: changes.read_only(),
            rows,
            starts: Rc::new(Vec::new),
        }));
        match row {
            Some(row) => {
                let row = row.map(|(offset, into_row)| {
                    let (line, col) = self.editor.offset_to_line_col(offset);
                    Row {
                        side: Side::Right,
                        line,
                        within: RowOfLine::With(col),
                        into_row,
                    }
                });
                let across = self.viewport().with_untracked(|view| view.x0);
                scroll.open_at_row(row, across);
            }
            None => scroll.open_at_caret(Side::Right),
        }
    }

    fn leave_rows_of_comments(&self) {
        let Some(scroll) = self.scroll_of_comments() else {
            return;
        };
        let doc = self.doc().buffer_id;
        let is_of_this = matches!(&*self.commented_file.0.shown.borrow(), Some(of) if of.of == doc);
        let row = is_of_this.then(|| self.row_that_stays().unwrap_or_default());
        scroll.stop();
        self.kind.set(EditorViewKind::Normal);
        if let Some(shown) = self.commented_file.0.shown.take() {
            dispose_after_update(shown.cx);
        }
        match row {
            Some(row) => self.go_to_saved_row(row),
            // Another file is to be shown at a place of its own.
            None => self.go_to_first_line(),
        }
    }

    /// Its view is about to be made anew.
    pub fn view_is_new(&self) {
        if let Some(scroll) = self.scroll_of_comments() {
            scroll.views_are_new();
        }
    }

    /// The scroll of a file while it shows comments.
    pub fn scroll_of_comments(&self) -> Option<DiffScroll> {
        let own = self.commented_file.0.shown.borrow();
        own.as_ref().map(|shown| shown.scroll.clone())
    }
}
