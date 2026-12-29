//! What a change is: a run of changed lines, cut where a function or a type begins or ends.

use std::ops::Range;

use lapce_core::{buffer::diff::DiffLines, units::Cut};

use super::diff_rows::Side;

/// The lines of a run or of a change on each side.
pub type Lines = [Range<usize>; 2];

/// The runs of changed lines, those of one place on both sides together.
pub fn runs(changes: &[DiffLines]) -> Vec<Lines> {
    let mut runs: Vec<Lines> = Vec::new();
    let mut at = [0, 0];
    let mut goes_on = false;
    for change in changes {
        let (left, right) = match change {
            DiffLines::Left(left) => (left.clone(), at[1]..at[1]),
            DiffLines::Right(right) => (at[0]..at[0], right.clone()),
            DiffLines::Both(both) => {
                at = [both.left.end, both.right.end];
                goes_on = false;
                continue;
            }
        };
        at = [left.end, right.end];
        match runs.last_mut().filter(|_| goes_on) {
            Some(run) => (run[0].end, run[1].end) = (at[0], at[1]),
            None => runs.push([left, right]),
        }
        goes_on = true;
    }
    runs
}

/// The side whose functions and types cut a run.
pub fn side_of(run: &Lines) -> Side {
    Side::right(!run[1].is_empty())
}

/// The lines that a change begins at within `run`, which are of the side that cuts it. The other
/// lines of it belong to the first change, so that one goes down from change to change in each view.
///
/// `cuts` are those of the run, in order. Lines without a word are no change beside another one.
pub fn starts(
    run: &Lines,
    cuts: &[Cut],
    has_word: impl Fn(usize) -> bool,
) -> Vec<usize> {
    let lines = &run[side_of(run) as usize];
    let mut starts = Vec::new();
    let mut before = lines.start;
    for (i, cut) in cuts.iter().enumerate() {
        let next = cuts.get(i + 1).map_or(lines.end, |next| next.line);
        let Some(first) = (cut.line..next).find(|line| has_word(*line)) else {
            continue;
        };
        if (before..cut.line).any(&has_word) {
            before = if cut.is_end { first } else { cut.line };
            starts.push(before);
        }
    }
    starts
}

/// The changes of a difference, from the top. They are the same ones in each view of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    runs: Vec<Lines>,
    all: Vec<Change>,
}

/// One of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// At least one side has a line.
    pub lines: Lines,
    /// The run of changed lines that it is of.
    run: usize,
}

impl Changes {
    /// `starts` are the lines of each side that a change begins at within a run, in order.
    pub fn new(changes: &[DiffLines], starts: &[Vec<usize>; 2]) -> Self {
        let runs = runs(changes);
        let mut all = Vec::new();
        for (n, run) in runs.iter().enumerate() {
            let side = side_of(run) as usize;
            let (own, other) = (&run[side], &run[1 - side]);
            let starts = &starts[side];
            let first = starts.partition_point(|start| *start <= own.start);
            let end = starts.partition_point(|start| *start < own.end);
            let mut start = own.start;
            let ends = starts[first..end.max(first)].iter().copied();
            for (i, end) in ends.chain([own.end]).enumerate() {
                let mut lines = [start..end, start..end];
                lines[1 - side] = match i {
                    0 => other.clone(),
                    _ => other.end..other.end,
                };
                all.push(Change { lines, run: n });
                start = end;
            }
        }
        Self { runs, all }
    }

    pub fn all(&self) -> &[Change] {
        &self.all
    }

    /// Those that a caret on a line of `side` is at. With `is_beside` the other side stands beside
    /// it, and a run without lines here is at the line above, as [`Difference`] has it. Several, if
    /// the other side is the one that cuts the run.
    ///
    /// [`Difference`]: super::diff_rows::Difference
    pub fn at(&self, side: Side, line: usize, is_beside: bool) -> Range<usize> {
        let at = side as usize;
        let of_run = |run: usize| {
            let first = self.all.partition_point(|change| change.run < run);
            first..self.all.partition_point(|change| change.run <= run)
        };
        let is_at = |run: &Lines| match run[at].is_empty() {
            true => is_beside && run[at].start.saturating_sub(1) == line,
            false => run[at].contains(&line),
        };
        // The runs are in order, and no line is of more than one but the first one of a side.
        let near = self.runs.partition_point(|run| run[at].end < line);
        let found = (near..self.runs.len())
            .take_while(|n| self.runs[*n][at].start <= line + 1)
            .find(|n| is_at(&self.runs[*n]));
        let Some(run) = found else {
            return 0..0;
        };
        let of_run = of_run(run);
        if is_beside && side_of(&self.runs[run]) != side {
            return of_run;
        }
        let own = self.all[of_run.clone()].iter();
        let within = own.take_while(|change| {
            change.lines[at].is_empty() || change.lines[at].end <= line
        });
        let own = of_run.start + within.count();
        own..(own + 1).min(of_run.end)
    }

    /// The first one that begins below a line of `side`, or how many there are.
    pub fn below(&self, side: Side, line: usize) -> usize {
        let at = side as usize;
        self.all
            .partition_point(|change| change.lines[at].start <= line)
    }
}

pub fn is_word(text: &str) -> bool {
    text.chars().any(char::is_alphanumeric)
}

#[cfg(test)]
mod tests {
    use lapce_core::buffer::diff::DiffBothInfo;

    use super::*;
    use crate::editor::{
        diff_rows::DiffRows,
        unified::{Table, column},
    };

    struct Random(u64);

    impl Random {
        fn below(&mut self, end: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % end as u64) as usize
        }

        /// Runs of changed lines with lines alike between them.
        fn changes(&mut self) -> Vec<DiffLines> {
            let mut at = [0, 0];
            let mut changes = Vec::new();
            for _ in 0..self.below(4) + 1 {
                let alike = self.below(4) + 1;
                changes.push(DiffLines::Both(DiffBothInfo {
                    left: at[0]..at[0] + alike,
                    right: at[1]..at[1] + alike,
                    skip: None,
                }));
                at = at.map(|at| at + alike);
                let kind = self.below(3);
                if kind != 0 {
                    let left = at[0]..at[0] + self.below(9) + 1;
                    at[0] = left.end;
                    changes.push(DiffLines::Left(left));
                }
                if kind != 1 {
                    let right = at[1]..at[1] + self.below(9) + 1;
                    at[1] = right.end;
                    changes.push(DiffLines::Right(right));
                }
            }
            changes
        }

        fn cuts(&mut self, lines: &Range<usize>) -> Vec<Cut> {
            let lines = lines.start + 1..lines.end;
            let cuts = lines.filter_map(|line| {
                let is_end = self.below(2) == 0;
                (self.below(3) == 0).then_some(Cut { line, is_end })
            });
            cuts.collect()
        }
    }

    #[test]
    fn a_caret_is_at_the_change_that_a_step_goes_to() {
        let mut random = Random(0x2545_f491_4f6c_dd1d);
        for _ in 0..3000 {
            let lines = random.changes();
            let mut all_starts = [Vec::new(), Vec::new()];
            for run in runs(&lines) {
                let side = side_of(&run);
                let cuts = random.cuts(&run[side as usize]);
                all_starts[side as usize].extend(starts(&run, &cuts, |_| true));
            }
            let changes = Changes::new(&lines, &all_starts);
            let context = format!("{lines:?} {all_starts:?}");
            // Each line is in one, and they go down on each side.
            for side in 0..2 {
                let of_runs =
                    runs(&lines).into_iter().flat_map(|run| run[side].clone());
                let of_all = changes.all().iter();
                let of_all = of_all.flat_map(|of| of.lines[side].clone());
                assert!(of_all.eq(of_runs), "{context}");
            }
            let rows = DiffRows::new(&lines, |_, _| 1);
            for side in Side::BOTH {
                let own = &all_starts[side as usize];
                let mut next = 0;
                for stop in rows.differences(side, own) {
                    let at = changes.at(side, stop.lines.0, true);
                    assert_eq!(at.start, next, "{side:?} {stop:?} {context}");
                    assert!(!at.is_empty(), "{side:?} {stop:?} {context}");
                    assert_eq!(
                        changes.at(side, stop.lines.1, true),
                        at,
                        "{context}"
                    );
                    next = at.end;
                }
                assert_eq!(next, changes.all().len(), "{context}");
            }
            for (n, change) in changes.all().iter().enumerate() {
                for side in Side::BOTH {
                    for line in change.lines[side as usize].clone() {
                        let at = changes.at(side, line, false);
                        assert_eq!(at, n..n + 1, "{side:?} {line} {context}");
                    }
                }
            }
        }
    }

    #[test]
    fn each_changed_line_is_in_one_change_and_none_crosses_a_cut() {
        let mut random = Random(0x9e37_79b9_7f4a_7c15);
        for _ in 0..5000 {
            let changes = random.changes();
            let words: Vec<_> = (0..64).map(|_| random.below(3) > 0).collect();
            let mut all = [Vec::new(), Vec::new()];
            for run in runs(&changes) {
                let side = side_of(&run) as usize;
                let lines = run[side].clone();
                let cuts = random.cuts(&lines);
                let starts = starts(&run, &cuts, |line| words[line]);
                let context = format!("{run:?} {cuts:?} {starts:?} {words:?}");
                let ends = starts.iter().copied().chain([lines.end]);
                let parts: Vec<_> = [lines.start]
                    .into_iter()
                    .chain(starts.iter().copied())
                    .zip(ends)
                    .map(|(start, end)| start..end)
                    .collect();
                assert!(parts.iter().all(|part| !part.is_empty()), "{context}");
                assert!(
                    parts.len() == 1
                        || parts.iter().all(|part| part.clone().any(|n| words[n])),
                    "one without a word is none of its own: {context}"
                );
                for cut in &cuts {
                    let crosses = parts.iter().any(|part| {
                        (part.start..cut.line).any(|n| words[n])
                            && (cut.line..part.end).any(|n| words[n])
                    });
                    assert!(!crosses, "{cut:?}: {context}");
                }
                for start in &starts {
                    let of = cuts.iter().rfind(|cut| cut.line <= *start);
                    let of = of.expect("a change begins at a cut");
                    assert!(
                        match of.is_end {
                            true => words[*start],
                            false => of.line == *start,
                        },
                        "{of:?}: {context}"
                    );
                }
                all[side].extend(starts);
            }
            goes_down(&changes, &all);
        }
    }

    /// Each view goes through all the lines from the top, change by change.
    fn goes_down(changes: &[DiffLines], starts: &[Vec<usize>; 2]) {
        let rows = DiffRows::new(changes, |_, _| 1);
        let table = Table::new(changes);
        let of_both = Side::BOTH.into_iter().flat_map(|side| {
            let lines = starts[side as usize].iter();
            lines.map(move |line| (side, *line))
        });
        let mut both: Vec<_> = of_both
            .map(|(side, line)| table.line_of(side, line).unwrap())
            .collect();
        both.sort();
        let column = DiffRows::new(&column(changes, true), |_, _| 1);
        let [left, right] = starts;
        let runs = runs(changes).len();
        for (rows, side, starts) in [
            (&rows, Side::Left, left),
            (&rows, Side::Right, right),
            (&column, Side::Right, &both),
        ] {
            let found: Vec<_> = rows.differences(side, starts).collect();
            assert_eq!(found.len(), runs + starts.len(), "{side:?} {changes:?}");
            for of in found.windows(2) {
                assert!(of[0].rows.end <= of[1].rows.start, "{of:?}");
                assert!(of[0].lines.1 < of[1].lines.0, "{of:?}");
            }
            for run in rows.changes() {
                let of_run = found.iter().filter(|of| run.contains(&of.rows.start));
                let height: usize = of_run.map(|of| of.rows.len()).sum();
                assert_eq!(height, run.len(), "all rows of the run");
            }
        }
    }
}
