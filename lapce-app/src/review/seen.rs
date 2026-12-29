//! Which changed lines of the files of a review a person has had in sight, in this window tab.

use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
    rc::Rc,
    sync::{Arc, atomic::AtomicU64},
};

use floem_rope::Rope;
use lapce_core::buffer::{diff::DiffLines, rope_text::RopeText};
use lapce_rpc::buffer::BufferId;

use crate::editor::{changes::Lines, diff_lines::diff_lines, diff_rows::Side};

/// A document at a revision.
pub type Stamp = (BufferId, u64);

/// By the names of the files.
pub type SeenFiles = Rc<RefCell<HashMap<String, Seen>>>;

/// What was in sight of the texts of a difference. It goes along with each line that stays as a text
/// becomes another.
#[derive(Default)]
pub struct Seen([SeenText; 2]);

#[derive(Default)]
struct SeenText {
    text: Option<(Stamp, Rope)>,
    /// Whether each line was seen, up to the last one that was.
    lines: Vec<bool>,
    /// The rows seen of lines that have others, with how many rows they had then.
    in_part: HashMap<usize, (usize, BTreeSet<usize>)>,
}

impl SeenText {
    fn follow(&mut self, stamp: Stamp, now: &Rope) {
        let before = match &self.text {
            Some((of, _)) if *of == stamp => return,
            before => before.as_ref().map(|(_, text)| text),
        };
        if let Some(before) = before {
            let counted = Arc::new(AtomicU64::new(0));
            let both = diff_lines([before, now], 0, &counted).unwrap_or_default();
            let mut lines = vec![false; now.last_line() + 1];
            for part in both {
                if let DiffLines::Both(both) = part {
                    for (was, is) in both.left.zip(both.right) {
                        lines[is] = self.has(was);
                    }
                }
            }
            self.lines = lines;
            self.in_part.clear();
        }
        self.text = Some((stamp, now.clone()));
    }

    fn has(&self, line: usize) -> bool {
        self.lines.get(line) == Some(&true)
    }

    fn see(&mut self, line: usize, row: usize, rows: usize) {
        if self.has(line) {
            return;
        }
        let (of, seen) = self.in_part.entry(line).or_default();
        if *of != rows {
            (*of, *seen) = (rows, BTreeSet::new());
        }
        seen.insert(row);
        if seen.len() < rows {
            return;
        }
        self.in_part.remove(&line);
        if self.lines.len() <= line {
            self.lines.resize(line + 1, false);
        }
        self.lines[line] = true;
    }

    fn unseen_row(&self, line: usize) -> Option<usize> {
        if self.has(line) {
            return None;
        }
        let seen = self.in_part.get(&line).map(|(_, seen)| seen);
        let row = (0..).find(|row| seen.is_none_or(|seen| !seen.contains(row)));
        row.or(Some(0))
    }
}

impl Seen {
    /// Goes on with these texts, None for a side without one.
    pub fn follow(&mut self, texts: [Option<(Stamp, &Rope)>; 2]) {
        for (of, now) in self.0.iter_mut().zip(texts) {
            if let Some((stamp, now)) = now {
                of.follow(stamp, now);
            }
        }
    }

    /// Row `row` of a line that has `rows` was in sight.
    pub fn see(&mut self, side: Side, line: usize, row: usize, rows: usize) {
        self.0[side as usize].see(line, row, rows);
    }

    /// Of each side the first of `lines` that was not wholly in sight, with the first row of it that
    /// was not.
    pub fn first_unseen(&self, lines: &Lines) -> [Option<(usize, usize)>; 2] {
        [0, 1].map(|side| {
            let mut lines = lines[side].clone();
            lines.find_map(|line| Some((line, self.0[side].unseen_row(line)?)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(lines: impl IntoIterator<Item = String>) -> Rope {
        lines.into_iter().collect::<String>().into()
    }

    fn numbered(lines: std::ops::Range<usize>) -> impl Iterator<Item = String> {
        lines.map(|n| format!("line {n}\n"))
    }

    fn unseen(seen: &Seen, lines: std::ops::Range<usize>) -> Vec<usize> {
        let is_unseen =
            |line: &usize| seen.first_unseen(&[0..0, *line..line + 1])[1].is_some();
        lines.filter(is_unseen).collect()
    }

    #[test]
    fn a_line_is_seen_once_each_of_its_rows_was() {
        let mut seen = Seen::default();
        seen.see(Side::Right, 3, 0, 3);
        seen.see(Side::Right, 3, 2, 3);
        assert_eq!(seen.first_unseen(&[0..0, 3..4]), [None, Some((3, 1))]);
        // With another width the line has other rows.
        seen.see(Side::Right, 3, 1, 2);
        assert_eq!(seen.first_unseen(&[0..0, 3..4]), [None, Some((3, 0))]);
        seen.see(Side::Right, 3, 0, 2);
        assert_eq!(seen.first_unseen(&[0..0, 3..4]), [None, None]);
        assert_eq!(
            seen.first_unseen(&[3..4, 2..4]),
            [Some((3, 0)), Some((2, 0))]
        );
        // It stays so.
        seen.see(Side::Right, 3, 0, 5);
        assert_eq!(seen.first_unseen(&[0..0, 3..4]), [None, None]);
    }

    #[test]
    fn a_line_that_is_written_anew_has_no_row_that_was_seen() {
        let of = BufferId::next();
        let [before, after] = ["one\nlong\n", "one\nother\n"].map(Rope::from);
        let mut seen = Seen::default();
        seen.follow([None, Some(((of, 1), &before))]);
        seen.see(Side::Right, 1, 0, 2);
        seen.follow([None, Some(((of, 2), &after))]);
        seen.see(Side::Right, 1, 1, 2);
        assert_eq!(seen.first_unseen(&[0..0, 1..2]), [None, Some((1, 0))]);
    }

    #[test]
    fn a_line_that_is_written_anew_is_unseen_and_the_others_stay_so() {
        let of = BufferId::next();
        let before = text(numbered(0..20));
        let mut seen = Seen::default();
        seen.follow([None, Some(((of, 1), &before))]);
        for line in 0..20 {
            seen.see(Side::Right, line, 0, 1);
        }
        assert!(unseen(&seen, 0..20).is_empty());
        let new = ["new\n".to_string(), "too\n".to_string()];
        let after = numbered(0..5).chain(new).chain(numbered(6..20));
        let after = text(after);
        seen.follow([None, Some(((of, 2), &after))]);
        assert_eq!(unseen(&seen, 0..21), [5, 6]);
        // The same text in another tab.
        seen.follow([None, Some(((BufferId::next(), 1), &after))]);
        assert_eq!(unseen(&seen, 0..21), [5, 6]);
    }
}
