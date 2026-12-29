//! How an editor that is no diff keeps the first line in view when the rows above it change, and
//! when its view is made anew. A diff does so for its two sides at once: see [`super::diff_scroll`].

use std::{cell::Cell, ops::Range};

use floem::{
    kurbo::{Rect, Vec2},
    reactive::{
        Effect, Memo, RwSignal, Scope, SignalGet, SignalTrack, SignalUpdate,
        SignalWith,
    },
    views::editor::visual_line::{LayoutEvent, RVLine, VLine},
};
use lapce_core::{
    buffer::{Buffer, rope_text::RopeText},
    cursor::CursorAffinity,
};
use lapce_rpc::buffer::BufferId;

use super::{
    EditorData,
    diff_rows::Side,
    diff_scroll::{Row, RowOfLine},
    location::EditorPosition,
    view::after_layout,
};

/// How far a view can be from where it was sent: the scroll view takes the nearest pixel of the
/// screen, which with Lapce's zoom can be half a pixel off and more.
const ROUNDING: f64 = 1.0;

/// How often the view is helped to where it goes: content whose height is not yet the new one can
/// hold it short.
const TRIES: usize = 6;

/// How many heights of the view the first line can be below it for the lines between to be laid out.
const NEAR: f64 = 4.0;

/// How many looks it takes at most till a scroll that was asked for is told.
const TOLD_WITHIN: usize = 3;

/// The start of the first row in view, as it was when the view was last scrolled.
#[derive(Clone, Copy, Debug)]
struct Held {
    /// The document, since an editor can be given another.
    doc: BufferId,
    offset: usize,
    /// How much of the row is above the view.
    into_row: f64,
    /// Where the view was.
    at: f64,
}

#[derive(Debug, Default)]
pub struct FirstLine {
    held: Cell<Option<Held>>,
    /// Where the view was sent before it was there. The rows are not known then.
    place: Cell<Option<f64>>,
    /// How far to the side the view is to begin, until it is at its line. It cannot go there before
    /// that line is laid out.
    across: Cell<Option<f64>>,
    /// Whether the editor has been sent to a place in its document, or scrolled in it.
    has_place: Cell<bool>,
    /// The height of the view when it was last on screen.
    seen_height: Cell<f64>,
    /// Where the scroll view has the view. The editor's `viewport` is of the scroll view before,
    /// till a new one has told.
    scrolled_to: Cell<f64>,
    /// Where the view was last sent, and how many looks more to wait for it to be told.
    sent_to: Cell<Option<(f64, usize)>>,
    /// Set while the rows are new and the view is not yet at its line. What it does then is no
    /// scroll of a person.
    is_going: Cell<bool>,
    /// Set until a new view has been at its line for two looks: it can have gone to the caret and
    /// not have told yet.
    is_new: Cell<bool>,
    /// Counts the changes of the rows, so that nobody looks after one that has been followed.
    turn: Cell<u64>,
    /// Whether the caret has moved in this editor, until the view has gone to it.
    caret_moved: Cell<bool>,
    /// Set while the view goes to a caret that was out of it. The first line is another one then.
    follows_caret: Cell<bool>,
    /// Counts the moves of the caret, so that nobody looks after one that has been followed.
    caret_turn: Cell<u64>,
}

impl FirstLine {
    /// The line that `other` holds, for a view beside its own.
    pub fn copy_from(&self, other: &FirstLine) {
        self.held.set(other.held.get());
    }

    /// Whether the view goes to the caret and not to a line that it holds.
    pub fn is_to_show_caret(&self) -> bool {
        self.held.get().is_none() || self.caret_moved.get()
    }

    /// The view goes to `y0`, whatever becomes of the rows. If there is none yet, it does so once
    /// it is there.
    pub fn go_to(&self, y0: f64) {
        self.held.set(None);
        self.place.set(Some(y0));
    }

    /// The editor is given another document.
    pub fn doc_is_another(&self) {
        self.has_place.set(false);
    }

    /// The editor is sent to a place in its document. Returns whether it had one there.
    pub fn takes_place(&self) -> bool {
        self.has_place.replace(true)
    }

    /// The view, which is not there yet, begins this far to the side.
    pub fn begin_across(&self, across: f64) {
        self.across.set(Some(across));
    }

    /// Where an editor goes that has had no view yet, which has no scroll of its own.
    pub fn goes_to(&self) -> Option<f64> {
        self.place.get().filter(|_| self.scrolled_to.get() == 0.0)
    }

    /// The caret is put at a place that is to be shown, which an editor without a view does when it
    /// gets one.
    pub fn caret_is_to_be_shown(&self, is_to_be: bool) {
        self.caret_moved.set(is_to_be);
    }

    /// The view goes elsewhere, and no longer to where the caret was put.
    pub fn leave_caret(&self) {
        self.caret_turn.set(self.caret_turn.get() + 1);
        self.caret_moved.set(false);
        self.follows_caret.set(false);
    }

    /// Goes along with an edit, to where it puts an offset.
    pub fn move_along(&self, new_offset: impl Fn(usize) -> usize) {
        if let Some(held) = self.held.get() {
            let offset = new_offset(held.offset);
            self.held.set(Some(Held { offset, ..held }));
        }
    }
}

impl EditorData {
    /// The view has been scrolled, or its size is another, and `viewport` is told.
    pub fn note_first_line(&self) {
        let view = self.viewport().get_untracked();
        let first = &self.first_line;
        first.scrolled_to.set(view.y0);
        if view.height() > 0.0 {
            first.seen_height.set(view.height());
        }
        if !first.is_new.get() {
            first.place.set(None);
        }
        if first
            .sent_to
            .get()
            .is_some_and(|(to, _)| (to - view.y0).abs() < ROUNDING)
        {
            first.sent_to.set(None);
        }
        let doc = self.doc().buffer_id;
        // The row of a caret is held for the way there alone.
        let is_there = |held: Held| {
            held.doc == doc
                && held.into_row >= 0.0
                && (held.at - view.y0).abs() < ROUNDING
        };
        if first.is_going.get()
            || view.height() <= 0.0
            || self.diff_rows().is_some()
            || first.held.get().is_some_and(is_there)
        {
            return;
        }
        self.hold(view.y0);
        if self.doc().loaded() {
            first.has_place.set(true);
        }
    }

    /// Where a view is to be that was scrolled up a little, to `view`. The lines it comes to can
    /// have more rows than was known, which would push the text on.
    pub fn view_scrolled_up(&self, view: Rect) -> Rect {
        let first = &self.first_line;
        let (Some(held), Some(before)) = (first.held.get(), self.first_line_top())
        else {
            return view;
        };
        let up = before - view.y0;
        // A place that the view was sent to is that one, whatever is above it.
        let was_sent = self
            .scroll_to()
            .get_untracked()
            .is_some_and(|to| (to.y - view.y0).abs() < ROUNDING);
        let is_scroll = !was_sent
            && (first.scrolled_to.get() - held.at).abs() < ROUNDING
            && (before - held.at).abs() < ROUNDING;
        if first.is_going.get()
            || first.caret_moved.get()
            || self.diff_rows().is_some()
            || !is_scroll
            || up <= 0.0
            || up > view.height()
        {
            return view;
        }
        let Some(line) = self.held_line() else {
            return view;
        };
        let line_height = self.line_height();
        let within = self.held_row_within(line) as f64 * line_height;
        let mut left = up - within - held.into_row;
        for line in (0..line).rev() {
            if left <= 0.0 {
                break;
            }
            let layout = self.editor.text_layout_trigger(line, false);
            left -= layout.line_count() as f64 * line_height;
        }
        let pushed = self.first_line_top().map_or(0.0, |now| now - before);
        if pushed < ROUNDING {
            return view;
        }
        let pushed = Vec2::new(0.0, pushed);
        // A step leaves the rest of the wheel's way as it is.
        self.scroll_delta().set(pushed);
        view + pushed
    }

    /// The start of the first row in view, and how much of the row is above it. None at the top.
    pub fn first_row(&self) -> Option<(usize, f64)> {
        if let Some(scroll) = self.scroll_of_comments() {
            let is_at_the_top = scroll.view().start <= 0.0;
            let first = scroll.first_line_in_view().filter(|_| !is_at_the_top);
            return first.map(|row| self.place_of_row(row));
        }
        let held = self.first_line.held.get()?;
        if held.doc != self.doc().buffer_id || held.at <= 0.0 {
            return None;
        }
        if held.into_row >= 0.0 {
            return Some((held.offset, held.into_row));
        }
        let top = self.first_line_top()?;
        let (offset, into_row) = self.row_at(top);
        (top > 0.0).then_some((offset, into_row))
    }

    /// The row that stays at its height when the lines around it become others: the caret's if it is
    /// in view, and the first one else. By a letter of it, and how far the view's top is below the
    /// row's. None at the top.
    pub fn row_that_stays(&self) -> Option<(usize, f64)> {
        let (offset, affinity) =
            self.cursor().with_untracked(|c| (c.offset(), c.affinity()));
        let caret = match self.scroll_of_comments() {
            Some(scroll) => {
                // The rows can be others already, for which the view has not moved.
                let rows = scroll.rows_in_view();
                let row = |row: RVLine| {
                    let first = rows.row_of_line(Side::Right, row.line)?;
                    Some(first + row.line_index)
                };
                self.row_in_view_by(offset, affinity, scroll.view(), row)
            }
            None => self.first_line_top().and_then(|top| {
                let view = top..top + self.first_line.seen_height.get();
                self.row_in_view(offset, affinity, view)
            }),
        };
        caret.or_else(|| self.first_row())
    }

    /// A row of a difference as [`Self::first_row`] tells one.
    pub fn place_of_row(&self, row: Row) -> (usize, f64) {
        let editor = &self.editor;
        let offset = match row.within {
            RowOfLine::Index(index) => {
                let rows = editor.text_layout(row.line).line_count();
                let row = RVLine::new(row.line, index.min(rows - 1));
                editor.offset_of_rvline(row)
            }
            RowOfLine::With(col) => editor.offset_of_line_col(row.line, col),
        };
        (offset, row.into_row)
    }

    /// The row that rows of another kind go on with, or None if the view is on its way to the
    /// caret.
    pub(super) fn row_to_go_on_with(&self) -> Option<Option<(usize, f64)>> {
        if let Some(y0) = self.first_line.place.take() {
            self.hold(y0);
        }
        let goes_to_caret = self.first_line.is_to_show_caret();
        (!goes_to_caret).then(|| self.row_that_stays())
    }

    /// The row that a caret is in, as [`Self::row_that_stays`] tells one, if `view` shows it.
    pub fn row_in_view(
        &self,
        offset: usize,
        affinity: CursorAffinity,
        view: Range<f64>,
    ) -> Option<(usize, f64)> {
        self.row_in_view_by(offset, affinity, view, |row| self.drawn_row(row))
    }

    fn row_in_view_by(
        &self,
        offset: usize,
        affinity: CursorAffinity,
        view: Range<f64>,
        drawn_row: impl Fn(RVLine) -> Option<usize>,
    ) -> Option<(usize, f64)> {
        self.editor.text_layout(self.editor.line_of_offset(offset));
        let row = self.editor.rvline_of_offset(offset, affinity);
        let top = drawn_row(row)? as f64 * self.line_height();
        let is_in_view = top > view.start - ROUNDING
            && top + self.line_height() < view.end + ROUNDING;
        // Its row begins at another letter in another width. Where a line wraps, a caret is behind
        // the last letter of a row or before the first of the next.
        let is_behind_a_letter = affinity == CursorAffinity::Backward
            && offset > self.editor.offset_of_line(row.line);
        let letter = match is_behind_a_letter {
            true => self
                .doc()
                .buffer
                .with_untracked(|buffer| buffer.prev_grapheme_offset(offset, 1, 0)),
            false => offset,
        };
        is_in_view.then(|| (letter, view.start - top))
    }

    /// Has the first line be the one of another editor of the same text.
    pub fn take_first_line_of(&self, other: &EditorData) {
        if other.scroll_of_comments().is_some() {
            self.begin_with(other.first_row());
            return self.first_line.caret_is_to_be_shown(false);
        }
        if let Some(y0) = other.first_line.place.take() {
            other.hold(y0);
        }
        self.first_line.copy_from(&other.first_line);
        self.first_line
            .caret_is_to_be_shown(other.first_line.caret_moved.get());
    }

    /// Has the view, which is not there yet, begin with a row as [`Self::row_that_stays`] tells it,
    /// or at the top without one.
    pub fn begin_with(&self, row: Option<(usize, f64)>) {
        let (offset, into_row) = row.unwrap_or_default();
        self.first_line.held.set(Some(Held {
            doc: self.doc().buffer_id,
            offset,
            into_row,
            at: if row.is_some() { 1.0 } else { 0.0 },
        }));
    }

    /// The row for an editor of a later run, as [`Self::first_row`] tells it, and (0, 0.0) at the
    /// top. None in a diff, which holds its own, and before there was a view.
    pub fn row_to_save(&self) -> Option<(usize, f64)> {
        if self.scroll_of_comments().is_some() {
            return Some(self.first_row().unwrap_or_default());
        }
        let held = self.first_line.held.get()?;
        let is_of_this = held.doc == self.doc().buffer_id;
        (is_of_this && self.diff_rows().is_none())
            .then(|| self.first_row().unwrap_or_default())
    }

    /// The view goes to a row that was saved, and not to the caret.
    pub fn go_to_saved_row(&self, (offset, into_row): (usize, f64)) {
        let first = &self.first_line;
        first.leave_caret();
        first.place.set(None);
        let offset = self
            .doc()
            .buffer
            .with_untracked(|text| EditorPosition::Offset(offset).to_offset(text));
        let row = (offset, into_row);
        self.begin_with((row != (0, 0.0)).then_some(row));
        self.move_caret_along(self.cursor().get_untracked());
        self.go_to_first_line();
    }

    /// The start of the first row of a view at `y0`, and how much of the row is above it.
    fn row_at(&self, y0: f64) -> (usize, f64) {
        // Of a row above no more is in view than can be from rounding.
        let row = ((y0 + ROUNDING) / self.line_height()).max(0.0) as usize;
        let into_row = (y0 - row as f64 * self.line_height()).max(0.0);
        (self.editor.offset_of_vline(VLine(row)), into_row)
    }

    fn hold(&self, y0: f64) {
        let (offset, into_row) = self.row_at(y0);
        self.first_line.held.set(Some(Held {
            doc: self.doc().buffer_id,
            offset,
            into_row,
            at: y0,
        }));
    }

    /// Where the view shows the first line first, `None` if there is none to go to. A view at the
    /// start of the text stays there.
    fn first_line_top(&self) -> Option<f64> {
        let held = self.first_line.held.get()?;
        let doc = self.doc();
        if held.doc != doc.buffer_id || !doc.loaded() {
            return None;
        }
        if held.at <= 0.0 {
            return Some(0.0);
        }
        let offset = held
            .offset
            .min(doc.buffer.with_untracked(|buffer| buffer.len()));
        // The row within the line is known once the line is laid out.
        self.editor.text_layout(self.editor.line_of_offset(offset));
        let row = self
            .editor
            .vline_of_offset(offset, CursorAffinity::Forward)
            .get();
        Some((row as f64 * self.line_height() + held.into_row).max(0.0))
    }

    /// The view as it is once it is back at its first line. An edit drops the rows that were known
    /// of wrapped lines, and the view goes to where that line is then.
    pub fn view_at_first_line(&self) -> Rect {
        let view = self.viewport().get_untracked();
        if self.diff_rows().is_some() {
            return view;
        }
        self.lay_out_from_first_line(view.height());
        let top = self.first_line_top().unwrap_or(view.y0);
        view + Vec2::new(0.0, top - view.y0)
    }

    fn held_line(&self) -> Option<usize> {
        let held = self.first_line.held.get()?;
        let doc = self.doc();
        let line =
            |buffer: &Buffer| buffer.line_of_offset(held.offset.min(buffer.len()));
        (held.doc == doc.buffer_id).then(|| doc.buffer.with_untracked(line))
    }

    /// How many rows of the first line's own are above the first row.
    fn held_row_within(&self, line: usize) -> usize {
        let Some(held) = self.first_line.held.get() else {
            return 0;
        };
        self.editor.text_layout_trigger(line, false);
        let buffer = &self.doc().buffer;
        let offset = held.offset.min(buffer.with_untracked(|b| b.len()));
        self.editor
            .rvline_of_offset(offset, CursorAffinity::Forward)
            .line_index
    }

    /// Lines above the view have more rows than was known, or fewer.
    fn lines_were_laid_out_above(&self) {
        let first = &self.first_line;
        if !first.is_going.get() && !first.follows_caret.get() {
            self.go_to_first_line();
        }
    }

    /// The rows can be others, or the view is new: goes back to the first line.
    pub(super) fn go_to_first_line(&self) {
        let first = &self.first_line;
        if !self.viewport().get_untracked().is_zero_area()
            && let Some(y0) = first.place.take()
        {
            self.hold(y0);
        }
        // One that looks after the rows before would send a diff back from where it opens.
        first.turn.set(first.turn.get() + 1);
        if self.diff_rows().is_some() || self.first_line_top().is_none() {
            first.is_going.set(false);
            first.across.set(None);
            return;
        }
        first.is_going.set(true);
        // A view that is not on screen goes when it comes there.
        if self.viewport().get_untracked().is_zero_area() {
            return;
        }
        self.look_at_first_line(first.turn.get(), TRIES, false);
    }

    fn look_at_first_line(&self, turn: u64, tries: usize, has_scrolled: bool) {
        let editor = self.clone();
        let look = move || {
            let first = &editor.first_line;
            if first.turn.get() != turn {
                return;
            }
            let view = editor.viewport().get_untracked();
            let y0 = first.scrolled_to.get();
            editor.lay_out_to_first_line(y0, view.height());
            let top = editor.first_line_top();
            let sent_to = first.sent_to.take();
            // Till it is told, the view can be at its line and about to leave it.
            let goes_to = sent_to.map_or(y0, |(to, _)| to);
            let across = first.across.get().unwrap_or(view.x0);
            let is_beside =
                sent_to.is_none() && (across - view.x0).abs() >= ROUNDING;
            if let Some(top) = top
                && (is_beside || (top - goes_to).abs() >= ROUNDING)
                && tries > 0
            {
                first.sent_to.set(Some((top, TOLD_WITHIN)));
                editor.scroll_to().set(Some(Vec2::new(across, top)));
                return editor.look_at_first_line(turn, tries - 1, true);
            }
            if let Some((to, looks)) = sent_to
                && looks > 0
            {
                first.sent_to.set(Some((to, looks - 1)));
                return editor.look_at_first_line(turn, tries, has_scrolled);
            }
            // The content was not yet as high as it will be, and held the view short.
            if let Some(top) = top
                && (top - y0).abs() >= ROUNDING
                && tries > 0
            {
                return editor.look_at_first_line(turn, tries, has_scrolled);
            }
            if first.is_new.take() {
                return editor.look_at_first_line(turn, tries, has_scrolled);
            }
            first.is_going.set(false);
            first.across.set(None);
            if let Some(held) = first.held.get() {
                first.held.set(Some(Held { at: y0, ..held }));
            }
            // It went to the caret before the view was at its line.
            if first.caret_moved.get() {
                if has_scrolled {
                    editor.show_caret.set(());
                }
                editor.follow_caret();
            }
        };
        if !after_layout(self, look) {
            self.first_line.is_going.set(false);
        }
    }

    /// Lays out the lines from where the view is to the first line, if that is near. A view that is
    /// held short of the first line lays out the lines there, which pushes it on by their rows, and
    /// would come only a line nearer at each try.
    fn lay_out_to_first_line(&self, y0: f64, height: f64) {
        let Some(top) = self.first_line_top() else {
            return;
        };
        let Some(first) = self.held_line() else {
            return;
        };
        if top - y0 < ROUNDING || top - y0 > NEAR * height {
            return;
        }
        let row = (y0 / self.line_height()).max(0.0) as usize;
        let from = self.editor.offset_of_vline(VLine(row));
        for line in self.editor.line_of_offset(from)..first {
            self.editor.text_layout(line);
        }
    }

    /// The view has been sent to the caret. The lines it comes to have more rows than was known,
    /// once they are laid out, and push the caret on.
    fn follow_caret(&self) {
        let first = &self.first_line;
        first.caret_turn.set(first.caret_turn.get() + 1);
        first.caret_moved.set(true);
        first.follows_caret.set(false);
        let (tries, wait) = match self.diff_rows() {
            Some(_) => (0, 0),
            None if self.row_is_in_view(self.caret_row()) => (TRIES, TOLD_WITHIN),
            None => {
                first.follows_caret.set(true);
                (TRIES, 0)
            }
        };
        self.look_at_caret(first.caret_turn.get(), None, tries, wait);
    }

    fn caret_row(&self) -> usize {
        let (offset, affinity) =
            self.cursor().with_untracked(|c| (c.offset(), c.affinity()));
        self.editor.vline_of_offset(offset, affinity).get()
    }

    fn row_is_in_view(&self, row: usize) -> bool {
        let y0 = self.first_line.scrolled_to.get();
        let y1 = y0 + self.viewport().with_untracked(|view| view.height());
        let [top, bottom] =
            [row, row + 1].map(|row| row as f64 * self.line_height());
        top > y0 - ROUNDING && bottom < y1 + ROUNDING
    }

    /// Lays out the caret's line and all that can be above it in one view.
    fn lay_out_to_caret(&self) {
        let height = self.viewport().with_untracked(|view| view.height());
        let mut rows = (height / self.line_height()).ceil() as usize;
        let (offset, affinity) =
            self.cursor().with_untracked(|c| (c.offset(), c.affinity()));
        let line = self.editor.line_of_offset(offset);
        self.editor.text_layout(line);
        let caret = self.editor.rvline_of_offset(offset, affinity);
        rows = rows.saturating_sub(caret.line_index + 1);
        for line in (0..line).rev() {
            if rows == 0 {
                break;
            }
            rows = rows.saturating_sub(self.editor.text_layout(line).line_count());
        }
    }

    /// Lays out the lines that a view of `height` shows from the first line on. An edit drops all
    /// rows, and with less of them the content would hold the view above its first line.
    pub fn lay_out_from_first_line(&self, height: f64) {
        // A diff keeps its place by its own means.
        if self.diff_rows().is_some() {
            return;
        }
        let Some(first) = self.held_line() else {
            return;
        };
        // Told to nobody, or the lines on screen are worked out again for each.
        let rows_of =
            |line| self.editor.text_layout_trigger(line, false).line_count();
        let in_view = (height / self.line_height()).ceil() as usize;
        let above = self.held_row_within(first);
        let mut rows = 0;
        for line in first..=self.editor.last_line() {
            if rows > above + in_view {
                return;
            }
            rows += rows_of(line);
        }
    }

    /// `shown` is the row that the view was last sent to, and `wait` how many looks more it can take
    /// till that is told.
    fn look_at_caret(
        &self,
        turn: u64,
        shown: Option<usize>,
        tries: usize,
        wait: usize,
    ) {
        let editor = self.clone();
        let look = move || {
            let first = &editor.first_line;
            // The view goes to its first line, and looks after the caret then.
            if first.caret_turn.get() != turn {
                return;
            }
            if first.is_going.get() {
                first.follows_caret.set(false);
                return;
            }
            if wait > 0 {
                return editor.look_at_caret(turn, shown, tries, wait - 1);
            }
            if tries > 0 && !first.follows_caret.get() {
                // A scroll that came with the move, as by a page, can have led to lines that push
                // the caret out once they are laid out.
                let is_in_view = editor.row_is_in_view(editor.caret_row());
                first.follows_caret.set(!is_in_view);
            }
            if tries > 0 && first.follows_caret.get() {
                editor.lay_out_to_caret();
                let row = editor.caret_row();
                if shown != Some(row) || !editor.row_is_in_view(row) {
                    // The content is as high as the rows that were known at its last layout.
                    if let Some(view) = editor.editor.editor_view_id.get_untracked()
                    {
                        view.request_mark_view_layout_dirty();
                        view.request_layout();
                    }
                    editor.show_caret.set(());
                    let row = Some(row);
                    return editor.look_at_caret(turn, row, tries - 1, TOLD_WITHIN);
                }
            }
            first.caret_moved.set(false);
            first.follows_caret.set(false);
            if shown.is_some() {
                first.held.set(None);
                editor.note_first_line();
            }
        };
        if !after_layout(self, look) {
            self.first_line.caret_moved.set(false);
            self.first_line.follows_caret.set(false);
        }
    }
}

/// Has the view of `editor` keep its first line, from when it is made.
pub fn keep_first_line(editor: RwSignal<EditorData>) {
    // The scroll view is new, and the editor can have been in another one.
    let first = editor.with_untracked(|editor| editor.first_line.clone());
    first.scrolled_to.set(0.0);
    first.sent_to.set(None);
    first.is_new.set(true);
    // Till the new one has told, this is where the one before was.
    let before = editor.with_untracked(EditorData::viewport).get_untracked();
    if first.across.get().is_none() && !before.is_zero_area() {
        first.across.set(Some(before.x0));
    }
    let room = Memo::new(move |_| {
        let viewport = editor.with(EditorData::viewport);
        viewport.with(|viewport| (viewport.width(), viewport.is_zero_area()))
    });
    Effect::new(move |_| {
        let editor = editor.get();
        editor.doc_signal().get().cache_rev.track();
        editor.kind.track();
        editor.editor.es.track();
        editor.common.config.track();
        room.track();
        editor.go_to_first_line();
    });
    let listens = Cell::new(None::<Scope>);
    let cx = Scope::current();
    Effect::new(move |_| {
        let editor = editor.get();
        if let Some(before) = listens.take() {
            before.dispose();
        }
        let cx = cx.create_child();
        listens.set(Some(cx));
        let layouts = editor.editor.lines().layout_event;
        layouts.listen_with(
            cx,
            move |LayoutEvent::CreatedLayout { line, .. }| {
                let layout = |line| editor.editor.text_layout_trigger(line, false);
                if editor.held_line().is_some_and(|held| line < held)
                    && layout(line).line_count() > 1
                {
                    editor.lines_were_laid_out_above();
                }
            },
        );
    });
    let moves_seen = Cell::new(None);
    Effect::new(move |before: Option<()>| {
        let editor = editor.get();
        let cursor = editor.cursor().get();
        let is_there = before.is_none() && !editor.first_line.caret_moved.get();
        if editor.has_moved_along(&moves_seen, &cursor) || is_there {
            return;
        }
        editor.follow_caret();
    });
}
