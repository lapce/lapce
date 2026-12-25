//! How the two sides of a diff scroll: as one, and with the first line in view held in its place
//! when the rows above it change.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use floem::{
    kurbo::{Point, Vec2},
    reactive::{
        Memo, RwSignal, Scope, SignalGet, SignalTrack, SignalUpdate, SignalWith,
    },
};

use super::{
    EditorData,
    diff_lines::{Moved, moved_line},
    diff_rows::{DiffRows, Place, Side},
    view::after_layout,
};

/// The rounds of floem's update after which a scroll that was asked for has been carried out and
/// told: one asks the scroll view, one scrolls, one tells of it.
const ROUNDS: usize = 3;

/// How often the sides are helped to where they go.
const TRIES: usize = 3;

/// How far apart two heights can be that are meant to be one. Layouts are of 32 bits, so that a
/// view at the end of its text can be a hair to either side of a row's top.
const HAIR: f64 = 0.1;

fn is_near(a: f64, b: f64) -> bool {
    (a - b).abs() < HAIR
}

fn are_near(a: Point, b: Point) -> bool {
    is_near(a.x, b.x) && is_near(a.y, b.y)
}

/// What the sides are doing. A scroll that is asked for is carried out later, one side can be there
/// before the other, and content whose height is not yet the new one can hold a side short of
/// where it goes. What a side does on the way is not to be taken for a scroll of its own.
#[derive(Clone, Copy)]
enum Going {
    /// Both go to one height.
    To(f64),
    /// One side goes where it wants and the other follows it.
    After { leader: Side, to_caret: bool },
}

#[derive(Clone)]
pub struct DiffScroll {
    sides: [EditorData; 2],
    rows: Memo<Rc<DiffRows>>,
    going: RwSignal<Option<Going>>,
    /// Counts what is set in `going`, so that nobody looks after what has been given up.
    turn: Rc<Cell<u64>>,
    /// The rounds since a scroll was last asked for.
    quiet: Rc<Cell<usize>>,
    /// The side whose caret has moved, until the rows of the text it moved in are there. The view
    /// of that side goes to the caret.
    caret_moved: Rc<Cell<Option<Side>>>,
    /// Where the lines went, for a change of the rows to those of another text.
    pub moved: Rc<RefCell<[Moved; 2]>>,
    /// The row to open at, of a diff that has no views yet.
    opens_at: Rc<Cell<Option<usize>>>,
    /// Set for a change of the rows after which the view does not keep its first line.
    pub leaves_view: Rc<Cell<bool>>,
}

impl DiffScroll {
    pub fn new(
        cx: Scope,
        sides: [EditorData; 2],
        rows: Memo<Rc<DiffRows>>,
        rows_are_current: impl Fn() -> bool + Clone + 'static,
    ) -> Self {
        let scroll = Self {
            sides,
            rows,
            going: cx.create_rw_signal(None),
            turn: Rc::default(),
            quiet: Rc::default(),
            caret_moved: Rc::default(),
            moved: Rc::default(),
            leaves_view: Rc::default(),
            opens_at: Rc::default(),
        };
        scroll.scroll_as_one(cx);
        scroll.watch_carets(cx, rows_are_current);
        scroll.keep_first_line(cx);
        scroll
    }

    fn view_origin(&self, side: Side) -> Point {
        self.sides[side as usize]
            .viewport()
            .with_untracked(|viewport| viewport.origin())
    }

    /// The height of the lower view, 0 before both are laid out.
    fn view_height(&self) -> f64 {
        let height = |side: &EditorData| {
            side.viewport().with_untracked(|viewport| viewport.height())
        };
        height(&self.sides[0]).min(height(&self.sides[1]))
    }

    fn scroll(&self, side: Side, to: Point) {
        self.quiet.set(0);
        let side = &self.sides[side as usize];
        side.scroll_to().set(Some(to.to_vec2()));
    }

    fn scroll_both(&self, top: f64) {
        for side in Side::BOTH {
            let Vec2 { x, .. } = self.view_origin(side).to_vec2();
            self.scroll(side, Point::new(x, top));
        }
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
                scroll.going.set(None);
            } else {
                scroll.look(tries - 1);
            }
        };
        if !after_layout(&self.sides[1], look) {
            self.going.set(None);
        }
    }

    fn is_there(&self, tries: usize) -> bool {
        match self.going.get_untracked() {
            None => true,
            Some(Going::To(top)) => {
                let is_there = Side::BOTH
                    .iter()
                    .all(|side| is_near(self.view_origin(*side).y, top));
                if !is_there {
                    self.scroll_both(top);
                }
                is_there
            }
            // The scrolls asked for before can have come after the caret.
            Some(Going::After { leader, to_caret })
                if to_caret && tries == TRIES =>
            {
                self.quiet.set(0);
                self.sides[leader as usize].show_caret.set(());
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
            let before = before.unwrap_or_default();
            if scroll.view_height() > 0.0
                && let Some(row) = scroll.opens_at.take()
            {
                scroll.open_at(row);
                return now;
            }
            let has_moved =
                |side: Side| !are_near(now[side as usize], before[side as usize]);
            match scroll.going.get() {
                Some(Going::To(_)) => {}
                Some(Going::After { leader, .. }) => {
                    if has_moved(leader) {
                        scroll.scroll(leader.other(), now[leader as usize]);
                    }
                }
                None if !are_near(now[0], now[1])
                    && Side::BOTH.into_iter().any(has_moved) =>
                {
                    let leader = Side::right(has_moved(Side::Right));
                    scroll.go(Going::After {
                        leader,
                        to_caret: false,
                    });
                    scroll.scroll(leader.other(), now[leader as usize]);
                }
                None => {}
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
            let cursor = self.sides[side as usize].cursor();
            cx.create_effect(move |before: Option<()>| {
                cursor.track();
                if before.is_none() {
                    return;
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

    /// Shows `row`, the first of the first difference of a diff that opens. A caret can be far from
    /// it, where the side has no line above the difference.
    pub fn open_at(&self, row: usize) {
        /// What is shown above it, if it is not in view from the top.
        const ABOVE: usize = 3;

        let height = self.view_height();
        if height == 0.0 {
            self.opens_at.set(Some(row));
            return;
        }
        let line_height = self.sides[1].line_height();
        let fits = (row + ABOVE) as f64 * line_height <= height;
        let first = if fits { 0 } else { row.saturating_sub(ABOVE) };
        self.caret_moved.set(None);
        self.scroll_both(first as f64 * line_height);
        self.go(Going::To(first as f64 * line_height));
    }

    /// The rows are those of the text the carets are in.
    pub fn carets_have_their_rows(&self) {
        let caret_moved = self.caret_moved.clone();
        if !after_layout(&self.sides[1], move || caret_moved.set(None)) {
            self.caret_moved.set(None);
        }
    }

    /// Scrolls so that the first line in view stays the first when lines above it get other rows.
    fn keep_first_line(&self, cx: Scope) {
        let scroll = self.clone();
        // The line that was kept last, and the height the view had with it. A width can come to the
        // two sides one after the other, and the line is to be the same for both.
        let kept: Cell<Option<(f64, Side, usize)>> = Cell::new(None);

        cx.create_effect(move |before: Option<Rc<DiffRows>>| {
            let now = scroll.rows.get();
            let moved = scroll.moved.take();
            let leaves_view = scroll.leaves_view.take();
            let Some(before) = before.filter(|before| *before != now) else {
                return now;
            };
            if !leaves_view {
                // The rows can change more than once before the view is where it was sent.
                let top = match scroll.going.get_untracked() {
                    Some(Going::To(top)) => top,
                    Some(Going::After { leader, .. }) => {
                        scroll.view_origin(leader).y
                    }
                    None => scroll.view_origin(Side::Right).y,
                };
                let first =
                    scroll.first_line_kept(&before, &now, &moved, top, kept.take());
                if let Some((to, ..)) = first {
                    kept.set(first);
                    if !is_near(to, top) {
                        scroll.scroll_both(to);
                        scroll.go(Going::To(to));
                    }
                }
            }
            if let Some(leader) = scroll.caret_moved.get() {
                scroll.go(Going::After {
                    leader,
                    to_caret: true,
                });
            }
            now
        });
    }

    /// Where the view at `top` has to go so that its first line stays the first, with the side and
    /// the number of that line `now`.
    fn first_line_kept(
        &self,
        before: &DiffRows,
        now: &DiffRows,
        moved: &[Moved; 2],
        top: f64,
        kept: Option<(f64, Side, usize)>,
    ) -> Option<(f64, Side, usize)> {
        let line_height = self.sides[1].line_height();
        let row = ((top + HAIR) / line_height).max(0.0) as usize;
        let line_at = |side: Side| match before.at(side, row) {
            Place::Line { line, .. } => Some(line),
            Place::Bar { .. } => {
                let bar = before.bars().find(|bar| bar.0 == row)?;
                Some(bar.1[side as usize])
            }
            _ => None,
        };
        let (side, line) = kept
            .filter(|(at, side, line)| {
                is_near(*at, top) && line_at(*side) == Some(*line)
            })
            .map(|(_, side, line)| (side, line))
            .or_else(|| {
                let mut sides = [Side::Right, Side::Left].into_iter();
                sides.find_map(|side| Some((side, line_at(side)?)))
            })?;
        let line_now = moved_line(&moved[side as usize], line);
        let rows_of = |rows: &DiffRows, line: usize| {
            rows.rows_or_bar(side, line)
                .or_else(|| rows.rows_or_bar(side, rows.shown(side, line, true)?))
        };
        let (old, new) = (rows_of(before, line)?, rows_of(now, line_now)?);
        // The line can have fewer rows than there were above the view.
        let row_now = new.start + (row - old.start).min(new.len() - 1);
        let to = top + (row_now as f64 - row as f64) * line_height;
        Some((to.min(self.end(now)).max(0.0), side, line_now))
    }

    /// How far a side that shows `rows` can be scrolled down.
    fn end(&self, rows: &DiffRows) -> f64 {
        let side = &self.sides[1];
        let style = side.editor.es;
        let last =
            match style.with_untracked(|style| style.scroll_beyond_last_line()) {
                true => side.line_height(),
                false => side.viewport().get_untracked().height(),
            };
        (rows.height() as f64 * side.line_height() - last).max(0.0)
    }
}
