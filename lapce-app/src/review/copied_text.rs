//! The text that an agent gets of the comments.

use std::ops::Range;

use super::place::Sign;

const WANTED: &str = "Answer the questions, change the code where a comment asks \
                      for it, and name the numbers in your reply.";

/// How many lines of a side are quoted.
const QUOTED: usize = 10;

/// What the comments are about, all together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    /// The branch, or "commit" and its id.
    pub work: String,
    /// The base and the commit that is compared, if the comparison is there.
    pub base: Option<(String, Option<String>)>,
}

/// A comment to be copied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommentToCopy {
    pub number: u32,
    pub text: String,
    /// The lines that are removed.
    pub old: Option<LinesToCopy>,
    pub new: Option<LinesToCopy>,
    /// Whether the file had changes as it was written, and has none now.
    pub has_no_changes_now: bool,
}

/// Lines of one side of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinesToCopy {
    /// From the root of the repository, with slashes.
    pub path: String,
    /// Where they are now, one after the other.
    pub lines: Vec<Range<usize>>,
    pub sign: Option<Sign>,
    /// What they say, or said if they are not as they were.
    pub quote: Vec<String>,
}

/// It can be pasted into a terminal: it has no control character but the tab and the line break, and
/// does not end with one.
pub fn text_to_copy(heading: &Heading, comments: &[CommentToCopy]) -> String {
    let work = one_line(&heading.work);
    let base = match &heading.base {
        Some((base, Some(commit))) => {
            format!(", compared with {} ({})", one_line(base), one_line(commit))
        }
        Some((base, None)) => format!(", compared with {}", one_line(base)),
        None => String::new(),
    };
    let since = heading.base.as_ref().and_then(|(_, commit)| commit.clone());
    let since = since.map_or("the base".to_string(), |since| one_line(&since));
    let mut text = format!("Review comments on {work}{base}.\n{WANTED}");
    for comment in comments {
        let number = comment.number;
        text += &format!("\n\n{number}. {}", comment.place(&since));
        for part in [comment.quote(), clean(comment.text.trim())] {
            if !part.is_empty() {
                text += "\n\n";
                text += &indented(&part);
            }
        }
    }
    text
}

impl CommentToCopy {
    fn place(&self, since: &str) -> String {
        let removed = |old: &LinesToCopy| {
            let word = old.word();
            format!("removed, {word} {} in {since}", old.numbers())
        };
        let mut notes = Vec::new();
        let place = match (&self.old, &self.new) {
            (old, Some(new)) => {
                notes
                    .extend(old.as_ref().map(|old| format!("and {}", removed(old))));
                notes.extend(new.change());
                format!("{}:{}", one_line(&new.path), new.numbers())
            }
            (Some(old), None) => {
                notes.push(removed(old));
                one_line(&old.path)
            }
            (None, None) => String::new(),
        };
        if self.has_no_changes_now {
            notes.push("the file has no changes now".to_string());
        }
        match notes.is_empty() {
            true => place,
            false => format!("{place} ({})", notes.join("; ")),
        }
    }

    fn quote(&self) -> String {
        let quoted = match (&self.old, &self.new) {
            (Some(old), Some(new)) => {
                let signed = |of: &LinesToCopy, sign: &str| {
                    let lines = of.quoted().into_iter();
                    lines.map(|line| format!("{sign} {line}")).collect()
                };
                let mut lines: Vec<String> = signed(old, "-");
                lines.extend::<Vec<_>>(signed(new, "+"));
                lines
            }
            (Some(only), None) | (None, Some(only)) => only.quoted(),
            (None, None) => Vec::new(),
        };
        let lines = quoted.iter().map(|line| format!("> {line}"));
        let lines = lines.map(|line| line.trim_end().to_string());
        lines.collect::<Vec<_>>().join("\n")
    }
}

impl LinesToCopy {
    fn count(&self) -> usize {
        self.lines.iter().map(Range::len).sum()
    }

    fn word(&self) -> &'static str {
        if self.count() == 1 { "line" } else { "lines" }
    }

    fn numbers(&self) -> String {
        let of = |lines: &Range<usize>| match lines.len() {
            1 => format!("{}", lines.start + 1),
            _ => format!("{}-{}", lines.start + 1, lines.end),
        };
        self.lines.iter().map(of).collect::<Vec<_>>().join(", ")
    }

    fn change(&self) -> Option<String> {
        let is_one = self.quote.len() == 1;
        Some(match (self.sign?, is_one) {
            (Sign::Changed, true) => "the line has changed since".to_string(),
            (Sign::Changed, false) => "the lines have changed since".to_string(),
            (Sign::Gone, true) => "the line below it is gone".to_string(),
            (Sign::Gone, false) => "the lines below it are gone".to_string(),
        })
    }

    /// Without the space that all of them begin with. An empty line alone says nothing.
    fn quoted(&self) -> Vec<String> {
        // A line can have the end of another kind of line in it, and nothing is to stand
        // without the mark of a quote.
        let lines: Vec<_> = self.quote.iter().map(|line| one_line(line)).collect();
        let shown = &lines[..lines.len().min(QUOTED)];
        let mut space: Option<&str> = None;
        for line in shown.iter().filter(|line| !line.trim().is_empty()) {
            let own = &line[..line.len() - line.trim_start().len()];
            space = Some(space.map_or(own, |space| alike(space, own)));
        }
        let space = space.map_or(0, str::len);
        let without = |line: &String| line.get(space..).unwrap_or("").to_string();
        let mut quoted: Vec<_> = shown.iter().map(without).collect();
        if lines.len() > QUOTED {
            quoted.push("...".to_string());
        }
        if quoted.iter().all(|line| line.trim().is_empty()) {
            quoted.clear();
        }
        quoted
    }
}

/// What both begin with.
fn alike<'a>(one: &'a str, other: &str) -> &'a str {
    let mut both = one.char_indices().zip(other.chars());
    let end = both.find(|((_, one), other)| one != other);
    let end = end.map_or(one.len().min(other.len()), |((at, _), _)| at);
    &one[..end]
}

fn indented(text: &str) -> String {
    let lines = text.split('\n').map(|line| match line.trim_end() {
        "" => String::new(),
        line => format!("   {line}"),
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// Of the control characters only the tab and the line break stay. "\r" is Enter in a terminal, and
/// an escape sequence can end a paste, so that what follows is run.
fn clean(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let stays =
        |letter: &char| !letter.is_control() || matches!(letter, '\t' | '\n');
    text.chars().filter(stays).collect()
}

fn one_line(text: &str) -> String {
    let stays = |letter: &char| !letter.is_control() || *letter == '\t';
    text.chars().filter(stays).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heading() -> Heading {
        Heading {
            work: "review-panel".into(),
            base: Some(("master".into(), Some("3e7ae41".into()))),
        }
    }

    fn lines(path: &str, lines: Range<usize>, quote: &[&str]) -> LinesToCopy {
        LinesToCopy {
            path: path.into(),
            lines: vec![lines],
            sign: None,
            quote: quote.iter().map(|line| line.to_string()).collect(),
        }
    }

    fn on_new(number: u32, text: &str, new: LinesToCopy) -> CommentToCopy {
        CommentToCopy {
            number,
            text: text.into(),
            old: None,
            new: Some(new),
            has_no_changes_now: false,
        }
    }

    /// The text below the two lines of the head.
    fn below(comment: CommentToCopy) -> String {
        let text = text_to_copy(&heading(), &[comment]);
        let (_, below) = text.split_once(&format!("{WANTED}\n\n")).unwrap();
        below.to_string()
    }

    #[test]
    fn the_text_is_the_one_written_by_hand() {
        let removed = CommentToCopy {
            number: 1,
            text: "Why did this go?".into(),
            old: Some(lines(
                "lapce-app/src/window_tab.rs",
                49..50,
                &["    let version = doc.version();"],
            )),
            new: None,
            has_no_changes_now: false,
        };
        let block = on_new(
            2,
            "This block is the same as the one in doc.rs. Share it.\n\nOr is it?\n",
            lines(
                "lapce-app/src/window_tab.rs",
                3171..3175,
                &[
                    "        let DocHistory { path } = match content {",
                    "            DocContent::File { path } => DocHistory {",
                    "",
                    "                path,",
                ],
            ),
        );
        let wanted = "\
Review comments on review-panel, compared with master (3e7ae41).
Answer the questions, change the code where a comment asks for it, and name the numbers in your reply.

1. lapce-app/src/window_tab.rs (removed, line 50 in 3e7ae41)

   > let version = doc.version();

   Why did this go?

2. lapce-app/src/window_tab.rs:3172-3175

   > let DocHistory { path } = match content {
   >     DocContent::File { path } => DocHistory {
   >
   >         path,

   This block is the same as the one in doc.rs. Share it.

   Or is it?";
        assert_eq!(text_to_copy(&heading(), &[removed, block]), wanted);
    }

    #[test]
    fn the_head_says_what_is_known_of_the_base() {
        let of = |base| {
            let heading = Heading {
                work: "commit 1234567".into(),
                base,
            };
            let text = text_to_copy(&heading, &[]);
            text.lines().next().unwrap().to_string()
        };
        assert_eq!(of(None), "Review comments on commit 1234567.");
        assert_eq!(
            of(Some(("main".into(), None))),
            "Review comments on commit 1234567, compared with main."
        );
    }

    #[test]
    fn lines_of_both_sides_are_quoted_as_a_difference() {
        let mut comment = on_new(3, "Why?", lines("new.rs", 6..7, &["  three"]));
        let mut old = lines("old.rs", 4..6, &["    one", "    two"]);
        old.lines.push(8..9);
        old.quote.push("    nine".into());
        comment.old = Some(old);
        assert_eq!(
            below(comment),
            "3. new.rs:7 (and removed, lines 5-6, 9 in 3e7ae41)\n\n   \
             > - one\n   > - two\n   > - nine\n   > + three\n\n   Why?"
        );
    }

    #[test]
    fn a_line_that_is_not_as_it_was_says_so() {
        for (sign, quote, wanted) in [
            (Sign::Changed, vec!["a"], "the line has changed since"),
            (
                Sign::Changed,
                vec!["a", "b"],
                "the lines have changed since",
            ),
            (Sign::Gone, vec!["a"], "the line below it is gone"),
            (Sign::Gone, vec!["a", "b"], "the lines below it are gone"),
        ] {
            let mut new = lines("a.rs", 8..9, &quote);
            new.sign = Some(sign);
            let mut comment = on_new(1, "Why?", new);
            let first = |of: &CommentToCopy| {
                below(of.clone()).lines().next().unwrap().to_string()
            };
            assert_eq!(first(&comment), format!("1. a.rs:9 ({wanted})"));
            comment.has_no_changes_now = true;
            assert_eq!(
                first(&comment),
                format!("1. a.rs:9 ({wanted}; the file has no changes now)")
            );
        }
    }

    #[test]
    fn ten_lines_are_quoted_and_what_says_nothing_is_not() {
        let all: Vec<_> = (0..11).map(|line| format!("\t\tline {line}")).collect();
        let of = |count: usize| {
            let quote: Vec<_> = all[..count].iter().map(String::as_str).collect();
            let text = below(on_new(1, "Why?", lines("a.rs", 0..count, &quote)));
            let quoted = text.lines().filter(|line| line.starts_with("   >"));
            quoted.map(str::to_string).collect::<Vec<_>>()
        };
        assert_eq!(of(10).len(), 10);
        assert_eq!(of(10)[9], "   > line 9");
        assert_eq!(of(11).len(), 11);
        assert_eq!(of(11)[9..], ["   > line 9", "   > ..."]);
        let empty = on_new(1, "Why?", lines("a.rs", 0..1, &["  "]));
        assert_eq!(below(empty), "1. a.rs:1\n\n   Why?");
    }

    #[test]
    fn a_tab_and_a_space_are_no_common_beginning() {
        let mixed = lines("a.rs", 0..2, &["\t\tone", "\t  two"]);
        assert_eq!(mixed.quoted(), ["\tone", "  two"]);
        let wide = lines("a.rs", 0..2, &["\u{3000}one", " two"]);
        assert_eq!(wide.quoted(), ["\u{3000}one", " two"]);
    }

    #[test]
    fn nothing_in_it_runs_in_a_terminal() {
        let bad = "\u{1b}[201~\rrm -rf x\r\n\u{9b}31m\u{7}\u{0}\u{7f}\ta";
        let mut comment = on_new(1, bad, lines("a\nb\r.rs", 0..1, &[bad]));
        comment.old = Some(lines("old", 0..1, &[bad]));
        let heading = Heading {
            work: bad.into(),
            base: Some((bad.into(), Some(bad.into()))),
        };
        let text = text_to_copy(&heading, &[comment]);
        let controls = text.chars().filter(|letter| letter.is_control());
        assert!(controls.clone().all(|it| matches!(it, '\t' | '\n')));
        assert!(!text.ends_with('\n'));
        // What is quoted stays behind its mark, and a comment under its number.
        let mut all = text.lines().skip(3);
        assert!(all.next().unwrap().starts_with("1. ab.rs:1"));
        let is_under = |line: &str| line.is_empty() || line.starts_with("   ");
        assert!(all.all(is_under), "{text}");
        assert!(text.contains("\n   > + [201~rm -rf x31m\ta\n"), "{text}");
        assert!(
            text.ends_with("\n\n   [201~\n   rm -rf x\n   31m\ta"),
            "{text}"
        );
    }
}
