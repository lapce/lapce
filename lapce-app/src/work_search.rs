//! The search in the list of all work: what a row has of the words, and what is lit of it.

use std::ops::Range;

use floem::reactive::{SignalUpdate, SignalWith};
use floem_store::{Field, Store};

use crate::all_work::{PullRequestOfRow, WorkRow};

/// What a person searches for in a window tab.
#[derive(Clone, Debug, Default, Store)]
pub struct WorkSearch {
    pub text: String,
    /// Which of the two rows that open and close were closed under this text: that of the others,
    /// and that of what is merged or closed.
    pub closed: [bool; 2],
    /// Whether the keys that are the panel's are the field's.
    pub has_keys: bool,
    /// Whether the field is there, as it is over a list.
    pub is_shown: bool,
    /// Selects all of the text each time that it is another number.
    pub selects: usize,
}

/// Puts `now` into the field. Whether something else is searched for with it.
pub fn write(search: Field<WorkSearch>, now: String) -> bool {
    let is_new = search
        .text()
        .with_untracked(|text| Query::from_text(text) != Query::from_text(&now));
    if is_new {
        search.closed().set([false; 2]);
    }
    search.text().set(now);
    is_new
}

/// Has the field take the keys, with its text selected, once the panel has them.
pub fn take_keys(search: Field<WorkSearch>) {
    search.has_keys().set(true);
    search.selects().update(|selects| *selects += 1);
}

/// The words of a text, each of which has to be in a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    words: Vec<Word>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Word {
    /// In small letters.
    letters: Vec<char>,
    /// The digits of one that can be the number of a pull request.
    number: Option<String>,
}

/// What of a row is searched, as the row shows it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Searched<'a> {
    pub number: Option<u64>,
    /// The pull request's, or that of the last commit.
    pub title: &'a str,
    pub branch: &'a str,
    /// Who has made the pull request.
    pub author: &'a str,
}

/// Where the words are in each of them, by bytes and in their order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    /// How many digits the number begins with.
    pub digits: usize,
    pub title: Vec<Range<usize>>,
    pub branch: Vec<Range<usize>>,
    pub author: Vec<Range<usize>>,
    /// Whether a word is in the branch and nowhere else.
    pub needs_branch: bool,
    /// Whether one is in the name of the author and nowhere else.
    pub needs_author: bool,
}

/// The two forms of the small sigma are one letter.
fn small(letter: char) -> impl Iterator<Item = char> {
    let one = |letter| if letter == 'ς' { 'σ' } else { letter };
    letter.to_lowercase().map(one)
}

/// What a capital i with a dot has over the small one.
const DOT: char = '\u{307}';

/// Whether `letter` says no more of the small one before it, as an i has a dot.
fn is_dot_of_i(before: Option<char>, letter: char) -> bool {
    before == Some('i') && letter == DOT
}

/// How many bytes `text` begins with of `letters`, if it does.
fn begins(text: &str, letters: &[char]) -> Option<usize> {
    let mut letters = letters.iter();
    let mut before = None;
    for (at, letter) in text.char_indices() {
        for letter in small(letter) {
            if is_dot_of_i(before.replace(letter), letter) {
                continue;
            }
            match letters.next() {
                Some(wanted) if *wanted != letter => return None,
                // It is a part of one that is two in small.
                _ => {}
            }
        }
        if letters.as_slice().is_empty() {
            let end = at + letter.len_utf8();
            let dot = text[end..].chars().next();
            let has_dot = dot.is_some_and(|dot| is_dot_of_i(before, dot));
            return Some(if has_dot { end + DOT.len_utf8() } else { end });
        }
    }
    None
}

impl From<&str> for Word {
    fn from(word: &str) -> Self {
        let digits = word.strip_prefix('#').unwrap_or(word);
        let is_number =
            !digits.is_empty() && digits.bytes().all(|of| of.is_ascii_digit());
        let mut before = None;
        let letters = word.chars().flat_map(small);
        let letters =
            letters.filter(|letter| !is_dot_of_i(before.replace(*letter), *letter));
        Self {
            letters: letters.collect(),
            number: is_number.then(|| digits.to_string()),
        }
    }
}

impl Word {
    fn places<'a>(&'a self, text: &'a str) -> impl Iterator<Item = Range<usize>> {
        let mut from = 0;
        std::iter::from_fn(move || {
            let rest = text.get(from..)?;
            let mut all = rest.char_indices();
            let (at, len) = all.find_map(|(at, _)| {
                Some((at, begins(&rest[at..], &self.letters)?))
            })?;
            let place = from + at..from + at + len;
            from = place.end;
            Some(place)
        })
    }

    fn is_in(&self, text: &str) -> bool {
        self.places(text).next().is_some()
    }

    fn begins_number(&self, number: Option<u64>) -> bool {
        self.number.as_ref().is_some_and(|digits| {
            number.is_some_and(|of| of.to_string().starts_with(digits))
        })
    }
}

impl<'a> From<&'a WorkRow> for Searched<'a> {
    fn from(row: &'a WorkRow) -> Self {
        let Some(PullRequestOfRow { of, branch, .. }) = &row.pull_request else {
            return row.git.as_ref().map_or(Self::default(), |git| Self {
                title: git.title.as_deref().unwrap_or_default(),
                branch: &git.short,
                ..Self::default()
            });
        };
        let of_git = row.git.as_ref().map(|git| git.short.as_str());
        Self {
            number: Some(of.number),
            title: &of.title,
            branch: of_git.or(branch.as_deref()).unwrap_or(&of.head),
            author: of.author.as_deref().unwrap_or_default(),
        }
    }
}

impl Query {
    /// None for a text without a word.
    pub fn from_text(text: &str) -> Option<Self> {
        let words: Vec<_> = text.split_whitespace().map(Word::from).collect();
        (!words.is_empty()).then_some(Self { words })
    }

    pub fn matches(&self, of: &Searched) -> bool {
        self.words.iter().all(|word| {
            word.begins_number(of.number)
                || word.is_in(of.title)
                || word.is_in(of.branch)
                || word.is_in(of.author)
        })
    }

    pub fn marks(&self, of: &Searched) -> Marks {
        let in_text = |text: &str| {
            let words = self.words.iter();
            let all = words.flat_map(|word| word.places(text));
            let mut all: Vec<_> = all.collect();
            all.sort_by_key(|place| (place.start, place.end));
            all.dedup_by(|next, last| {
                let goes_on = next.start <= last.end;
                if goes_on {
                    last.end = last.end.max(next.end);
                }
                goes_on
            });
            all
        };
        let digits = self
            .words
            .iter()
            .filter(|of_it| of_it.begins_number(of.number));
        let digits = digits.filter_map(|word| word.number.as_ref().map(String::len));
        let needs = |here: &str, others: [&str; 2]| {
            self.words.iter().any(|word| {
                word.is_in(here)
                    && !word.begins_number(of.number)
                    && !others.iter().any(|text| word.is_in(text))
            })
        };
        Marks {
            digits: digits.max().unwrap_or(0),
            title: in_text(of.title),
            branch: in_text(of.branch),
            author: in_text(of.author),
            needs_branch: needs(of.branch, [of.title, of.author]),
            needs_author: needs(of.author, [of.title, of.branch]),
        }
    }
}

/// Before a text whose front is cut, and after one whose end is.
pub const DOTS: &str = "...";

/// How many letters stand before what matches, at the most, if the front has to go.
const BEFORE: usize = 12;

/// `text` with the first of `marks` in the first `room` of it. If its front hides that it begins a
/// little before it, at a word where there is one.
pub fn in_sight(
    text: &str,
    marks: &[Range<usize>],
    room: f64,
    width: impl Fn(&str, &[Range<usize>]) -> f64,
) -> (String, Vec<Range<usize>>) {
    let whole = || (text.to_string(), marks.to_vec());
    let Some(first) = marks.first() else {
        return whole();
    };
    let after = if first.end < text.len() { DOTS } else { "" };
    let of_first = |start: usize| {
        let before = if start > 0 { DOTS } else { "" };
        let shift = |at: usize| at - start + before.len();
        let shown = format!("{before}{}{after}", &text[start..first.end]);
        let mark = shift(first.start)..shift(first.end);
        width(&shown, std::slice::from_ref(&mark))
    };
    if width(text, marks) <= room || of_first(0) <= room {
        return whole();
    }
    let front = &text[..first.start];
    let letters = front.char_indices().rev().take(BEFORE);
    let is_word = |at: usize| {
        let before = front[..at].chars().next_back();
        before.is_none_or(|before| !before.is_alphanumeric())
            && front[at..].starts_with(char::is_alphanumeric)
    };
    let words = letters.map(|(at, _)| at).filter(|at| is_word(*at));
    let words: Vec<_> = words.collect();
    let mut from = words.into_iter().rev().chain([first.start]);
    let start = from.find(|start| of_first(*start) <= room);
    let start = start.unwrap_or(first.start);
    if start == 0 {
        return whole();
    }
    let shift = |at: usize| at - start + DOTS.len();
    let moved = marks.iter().filter(|mark| mark.start >= start);
    let moved = moved.map(|mark| shift(mark.start)..shift(mark.end));
    (format!("{DOTS}{}", &text[start..]), moved.collect())
}

#[cfg(test)]
mod tests {
    use super::{Marks, Query, Searched, in_sight};

    const ROW: Searched = Searched {
        number: Some(4171),
        title: "Fix the height of the tab bar in 41 places",
        branch: "ui/Tab-height",
        author: "Mossy",
    };

    #[test]
    fn each_word_is_somewhere_in_the_row() {
        for (text, is_it) in [
            ("tab", true),
            ("TAB BAR", true),
            ("bar tab", true),
            ("mossy height", true),
            ("ui/tab 4171", true),
            ("4171", true),
            ("#4171", true),
            ("41", true),
            ("#41", true),
            ("#417", true),
            ("171", false),
            ("#171", false),
            ("#", false),
            ("mossy zig", false),
            ("41 zig", false),
        ] {
            let query = Query::from_text(text).unwrap();
            assert_eq!(query.matches(&ROW), is_it, "{text}");
        }
        assert_eq!(Query::from_text(" \t "), None);
        assert_eq!(Query::from_text("a "), Query::from_text(" A"));
        // By its title alone, as the number begins with other digits.
        let other = Searched {
            number: Some(9),
            ..ROW
        };
        assert!(Query::from_text("41").unwrap().matches(&other));
        assert!(!Query::from_text("#41").unwrap().matches(&other));
    }

    #[test]
    fn letters_of_any_script_are_the_same_big_and_small() {
        for (text, title) in [
            ("größe", "Die GRÖSSE und die GRÖßE"),
            ("ΟΔΟΣ", "η οδος"),
            ("οδός", "Η ΟΔΌΣ"),
            ("ЖУК", "жук"),
            ("i\u{307}stanbul", "İstanbul"),
            ("istanbul", "İstanbul"),
            ("İSTANBUL", "Istanbul"),
            ("istan", "i\u{307}stanbul"),
            ("为什", "为什么"),
        ] {
            let title = Searched {
                title,
                ..Searched::default()
            };
            assert!(Query::from_text(text).unwrap().matches(&title), "{text}");
        }
    }

    #[test]
    fn the_dot_of_a_letter_is_marked_with_it() {
        let title = Searched {
            title: "in i\u{307}s",
            ..Searched::default()
        };
        let marks = Query::from_text("i").unwrap().marks(&title);
        assert_eq!(marks.title, [0..1, 3..6]);
    }

    #[test]
    fn what_matches_is_marked_wherever_it_is() {
        let marks = |text| Query::from_text(text).unwrap().marks(&ROW);
        let lit = |text: &str, marks: &[std::ops::Range<usize>]| {
            let all = marks.iter().map(|mark| text[mark.clone()].to_string());
            all.collect::<Vec<_>>()
        };
        let of = marks("he t 41");
        assert_eq!(
            lit(ROW.title, &of.title),
            ["the", "he", "t", "the", "t", "41"]
        );
        assert_eq!(lit(ROW.branch, &of.branch), ["T", "he", "t"]);
        assert_eq!(of.digits, 2);
        assert!(!of.needs_branch && !of.needs_author);
        assert_eq!(marks("#4171").digits, 4);
        assert!(marks("ui/").needs_branch);
        assert!(marks("moss").needs_author);
        assert!(!marks("4171").needs_branch);
        assert_eq!(Marks::default().digits, 0);
    }

    #[test]
    fn the_front_goes_where_it_hides_what_matches() {
        // By letters.
        let shown = |text: &str, word: &str, room: usize| {
            let row = Searched {
                title: text,
                ..Searched::default()
            };
            let marks = Query::from_text(word).unwrap().marks(&row).title;
            let width = |text: &str, _: &[_]| text.chars().count() as f64;
            let (shown, marks) = in_sight(text, &marks, room as f64, width);
            let lit = marks.iter().map(|mark| shown[mark.clone()].to_string());
            let lit: Vec<_> = lit.collect();
            (shown, lit.join(" "))
        };
        let title = "Fix the height of the tab bar";
        let of = |text: &str, lit: &str| (text.to_string(), lit.to_string());
        assert_eq!(shown(title, "bar", 29), of(title, "bar"));
        assert_eq!(shown(title, "fix", 10), of(title, "Fix"), "the end goes");
        assert_eq!(shown(title, "tab", 20), of("...of the tab bar", "tab"));
        assert_eq!(shown(title, "bar", 28), of("...of the tab bar", "bar"));
        assert_eq!(shown(title, "bar", 16), of("...the tab bar", "bar"));
        assert_eq!(shown(title, "bar", 10), of("...tab bar", "bar"));
        assert_eq!(shown(title, "bar", 9), of("...bar", "bar"));
        assert_eq!(shown(title, "bar", 2), of("...bar", "bar"));
        assert_eq!(shown(title, "zig", 2), of(title, ""));
        let long = "one-with-a-long-größeres-wort";
        assert_eq!(shown(long, "öß", 12), of("...größeres-wort", "öß"));
    }
}
