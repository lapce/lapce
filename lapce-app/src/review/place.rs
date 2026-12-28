//! Where the lines of a comment are in a text that is another than the one they were written on.

use std::{borrow::Cow, ops::Range};

use floem_rope::Rope;
use lapce_core::buffer::{
    diff::{DiffBothInfo, DiffLines},
    rope_text::RopeText,
};

/// The lines on each side that a moved block is known by.
const AROUND: usize = 3;

/// What became of the lines of a comment, if they are not as they were.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    Changed,
    /// None of them is there. The place is the line before.
    Gone,
}

/// The lines of a comment now, at least one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommentPlace {
    pub lines: Range<usize>,
    pub sign: Option<Sign>,
}

/// Where one line is.
#[derive(Clone, Copy)]
enum Line {
    Kept(usize),
    Changed(usize),
    Gone(usize),
}

impl CommentPlace {
    /// Where `lines` of the text `was` are in `now`, by what [`diff_lines`] says of the two.
    ///
    /// [`diff_lines`]: crate::editor::diff_lines::diff_lines
    pub fn find(
        [was, now]: [&Rope; 2],
        changes: &[DiffLines],
        lines: Range<usize>,
    ) -> Self {
        let last = was.last_line();
        let first = lines.start.min(last);
        let lines = first..lines.end.clamp(first + 1, last + 1);
        let places = lines_now(changes, &lines);
        let says_something = |line: usize| {
            text(was, line)
                .chars()
                .any(|letter| letter.is_alphanumeric())
        };
        let is_all_kept = places.iter().all(|line| matches!(line, Line::Kept(_)));
        // A bracket or an empty line is found in any text.
        let is_any_kept = lines.clone().zip(&places).any(|(line, place)| {
            matches!(place, Line::Kept(_)) && says_something(line)
        });
        if !is_all_kept
            && !is_any_kept
            && let Some(start) = moved_to([was, now], changes, &lines)
        {
            return Self {
                lines: start..start + lines.len(),
                sign: None,
            };
        }
        let there = places.iter().filter_map(|line| match line {
            Line::Kept(at) | Line::Changed(at) => Some(*at),
            Line::Gone(_) => None,
        });
        let (Some(start), Some(end)) = (there.clone().min(), there.max()) else {
            let before = match places.first() {
                Some(Line::Gone(before)) => *before,
                _ => 0,
            };
            return Self {
                lines: before..before + 1,
                sign: Some(Sign::Gone),
            };
        };
        let now = start..end + 1;
        let is_as_it_was = is_all_kept && now.len() == lines.len();
        Self {
            lines: now,
            sign: (!is_as_it_was).then_some(Sign::Changed),
        }
    }
}

/// A line without its line break.
fn text(of: &Rope, line: usize) -> Cow<'_, str> {
    let end = of.line_end_offset(line, true);
    of.slice_to_cow(of.offset_of_line(line)..end)
}

fn lines_now(changes: &[DiffLines], lines: &Range<usize>) -> Vec<Line> {
    let mut places = Vec::with_capacity(lines.len());
    let part_of =
        |run: &Range<usize>| run.start.max(lines.start)..run.end.min(lines.end);
    // How many lines of the new text are above.
    let mut above = 0;
    let mut changes = changes.iter().peekable();
    while let Some(change) = changes.next() {
        match change {
            DiffLines::Both(DiffBothInfo { left, right, .. }) => {
                places.extend(part_of(left).map(|line| {
                    let at = right.start + line - left.start;
                    // Beside the last line of a side there may be none.
                    match right.contains(&at) {
                        true => Line::Kept(at),
                        false => Line::Gone(right.end.max(1) - 1),
                    }
                }));
                above = right.end;
            }
            DiffLines::Left(left) => {
                let new = match changes.peek() {
                    Some(DiffLines::Right(right)) => right.clone(),
                    _ => 0..0,
                };
                places.extend(part_of(left).map(|line| match new.is_empty() {
                    true => Line::Gone(above.max(1) - 1),
                    false => {
                        let n = line - left.start;
                        Line::Changed(new.start + n.min(new.len() - 1))
                    }
                }));
            }
            DiffLines::Right(right) => above = right.end,
        }
    }
    places
}

/// Where `lines` begin, if they and those around them are among the new lines, and only once.
fn moved_to(
    [was, now]: [&Rope; 2],
    changes: &[DiffLines],
    lines: &Range<usize>,
) -> Option<usize> {
    let from = lines.start.saturating_sub(AROUND);
    let to = (lines.end + AROUND).min(was.last_line() + 1);
    let block: Vec<_> = (from..to).map(|line| text(was, line)).collect();
    let mut found = None;
    for change in changes {
        let DiffLines::Right(new) = change else {
            continue;
        };
        let new_lines: Vec<_> = new.clone().map(|line| text(now, line)).collect();
        for (n, place) in new_lines.windows(block.len()).enumerate() {
            if place == block {
                if found.is_some() {
                    return None;
                }
                found = Some(new.start + n + lines.start - from);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, atomic::AtomicU64};

    use super::*;
    use crate::editor::diff_lines::diff_lines;

    const CHANGED: Option<Sign> = Some(Sign::Changed);
    const GONE: Option<Sign> = Some(Sign::Gone);

    fn find(was: &str, now: &str, lines: Range<usize>) -> CommentPlace {
        let texts = [&Rope::from(was), &Rope::from(now)];
        let changes = diff_lines(texts, 0, &Arc::new(AtomicU64::new(0))).unwrap();
        CommentPlace::find(texts, &changes, lines)
    }

    fn assert_at(
        was: &str,
        now: &str,
        lines: Range<usize>,
        wanted: Range<usize>,
        sign: Option<Sign>,
    ) {
        let place = CommentPlace {
            lines: wanted,
            sign,
        };
        assert_eq!(find(was, now, lines.clone()), place, "{lines:?} of {was:?}");
    }

    fn numbered(word: &str, lines: Range<usize>) -> String {
        lines.map(|n| format!("{word} {n}\n")).collect()
    }

    #[test]
    fn a_line_that_stays_is_where_it_stays() {
        let was = numbered("a", 0..10);
        assert_at(&was, &was, 4..5, 4..5, None);
        assert_at(&was, &format!("new\n{was}"), 4..5, 5..6, None);
        assert_at(&was, &was.replace("a 2\n", ""), 4..7, 3..6, None);
        let above = numbered("new", 0..200);
        let again = was.replace("a 3\n", "b 3\n");
        assert_at(&was, &format!("{above}{again}"), 4..5, 204..205, None);
    }

    #[test]
    fn a_changed_line_is_as_far_in_the_changed_ones_as_it_was() {
        let was = numbered("a", 0..10);
        let now = was.replace("a 4\na 5\na 6\n", "b\nc\nd\n");
        assert_at(&was, &now, 5..6, 5..6, CHANGED);
        assert_at(&was, &now, 3..7, 3..7, CHANGED);
        let now = was.replace("a 4\na 5\na 6\n", "b\nc\n");
        assert_at(&was, &now, 6..7, 5..6, CHANGED);
        // Of several it is from the first to the last that is there.
        assert_at(&was, &was.replace("a 4\na 5\n", ""), 3..6, 3..4, CHANGED);
        assert_at(&was, &was.replace("a 5\n", "a 5\nx\n"), 4..7, 4..8, CHANGED);
    }

    #[test]
    fn a_line_that_is_gone_stands_at_the_one_before() {
        let was = numbered("a", 0..10);
        assert_at(&was, &was.replace("a 4\na 5\n", ""), 4..6, 3..4, GONE);
        assert_at(&was, &was.replace("a 0\n", ""), 0..1, 0..1, GONE);
        assert_at(&was, "", 9..10, 0..1, GONE);
        // The empty line behind the last break.
        assert_at("a\nb\n", "a\nb", 2..3, 1..2, GONE);
    }

    #[test]
    fn a_block_that_moved_is_found_there() {
        let rest = numbered("a", 0..30);
        let block = numbered("block", 0..12);
        let was = format!("{block}{rest}");
        assert_at(&was, &format!("{rest}{block}"), 4..6, 34..36, None);
        let twice = format!("{rest}{block}a x\n{block}");
        let place = find(&was, &twice, 4..6);
        assert_eq!(place.sign, GONE, "{place:?}");
        // A line around it is another.
        let other = block.replace("block 2\n", "other\n");
        assert_eq!(find(&was, &format!("{rest}{other}"), 4..6).sign, GONE);
        assert_at(&was, &format!("{rest}{other}"), 6..7, 36..37, None);
    }

    #[test]
    fn lines_that_are_partly_there_stay_though_their_like_was_put_in() {
        let block = numbered("b", 0..12);
        let was = format!("{block}{}", numbered("a", 0..30));
        let now = was.replace("b 5\n", "x 5\n") + &block;
        assert_at(&was, &now, 4..7, 4..7, CHANGED);
    }

    #[test]
    fn one_block_above_equal_ones_leaves_a_line_in_the_run_of_them() {
        let block = "{\n  same\n}\n";
        let of = |n: usize| format!("start\n{}end\n", block.repeat(n));
        let place = find(&of(4), &of(5), 5..6);
        assert_eq!(place.sign, None);
        assert_eq!(place.lines.start % 3, 2, "{place:?}");
        assert!((2..15).contains(&place.lines.start), "{place:?}");
    }

    #[test]
    fn the_first_and_the_last_line_and_a_text_without_any() {
        let was = "a\nb\nc";
        assert_at(was, "x\na\nb\nc", 0..1, 1..2, None);
        assert_at(was, "a\nb\nc\nd", 2..3, 2..3, None);
        assert_at("", "", 0..1, 0..1, None);
        assert_at("", "a\n", 0..1, 1..2, None);
        assert_at(was, "x\ny\nz", 7..9, 2..3, CHANGED);
    }

    #[test]
    fn a_line_break_of_two_letters_is_one() {
        let was = numbered("a", 0..10).replace('\n', "\r\n");
        let now = format!("new\r\n{was}");
        assert_at(&was, &now, 4..5, 5..6, None);
        let place = find(&was, &numbered("a", 0..10), 4..5);
        assert_eq!(place.lines, 4..5);
        let rest = numbered("b", 0..30).replace('\n', "\r\n");
        let [was, now] = [format!("{was}{rest}"), format!("{rest}{was}")];
        assert_at(&was, &now, 5..6, 35..36, None);
    }

    /// Numbers that look random and are the same each time.
    struct Dice(u64);

    impl Dice {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }
    }

    /// The lines around `line` that have its text.
    fn equal_lines(lines: &[&str], line: usize) -> Range<usize> {
        let is_equal = |other: &&&str| **other == lines[line];
        let above = lines[..line].iter().rev().take_while(is_equal).count();
        let below = lines[line..].iter().take_while(is_equal).count();
        line - above..line + below
    }

    /// No comparison can tell which of equal lines is which.
    #[test]
    fn a_line_without_a_sign_has_its_text_in_its_run_of_equal_lines() {
        const WORDS: [&str; 6] = ["", "}", "    }", "x", "let y;", "    z();"];
        let mut dice = Dice(0x9e3779b97f4a7c15);
        let mut without_a_sign = 0;
        let [mut untouched, mut in_place, mut with_a_sign] = [0; 3];
        for round in 0..3000 {
            // Each line with where it came from.
            let mut now: Vec<(Option<usize>, String)> = (0..5 + dice.below(40))
                .map(|n| {
                    let text = match dice.below(3) {
                        0 => format!("only {n}"),
                        _ => WORDS[dice.below(WORDS.len())].to_string(),
                    };
                    (Some(n), text)
                })
                .collect();
            let join = |lines: &[(Option<usize>, String)]| {
                let lines: Vec<_> =
                    lines.iter().map(|(_, text)| text.as_str()).collect();
                lines.join("\n")
            };
            let was = join(&now);
            for _ in 0..1 + dice.below(4) {
                let at = dice.below(now.len());
                let len = 1 + dice.below(4).min(now.len() - at - 1);
                match dice.below(3) {
                    0 if len < now.len() => drop(now.drain(at..at + len)),
                    1 => now[at] = (None, format!("new {round}")),
                    _ => {
                        let word = WORDS[dice.below(WORDS.len())].to_string();
                        now.insert(at, (None, word));
                    }
                }
            }
            let text = join(&now);
            let texts = [&Rope::from(was.as_str()), &Rope::from(text.as_str())];
            let rev = Arc::new(AtomicU64::new(0));
            let changes = diff_lines(texts, 0, &rev).unwrap();
            let [was, text] =
                [&was, &text].map(|text| text.split('\n').collect::<Vec<_>>());
            for line in 0..was.len() {
                let place = CommentPlace::find(texts, &changes, line..line + 1);
                let CommentPlace { lines, sign } = place;
                assert!(!lines.is_empty() && lines.end <= text.len());
                let true_place = now.iter().position(|(of, _)| *of == Some(line));
                if sign.is_none() {
                    without_a_sign += 1;
                    assert_eq!(text[lines.start], was[line]);
                }
                let Some(at) = true_place else {
                    // Text that is nowhere else is not found where it is gone.
                    assert!(sign.is_some() || !was[line].starts_with("only"));
                    continue;
                };
                untouched += 1;
                match sign {
                    None if equal_lines(&text, at).contains(&lines.start) => {
                        in_place += 1;
                    }
                    None => assert!(!was[line].starts_with("only")),
                    Some(_) => with_a_sign += 1,
                }
            }
        }
        assert!(without_a_sign > 10_000, "{without_a_sign}");
        assert!(in_place + with_a_sign <= untouched);
        // Where an edit puts an equal line in nearby, two answers are as good.
        let elsewhere = untouched - in_place - with_a_sign;
        assert!(elsewhere * 1000 < untouched, "{elsewhere} of {untouched}");
        assert!(
            with_a_sign * 100 < untouched,
            "{with_a_sign} of {untouched}"
        );
    }
}
