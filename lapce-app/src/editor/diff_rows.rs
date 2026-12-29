//! Where the lines of a diff's two sides stand.
//!
//! The unit is a row: a line has more than one if it is wrapped. Both sides are as high, so that
//! they scroll as one, and a line that did not change stands at the same height on both.

use std::ops::Range;

use lapce_core::buffer::diff::DiffLines;

use super::diff_lines;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub const BOTH: [Side; 2] = [Side::Left, Side::Right];

    pub fn right(is_right: bool) -> Side {
        if is_right { Side::Right } else { Side::Left }
    }

    pub fn other(self) -> Side {
        match self {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        }
    }

    fn of<T>(self, [left, right]: &[T; 2]) -> &T {
        match self {
            Side::Left => left,
            Side::Right => right,
        }
    }
}

/// Lines that belong together on the two sides.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Block {
    /// The first of its rows.
    top: usize,
    /// Its rows, as many on each side.
    height: usize,
    lines: [Range<usize>; 2],
    kind: Kind,
    /// Whether it is of the same run of lines as the block above it. A box parts a run.
    goes_on: bool,
}

/// A box with a comment, which stands under the last line it is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoxUnder {
    pub side: Side,
    pub line: usize,
    /// Its rows, at least one.
    pub height: usize,
}

/// Where the rows of a box are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoxAt {
    /// Which one it is of those that the table was made with.
    pub index: usize,
    pub side: Side,
    pub top: usize,
    pub height: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Kind {
    /// Lines alike on both sides, `lines[i].start + n` beside each other. `tops` has the row each
    /// line starts at, counted from the block's top, and the block's height at its end. One side
    /// can lack the last line, if its text has no line break at the end.
    Alike { tops: Vec<usize> },
    /// Lines of one side or both, with the rows each of them starts at, and at their end the rows
    /// the side has in all. `free` is the side that has a box under these lines and waits for the
    /// end of a line on the other one.
    Changed {
        tops: [Vec<usize>; 2],
        free: Option<Side>,
    },
    /// Hidden lines, one row in all.
    Hidden,
    /// The boxes of each side, one under the other, and those of the two beside each other: as high
    /// as the higher ones, with nothing below the others. Each by its number among those that were
    /// given, and its height.
    Boxes([Vec<(usize, usize)>; 2]),
}

/// What stands at a row of one side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Row `index` of a line. One past the line's last is the empty space under it, where the
    /// same line has more rows on the other side.
    Line { line: usize, index: usize },
    /// The hatched area at the end of a changed block. `line` is the last line of the block, or
    /// the shown one nearest to it if the block has none of this side.
    Hatch { line: Option<usize> },
    /// Beside the empty last line that the other side alone has. `line` is the shown one above.
    Beside { line: Option<usize> },
    /// The bar that stands for hidden lines. `line` is the shown one nearest to it, the one above
    /// if there is one, and `below` the one below, if there is one.
    Bar {
        line: Option<usize>,
        below: Option<usize>,
    },
    /// A box with a comment, the space beside it, or the space above it where the other side is in
    /// the middle of a line. `line` is the shown one above, or the one below if there is none.
    Comment { line: Option<usize> },
    /// Below the last row.
    End,
}

/// A run of rows drawn alike.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Section {
    pub top: usize,
    pub height: usize,
    pub kind: SectionKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionKind {
    /// Lines of this side alone.
    Changed,
    Hatch,
}

/// Where each line of a diff stands, on both sides.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffRows {
    blocks: Vec<Block>,
}

impl DiffRows {
    /// `rows` tells how many rows a line has on a side. It is asked for the lines that are shown.
    pub fn new(
        changes: &[DiffLines],
        rows: impl FnMut(Side, usize) -> usize,
    ) -> Self {
        Self::with_boxes(changes, &[], rows)
    }

    /// With `boxes`, of which those under the same line stand in the order they have here. One
    /// under a hidden line has no rows.
    pub fn with_boxes(
        changes: &[DiffLines],
        boxes: &[BoxUnder],
        mut rows: impl FnMut(Side, usize) -> usize,
    ) -> Self {
        let mut table = Self::default();
        // Where each side is at a block that has no lines of it.
        let mut at = [0, 0];
        let mut changes = changes.iter().peekable();
        while let Some(change) = changes.next() {
            let mut changed = |lines: [Range<usize>; 2]| {
                let heights = Side::BOTH.map(|side| {
                    let lines = side.of(&lines).clone();
                    lines.map(|line| rows(side, line)).collect()
                });
                table.add_changed(lines, heights, boxes);
            };
            match change {
                DiffLines::Left(left) => {
                    let right = match changes.peek() {
                        Some(DiffLines::Right(right)) => {
                            let right = right.clone();
                            changes.next();
                            right
                        }
                        _ => at[1]..at[1],
                    };
                    at = [left.end, right.end];
                    changed([left.clone(), right]);
                }
                DiffLines::Right(right) => {
                    let left = at[0]..at[0];
                    at[1] = right.end;
                    changed([left, right.clone()]);
                }
                DiffLines::Both(both) => {
                    let len = diff_lines::len(both);
                    let part = |part: Range<usize>| {
                        [&both.left, &both.right].map(|side| {
                            let at = |n: usize| (side.start + n).min(side.end);
                            at(part.start)..at(part.end)
                        })
                    };
                    let hidden = both.skip.clone().unwrap_or(len..len);
                    let hidden = hidden.start.min(len)..hidden.end.min(len);
                    for shown in [0..hidden.start, hidden.end..len] {
                        let lines = part(shown.clone());
                        let heights = shown.clone().map(|n| {
                            let mut height = 0;
                            for side in Side::BOTH {
                                let of = side.of(&lines);
                                let line = of.start + n - shown.start;
                                if line < of.end {
                                    height = height.max(rows(side, line));
                                }
                            }
                            height
                        });
                        let heights: Vec<_> = heights.collect();
                        table.add_alike(lines, &heights, boxes);
                        if shown.start == 0 && !hidden.is_empty() {
                            table.add(1, part(hidden.clone()), Kind::Hidden);
                        }
                    }
                    at = [both.left.end, both.right.end];
                }
            }
        }
        table
    }

    fn add(&mut self, height: usize, lines: [Range<usize>; 2], kind: Kind) {
        let is_box = matches!(kind, Kind::Boxes(_));
        if is_box || lines.iter().any(|lines| !lines.is_empty()) {
            self.blocks.push(Block {
                top: self.height(),
                height,
                lines,
                kind,
                goes_on: false,
            });
        }
    }

    /// Those that are told by their numbers, above the lines `at`.
    fn add_boxes(
        &mut self,
        under: impl Iterator<Item = usize>,
        boxes: &[BoxUnder],
        at: [usize; 2],
    ) {
        let mut sides = [Vec::new(), Vec::new()];
        for index in under {
            let of = &boxes[index];
            sides[of.side as usize].push((index, of.height));
        }
        let height = sides
            .each_ref()
            .map(|side| side.iter().map(|(_, height)| height).sum());
        let height = height.into_iter().max().unwrap_or(0);
        self.add(height, at.map(|at| at..at), Kind::Boxes(sides));
    }

    /// Says of the blocks from `first` on that they are one run, but for boxes below its last line.
    fn is_one_run(&mut self, first: usize) {
        let run = &mut self.blocks[first..];
        let end = run.iter().rposition(|block| !block.is_box());
        for block in run.iter_mut().take(end.map_or(0, |end| end + 1)).skip(1) {
            block.goes_on = true;
        }
    }

    fn add_alike(
        &mut self,
        lines: [Range<usize>; 2],
        heights: &[usize],
        boxes: &[BoxUnder],
    ) {
        let first = self.blocks.len();
        let at = |n: usize| {
            lines
                .each_ref()
                .map(|lines| (lines.start + n).min(lines.end))
        };
        // Each box with the number of the line that it stands under.
        let under = |of: &BoxUnder| {
            let lines = of.side.of(&lines);
            lines.contains(&of.line).then(|| of.line - lines.start)
        };
        let mut under: Vec<_> = boxes
            .iter()
            .enumerate()
            .filter_map(|(i, of)| Some((under(of)?, i)))
            .collect();
        under.sort();
        let mut start = 0;
        for of_line in under.chunk_by(|(a, _), (b, _)| a == b) {
            let end = of_line[0].0 + 1;
            self.add_alike_part([at(start), at(end)], &heights[start..end]);
            start = end;
            self.add_boxes(of_line.iter().map(|(_, i)| *i), boxes, at(start));
        }
        self.add_alike_part([at(start), at(heights.len())], &heights[start..]);
        self.is_one_run(first);
    }

    fn add_alike_part(&mut self, [from, to]: [[usize; 2]; 2], heights: &[usize]) {
        let tops = tops(heights.iter().copied());
        let height = tops.last().copied().unwrap_or(0);
        let lines = [from[0]..to[0], from[1]..to[1]];
        self.add(height, lines, Kind::Alike { tops });
    }

    fn add_changed(
        &mut self,
        lines: [Range<usize>; 2],
        heights: [Vec<usize>; 2],
        boxes: &[BoxUnder],
    ) {
        let first = self.blocks.len();
        let mut left: Vec<_> = boxes
            .iter()
            .enumerate()
            .filter(|(_, of)| of.side.of(&lines).contains(&of.line))
            .collect();
        // The lines that stand above already.
        let mut done = [0, 0];
        while !left.is_empty() {
            let stops = left.iter().enumerate().map(|(i, (index, of))| {
                let n = of.line - of.side.of(&lines).start;
                (Stop::under(n, of.side, done, &heights), *index, i)
            });
            let (stop, _, i) = stops
                .min_by_key(|(stop, index, _)| (stop.row, stop.end, *index))
                .expect("there is one");
            let free = (stop.end < stop.row).then_some(left[i].1.side);
            self.add_changed_part([done, stop.done], &lines, &heights, free);
            done = stop.done;
            let at = [0, 1].map(|side| lines[side].start + done[side]);
            let is_above = |of: &BoxUnder| of.line < at[of.side as usize];
            let here = left.extract_if(.., |(_, of)| is_above(of));
            let here: Vec<_> = here.map(|(index, _)| index).collect();
            self.add_boxes(here.into_iter(), boxes, at);
        }
        let all = heights.each_ref().map(Vec::len);
        self.add_changed_part([done, all], &lines, &heights, None);
        self.is_one_run(first);
    }

    fn add_changed_part(
        &mut self,
        [from, to]: [[usize; 2]; 2],
        lines: &[Range<usize>; 2],
        heights: &[Vec<usize>; 2],
        free: Option<Side>,
    ) {
        let tops = [0, 1].map(|i| tops(heights[i][from[i]..to[i]].iter().copied()));
        let height = tops.iter().filter_map(|tops| tops.last()).max();
        let height = height.copied().unwrap_or(0);
        let lines = [0, 1].map(|i| lines[i].start + from[i]..lines[i].start + to[i]);
        self.add(height, lines, Kind::Changed { tops, free });
    }

    /// The boxes, from the top, and of those beside each other the left ones first.
    pub fn boxes(&self) -> impl Iterator<Item = BoxAt> + '_ {
        self.blocks.iter().flat_map(|block| {
            let sides = match &block.kind {
                Kind::Boxes(sides) => sides.each_ref().map(Vec::as_slice),
                _ => [&[][..]; 2],
            };
            Side::BOTH.into_iter().flat_map(move |side| {
                let mut below = block.top;
                side.of(&sides).iter().map(move |(index, height)| {
                    let top = below;
                    below += height;
                    BoxAt {
                        index: *index,
                        side,
                        top,
                        height: *height,
                    }
                })
            })
        })
    }

    /// The parts of `rows` that no box has, from the top.
    pub fn without_boxes(
        &self,
        rows: Range<usize>,
    ) -> impl Iterator<Item = Range<usize>> + '_ {
        let first = self
            .blocks
            .partition_point(|block| block.top + block.height <= rows.start);
        let runs = self.blocks[first..]
            .chunk_by(|block, next| block.is_box() == next.is_box())
            .take_while(move |run| run[0].top < rows.end)
            .filter(|run| !run[0].is_box())
            .map(rows_of);
        runs.map(move |run| run.start.max(rows.start)..run.end.min(rows.end))
    }

    /// The blocks of each run of changed lines, with the boxes between them.
    fn changed_runs(&self) -> impl DoubleEndedIterator<Item = &[Block]> + '_ {
        let runs = self.blocks.chunk_by(|_, next| next.goes_on);
        runs.filter(|run| matches!(run[0].kind, Kind::Changed { .. }))
    }

    pub fn height(&self) -> usize {
        self.blocks
            .last()
            .map_or(0, |block| block.top + block.height)
    }

    fn block_of_line(&self, side: Side, line: usize) -> Option<&Block> {
        let after = self
            .blocks
            .partition_point(|block| side.of(&block.lines).start <= line);
        // A block without lines of this side starts where the next one does.
        self.blocks[..after]
            .iter()
            .rev()
            .find(|block| !side.of(&block.lines).is_empty())
            .filter(|block| side.of(&block.lines).contains(&line))
    }

    /// The row a line starts at. `None` if it is hidden, or not in the diff.
    pub fn row_of_line(&self, side: Side, line: usize) -> Option<usize> {
        let block = self.block_of_line(side, line)?;
        let n = line - side.of(&block.lines).start;
        Some(block.top + block.tops(side)?.get(n)?)
    }

    /// Whether `line` is one of those a bar stands for.
    pub fn hides(&self, side: Side, line: usize) -> bool {
        self.block_of_line(side, line)
            .is_some_and(|block| block.kind == Kind::Hidden)
    }

    /// The rows of `line` with the empty space under it, or the row of the bar that stands for it.
    pub fn rows_or_bar(&self, side: Side, line: usize) -> Option<Range<usize>> {
        let block = self.block_of_line(side, line)?;
        let rows = match block.tops(side) {
            None => 0..1,
            Some(tops) => {
                let n = line - side.of(&block.lines).start;
                *tops.get(n)?..*tops.get(n + 1)?
            }
        };
        Some(block.top + rows.start..block.top + rows.end)
    }

    /// The rows of lines of a side with what stands between them. None for no line.
    pub fn rows_of_lines(
        &self,
        side: Side,
        lines: &Range<usize>,
    ) -> Option<Range<usize>> {
        let last = lines.end.checked_sub(1).filter(|_| !lines.is_empty())?;
        let start = self.rows_or_bar(side, lines.start)?.start;
        Some(start..self.rows_or_bar(side, last)?.end)
    }

    /// What stands at `row` on a side.
    pub fn at(&self, side: Side, row: usize) -> Place {
        let after = self.blocks.partition_point(|block| block.top <= row);
        let Some(block) = after.checked_sub(1).map(|i| &self.blocks[i]) else {
            return Place::End;
        };
        let row = row - block.top;
        if row >= block.height {
            return Place::End;
        }
        if let Kind::Boxes(_) = block.kind {
            let first = side.of(&block.lines).start;
            let line = self.shown(side, first.saturating_sub(1), false);
            return Place::Comment { line };
        }
        let Some(tops) = block.tops(side) else {
            let first = side.of(&block.lines).start;
            let line = self.shown(side, first, false);
            let below = self.shown(side, first, true).filter(|n| *n >= first);
            return Place::Bar { line, below };
        };
        let lines = side.of(&block.lines);
        let n = tops.partition_point(|top| *top <= row) - 1;
        if n >= lines.len() {
            let line = self.shown(side, lines.end.saturating_sub(1), false);
            return match block.kind {
                Kind::Changed { free, .. } if free == Some(side) => {
                    Place::Comment { line }
                }
                Kind::Changed { .. } => Place::Hatch { line },
                _ => Place::Beside { line },
            };
        }
        Place::Line {
            line: lines.start + n,
            index: row - tops[n],
        }
    }

    /// The shown line nearest to `line`, itself if it is shown: from it on in the direction of
    /// `forward`, and the other way if there is none.
    pub fn shown(&self, side: Side, line: usize, forward: bool) -> Option<usize> {
        let shown = |block: &&Block| {
            block.tops(side).is_some() && !side.of(&block.lines).is_empty()
        };
        let after = || {
            let i = self
                .blocks
                .partition_point(|block| side.of(&block.lines).end <= line);
            let block = self.blocks[i..].iter().find(shown)?;
            Some(side.of(&block.lines).start.max(line))
        };
        let before = || {
            let i = self
                .blocks
                .partition_point(|block| side.of(&block.lines).start <= line);
            let block = self.blocks[..i].iter().rev().find(shown)?;
            Some((side.of(&block.lines).end - 1).min(line))
        };
        if forward {
            after().or_else(before)
        } else {
            before().or_else(after)
        }
    }

    /// The runs of rows with a colour or a pattern of their own that reach into `rows`.
    pub fn sections(
        &self,
        side: Side,
        rows: Range<usize>,
    ) -> impl Iterator<Item = Section> + '_ {
        let first = self
            .blocks
            .partition_point(|block| block.top + block.height <= rows.start);
        self.blocks[first..]
            .iter()
            .take_while(move |block| block.top < rows.end)
            .flat_map(move |block| {
                let Kind::Changed { tops, free } = &block.kind else {
                    return [None, None];
                };
                let own = side.of(tops).last().copied().unwrap_or(0);
                let hatched = match *free == Some(side) {
                    true => 0,
                    false => block.height - own,
                };
                let section = |top: usize, height: usize, kind| {
                    (height > 0).then_some(Section { top, height, kind })
                };
                [
                    section(block.top, own, SectionKind::Changed),
                    section(block.top + own, hatched, SectionKind::Hatch),
                ]
            })
            .flatten()
    }

    /// The row of each bar, with the first line it hides on each side and how many they are.
    pub fn bars(&self) -> impl Iterator<Item = (usize, [usize; 2], usize)> + '_ {
        self.blocks
            .iter()
            .filter(|block| block.kind == Kind::Hidden)
            .map(|block| {
                let [left, right] = &block.lines;
                let lines = left.len().max(right.len());
                (block.top, [left.start, right.start], lines)
            })
    }

    /// The rows of each run of changed lines, with the boxes in it.
    pub fn changes(&self) -> impl DoubleEndedIterator<Item = Range<usize>> + '_ {
        self.changed_runs().map(rows_of)
    }
}

impl DiffRows {
    /// Whether the same lines are shown and hidden as in `other`, on as many rows or not.
    pub fn has_the_lines_of(&self, other: &DiffRows) -> bool {
        let runs = |of: &'_ DiffRows| -> Vec<_> {
            let runs = of.blocks.chunk_by(|_, next| next.goes_on);
            let lines = runs.map(|run| {
                let lines = Side::BOTH.map(|side| lines_of(run, side));
                (lines, std::mem::discriminant(&run[0].kind), run)
            });
            lines
                .filter(|(_, _, run)| !run[0].is_box())
                .map(|(lines, kind, _)| (lines, kind))
                .collect()
        };
        runs(self) == runs(other)
    }
}

/// A change as one side has it: a changed block, or a part of one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Difference {
    /// Its first and its last line on the side. For a block without lines of the side both are the
    /// line above it, or the one below if there is none above.
    pub lines: (usize, usize),
    pub rows: Range<usize>,
}

impl DiffRows {
    /// The changes of a side that shows any line, from the top. `starts` are the lines of the side
    /// that a change begins at within a block, in order.
    pub fn differences<'a>(
        &'a self,
        side: Side,
        starts: &'a [usize],
    ) -> impl DoubleEndedIterator<Item = Difference> + 'a {
        self.changed_runs().flat_map(move |run| {
            let lines = lines_of(run, side);
            let rows = rows_of(run);
            if lines.is_empty() {
                let beside = match lines.start.checked_sub(1) {
                    None => self.shown(side, 0, true),
                    Some(above) => self.shown(side, above, false),
                };
                let whole = beside.map(|line| Difference {
                    lines: (line, line),
                    rows,
                });
                return whole.into_iter().collect::<Vec<_>>();
            }
            let first = starts.partition_point(|start| *start <= lines.start);
            let end = starts.partition_point(|start| *start < lines.end);
            let starts = &starts[first..end.max(first)];
            let top = |line: &usize| self.row_of_line(side, *line);
            let tops = starts
                .iter()
                .map(|line| (*line, top(line).unwrap_or(rows.end)));
            let mut tops: Vec<_> = tops.collect();
            tops.insert(0, (lines.start, rows.start));
            tops.push((lines.end, rows.end));
            tops.windows(2)
                .map(|of| Difference {
                    lines: (of[0].0, of[1].0 - 1),
                    rows: of[0].1..of[1].1,
                })
                .collect()
        })
    }
}

impl Block {
    fn is_box(&self) -> bool {
        matches!(self.kind, Kind::Boxes(_))
    }

    /// `None` for hidden lines.
    fn tops(&self, side: Side) -> Option<&[usize]> {
        match &self.kind {
            Kind::Alike { tops } => Some(tops),
            Kind::Changed { tops, .. } => Some(side.of(tops)),
            Kind::Hidden | Kind::Boxes(_) => None,
        }
    }
}

fn rows_of(run: &[Block]) -> Range<usize> {
    let last = &run[run.len() - 1];
    run[0].top..last.top + last.height
}

fn lines_of(run: &[Block], side: Side) -> Range<usize> {
    let [first, last] = [0, run.len() - 1].map(|n| side.of(&run[n].lines));
    first.start..last.end
}

/// Where a box can stand in changed lines whose first ones, `done`, stand above already.
struct Stop {
    /// Where the line ends that it stands under.
    end: usize,
    /// The first row from there on that is in the middle of no line of the other side.
    row: usize,
    /// The lines that stand above that row.
    done: [usize; 2],
}

impl Stop {
    fn under(
        n: usize,
        side: Side,
        mut done: [usize; 2],
        heights: &[Vec<usize>; 2],
    ) -> Self {
        let own = done[side as usize]..(n + 1).max(done[side as usize]);
        let end = side.of(heights)[own.clone()].iter().sum();
        done[side as usize] = own.end;
        let other = side.other();
        let mut row = 0;
        for height in &other.of(heights)[done[other as usize]..] {
            if row >= end {
                break;
            }
            row += height;
            done[other as usize] += 1;
        }
        let row = row.max(end);
        Self { end, row, done }
    }
}

/// Where each of some heights starts when they stand on each other, and at the end their sum.
fn tops(heights: impl Iterator<Item = usize>) -> Vec<usize> {
    let mut sum = 0;
    let mut tops = vec![0];
    tops.extend(heights.map(|height| {
        sum += height;
        sum
    }));
    tops
}

#[cfg(test)]
mod tests {
    use lapce_core::buffer::diff::{DiffBothInfo, DiffLines};

    use super::*;

    struct Random(u64);

    impl Random {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }
    }

    /// Blocks as a diff gives them, over as many lines as they say, and the rows of each line.
    fn random_diff(random: &mut Random) -> (Vec<DiffLines>, [Vec<usize>; 2]) {
        let mut at = [0, 0];
        let mut changes = Vec::new();
        let mut take = |side: usize, len: usize| {
            let start = at[side];
            at[side] += len;
            start..at[side]
        };
        for _ in 0..random.below(8) {
            let len = 1 + random.below(6);
            match random.below(4) {
                0 => changes.push(DiffLines::Left(take(0, len))),
                1 => changes.push(DiffLines::Right(take(1, len))),
                _ => {
                    let skip = random.below(len)..1 + random.below(len);
                    changes.push(DiffLines::Both(DiffBothInfo {
                        left: take(0, len),
                        right: take(1, len),
                        skip: (random.below(2) == 0 && !skip.is_empty())
                            .then_some(skip),
                    }))
                }
            }
        }
        // The empty last line of one side alone.
        if random.below(3) == 0 {
            let side = random.below(2);
            let mut ends = at.map(|end| end..end);
            ends[side].end += 1;
            at[side] += 1;
            match changes.last_mut() {
                Some(DiffLines::Both(both)) => {
                    both.left.end = ends[0].end;
                    both.right.end = ends[1].end;
                    let len = diff_lines::len(both);
                    if let Some(skip) = &mut both.skip
                        && skip.end == len - 1
                    {
                        skip.end = len;
                    }
                }
                _ => {
                    let [left, right] = ends;
                    changes.push(DiffLines::Both(DiffBothInfo {
                        left,
                        right,
                        skip: None,
                    }))
                }
            }
        }
        let rows =
            at.map(|len| (0..len).map(|_| 1 + random.below(4)).collect::<Vec<_>>());
        (changes, rows)
    }

    const BAR: Place = Place::Bar {
        line: None,
        below: None,
    };

    /// Some boxes, also under lines that are hidden.
    fn random_boxes(random: &mut Random, rows: &[Vec<usize>; 2]) -> Vec<BoxUnder> {
        let mut boxes = Vec::new();
        for _ in 0..random.below(6) {
            let side = Side::right(random.below(2) == 0);
            let lines = side.of(rows).len();
            if lines > 0 {
                boxes.push(BoxUnder {
                    side,
                    line: random.below(lines),
                    height: 1 + random.below(3),
                });
            }
        }
        boxes
    }

    const COMMENT: Place = Place::Comment { line: None };

    /// The rows that boxes take of both sides: those of one stand on each other, and the higher side
    /// counts.
    fn beside<'a>(boxes: impl Iterator<Item = &'a BoxUnder>) -> Vec<Place> {
        let mut heights = [0, 0];
        for of in boxes {
            heights[of.side as usize] += of.height;
        }
        [COMMENT].repeat(heights[0].max(heights[1]))
    }

    /// The rows of changed lines, as one would write them from the top: a side that has a box to
    /// put waits till the other one has ended its line.
    fn changed_row_by_row(
        lines: [Range<usize>; 2],
        rows: &[Vec<usize>; 2],
        boxes: &[BoxUnder],
    ) -> [Vec<Place>; 2] {
        let last = lines.clone().map(|lines| lines.last());
        let mut to_come = lines.map(|lines| lines.peekable());
        let mut sides = [Vec::new(), Vec::new()];
        // The line that each side is in, and how many rows of it are there.
        let mut within: [Option<(usize, usize)>; 2] = [None, None];
        let mut waiting: Vec<usize> = Vec::new();
        loop {
            if within == [None, None] && !waiting.is_empty() {
                let more = beside(waiting.drain(..).map(|n| &boxes[n]));
                sides.iter_mut().for_each(|side| side.extend(&more));
            }
            for i in 0..2 {
                let is_free = waiting.iter().any(|n| boxes[*n].side as usize == i);
                if within[i].is_none() && !is_free && waiting.is_empty() {
                    within[i] = to_come[i].next().map(|line| (line, 0));
                }
            }
            if within == [None, None] {
                return sides;
            }
            let mut ended = Vec::new();
            for i in 0..2 {
                let is_free = waiting.iter().any(|n| boxes[*n].side as usize == i);
                sides[i].push(match within[i] {
                    Some((line, index)) => Place::Line { line, index },
                    None if is_free => COMMENT,
                    None => Place::Hatch { line: last[i] },
                });
                if let Some((line, index)) = &mut within[i] {
                    *index += 1;
                    if *index == rows[i][*line] {
                        ended.push((i, *line));
                        within[i] = None;
                    }
                }
            }
            waiting.extend((0..boxes.len()).filter(|n| {
                let of = &boxes[*n];
                ended.contains(&(of.side as usize, of.line))
            }));
        }
    }

    /// What stands at each row of the two sides, put there row by row. The hatched area says `None`
    /// for a block without lines of its side, and a bar and a comment always.
    fn row_by_row(
        changes: &[DiffLines],
        rows: &[Vec<usize>; 2],
        boxes: &[BoxUnder],
    ) -> [Vec<Place>; 2] {
        let mut sides = [Vec::new(), Vec::new()];
        let line = |side: usize, line: usize, height: usize| {
            (0..height.max(rows[side][line]))
                .map(move |index| Place::Line { line, index })
        };
        let mut i = 0;
        while i < changes.len() {
            match (&changes[i], changes.get(i + 1)) {
                (DiffLines::Both(both), _) => {
                    for n in 0..diff_lines::len(both) {
                        if let Some(skip) = &both.skip {
                            if n == skip.start {
                                sides.iter_mut().for_each(|s| s.push(BAR));
                            }
                            if skip.contains(&n) {
                                continue;
                            }
                        }
                        let lines = [&both.left, &both.right].map(|of| {
                            Some(of.start + n).filter(|line| *line < of.end)
                        });
                        let own =
                            |i: usize| lines[i].map_or(0, |line| rows[i][line]);
                        let height = own(0).max(own(1));
                        for (i, side) in sides.iter_mut().enumerate() {
                            match lines[i] {
                                Some(n) => side.extend(line(i, n, height)),
                                None => side.extend(
                                    (0..height)
                                        .map(|_| Place::Beside { line: None }),
                                ),
                            }
                        }
                        let more =
                            beside(boxes.iter().filter(|of| {
                                lines[of.side as usize] == Some(of.line)
                            }));
                        sides.iter_mut().for_each(|s| s.extend(&more));
                    }
                }
                (first, second) => {
                    let lines = match (first, second) {
                        (DiffLines::Left(left), Some(DiffLines::Right(right))) => {
                            i += 1;
                            [left.clone(), right.clone()]
                        }
                        (DiffLines::Left(left), _) => [left.clone(), 0..0],
                        (DiffLines::Right(right), _) => [0..0, right.clone()],
                        (DiffLines::Both(_), _) => unreachable!(),
                    };
                    let more = changed_row_by_row(lines, rows, boxes);
                    for (side, more) in sides.iter_mut().zip(more) {
                        side.extend(more);
                    }
                }
            }
            i += 1;
        }
        sides
    }

    #[test]
    fn the_table_has_what_goes_row_by_row() {
        let mut random = Random(0x2545_f491_4f6c_dd1d);
        for _ in 0..3000 {
            let (changes, rows) = random_diff(&mut random);
            let boxes = random_boxes(&mut random, &rows);
            let expected = row_by_row(&changes, &rows, &boxes);
            let rows_of = |side: Side, line: usize| side.of(&rows)[line];
            let table = DiffRows::with_boxes(&changes, &boxes, rows_of);
            assert_eq!([table.height(); 2], [expected[0].len(), expected[1].len()]);
            for side in Side::BOTH {
                let expected = side.of(&expected);
                let shown: Vec<usize> = expected
                    .iter()
                    .filter_map(|place| match place {
                        Place::Line { line, index: 0 } => Some(*line),
                        _ => None,
                    })
                    .collect();
                for (row, place) in expected.iter().enumerate() {
                    let got = table.at(side, row);
                    match (*place, got) {
                        (Place::Hatch { line: None }, Place::Hatch { line })
                        | (Place::Beside { .. }, Place::Beside { line })
                        | (Place::Comment { .. }, Place::Comment { line })
                        | (Place::Bar { .. }, Place::Bar { line, .. }) => {
                            let above = expected[..row].iter().rev();
                            let above = above
                                .filter_map(|place| match place {
                                    Place::Line { line, .. } => Some(*line),
                                    _ => None,
                                })
                                .next();
                            let below = shown.first().copied();
                            assert_eq!(line, above.or(below), "{changes:?}");
                            if let Place::Bar { below, .. } = got {
                                let after = expected[row..].iter();
                                let mut after = after.filter_map(|p| match p {
                                    Place::Line { line, .. } => Some(*line),
                                    _ => None,
                                });
                                assert_eq!(below, after.next(), "{changes:?}");
                            }
                        }
                        (place, got) => assert_eq!(got, place, "{changes:?}"),
                    }
                }
                assert_eq!(table.at(side, expected.len()), Place::End);
                for line in 0..side.of(&rows).len() + 2 {
                    let is_hidden =
                        line < side.of(&rows).len() && !shown.contains(&line);
                    assert_eq!(table.hides(side, line), is_hidden);
                    if let Some(at) = table.rows_or_bar(side, line) {
                        assert!(!at.is_empty());
                        for row in at {
                            match table.at(side, row) {
                                Place::Line { line: here, .. } => {
                                    assert_eq!(here, line)
                                }
                                Place::Bar { .. } => assert!(is_hidden),
                                place => panic!("{place:?}"),
                            }
                        }
                    }
                    let first = Place::Line { line, index: 0 };
                    assert_eq!(
                        table.row_of_line(side, line),
                        expected.iter().position(|place| *place == first)
                    );
                    let after = shown.iter().copied().find(|shown| *shown >= line);
                    let before =
                        shown.iter().copied().rev().find(|shown| *shown <= line);
                    assert_eq!(table.shown(side, line, true), after.or(before));
                    assert_eq!(table.shown(side, line, false), before.or(after));
                }
            }
        }
    }

    #[test]
    fn the_sections_are_the_runs_of_changed_lines_and_of_the_hatched_area() {
        let mut random = Random(0x9e37_79b9_7f4a_7c15);
        for _ in 0..3000 {
            let (changes, rows) = random_diff(&mut random);
            let boxes = random_boxes(&mut random, &rows);
            let rows_of = |side: Side, line: usize| side.of(&rows)[line];
            let table = DiffRows::with_boxes(&changes, &boxes, rows_of);
            for side in Side::BOTH {
                let changed = |line: usize| {
                    changes.iter().any(|change| match (side, change) {
                        (Side::Left, DiffLines::Left(lines))
                        | (Side::Right, DiffLines::Right(lines)) => {
                            lines.contains(&line)
                        }
                        _ => false,
                    })
                };
                let start = random.below(table.height() + 1);
                let view = start..start + random.below(12);
                let sections: Vec<Section> =
                    table.sections(side, view.clone()).collect();
                for row in view.start..view.end.min(table.height()) {
                    let kind = match table.at(side, row) {
                        Place::Line { line, .. } if changed(line) => {
                            Some(SectionKind::Changed)
                        }
                        Place::Hatch { .. } => Some(SectionKind::Hatch),
                        _ => None,
                    };
                    let mut here = sections.iter().filter(|section| {
                        (section.top..section.top + section.height).contains(&row)
                    });
                    assert_eq!(here.next().map(|section| section.kind), kind);
                    assert!(here.next().is_none());
                }
            }
        }
    }

    #[test]
    fn a_box_parts_no_run_of_lines_and_stands_by_its_line() {
        let mut random = Random(0x5851_f42d_4c95_7f2d);
        for _ in 0..3000 {
            let (changes, rows) = random_diff(&mut random);
            let boxes = random_boxes(&mut random, &rows);
            let rows_of = |side: Side, line: usize| side.of(&rows)[line];
            let table = DiffRows::with_boxes(&changes, &boxes, rows_of);
            let without = DiffRows::new(&changes, rows_of);
            assert!(table.has_the_lines_of(&without));
            assert_eq!(table.changes().count(), without.changes().count());
            for side in Side::BOTH {
                let lines = |of: &DiffRows| -> Vec<_> {
                    of.differences(side, &[]).map(|of| of.lines).collect()
                };
                assert_eq!(lines(&table), lines(&without));
            }
            let mut shown: Vec<_> = table.boxes().map(|at| at.index).collect();
            shown.sort();
            let is_shown = |n: &usize| {
                without
                    .row_of_line(boxes[*n].side, boxes[*n].line)
                    .is_some()
            };
            let wanted: Vec<_> = (0..boxes.len()).filter(is_shown).collect();
            assert_eq!(shown, wanted, "each once, if its line is shown");
            for at in table.boxes() {
                let of = &boxes[at.index];
                assert_eq!((at.side, at.height), (of.side, of.height));
                for side in Side::BOTH {
                    for row in at.top..at.top + at.height {
                        let place = table.at(side, row);
                        assert!(matches!(place, Place::Comment { .. }));
                    }
                }
                // Between it and its line there is at most the room that the other side needs, and
                // other boxes.
                let line = table.rows_or_bar(of.side, of.line).unwrap();
                for row in line.end..at.top {
                    let place = table.at(of.side, row);
                    assert!(matches!(place, Place::Comment { .. }), "{place:?}");
                }
                let next = table.row_of_line(of.side, of.line + 1);
                assert!(next.is_none_or(|next| next >= at.top + at.height));
            }
        }
    }
    /// The top and the height of each box, by its number, and the rows in all.
    fn placed(
        changes: &[DiffLines],
        boxes: &[BoxUnder],
        rows: impl Fn(Side, usize) -> usize,
    ) -> (Vec<(usize, usize)>, usize) {
        let table = DiffRows::with_boxes(changes, boxes, rows);
        let mut at: Vec<_> = table.boxes().collect();
        at.sort_by_key(|at| at.index);
        let at = at.iter().map(|at| (at.top, at.height)).collect();
        (at, table.height())
    }

    #[test]
    fn boxes_of_both_sides_stand_beside_each_other() {
        let alike = vec![DiffLines::Both(DiffBothInfo {
            left: 0..9,
            right: 0..9,
            skip: None,
        })];
        let changed = vec![DiffLines::Left(0..9), DiffLines::Right(0..9)];
        let one_row = |_: Side, _: usize| 1;
        let under = |side: Side, height: usize| BoxUnder {
            side,
            line: 4,
            height,
        };
        for changes in [alike, changed] {
            for height in 1..6 {
                let boxes = [under(Side::Right, height), under(Side::Left, 3)];
                let (at, rows) = placed(&changes, &boxes, one_row);
                assert_eq!(at, [(5, height), (5, 3)], "each under its line");
                assert_eq!(rows, 9 + height.max(3), "{changes:?}");
            }
            // Those of one side stand on each other.
            let boxes = [
                under(Side::Left, 2),
                under(Side::Right, 1),
                under(Side::Left, 2),
                under(Side::Right, 1),
            ];
            let (at, rows) = placed(&changes, &boxes, one_row);
            assert_eq!(at, [(5, 2), (5, 1), (7, 2), (6, 1)]);
            assert_eq!(rows, 9 + 4);
            // One alone is where it was.
            let (at, rows) = placed(&changes, &boxes[..1], one_row);
            assert_eq!((at, rows), (vec![(5, 2)], 9 + 2));
        }
        // The left line has more rows, and both begin below them.
        let changes = vec![DiffLines::Left(0..9), DiffLines::Right(0..9)];
        let boxes = [under(Side::Left, 2), under(Side::Right, 3)];
        let is_long = |side: Side, line: usize| side == Side::Left && line == 4;
        let rows = |side: Side, line: usize| 1 + 2 * is_long(side, line) as usize;
        let (at, _) = placed(&changes, &boxes, rows);
        assert_eq!(at, [(7, 2), (7, 3)]);
    }
}
