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
