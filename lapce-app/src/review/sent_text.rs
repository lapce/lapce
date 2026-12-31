//! The text that a terminal gets of the comments: one line, which nothing in it can end.

use super::copied_text::{CommentToCopy, Heading, LinesToCopy, one_line};

/// An old shell with vi's keys takes the first letters for commands, and "R" is one that begins to
/// type. A shell throws a line away that has a ")" without its "(", also if somebody presses Enter
/// a moment too late: one is before the first word that is not ours, and one at the end.
const BEGINS: &str = "Review comments. Please a) answer the questions, b) change the \
                      code where a comment asks for it, c) name the numbers in your \
                      reply.";

/// How many letters of a line are quoted.
const QUOTED: usize = 80;

pub fn text_to_send(heading: &Heading, comments: &[CommentToCopy]) -> String {
    let mut text = format!("{BEGINS} They are on {}", heading.work);
    let since = match &heading.base {
        Some((base, commit)) => {
            text += &format!(", compared with {base}");
            if let Some(commit) = commit {
                text += &format!(" ({commit})");
            }
            commit.as_deref()
        }
        None => None,
    };
    text += ".";
    let since = one_line(since.unwrap_or("the base"));
    for comment in comments {
        text += &format!(" {}) {}", comment.number, comment.place(&since));
        let quote = match (&comment.old, &comment.new) {
            (Some(old), Some(new)) => [quote(old, "- "), quote(new, "+ ")],
            (old, new) => [old, new].map(|of| quote(of.as_ref()?, "")),
        };
        for part in quote
            .into_iter()
            .flatten()
            .chain([in_a_line(&comment.text)])
        {
            text += " ";
            text += &part;
        }
    }
    if let Some(last) = comments.last() {
        let count = match comments.len() {
            1 => "1 comment".to_string(),
            count => format!("{count} comments"),
        };
        text += &format!(" End of {count}, the last is {}).", last.number);
    }
    text.replace('\t', " ")
        .chars()
        .filter(|letter| is_text(*letter))
        .collect()
}

/// The first line that says something.
fn quote(lines: &LinesToCopy, sign: &str) -> Option<String> {
    let mut all = lines.quote.iter().map(|line| one_line(line));
    let first = all.find(|line| !line.trim().is_empty())?;
    let first = first.trim();
    let shown: String = first.chars().take(QUOTED).collect();
    let is_all =
        shown.len() == first.len() && all.all(|line| line.trim().is_empty());
    let more = if is_all { "" } else { " ..." };
    Some(format!("“{sign}{shown}”{more}"))
}

fn in_a_line(comment: &str) -> String {
    let is_break = |letter: char| {
        matches!(letter, '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}')
            || is_separator(letter)
    };
    let lines = comment.trim().split(is_break);
    let lines = lines.filter(|line| line.chars().any(is_seen));
    let mut text = lines.collect::<Vec<_>>().join(" / ");
    let last = text.char_indices().rfind(|(_, letter)| is_seen(*letter));
    if let Some((at, last)) = last {
        // What is not seen goes from the text, and would leave a space there.
        text.truncate(at + last.len_utf8());
        if !ends_a_sentence(last) {
            text.push('.');
        }
    }
    text
}

fn ends_a_sentence(letter: char) -> bool {
    matches!(
        letter,
        '.' | '!'
            | '?'
            | ':'
            | ';'
            | '…'
            | '。'
            | '！'
            | '？'
            | '：'
            | '；'
            | '؟'
            | '۔'
            | '।'
    )
}

fn is_seen(letter: char) -> bool {
    is_text(letter) && !letter.is_whitespace()
}

fn is_separator(letter: char) -> bool {
    matches!(letter, '\u{2028}' | '\u{2029}')
}

/// Not what a terminal acts on, nor what has other letters stand where they are not.
fn is_text(letter: char) -> bool {
    let is_direction = matches!(
        letter,
        '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    );
    !letter.is_control() && !is_separator(letter) && !is_direction
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heading(work: &str, base: &str, commit: &str) -> Heading {
        Heading {
            work: work.into(),
            base: Some((base.into(), Some(commit.into()))),
        }
    }

    fn lines(path: &str, first: usize, quote: &[&str]) -> LinesToCopy {
        LinesToCopy {
            path: path.into(),
            lines: std::iter::once(first..first + quote.len()).collect(),
            sign: None,
            written_on: quote.len(),
            quote: quote.iter().map(|line| line.to_string()).collect(),
        }
    }

    fn comment(
        number: u32,
        text: &str,
        old: Option<LinesToCopy>,
        new: Option<LinesToCopy>,
    ) -> CommentToCopy {
        CommentToCopy {
            number,
            text: text.into(),
            old,
            new,
            has_no_changes_now: false,
            is_file_gone: false,
        }
    }

    /// What stands between the heading and the last sentence, of one comment on new lines.
    fn between(text: &str, quote: &[&str]) -> String {
        let one = comment(1, text, None, Some(lines("a.rs", 0, quote)));
        let text = text_to_send(&heading("work", "main", "1234567"), &[one]);
        let (_, text) = text.split_once("(1234567). 1) a.rs:").unwrap();
        let text = text.strip_suffix(" End of 1 comment, the last is 1).");
        let (_, text) = text.unwrap().split_once(' ').unwrap();
        text.to_string()
    }

    #[test]
    fn the_text_is_the_one_written_by_hand() {
        let file = "lapce-app/src/window_tab.rs";
        let gone = lines(file, 49, &["    source_control::FileDiff,"]);
        let block = ["", "    let path = doc.path();", "    let a = 1;", "}"];
        let all = [
            comment(1, "Why did this go?", Some(gone), None),
            comment(2, "Share it.\n", None, Some(lines(file, 3171, &block))),
        ];
        let heading = heading("review-panel", "master", "3e7ae41");
        assert_eq!(
            text_to_send(&heading, &all),
            "Review comments. Please a) answer the questions, b) change the code where \
             a comment asks for it, c) name the numbers in your reply. They are on \
             review-panel, compared with master (3e7ae41). 1) \
             lapce-app/src/window_tab.rs (removed, line 50 in 3e7ae41) \
             “source_control::FileDiff,” Why did this go? 2) \
             lapce-app/src/window_tab.rs:3172-3175 “let path = doc.path();” ... Share \
             it. End of 2 comments, the last is 2)."
        );
    }

    /// Shells get this one in the tests of the terminal, and must carry nothing of it out.
    #[test]
    fn a_text_full_of_commands_is_as_shells_are_tried_with() {
        let code = ["`touch ran`;touch ran", "touch ran"];
        let one = comment(
            1,
            ";touch ran\ntouch ran&touch ran||touch ran",
            None,
            Some(lines("src/$(touch ran).rs", 11, &code)),
        );
        let heading =
            heading(";touch${IFS}ran;`touch${IFS}ran`", "master", "3e7ae41");
        let tried = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../lapce-proxy/src/terminal/testdata/comments.txt"
        ));
        assert_eq!(text_to_send(&heading, &[one]), tried);
    }

    /// In vi's command mode of a shell that does not know the marks of a paste "R" begins to type.
    /// With another letter the text could carry out a line of its history.
    #[test]
    fn it_begins_with_the_letter_that_types_in_vi() {
        let text = text_to_send(&heading("a", "b", "c"), &[]);
        assert!(text.starts_with('R'));
    }

    #[test]
    fn a_lone_bracket_is_before_the_first_word_of_others_and_at_the_end() {
        let one =
            comment(7, "touch x", None, Some(lines("a.rs", 0, &["`touch x`"])));
        let text = text_to_send(&heading("$(touch x)", "b", "c"), &[one]);
        let closes_alone = |text: &str| text.contains(')') && !text.contains('(');
        assert!(closes_alone(text.split_once("$(touch").unwrap().0));
        let last = text.rsplit_once(" End of").unwrap().1;
        assert!(closes_alone(last), "{last}");
    }

    #[test]
    fn a_comment_of_several_lines_is_in_one() {
        for (typed, sent) in [
            ("one\ntwo", "one / two."),
            (
                "\n one \n\n  \n\ttwo  three\r\nfour\n",
                "one  /  two  three / four.",
            ),
            ("one\u{2028}two\u{2029}", "one / two."),
            (
                "1\r\n2\r3\u{85}4\u{b}5\u{c}6\u{2029}7",
                "1 / 2 / 3 / 4 / 5 / 6 / 7.",
            ),
            ("one\u{202e}\u{200f}\n\u{2066}\ntwo\u{7}", "one / two."),
            ("👩‍💻 e\u{301}", "👩‍💻 e\u{301}."),
        ] {
            assert_eq!(between(typed, &[]), sent, "{typed:?}");
        }
        let long = "word ".repeat(2000);
        assert_eq!(
            between(&long, &[]),
            format!("{}.", long.trim()),
            "it is never cut"
        );
    }

    /// The number of the next comment would read as a part of it.
    #[test]
    fn a_comment_ends_as_a_sentence_does() {
        for (typed, sent) in [
            ("Rename it", "Rename it."),
            ("Rename it. ", "Rename it."),
            ("Why?", "Why?"),
            ("No!", "No!"),
            ("Like this:", "Like this:"),
            ("And so on…", "And so on…"),
            ("为什么？", "为什么？"),
            ("改名。", "改名。"),
            ("Rename it \u{200e}", "Rename it."),
            ("Rename it. \u{200e}", "Rename it."),
            ("See `a.rs`", "See `a.rs`."),
            ("Rename it (see 1.)", "Rename it (see 1.)."),
            ("He said \"why?\"", "He said \"why?\"."),
        ] {
            assert_eq!(between(typed, &[]), sent, "{typed:?}");
        }
    }

    #[test]
    fn one_line_of_the_code_is_quoted() {
        let long = "x".repeat(81);
        let (exact, cut) = (&long[1..], format!("“{}” ... Why?", &long[1..]));
        for (quote, sent) in [
            (vec!["", "  a\tb  ", " "], "“a b” Why?".to_string()),
            (vec!["a", "b"], "“a” ... Why?".to_string()),
            (vec![exact], format!("“{exact}” Why?")),
            (vec![&long], cut),
            (vec!["", "  "], "Why?".to_string()),
        ] {
            assert_eq!(between("Why?", &quote), sent, "{quote:?}");
        }
    }

    #[test]
    fn both_sides_have_a_quote() {
        let old = lines("a.rs", 4, &["  was", "was too"]);
        let new = lines("a.rs", 6, &["  is"]);
        let one = comment(1, "Why?", Some(old), Some(new));
        let text = text_to_send(&heading("work", "main", "1234567"), &[one]);
        let wanted = "1) a.rs:7 (and removed, lines 5-6 in 1234567) “- was” ... “+ is” \
                      Why? End";
        assert!(text.contains(wanted), "{text}");
    }

    #[test]
    fn the_words_for_the_base_are_those_of_copy() {
        let of = |base| {
            let work = "work".into();
            let text = text_to_send(&Heading { work, base }, &[]);
            let (_, base) = text.split_once("They are on work").unwrap();
            base.to_string()
        };
        assert_eq!(of(None), ".");
        assert_eq!(of(Some(("main".into(), None))), ", compared with main.");
        let last = Some(("the last commit".into(), Some("4b9784e".into())));
        assert_eq!(of(last), ", compared with the last commit (4b9784e).");
    }

    #[test]
    fn whatever_is_in_it_stays_one_line_with_every_word() {
        // Always the same steps, by the generator of Knuth and Lewis.
        let mut state: u32 = 20_261_230;
        let mut any = |below: usize| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) as usize % below
        };
        let odd = [
            "\n",
            "\r",
            "\r\n",
            "\t",
            "\u{b}",
            "\u{c}",
            "\u{1b}[201~",
            "\u{85}",
            "\u{9b}",
            "\u{0}",
            "\u{7f}",
            "\u{2028}",
            "\u{2029}",
            "\u{202e}",
            "\u{2066}",
            "\u{200f}",
            "\u{61c}",
            "`touch x`",
            "$(touch x)",
            ";",
            "'",
            "\"",
            ")",
            "“",
            "”",
            " ",
            " ",
            "é",
            "漢字",
            "👩‍💻",
            "@name",
            "word",
            "!",
        ];
        let mut text = |longest: usize| {
            let parts = (0..any(longest)).map(|_| match any(3) {
                0 => char::from_u32(any(0x3000) as u32)
                    .unwrap_or('?')
                    .to_string(),
                _ => odd[any(odd.len())].to_string(),
            });
            parts.collect::<String>()
        };
        for _ in 0..3000 {
            let quotes = [text(20), text(20)];
            let quotes = [&quotes[0][..], &quotes[1][..]];
            let sides = [text(8), text(8)].map(|path| lines(&path, 3, &quotes));
            let [old, new] = sides.map(Some);
            let typed = [text(30), text(30)];
            let all = [
                comment(1, &typed[0], old, new.clone()),
                comment(2, &typed[1], None, new),
            ];
            let sent = text_to_send(&heading(&text(8), &text(8), &text(8)), &all);
            assert!(sent.chars().all(is_text), "{sent:?}");
            assert!(sent.starts_with(BEGINS));
            assert!(sent.ends_with(" End of 2 comments, the last is 2)."));
            let mut rest = &sent[..];
            for typed in &typed {
                for word in typed.split_whitespace() {
                    let word: String =
                        word.chars().filter(|it| is_text(*it)).collect();
                    let at = rest.find(&word);
                    let at = at.unwrap_or_else(|| panic!("{word:?} in {sent:?}"));
                    rest = &rest[at + word.len()..];
                }
            }
        }
    }
}
