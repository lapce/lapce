//! Compares two texts line by line.

use std::{
    borrow::Cow,
    collections::HashMap,
    ops::Range,
    sync::atomic::{AtomicU64, Ordering},
};

use lapce_xi_rope::Rope;

use crate::buffer::diff::{DiffBothInfo, DiffLines};

/// The longest common subsequence takes a table of the lines on one side times those on the other,
/// four bytes each: at most 16 MB.
const LARGEST_TABLE: usize = 4 * 1024 * 1024;

/// How often a stretch is split at the lines that are there once, each time in linear time.
const SPLITS: usize = 16;

/// The lines of two texts, all of them shown. `None` if `rev` is no longer that of `atomic_rev`.
pub fn rope_diff(
    left: &Rope,
    right: &Rope,
    rev: u64,
    atomic_rev: &AtomicU64,
) -> Option<Vec<DiffLines>> {
    diff(left, right, LARGEST_TABLE, &|| {
        atomic_rev.load(Ordering::Acquire) != rev
    })
}

fn diff(
    left: &Rope,
    right: &Rope,
    largest_table: usize,
    is_old: &dyn Fn() -> bool,
) -> Option<Vec<DiffLines>> {
    let [left, right] =
        [left, right].map(|text| text.lines(..).collect::<Vec<Cow<str>>>());
    if is_old() {
        return None;
    }
    let alike = left.iter().zip(&right);
    let head = alike.take_while(|(l, r)| l == r).count();
    let alike = left[head..].iter().rev().zip(right[head..].iter().rev());
    let tail = alike.take_while(|(l, r)| l == r).count();
    let counts = [left.len(), right.len()];

    let mut numbers: HashMap<&str, u32> = HashMap::new();
    let [left, right] = [&left, &right].map(|lines| {
        lines[head..lines.len() - tail]
            .iter()
            .map(|line| {
                let next = numbers.len() as u32;
                *numbers.entry(line).or_insert(next)
            })
            .collect::<Vec<u32>>()
    });
    let mut comparison = Comparison {
        is_old,
        largest_table,
        seen: vec![Seen::default(); numbers.len()],
        same: Vec::new(),
    };
    comparison.compare(0..left.len(), 0..right.len(), &left, &right, SPLITS)?;

    let at_the_start = Same {
        left: 0,
        right: 0,
        lines: head,
    };
    let at_the_end = Same {
        left: counts[0] - tail,
        right: counts[1] - tail,
        lines: tail,
    };
    let between = comparison.same.into_iter().map(|same| Same {
        left: same.left + head,
        right: same.right + head,
        ..same
    });
    let same: Vec<Same> = [at_the_start]
        .into_iter()
        .chain(between)
        .chain([at_the_end])
        .collect();
    Some(changes(&same, counts[0], counts[1]))
}

/// Lines that are the same on both sides.
#[derive(Clone, Copy)]
struct Same {
    left: usize,
    right: usize,
    lines: usize,
}

/// How often a line is in the stretch on each side, and where on the right.
#[derive(Clone, Copy, Default)]
struct Seen {
    left: u32,
    right: u32,
    at: usize,
}

struct Comparison<'a> {
    is_old: &'a dyn Fn() -> bool,
    largest_table: usize,
    /// By the number of the line. All zero between two stretches.
    seen: Vec<Seen>,
    same: Vec<Same>,
}

impl Comparison<'_> {
    fn add(&mut self, left: usize, right: usize, lines: usize) {
        match self.same.last_mut() {
            Some(last)
                if last.left + last.lines == left
                    && last.right + last.lines == right =>
            {
                last.lines += lines
            }
            _ if lines > 0 => self.same.push(Same { left, right, lines }),
            _ => {}
        }
    }

    fn compare(
        &mut self,
        mut l: Range<usize>,
        mut r: Range<usize>,
        left: &[u32],
        right: &[u32],
        splits: usize,
    ) -> Option<()> {
        if (self.is_old)() {
            return None;
        }

        let head = left[l.clone()]
            .iter()
            .zip(&right[r.clone()])
            .take_while(|(l, r)| l == r)
            .count();
        self.add(l.start, r.start, head);
        l.start += head;
        r.start += head;
        let tail = left[l.clone()]
            .iter()
            .rev()
            .zip(right[r.clone()].iter().rev())
            .take_while(|(l, r)| l == r)
            .count();
        l.end -= tail;
        r.end -= tail;

        if !l.is_empty() && !r.is_empty() {
            if (l.len() + 1).saturating_mul(r.len() + 1) <= self.largest_table {
                self.by_table(l.clone(), r.clone(), left, right)?;
            } else if splits > 0 {
                let (mut from_left, mut from_right) = (l.start, r.start);
                for (at_left, at_right) in
                    self.there_once(l.clone(), r.clone(), left, right)
                {
                    self.compare(
                        from_left..at_left,
                        from_right..at_right,
                        left,
                        right,
                        splits - 1,
                    )?;
                    self.add(at_left, at_right, 1);
                    (from_left, from_right) = (at_left + 1, at_right + 1);
                }
                if from_left > l.start {
                    self.compare(
                        from_left..l.end,
                        from_right..r.end,
                        left,
                        right,
                        splits - 1,
                    )?;
                }
            }
        }

        self.add(l.end, r.end, tail);
        Some(())
    }

    /// The longest run in the same order of the lines that are in both stretches, once in each.
    fn there_once(
        &mut self,
        l: Range<usize>,
        r: Range<usize>,
        left: &[u32],
        right: &[u32],
    ) -> Vec<(usize, usize)> {
        for line in &left[l.clone()] {
            self.seen[*line as usize].left += 1;
        }
        for at in r.clone() {
            let seen = &mut self.seen[right[at] as usize];
            seen.right += 1;
            seen.at = at;
        }
        let pairs: Vec<(usize, usize)> = l
            .clone()
            .filter_map(|at| {
                let seen = self.seen[left[at] as usize];
                (seen.left == 1 && seen.right == 1).then_some((at, seen.at))
            })
            .collect();
        for line in left[l].iter().chain(&right[r]) {
            self.seen[*line as usize] = Seen::default();
        }

        // `ends[n]` is the pair with the lowest place on the right that ends a run of n + 1.
        let mut ends: Vec<usize> = Vec::new();
        let mut before: Vec<Option<usize>> = Vec::with_capacity(pairs.len());
        for (i, pair) in pairs.iter().enumerate() {
            let n = ends.partition_point(|end| pairs[*end].1 < pair.1);
            before.push(n.checked_sub(1).map(|n| ends[n]));
            if n == ends.len() {
                ends.push(i);
            } else {
                ends[n] = i;
            }
        }
        let mut run: Vec<_> =
            std::iter::successors(ends.last().copied(), |i| before[*i])
                .map(|i| pairs[i])
                .collect();
        run.reverse();
        run
    }

    /// The longest common subsequence.
    fn by_table(
        &mut self,
        l: Range<usize>,
        r: Range<usize>,
        left: &[u32],
        right: &[u32],
    ) -> Option<()> {
        let width = r.len() + 1;
        let mut table = vec![0u32; (l.len() + 1) * width];
        for (i, line) in left[l.clone()].iter().enumerate() {
            if (self.is_old)() {
                return None;
            }
            let (above, row) = table[i * width..].split_at_mut(width);
            for (j, other) in right[r.clone()].iter().enumerate() {
                row[j + 1] = if line == other {
                    above[j] + 1
                } else {
                    above[j + 1].max(row[j])
                };
            }
        }

        let (mut i, mut j) = (l.len(), r.len());
        let mut pairs = Vec::with_capacity(table[i * width + j] as usize);
        while i > 0 && j > 0 {
            let common = table[i * width + j];
            if common == table[i * width + j - 1] {
                j -= 1;
            } else if common == table[(i - 1) * width + j] {
                i -= 1;
            } else {
                i -= 1;
                j -= 1;
                pairs.push((l.start + i, r.start + j));
            }
        }
        for (left, right) in pairs.into_iter().rev() {
            self.add(left, right, 1);
        }
        Some(())
    }
}

fn changes(same: &[Same], left_count: usize, right_count: usize) -> Vec<DiffLines> {
    let mut changes = Vec::new();
    let (mut left, mut right) = (0, 0);
    let end = Same {
        left: left_count,
        right: right_count,
        lines: 0,
    };
    for same in same.iter().chain([&end]) {
        if same.left > left {
            changes.push(DiffLines::Left(left..same.left));
        }
        if same.right > right {
            changes.push(DiffLines::Right(right..same.right));
        }
        left = same.left + same.lines;
        right = same.right + same.lines;
        if same.lines > 0 {
            changes.push(DiffLines::Both(DiffBothInfo {
                left: same.left..left,
                right: same.right..right,
                skip: None,
            }));
        }
    }
    changes
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::buffer::diff::rope_diff as whole_table;

    struct Random(u64);

    impl Random {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 20) as usize % n
        }

        /// A text of up to `lines` lines out of `kinds`, and the same with some of it changed.
        fn texts(&mut self, lines: usize, kinds: usize) -> [String; 2] {
            let line = |random: &mut Self| {
                let end = ["\n", "\n", "\n", "\r\n"][random.below(4)];
                format!("{}{end}", random.below(kinds))
            };
            let left: Vec<String> =
                (0..self.below(lines + 1)).map(|_| line(self)).collect();
            let mut right = left.clone();
            for _ in 0..self.below(8) {
                let start = self.below(right.len() + 1);
                let end = (start + self.below(5)).min(right.len());
                let new: Vec<_> = (0..self.below(5)).map(|_| line(self)).collect();
                right.splice(start..end, new);
            }
            [left, right].map(|lines| {
                let mut text = lines.concat();
                if self.below(3) == 0 {
                    text.truncate(text.trim_end().len());
                }
                text
            })
        }
    }

    fn compare(left: &str, right: &str) -> Vec<DiffLines> {
        rope_diff(&left.into(), &right.into(), 1, &AtomicU64::new(1)).unwrap()
    }

    /// Each line is told once on its side and in order, and those said to be the same are.
    fn check(left: &str, right: &str, changes: &[DiffLines]) {
        let [left, right] = [left, right].map(|text| {
            let text = Rope::from(text);
            text.lines(..).map(String::from).collect::<Vec<_>>()
        });
        let (mut l, mut r) = (0, 0);
        for change in changes {
            match change {
                DiffLines::Left(lines) => {
                    assert_eq!(l, lines.start);
                    l = lines.end;
                }
                DiffLines::Right(lines) => {
                    assert_eq!(r, lines.start);
                    r = lines.end;
                }
                DiffLines::Both(info) => {
                    assert_eq!((l, r), (info.left.start, info.right.start));
                    assert_eq!(left[info.left.clone()], right[info.right.clone()]);
                    (l, r) = (info.left.end, info.right.end);
                }
            }
        }
        assert_eq!((l, r), (left.len(), right.len()));
    }

    #[test]
    fn a_diff_with_a_small_table_is_the_longest_common_one() {
        let mut random = Random(88172645463325252);
        for round in 0..4000 {
            let kinds = [2, 5, 40][round % 3];
            let [left, right] = random.texts(40, kinds);
            let rev = Arc::new(AtomicU64::new(1));
            assert_eq!(
                compare(&left, &right),
                whole_table(
                    left.as_str().into(),
                    right.as_str().into(),
                    1,
                    rev,
                    None
                )
                .unwrap(),
                "{left:?} and {right:?}"
            );
        }
    }

    #[test]
    fn a_diff_past_the_largest_table_tells_each_line_once() {
        let mut random = Random(1234567);
        for round in 0..4000 {
            let kinds = [2, 5, 40, 1000][round % 4];
            let [left, right] = random.texts(60, kinds);
            let largest_table = [0, 20, 100][random.below(3)];
            let changes = diff(
                &left.as_str().into(),
                &right.as_str().into(),
                largest_table,
                &|| false,
            )
            .unwrap();
            check(&left, &right, &changes);
        }
    }

    /// The numbers of the lines on both sides that are taken for the same, with no table.
    fn same(left: &str, right: &str) -> Vec<(usize, usize)> {
        let [left, right] = [left, right].map(|text| text.replace(' ', "\n").into());
        let changes = diff(&left, &right, 0, &|| false).unwrap();
        let both = changes.into_iter().filter_map(|change| match change {
            DiffLines::Both(info) => Some(info.left.zip(info.right)),
            _ => None,
        });
        both.flatten().collect()
    }

    #[test]
    fn past_the_largest_table_a_line_counts_where_it_is_there_once() {
        assert_eq!([(1, 1)], *same("a x b", "c x d"));
        assert!(same("a x b", "c x d x e").is_empty());
        assert!(same("a x b x c", "d x e").is_empty());
        // `x` is there twice, but once on each side of `y`.
        assert_eq!(
            [(1, 1), (3, 3), (5, 5)],
            *same("a x b y c x d", "e x f y g x h")
        );
    }

    #[test]
    fn many_changed_lines_are_told_one_by_one() {
        let text = |changed: &str| {
            (0..60_000)
                .map(|i| match i % 3 {
                    0 => format!("{changed} {i}\n"),
                    1 => format!("line {i}\n"),
                    _ => "}\n".to_string(),
                })
                .collect::<String>()
        };
        let (left, right) = (text("old"), text("new"));
        let changes = compare(&left, &right);
        check(&left, &right, &changes);
        assert_eq!(60_000, changes.len());
        for (i, change) in changes.chunks(3).enumerate() {
            let line = i * 3;
            assert_eq!(DiffLines::Left(line..line + 1), change[0]);
            assert_eq!(DiffLines::Right(line..line + 1), change[1]);
        }
    }

    #[test]
    fn texts_with_nothing_in_common_are_one_change() {
        let text = |word: &str| {
            (0..60_000)
                .map(|i| format!("{word} {i}\n"))
                .collect::<String>()
        };
        assert_eq!(
            vec![DiffLines::Left(0..60_000), DiffLines::Right(0..60_000)],
            compare(&text("old"), &text("new"))
        );
    }

    #[test]
    fn a_diff_ends_wherever_the_text_becomes_an_older_one() {
        let text = |word: &str| -> Rope {
            let lines = (0..300).map(|i| match i % 3 {
                0 => format!("{word} {i}\n"),
                _ => format!("{}\n", i % 7),
            });
            lines.collect::<String>().into()
        };
        let (left, right) = (text("old"), text("new"));
        let diff_till = |turn: usize| {
            let looks = std::cell::Cell::new(0);
            let is_old = || looks.replace(looks.get() + 1) >= turn;
            let changes = diff(&left, &right, LARGEST_TABLE, &is_old);
            (changes.is_some(), looks.get())
        };
        let (is_whole, looks) = diff_till(usize::MAX);
        assert!(is_whole && looks >= 300, "{looks} looks at 300 lines");
        for turn in 0..looks {
            assert_eq!((false, turn + 1), diff_till(turn));
        }
    }

    #[test]
    fn a_diff_of_an_older_text_ends() {
        let rev = AtomicU64::new(2);
        assert_eq!(None, rope_diff(&"a\n".into(), &"b\n".into(), 1, &rev));
    }
}
