//! How the two sides of a diff scroll: as one, and with the first line in view held in its place
//! when the rows above it change.

use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};

use floem::{
    kurbo::Point,
    reactive::{
        Memo, RwSignal, Scope, SignalGet, SignalTrack, SignalUpdate, SignalWith,
    },
};
use lapce_core::cursor::{Cursor, CursorAffinity};

use super::{
    EditorData,
    diff_rows::{DiffRows, Place, Side},
    view::{TEXT_FROM, after_layout},
};
use crate::review::{Step, commented::CommentsShown};

/// The rounds of floem's update after which a scroll that was asked for has been carried out and
/// told: one asks the scroll view, one scrolls, one tells of it.
const ROUNDS: usize = 3;

/// How often the sides are helped to where they go.
const TRIES: usize = 3;

/// How far apart two sides can be that stand level. Layouts are of 32 bits, so that a view at the
/// end of its text can be a hair off. A step of one pixel on the finest screens is more.
const HAIR: f64 = 0.1;

/// How far a view can be from where it was sent: the scroll view takes the nearest pixel of the
/// screen, which with Lapce's zoom can be half a pixel off and more.
const ROUNDING: f64 = 1.0;

fn is_near(a: f64, b: f64) -> bool {
    (a - b).abs() < HAIR
}

fn are_near(a: Point, b: Point) -> bool {
    is_near(a.x, b.x) && is_near(a.y, b.y)
}

/// The first line in view as it was when a person last scrolled, or the caret took the view along.
/// It is kept over all that changes the rows after that: worked out anew from where the view came
/// to stand each time, what the scroll view rounds off would add up.
#[derive(Clone, Copy)]
struct Held {
    side: Side,
    line: usize,
    /// The line's row at the view's top, which it can lack for a while.
    within: RowOfLine,
    /// How far into that row the view's top is.
    into_row: f64,
    /// Where the view was sent, or was found.
    at: f64,
    /// Whether the end keeps the view from going down to the line. It gets there once the end lets
    /// it, if till then only the size of the view has changed.
    is_short: bool,
}

/// What the sides are doing. A scroll that is asked for is carried out later, one side can be there
/// before the other, and content whose height is not yet the new one can hold a side short of
/// where it goes. What a side does on the way is not to be taken for a scroll of its own.
#[derive(Clone, Copy)]
enum Going {
    /// Both go to one height.
    To(f64),
    /// Both go to where the difference is shown that one comes to first with the step, at this
    /// height with the rows known so far.
    ToDifference(f64, Step),
    /// One side goes where it wants and the other follows it.
    After { leader: Side, to_caret: bool },
}

/// Where the lines of a side went, for a change of its text.
pub type Moves = Option<Rc<dyn Fn(usize) -> usize>>;

/// The line of `side` that is `from_top` below the top of a view at `top`.
fn line_below_top(
    rows: &DiffRows,
    side: Side,
    from_top: f64,
    top: f64,
    line_height: f64,
) -> Option<Held> {
    let row = ((top + from_top + ROUNDING) / line_height).max(0.0) as usize;
    let Place::Line { line, index } = rows.at(side, row) else {
        return None;
    };
    Some(Held {
        side,
        line,
        within: RowOfLine::Index(index),
        into_row: top - row as f64 * line_height,
        at: top,
        is_short: false,
    })
}

/// The line nearest above a row that has a box or nothing on both sides, and its last row.
fn line_above_box(rows: &DiffRows, row: usize) -> Option<(Side, usize, usize)> {
    let above = |side: Side| {
        let Place::Comment { line: Some(line) } = rows.at(side, row) else {
            return None;
        };
        let last = rows.rows_or_bar(side, line)?.end - 1;
        (last < row).then_some((side, line, last))
    };
    let sides = [Side::Left, Side::Right].into_iter();
    sides.filter_map(above).max_by_key(|(.., last)| *last)
}

/// Which of a line's rows.
#[derive(Clone, Copy, Debug)]
pub enum RowOfLine {
    Index(usize),
    /// The one with this column, whatever the width is.
    With(usize),
}

/// A row that stands in a view, by its line and its place in that.
#[derive(Clone, Copy, Debug)]
pub struct Row {
    pub side: Side,
    pub line: usize,
    pub within: RowOfLine,
    /// How far the view's top is below the row's. Less than 0 for a row further down.
    pub into_row: f64,
}

#[derive(Clone)]
pub struct DiffScroll {
    sides: [EditorData; 2],
    /// The side that is shown without the other.
    alone: Rc<Cell<Option<Side>>>,
    rows: Memo<Rc<DiffRows>>,
    going: RwSignal<Option<Going>>,
    /// Counts what is set in `going`, so that nobody looks after what has been given up.
    turn: Rc<Cell<u64>>,
    /// The rounds since a scroll was last asked for.
    quiet: Rc<Cell<usize>>,
    /// The side whose caret has moved, until the rows of the text it moved in are there. The view
    /// of that side goes to the caret.
    caret_moved: Rc<Cell<Option<Side>>>,
    held: Rc<Cell<Option<Held>>>,
    /// The rows that `held` is of.
    held_in: Rc<RefCell<Rc<DiffRows>>>,
    /// The height of the lower view when it was last on screen.
    seen_height: Rc<Cell<f64>>,
    /// How far they were scrolled sideways then.
    seen_across: Rc<Cell<f64>>,
    /// Set while the views are new or not on screen: they go to `held` once they are there.
    is_to_go: Rc<Cell<bool>>,
    /// The side whose caret was put somewhere in that time: they go there instead.
    caret_waits: Rc<Cell<Option<Side>>>,
    /// Set when changes have come, after which the rows can be as before.
    changes_came: RwSignal<()>,
    /// Where the lines went, for a change of the rows to those of another text.
    pub moved: Rc<RefCell<[Moves; 2]>>,
    /// Set for a diff that opens at the difference that one comes to first with the step, and has no
    /// views yet.
    is_to_open: Rc<Cell<Option<Step>>>,
    /// How far they are to be scrolled sideways once they are at `held`, if not as they are.
    to_across: Rc<Cell<Option<f64>>>,
    /// Set for a change of the rows after which the view does not keep its first line.
    pub leaves_view: Rc<Cell<bool>>,
    comments: CommentsShown,
}

impl DiffScroll {
    pub fn new(
        cx: Scope,
        sides: [EditorData; 2],
        rows: Memo<Rc<DiffRows>>,
        comments: CommentsShown,
        rows_are_current: impl Fn() -> bool + Clone + 'static,
    ) -> Self {
        let scroll = Self {
            sides,
            alone: Rc::default(),
            rows,
            going: cx.create_rw_signal(None),
            turn: Rc::default(),
            quiet: Rc::default(),
            caret_moved: Rc::default(),
            held: Rc::default(),
            held_in: Rc::default(),
            seen_height: Rc::default(),
            seen_across: Rc::default(),
            is_to_go: Rc::default(),
            caret_waits: Rc::default(),
            changes_came: cx.create_rw_signal(()),
            moved: Rc::default(),
            leaves_view: Rc::default(),
            is_to_open: Rc::default(),
            to_across: Rc::default(),
            comments,
        };
        scroll.scroll_as_one(cx);
        scroll.watch_carets(cx, rows_are_current.clone());
        scroll.keep_first_line(cx, rows_are_current);
        scroll
    }

    /// Has one side be shown without the other, or both with `None`.
    pub fn show_alone(&self, side: Option<Side>) {
        self.alone.set(side);
    }

    /// The editor that is shown for a side, which is the other one if that is alone.
    fn shown(&self, side: Side) -> &EditorData {
        &self.sides[self.alone.get().unwrap_or(side) as usize]
    }

    /// Gives up where the sides go and what they hold.
    pub fn stop(&self) {
        self.turn.set(self.turn.get() + 1);
        self.going.set(None);
        self.held.set(None);
        self.caret_waits.set(None);
        self.is_to_go.set(false);
        self.is_to_open.set(None);
        self.to_across.set(None);
    }

    fn view_origin(&self, side: Side) -> Point {
        self.shown(side)
            .viewport()
            .with_untracked(|viewport| viewport.origin())
    }

    /// The height of the lower view, 0 before both are laid out.
    fn view_height(&self) -> f64 {
        let height = |side: &EditorData| {
            side.viewport().with_untracked(|viewport| viewport.height())
        };
        height(self.shown(Side::Left)).min(height(self.shown(Side::Right)))
    }

    fn scroll(&self, side: Side, to: Point) {
        self.quiet.set(0);
        self.shown(side).scroll_to().set(Some(to.to_vec2()));
    }

    fn scroll_both(&self, top: f64) {
        for side in Side::BOTH {
            let x = self.to_across.get().unwrap_or(self.view_origin(side).x);
            self.scroll(side, Point::new(x, top));
        }
    }

    /// Whether the views are on their way to a place.
    pub fn is_going(&self) -> bool {
        self.is_to_go.get() || self.going.get_untracked().is_some()
    }

    /// Whether they go somewhere without a scroll of a person's own.
    pub fn is_going_to_a_place(&self) -> bool {
        let going = self.going.get_untracked();
        self.is_to_go.get()
            || matches!(going, Some(Going::To(_) | Going::ToDifference(..)))
    }

    pub fn is_going_to_a_caret(&self) -> bool {
        let going = self.going.get_untracked();
        matches!(going, Some(Going::After { to_caret: true, .. }))
    }

    /// Tells of each end of a way to a place.
    pub fn track_going(&self) {
        self.going.track();
    }

    fn go(&self, going: Going) {
        self.turn.set(self.turn.get() + 1);
        self.quiet.set(0);
        self.going.set(Some(going));
        self.look(TRIES);
    }

    /// Looks where the sides are once the scrolls that were asked for have been carried out, and
    /// helps if they are not where they go.
    fn look(&self, tries: usize) {
        let scroll = self.clone();
        let turn = self.turn.get();
        let look = move || {
            if scroll.turn.get() != turn {
                return;
            }
            scroll.quiet.set(scroll.quiet.get() + 1);
            if scroll.quiet.get() < ROUNDS {
                return scroll.look(tries);
            }
            if tries == 0 || scroll.is_there(tries) {
                scroll.to_across.set(None);
                scroll.going.set(None);
            } else {
                scroll.look(tries - 1);
            }
        };
        if !after_layout(self.shown(Side::Right), look) {
            self.going.set(None);
        }
    }

    fn is_there(&self, tries: usize) -> bool {
        match self.going.get_untracked() {
            None => true,
            Some(Going::To(top) | Going::ToDifference(top, _)) => {
                let across = self.to_across.get();
                let is_there = Side::BOTH.iter().all(|side| {
                    let Point { x, y } = self.view_origin(*side);
                    (y - top).abs() < ROUNDING
                        && across.is_none_or(|across| (x - across).abs() < ROUNDING)
                });
                if !is_there {
                    if tries == 1 && across.is_some() {
                        // One of them cannot go as far.
                        let [a, b] = Side::BOTH.map(|side| self.view_origin(side).x);
                        self.to_across.set(Some(a.min(b)));
                    }
                    self.scroll_both(top);
                }
                is_there
            }
            // The scrolls asked for before can have come after the caret.
            Some(Going::After { leader, to_caret })
                if to_caret && tries == TRIES =>
            {
                self.quiet.set(0);
                self.shown(leader).show_caret.set(());
                false
            }
            Some(Going::After { leader, .. }) => {
                let follower = leader.other();
                let [to, at] = [leader, follower].map(|side| self.view_origin(side));
                match tries {
                    _ if are_near(to, at) => return true,
                    // The follower cannot go as far.
                    1 => self.scroll(leader, at),
                    _ => self.scroll(follower, to),
                }
                false
            }
        }
    }

    /// Has each side follow when the other is scrolled.
    fn scroll_as_one(&self, cx: Scope) {
        let scroll = self.clone();
        cx.create_effect(move |before: Option<[Point; 2]>| {
            let now = scroll
                .sides
                .each_ref()
                .map(|side| side.viewport().get().origin());
            let now = match scroll.alone.get() {
                Some(side) => [now[side as usize]; 2],
                None => now,
            };
            let before = before.unwrap_or_default();
            // What the old side says then has no line that stands level with one of the file.
            if scroll.sides[0].doc().is_unreadable.get() {
                return now;
            }
            if scroll.view_height() <= 0.0 {
                if scroll.held.get().is_some() {
                    scroll.is_to_go.set(true);
                }
                return now;
            }
            scroll.seen_height.set(scroll.view_height());
            scroll.seen_across.set(now[1].x);
            if let Some(step) = scroll.is_to_open.take() {
                scroll.open_at_difference(step);
                return now;
            }
            if let Some(leader) = scroll.caret_waits.take() {
                scroll.go(Going::After {
                    leader,
                    to_caret: true,
                });
                return now;
            }
            if scroll.is_to_go.take() {
                scroll.go_to_first_line();
                return now;
            }
            let has_moved =
                |side: Side| !are_near(now[side as usize], before[side as usize]);
            match scroll.going.get() {
                Some(Going::To(_) | Going::ToDifference(..)) => {}
                Some(Going::After { leader, .. }) => {
                    if has_moved(leader) {
                        scroll.scroll(leader.other(), now[leader as usize]);
                    }
                }
                None if !are_near(now[0], now[1])
                    && Side::BOTH.into_iter().any(has_moved) =>
                {
                    let leader = Side::right(has_moved(Side::Right));
                    scroll.held.set(None);
                    scroll.go(Going::After {
                        leader,
                        to_caret: false,
                    });
                    scroll.scroll(leader.other(), now[leader as usize]);
                }
                None => scroll.note_first_line(),
            }
            now
        });
    }

    fn watch_carets(
        &self,
        cx: Scope,
        rows_are_current: impl Fn() -> bool + Clone + 'static,
    ) {
        for side in Side::BOTH {
            let scroll = self.clone();
            let rows_are_current = rows_are_current.clone();
            let editor = self.sides[side as usize].clone();
            let moves_seen = Cell::new(None);
            cx.create_effect(move |before: Option<()>| {
                let cursor = editor.cursor().get();
                let has_moved_along = editor.has_moved_along(&moves_seen, &cursor);
                if before.is_none() || has_moved_along {
                    return;
                }
                if scroll.is_to_go.take() || scroll.view_height() <= 0.0 {
                    scroll.held.set(None);
                    scroll.caret_waits.set(Some(side));
                }
                scroll.caret_moved.set(Some(side));
                if scroll.going.with_untracked(|going| going.is_some()) {
                    scroll.go(Going::After {
                        leader: side,
                        to_caret: true,
                    });
                }
                if rows_are_current() {
                    scroll.carets_have_their_rows();
                }
            });
        }
    }

    /// Shows the first row of the difference that one comes to first with `step`, in a diff that
    /// opens. A caret can be far from it, where the side has no line above the difference.
    ///
    /// The views can still stand where they were beside an empty text, and be pushed from there.
    pub fn open_at_difference(&self, step: Step) {
        /// What is shown above it, if it is not in view from the top.
        const ABOVE: usize = 3;

        let height = self.view_height();
        if height == 0.0 {
            // The rows are others once the views have a width.
            self.is_to_open.set(Some(step));
            return;
        }
        let rows = self.rows.get_untracked();
        let mut changes = rows.changes();
        let shown = match step {
            Step::Next => {
                changes.next().map(|rows| (rows.start, rows.start + ABOVE))
            }
            Step::Previous => {
                // The caret was put on the last one of its side, and a syntax tree that has come
                // since cuts it.
                let editor = self.shown(Side::Right);
                let caret = editor.cursor().with_untracked(Cursor::offset);
                let caret = editor.editor.line_of_offset(caret);
                let mut all = editor.differences().into_iter().rev().peekable();
                let last = all.peek().cloned();
                let last = all.find(|of| of.lines.0 == caret).or(last);
                let last =
                    last.map(|last| last.rows).or_else(|| changes.next_back());
                last.map(|rows| (rows.start, rows.end))
            }
        };
        let Some((row, end)) = shown else {
            return;
        };
        let line_height = self.line_height();
        let fits = end as f64 * line_height <= height;
        let first = if fits { 0 } else { row.saturating_sub(ABOVE) };
        self.leave_carets();
        let top = first as f64 * line_height;
        // The change to these rows can still be on its way to `follow_change`.
        self.held.set(self.first_line(&rows, top, line_height));
        self.scroll_both(top);
        self.go(Going::ToDifference(top, step));
    }

    fn line_height(&self) -> f64 {
        self.sides[1].line_height()
    }

    /// The first row in view.
    pub fn first_row(&self) -> Option<Row> {
        let view = self.view();
        let held = match self.held.get() {
            // Another one can be held, further down.
            Some(held) if held.into_row >= 0.0 || view.is_empty() => held,
            _ => {
                let rows = self.held_in.borrow();
                self.first_line(&rows, view.start, self.line_height())?
            }
        };
        Some(Row {
            side: held.side,
            line: held.line,
            within: held.within,
            into_row: held.into_row,
        })
    }

    /// The first row in view that is of a line, for a view that hides none.
    pub fn first_line_in_view(&self) -> Option<Row> {
        let first = self.first_row()?;
        let rows = self.held_in.borrow();
        let row = self.row_at_top(&rows, &first)?;
        if matches!(rows.at(first.side, row), Place::Line { .. }) {
            return Some(first);
        }
        let line_at = |row| {
            let mut sides = [Side::Right, Side::Left].into_iter();
            sides.find_map(|side| match rows.at(side, row) {
                Place::Line { line, index } => Some(Row {
                    side,
                    line,
                    within: RowOfLine::Index(index),
                    into_row: 0.0,
                }),
                _ => None,
            })
        };
        (row..rows.height()).find_map(line_at).or(Some(first))
    }

    /// The row that is in view where `held` is the first one.
    fn row_at_top(&self, rows: &DiffRows, held: &Row) -> Option<usize> {
        let at = rows.rows_or_bar(held.side, held.line)?;
        let index = self.index_of(held.side, held.line, held.within);
        // The view can begin in a box, further down.
        let below = (held.into_row.max(0.0) / self.line_height()) as usize;
        Some(at.start + index.min(at.len() - 1) + below)
    }

    /// Has the view go to where a row stands as told, or to the top without one.
    pub fn open_at_row(&self, row: Option<Row>, across: f64) {
        self.leave_carets();
        self.to_across.set(Some(across));
        let rows = self.rows.get_untracked();
        let held = match row {
            Some(row) => Some(Held {
                side: row.side,
                line: row.line,
                within: row.within,
                into_row: row.into_row,
                at: 0.0,
                is_short: false,
            }),
            None => self.first_line(&rows, 0.0, self.line_height()),
        };
        self.held.set(held);
        self.held_in.replace(rows);
        if self.view_height() <= 0.0 {
            self.is_to_go.set(true);
        } else {
            self.go_to_first_line();
        }
    }

    /// Other texts are about to be shown, from the start of their lines.
    pub fn texts_are_new(&self) {
        self.to_across.set(Some(-TEXT_FROM));
    }

    /// How far the views are scrolled sideways, or are to be.
    pub fn across(&self) -> f64 {
        self.to_across.get().unwrap_or(self.seen_across.get())
    }

    pub fn open_at_caret(&self, side: Side) {
        if self.view_height() <= 0.0 {
            self.held.set(None);
            self.caret_waits.set(Some(side));
        } else {
            self.go(Going::After {
                leader: side,
                to_caret: true,
            });
        }
    }

    /// The rows that [`Self::view`] is of.
    pub fn rows_in_view(&self) -> Rc<DiffRows> {
        self.held_in.borrow().clone()
    }

    /// The heights that the views show, or go to, or showed when they were last on screen.
    pub fn view(&self) -> Range<f64> {
        let rows = self.held_in.borrow();
        let is_there = self.view_height() > 0.0 && !self.is_to_go.get();
        let top = match self.held.get() {
            Some(held) if is_there => held.at,
            Some(held) => self
                .moved_first_line(held, &rows, &Default::default())
                .map_or(0.0, |held| held.at),
            None => self.view_origin(Side::Right).y,
        };
        top..top + self.seen_height.get()
    }

    /// The first row of the new side in view, or one further down that it is known by. None at the
    /// top.
    pub fn first_row_of_the_file(&self) -> Option<Row> {
        let row_of = |line, within, into_row| Row {
            side: Side::Right,
            line,
            within,
            into_row,
        };
        let view = self.view();
        let rows = self.held_in.borrow();
        let line_height = self.sides[1].line_height();
        let held = match self.held.get() {
            Some(held) if held.into_row >= 0.0 => held,
            Some(held) if held.side == Side::Right && view.is_empty() => {
                return Some(row_of(held.line, held.within, held.into_row));
            }
            _ => self.first_line(&rows, view.start, line_height)?,
        };
        let first = self.row_at_top(
            &rows,
            &Row {
                side: held.side,
                line: held.line,
                within: held.within,
                into_row: held.into_row,
            },
        )?;
        let is_bar = matches!(rows.at(Side::Right, first), Place::Bar { .. });
        if first == 0 && held.into_row <= 0.0 && !is_bar {
            return None;
        }
        let shown = (first..rows.height()).find_map(|row| {
            let into_row = match row == first {
                true if held.into_row > 0.0 => held.into_row % line_height,
                true => held.into_row,
                false => 0.0,
            };
            match rows.at(Side::Right, row) {
                Place::Line { line, index } => {
                    Some(row_of(line, RowOfLine::Index(index), into_row))
                }
                _ => None,
            }
        });
        shown.or_else(|| {
            let mut bars = rows.bars();
            let bar = bars.find(|bar| bar.0 >= first)?;
            Some(row_of(bar.1[1], RowOfLine::Index(0), 0.0))
        })
    }

    fn leave_carets(&self) {
        for side in &self.sides {
            side.first_line.leave_caret();
        }
        self.caret_moved.set(None);
        self.is_to_go.set(false);
        self.caret_waits.set(None);
    }

    /// The rows are those of the text the carets are in.
    fn carets_have_their_rows(&self) {
        let caret_moved = self.caret_moved.clone();
        if !after_layout(self.shown(Side::Right), move || caret_moved.set(None)) {
            self.caret_moved.set(None);
        }
    }

    /// Scrolls so that the first line in view stays the first when lines above it get other rows,
    /// or other lines come into the rows as they are.
    fn keep_first_line(
        &self,
        cx: Scope,
        rows_are_current: impl Fn() -> bool + 'static,
    ) {
        let scroll = self.clone();
        let config = self.sides[1].common.config;
        let line_height = cx
            .create_memo(move |_| config.with(|config| config.editor.line_height()));
        cx.create_effect(move |before: Option<(Rc<DiffRows>, f64)>| {
            let now = scroll.rows.get();
            let line_height = line_height.get() as f64;
            scroll.changes_came.track();
            let moved = scroll.moved.take();
            let leaves_view = scroll.leaves_view.take();
            if let Some((before, height_before)) = before
                && (before != now
                    || height_before != line_height
                    || moved.iter().any(Option::is_some))
            {
                // An edit changes the rows once before its changes have come, too.
                let is_same_text =
                    rows_are_current() && moved.iter().all(Option::is_none);
                if (!is_same_text || !now.has_the_lines_of(&before))
                    && scroll.held.get().is_some_and(|held| held.is_short)
                {
                    scroll.held.set(None);
                }
                scroll.follow_change(
                    (&before, height_before),
                    &now,
                    &moved,
                    leaves_view,
                );
                // Till the changes have come the end can be nearer than it will be.
                if !rows_are_current()
                    && let Some(held) = scroll.held.get()
                {
                    let is_short = false;
                    scroll.held.set(Some(Held { is_short, ..held }));
                }
            }
            scroll.held_in.replace(now.clone());
            (now, line_height)
        });
    }

    /// The rows are about to be those of the changes that came last.
    pub fn changes_have_come(&self) {
        self.changes_came.set(());
        self.carets_have_their_rows();
    }

    /// The views of the sides are made anew, and are to show what they showed.
    pub fn views_are_new(&self) {
        let is_to_go = self.held.get().is_some();
        self.is_to_go.set(is_to_go);
        if is_to_go {
            self.to_across.set(Some(self.across()));
        }
    }

    /// The place of `other`, for views beside its own.
    pub fn copy_place(&self, other: &DiffScroll) {
        self.held.set(other.held.get());
        self.seen_across.set(other.across());
        self.held_in.replace(other.held_in.borrow().clone());
        self.views_are_new();
    }

    /// Both views stand still.
    fn note_first_line(&self) {
        let top = self.view_origin(Side::Right).y;
        let is_there = |held: Held| (held.at - top).abs() < ROUNDING;
        if !self.held.get().is_some_and(is_there) {
            let line_height = self.line_height();
            let rows = self.held_in.borrow();
            self.held.set(self.first_line(&rows, top, line_height));
        }
    }

    fn go_to_first_line(&self) {
        let rows = self.held_in.borrow().clone();
        let line = self.held.take().and_then(|held| {
            self.moved_first_line(held, &rows, &Default::default())
        });
        self.held.set(line);
        if let Some(line) = line {
            self.scroll_both(line.at);
            self.go(Going::To(line.at));
        }
    }

    fn follow_change(
        &self,
        (before, height_before): (&DiffRows, f64),
        now: &DiffRows,
        moved: &[Moves; 2],
        leaves_view: bool,
    ) {
        // Line numbers of more digits can leave the text less width as soon as it is there.
        if let Some(Going::ToDifference(_, step)) = self.going.get_untracked() {
            return self.open_at_difference(step);
        }
        let scale = self.line_height() / height_before;
        let scaled = |held: Held| Held {
            into_row: held.into_row * scale,
            ..held
        };
        if leaves_view {
            self.held.set(None);
        } else if self.is_to_go.get() || self.view_height() <= 0.0 {
            let line = self.held.take().map(scaled);
            let line = line.and_then(|line| self.moved_first_line(line, now, moved));
            self.held.set(line);
            self.is_to_go.set(line.is_some());
        } else {
            // The rows can change more than once before the view is where it was sent.
            let top = match self.going.get_untracked() {
                Some(Going::To(top) | Going::ToDifference(top, _)) => top,
                Some(Going::After { leader, .. }) => self.view_origin(leader).y,
                None => self.view_origin(Side::Right).y,
            };
            // The row of a caret is held for the way there, and for comments that come after it.
            // What a person does there leaves the first line in its place.
            let boxes = |rows: &DiffRows| -> usize {
                rows.boxes().map(|of| of.height).sum()
            };
            let holds_caret = self.going.with_untracked(Option::is_some)
                || boxes(now) > boxes(before) && !self.comments.has_one_open();
            let pressed = self.pressed_line(before, top, height_before);
            let pressed = pressed.filter(|_| boxes(now) < boxes(before));
            let pressed = pressed.or_else(|| {
                Side::BOTH.into_iter().find_map(|side| {
                    let stays = self.sides[side as usize].line_that_stays.get()?;
                    line_below_top(before, side, stays, top, height_before)
                })
            });
            let is_pressed = pressed.is_some();
            let line = self
                .held
                .take()
                .filter(|held| (held.at - top).abs() < ROUNDING)
                .filter(|held| held.into_row >= 0.0 || holds_caret)
                .filter(|_| !is_pressed)
                .or(pressed)
                .or_else(|| self.first_line(before, top, height_before))
                .map(scaled)
                .and_then(|line| self.moved_first_line(line, now, moved));
            if let Some(line) = line {
                self.held.set(Some(line));
                if (line.at - top).abs() >= ROUNDING {
                    self.scroll_both(line.at);
                    self.go(Going::To(line.at));
                }
            }
        }
        if let Some(leader) = self.caret_moved.get() {
            self.go(Going::After {
                leader,
                to_caret: true,
            });
        }
    }

    /// The line under a press that has these rows change.
    fn pressed_line(
        &self,
        rows: &DiffRows,
        top: f64,
        line_height: f64,
    ) -> Option<Held> {
        Side::BOTH.into_iter().find_map(|side| {
            let from_top = self.sides[side as usize].press_that_closes.take()?;
            line_below_top(rows, side, from_top, top, line_height)
        })
    }

    /// The first line of a view at `top`.
    fn first_line(
        &self,
        rows: &DiffRows,
        top: f64,
        line_height: f64,
    ) -> Option<Held> {
        // Of a row above no more is in view than can be from rounding.
        let row = ((top + ROUNDING) / line_height).max(0.0) as usize;
        let into_row = (top - row as f64 * line_height).max(0.0);
        let into_row = if into_row < ROUNDING { 0.0 } else { into_row };
        let line_at = |side: Side| match rows.at(side, row) {
            Place::Line { line, .. } => Some(line),
            Place::Bar { .. } => {
                let bar = rows.bars().find(|bar| bar.0 == row)?;
                Some(bar.1[side as usize])
            }
            _ => None,
        };
        let mut sides = [Side::Right, Side::Left].into_iter();
        let found = sides.find_map(|side| Some((side, line_at(side)?)));
        let (side, line, index, into_row) = match found {
            Some((side, line)) => {
                let index = row - rows.rows_or_bar(side, line)?.start;
                (side, line, index, into_row)
            }
            None => {
                let (side, line, last) = line_above_box(rows, row)?;
                let into_row = top - last as f64 * line_height;
                // Its last row, however many it gets.
                (side, line, usize::MAX, into_row)
            }
        };
        Some(Held {
            side,
            line,
            within: RowOfLine::Index(index),
            into_row,
            at: top,
            is_short: false,
        })
    }

    /// `held` after a change to `rows`, and to the text as `moved` says, with the height at which
    /// it is the first line again. For a line that is gone it is the next one that is shown.
    fn moved_first_line(
        &self,
        held: Held,
        rows: &DiffRows,
        moved: &[Moves; 2],
    ) -> Option<Held> {
        let side = held.side;
        let moves = &moved[side as usize];
        let line = moves.as_ref().map_or(held.line, |to| to(held.line));
        let (line, at) = match rows.rows_or_bar(side, line) {
            Some(at) => (line, at),
            None => {
                let next = rows.shown(side, line, true)?;
                (next, rows.rows_or_bar(side, next)?)
            }
        };
        let index = self.index_of(side, line, held.within);
        let row = at.start + index.min(at.len() - 1);
        let wanted = row as f64 * self.line_height() + held.into_row;
        let at = wanted.min(self.end(rows)).max(0.0);
        let is_short = wanted - at >= ROUNDING;
        Some(Held {
            line,
            at,
            is_short,
            ..held
        })
    }

    fn index_of(&self, side: Side, line: usize, within: RowOfLine) -> usize {
        let editor = &self.sides[side as usize].editor;
        match within {
            RowOfLine::Index(index) => index,
            RowOfLine::With(_) if line > editor.last_line() => 0,
            RowOfLine::With(col) => {
                editor.text_layout(line);
                let offset = editor.offset_of_line_col(line, col);
                let affinity = CursorAffinity::Forward;
                editor.rvline_of_offset(offset, affinity).line_index
            }
        }
    }

    /// How far a side that shows `rows` can be scrolled down.
    fn end(&self, rows: &DiffRows) -> f64 {
        let side = self.shown(Side::Right);
        let style = side.editor.es;
        let last =
            match style.with_untracked(|style| style.scroll_beyond_last_line()) {
                true => side.line_height(),
                false => side.viewport().get_untracked().height(),
            };
        (rows.height() as f64 * side.line_height() - last).max(0.0)
    }
}
