//! Where the lines of a diff's two sides stand.
//!
//! The unit is a row: a line has more than one if it is wrapped. Both sides are as high, so that
//! they scroll as one, and a line that did not change stands at the same height on both.

use std::ops::Range;

use lapce_core::buffer::diff::DiffLines;

use super::diff_lines;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Kind {
    /// Lines alike on both sides, `lines[i].start + n` beside each other. `tops` has the row each
    /// line starts at, counted from the block's top, and the block's height at its end. One side
    /// can lack the last line, if its text has no line break at the end.
    Alike { tops: Vec<usize> },
    /// Lines of one side or both, with the rows each of them starts at, and at their end the rows
    /// the side has in all.
    Changed { tops: [Vec<usize>; 2] },
    /// Hidden lines, one row in all.
    Hidden,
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
        mut rows: impl FnMut(Side, usize) -> usize,
    ) -> Self {
        let mut blocks = Vec::new();
        let mut top = 0;
        let mut add = |height: usize, lines: [Range<usize>; 2], kind: Kind| {
            if lines.iter().all(|lines| lines.is_empty()) {
                return;
            }
            blocks.push(Block {
                top,
                height,
                lines,
                kind,
            });
            top += height;
        };
        // Where each side is at a block that has no lines of it.
        let mut at = [0, 0];
        let mut changes = changes.iter().peekable();
        while let Some(change) = changes.next() {
            let mut changed = |lines: [Range<usize>; 2]| {
                let tops = Side::BOTH.map(|side| {
                    tops(side.of(&lines).clone().map(|line| rows(side, line)))
                });
                let height = tops.iter().filter_map(|tops| tops.last()).max();
                let height = height.copied().unwrap_or(0);
                add(height, lines, Kind::Changed { tops });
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
                        let tops = tops(shown.clone().map(|n| {
                            let mut height = 0;
                            for side in Side::BOTH {
                                let of = side.of(&lines);
                                let line = of.start + n - shown.start;
                                if line < of.end {
                                    height = height.max(rows(side, line));
                                }
                            }
                            height
                        }));
                        let height = tops.last().copied().unwrap_or(0);
                        add(height, lines, Kind::Alike { tops });
                        if shown.start == 0 && !hidden.is_empty() {
                            add(1, part(hidden.clone()), Kind::Hidden);
                        }
                    }
                    at = [both.left.end, both.right.end];
                }
            }
        }
        Self { blocks }
    }

    /// All rows of a side.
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
                let own = match &block.kind {
                    Kind::Changed { tops } => {
                        side.of(tops).last().copied().unwrap_or(0)
                    }
                    Kind::Alike { .. } | Kind::Hidden => return [None, None],
                };
                let section = |top: usize, height: usize, kind| {
                    (height > 0).then_some(Section { top, height, kind })
                };
                [
                    section(block.top, own, SectionKind::Changed),
                    section(block.top + own, block.height - own, SectionKind::Hatch),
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

    /// The rows of each changed block.
    pub fn changes(&self) -> impl DoubleEndedIterator<Item = Range<usize>> + '_ {
        self.blocks
            .iter()
            .filter(|block| matches!(block.kind, Kind::Changed { .. }))
            .map(|block| block.top..block.top + block.height)
    }
}

impl DiffRows {
    /// Whether the same lines are shown and hidden as in `other`, on as many rows or not.
    pub fn has_the_lines_of(&self, other: &DiffRows) -> bool {
        let lines = |block: &Block| {
            (block.lines.clone(), std::mem::discriminant(&block.kind))
        };
        self.blocks
            .iter()
            .map(lines)
            .eq(other.blocks.iter().map(lines))
    }
}

/// A changed block as one side has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Difference {
    /// Its first and its last line on the side. For a block without lines of the side both are the
    /// line above it, or the one below if there is none above.
    pub lines: (usize, usize),
    pub rows: Range<usize>,
}

impl DiffRows {
    /// The changed blocks of a side that shows any line, from the top.
    pub fn differences(&self, side: Side) -> impl Iterator<Item = Difference> + '_ {
        let changed = |block: &&Block| matches!(block.kind, Kind::Changed { .. });
        self.blocks.iter().filter(changed).filter_map(move |block| {
            let lines = side.of(&block.lines);
            let lines = match lines.is_empty() {
                false => (lines.start, lines.end - 1),
                true if lines.start == 0 => {
                    let below = self.shown(side, 0, true)?;
                    (below, below)
                }
                true => {
                    let above = self.shown(side, lines.start - 1, false)?;
                    (above, above)
                }
            };
            let rows = block.top..block.top + block.height;
            Some(Difference { lines, rows })
        })
    }
}

impl Block {
    /// `None` for hidden lines.
    fn tops(&self, side: Side) -> Option<&[usize]> {
        match &self.kind {
            Kind::Alike { tops } => Some(tops),
            Kind::Changed { tops } => Some(side.of(tops)),
            Kind::Hidden => None,
        }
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

    /// What stands at each row of the two sides, put there row by row. The hatched area says `None`
    /// for a block without lines of its side, and a bar always.
    fn row_by_row(changes: &[DiffLines], rows: &[Vec<usize>; 2]) -> [Vec<Place>; 2] {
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
                    }
                }
                (first, second) => {
                    let mut last = [None, None];
                    let mut add = |side: usize, range: &Range<usize>| {
                        last[side] = range.clone().last();
                        for n in range.clone() {
                            sides[side].extend(line(side, n, 0));
                        }
                    };
                    match (first, second) {
                        (DiffLines::Left(left), Some(DiffLines::Right(right))) => {
                            add(0, left);
                            add(1, right);
                            i += 1;
                        }
                        (DiffLines::Left(left), _) => add(0, left),
                        (DiffLines::Right(right), _) => add(1, right),
                        (DiffLines::Both(_), _) => unreachable!(),
                    }
                    let height = sides[0].len().max(sides[1].len());
                    for (side, line) in sides.iter_mut().zip(last) {
                        side.resize(height, Place::Hatch { line });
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
            let expected = row_by_row(&changes, &rows);
            let table = DiffRows::new(&changes, |side, line| side.of(&rows)[line]);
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
            let table = DiffRows::new(&changes, |side, line| side.of(&rows)[line]);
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
}
