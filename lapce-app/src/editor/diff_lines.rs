//! What a diff shows of the lines that did not change, and what stays shown over an edit.

use std::{
    ops::Range,
    sync::{Arc, atomic::AtomicU64},
};

use floem_rope::Rope;
use lapce_core::buffer::{
    diff::{DiffBothInfo, DiffLines, rope_diff},
    rope_text::RopeText,
};

/// The lines shown on each side of a change.
const CONTEXT: usize = 3;

/// The lines of two texts, all of them shown. `None` if `rev` is no longer that of `atomic_rev`.
///
/// Unlike [`rope_diff`]'s, they have the empty line after a text's last line break. If one side
/// alone has it, the last block has a line more on that side.
pub fn diff_lines(
    texts: [&Rope; 2],
    rev: u64,
    atomic_rev: &Arc<AtomicU64>,
) -> Option<Vec<DiffLines>> {
    let mut changes = rope_diff(
        texts[0].clone(),
        texts[1].clone(),
        rev,
        atomic_rev.clone(),
        None,
    )?;
    let ends = ends(&changes);
    let lines = [0, 1].map(|i| texts[i].last_line() + 1);
    if ends != lines {
        let [left, right] = [0, 1].map(|i| ends[i]..lines[i]);
        match changes.last_mut() {
            Some(DiffLines::Both(both)) => {
                both.left.end = left.end;
                both.right.end = right.end;
            }
            _ => changes.push(DiffLines::Both(DiffBothInfo {
                left,
                right,
                skip: None,
            })),
        }
    }
    Some(changes)
}

/// How many lines of each side `changes` have.
fn ends(changes: &[DiffLines]) -> [usize; 2] {
    let mut ends = [0, 0];
    for change in changes {
        match change {
            DiffLines::Left(left) => ends[0] = left.end,
            DiffLines::Right(right) => ends[1] = right.end,
            DiffLines::Both(both) => ends = [both.left.end, both.right.end],
        }
    }
    ends
}

/// The lines of a block of both sides. Beside the last one of a side there may be none.
pub fn len(both: &DiffBothInfo) -> usize {
    both.left.len().max(both.right.len())
}

/// Hides what is far from any change.
pub fn hide_far_lines(changes: &mut [DiffLines]) {
    let last = changes.len().saturating_sub(1);
    for (i, change) in changes.iter_mut().enumerate() {
        if let DiffLines::Both(both) = change {
            let len = len(both);
            let start = if i == 0 { 0 } else { CONTEXT };
            let end = if i == last && i > 0 { 0 } else { CONTEXT };
            both.skip = (len > start + end).then(|| start..len.saturating_sub(end));
        }
    }
}

/// Hides, of the lines hidden in `changes`, those alone for which `hidden` says so of the line on
/// each side.
pub fn hide_only(
    changes: &[DiffLines],
    hidden: impl Fn([Option<usize>; 2]) -> bool,
) -> Vec<DiffLines> {
    let mut only = Vec::with_capacity(changes.len());
    for change in changes {
        let DiffLines::Both(both) = change else {
            only.push(change.clone());
            continue;
        };
        let line = |side: &Range<usize>, n: usize| {
            Some(side.start + n).filter(|line| *line < side.end)
        };
        let mut runs: Vec<Range<usize>> = Vec::new();
        for n in both.skip.clone().unwrap_or(0..0) {
            if hidden([line(&both.left, n), line(&both.right, n)]) {
                match runs.last_mut() {
                    Some(run) if run.end == n => run.end = n + 1,
                    _ => runs.push(n..n + 1),
                }
            }
        }
        // A block has one run of hidden lines, so that each further one begins a block.
        let part = |of: &Range<usize>, part: &Range<usize>| {
            let at = |n: usize| (of.start + n).min(of.end);
            at(part.start)..at(part.end)
        };
        let mut start = 0;
        for i in 0..runs.len().max(1) {
            let end = runs.get(i + 1).map_or(len(both), |next| next.start);
            only.push(DiffLines::Both(DiffBothInfo {
                left: part(&both.left, &(start..end)),
                right: part(&both.right, &(start..end)),
                skip: runs.get(i).map(|run| run.start - start..run.end - start),
            }));
            start = end;
        }
    }
    only
}

/// Whether a line of the left or the right side is among the hidden ones.
pub fn is_hidden(changes: &[DiffLines], is_right: bool, line: usize) -> bool {
    changes.iter().any(|change| match change {
        DiffLines::Both(both) => both.skip.as_ref().is_some_and(|skip| {
            let start = if is_right { &both.right } else { &both.left }.start;
            skip.contains(&line.wrapping_sub(start))
        }),
        _ => false,
    })
}

/// Shows a line of the left or the right side, and the lines around it.
pub fn show_line(
    changes: &[DiffLines],
    is_right: bool,
    line: usize,
) -> Vec<DiffLines> {
    show_lines(changes, is_right, line..line + 1)
}

/// Shows lines of the left or the right side, and those around them.
pub fn show_lines(
    changes: &[DiffLines],
    is_right: bool,
    lines: Range<usize>,
) -> Vec<DiffLines> {
    let around = lines.start.saturating_sub(CONTEXT)..lines.end + CONTEXT;
    hide_only(changes, |lines| {
        !lines[is_right as usize].is_some_and(|line| around.contains(&line))
    })
}

/// Where the lines of a side's text before an edit are after it, `None` if it did not change.
pub type Moved = Option<Vec<DiffLines>>;

/// Hides, of the lines hidden in `new`, those alone that were hidden in `old`, so that an edit
/// takes no line out of sight.
pub fn hide_what_was_hidden(
    old: &[DiffLines],
    moved: &[Moved; 2],
    new: &[DiffLines],
) -> Vec<DiffLines> {
    let ends = ends(new);
    let hidden = [0, 1].map(|side| {
        let mut before = Vec::new();
        for change in old {
            if let DiffLines::Both(both) = change
                && let Some(skip) = &both.skip
            {
                let of = if side == 0 { &both.left } else { &both.right };
                before.extend(
                    skip.clone().map(|n| of.start + n).filter(|n| *n < of.end),
                );
            }
        }
        let mut hidden = vec![false; ends[side]];
        let mut hide = |line: usize| {
            if let Some(hidden) = hidden.get_mut(line) {
                *hidden = true;
            }
        };
        match &moved[side] {
            None => before.into_iter().for_each(hide),
            Some(moved) => {
                let mut before = before.into_iter().peekable();
                for change in moved {
                    let DiffLines::Both(both) = change else {
                        continue;
                    };
                    while before.next_if(|n| *n < both.left.start).is_some() {}
                    while let Some(n) = before.next_if(|n| *n < both.left.end) {
                        hide(both.right.start + n - both.left.start);
                    }
                }
            }
        }
        hidden
    });
    hide_only(new, |lines| {
        let mut sides = lines.iter().zip(&hidden);
        sides.all(|(line, hidden)| line.is_none_or(|line| hidden[line]))
    })
}

/// Where `line` is after an edit. For one that is gone it is the line in its place, or the next.
pub fn moved_line(moved: &Moved, line: usize) -> usize {
    let Some(moved) = moved else {
        return line;
    };
    let mut changes = moved.iter().peekable();
    while let Some(change) = changes.next() {
        match change {
            DiffLines::Both(both) if line < both.left.end => {
                let to = both.right.start + line - both.left.start;
                return to.min(both.right.end.max(1) - 1);
            }
            DiffLines::Left(left) if line < left.end => {
                let n = line - left.start;
                return match changes.peek() {
                    Some(DiffLines::Right(right)) => {
                        right.start + n.min(right.len())
                    }
                    _ => ends(&moved[..moved.len() - changes.len()])[1],
                };
            }
            _ => {}
        }
    }
    ends(moved)[1].max(1) - 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(left: &str, right: &str) -> Vec<DiffLines> {
        let rev = Arc::new(AtomicU64::new(0));
        diff_lines([&Rope::from(left), &Rope::from(right)], 0, &rev).unwrap()
    }

    fn both(
        left: Range<usize>,
        right: Range<usize>,
        skip: Option<Range<usize>>,
    ) -> DiffLines {
        DiffLines::Both(DiffBothInfo { left, right, skip })
    }

    /// The lines of a side that are hidden.
    fn hidden(changes: &[DiffLines], side: usize) -> Vec<usize> {
        let mut hidden = Vec::new();
        for change in changes {
            if let DiffLines::Both(both) = change
                && let Some(skip) = &both.skip
            {
                let of = [&both.left, &both.right][side];
                hidden.extend(
                    skip.clone().map(|n| of.start + n).filter(|n| *n < of.end),
                );
            }
        }
        hidden
    }

    #[test]
    fn the_empty_line_after_the_last_line_break_is_one() {
        assert_eq!(lines("a\n", "a\n"), [both(0..2, 0..2, None)]);
        assert_eq!(lines("a\n", "a"), [both(0..2, 0..1, None)]);
        assert_eq!(lines("a", "a\n"), [both(0..1, 0..2, None)]);
        assert_eq!(lines("a", "a"), [both(0..1, 0..1, None)]);
        assert_eq!(lines("", ""), [both(0..1, 0..1, None)]);
        assert_eq!(
            lines("a", "b\n"),
            [
                DiffLines::Left(0..1),
                DiffLines::Right(0..1),
                both(1..1, 1..2, None)
            ]
        );
    }

    #[test]
    fn the_empty_last_line_is_hidden_with_those_far_from_a_change() {
        let text = |first: &str| format!("{first}\n{}", "x\n".repeat(9));
        let mut changes = lines(&text("a"), &text("b"));
        hide_far_lines(&mut changes);
        assert_eq!(changes[2], both(1..11, 1..11, Some(3..10)));
    }

    #[test]
    fn a_line_is_shown_with_those_around_it() {
        let text = |last: &str| format!("{}{last}", "x\n".repeat(30));
        let mut changes = lines(&text("a"), &text("b"));
        hide_far_lines(&mut changes);
        assert_eq!(hidden(&changes, 1), (0..27).collect::<Vec<_>>());
        let changes = show_line(&changes, true, 10);
        let expected: Vec<_> = (0..7).chain(14..27).collect();
        assert_eq!(hidden(&changes, 0), expected);
        assert_eq!(hidden(&changes, 1), expected);
        assert_eq!(ends(&changes), [31, 31]);
        let changes = show_line(&changes, true, 0);
        assert_eq!(hidden(&changes, 1), [&[4, 5, 6], &expected[7..]].concat());
    }

    /// Texts of few different lines, so that lines are alike, and edits of them at random: a line
    /// that was shown and is still there stays shown.
    #[test]
    fn no_edit_hides_a_line_that_was_shown() {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut below = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let rope = |lines: &[String]| Rope::from(lines.join("\n"));
        for _ in 0..500 {
            // Each line is one of its kind, so that a line after an edit is known by its text.
            let left: Vec<String> =
                (0..20 + below(40)).map(|n| format!("{n}")).collect();
            let mut right = left.clone();
            let mut made = 0;
            let mut edit = |right: &mut Vec<String>| {
                let at = below(right.len());
                made += 1;
                match below(3) {
                    0 if right.len() > 1 => drop(right.remove(at)),
                    1 => right.insert(at, format!("new {made}")),
                    _ => right[at] = format!("other {made}"),
                }
            };
            for _ in 0..3 {
                edit(&mut right);
            }
            let rev = Arc::new(AtomicU64::new(0));
            let diff = |a: &[String], b: &[String]| {
                diff_lines([&rope(a), &rope(b)], 0, &rev).unwrap()
            };
            let mut changes = diff(&left, &right);
            hide_far_lines(&mut changes);
            for _ in 0..4 {
                let before = right.clone();
                edit(&mut right);
                let was_hidden: Vec<&String> =
                    hidden(&changes, 1).iter().map(|n| &before[*n]).collect();
                let moved = [None, Some(diff(&before, &right))];
                let mut new = diff(&left, &right);
                hide_far_lines(&mut new);
                let far = hidden(&new, 1);
                let new = hide_what_was_hidden(&changes, &moved, &new);
                let expected: Vec<usize> = far
                    .into_iter()
                    .filter(|n| was_hidden.contains(&&right[*n]))
                    .collect();
                assert_eq!(hidden(&new, 1), expected);
                for (n, line) in before.iter().enumerate() {
                    if let Some(at) = right.iter().position(|other| other == line) {
                        assert_eq!(moved_line(&moved[1], n), at);
                    }
                }
                changes = new;
            }
        }
    }

    #[test]
    fn a_line_that_is_gone_leads_to_the_next() {
        let moved = Some(lines("a\nb\nc\nd", "a\nd"));
        let to = |line| moved_line(&moved, line);
        assert_eq!([0, 1, 2, 3].map(to), [0, 1, 1, 1]);
        let moved = Some(lines("a\nb\nc", "a\nx\nc"));
        assert_eq!(moved_line(&moved, 1), 1);
        let moved = Some(lines("a\nb\nc", "a"));
        assert_eq!(
            moved_line(&moved, 2),
            1,
            "past the end: there is no next line"
        );
    }
}
