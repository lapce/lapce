use std::borrow::Cow;

use floem::{
    prelude::SignalTrack,
    reactive::{RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
};
use lapce_core::{
    cursor::CursorAffinity,
    selection::{SelRegion, Selection},
    word::{CharClassification, get_char_property},
};
use lapce_xi_rope::{
    Cursor, Rope,
    find::{CaseMatching, find, is_multiline_regex},
};
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

const REGEX_SIZE_LIMIT: usize = 1000000;

/// Indicates what changed in the find state.
#[derive(PartialEq, Debug, Clone)]
pub enum FindProgress {
    /// Incremental find is done/not running.
    Ready,

    /// The find process just started.
    Started,

    /// Incremental find is in progress. Keeps tracked of already searched range.
    InProgress(Selection),
}

#[derive(Serialize, Deserialize, Debug)]
pub struct FindStatus {
    /// Identifier for the current search query.
    id: usize,

    /// The current search query.
    chars: Option<String>,

    /// Whether the active search is case matching.
    case_sensitive: Option<bool>,

    /// Whether the search query is considered as regular expression.
    is_regex: Option<bool>,

    /// Query only matches whole words.
    whole_words: Option<bool>,

    /// Total number of matches.
    matches: usize,

    /// Line numbers which have find results.
    lines: Vec<usize>,
}

#[derive(Clone)]
pub struct FindSearchString {
    pub content: String,
    pub regex: Option<Regex>,
}

#[derive(Clone)]
pub struct Find {
    pub rev: RwSignal<u64>,
    /// If the find is shown
    pub visual: RwSignal<bool>,
    /// The currently active search string.
    pub search_string: RwSignal<Option<FindSearchString>>,
    /// The case matching setting for the currently active search.
    pub case_matching: RwSignal<CaseMatching>,
    /// Query matches only whole words.
    pub whole_words: RwSignal<bool>,
    /// The search query should be considered as regular expression.
    pub is_regex: RwSignal<bool>,
    /// replace editor is shown
    pub replace_active: RwSignal<bool>,
    /// replace editor is focused
    pub replace_focus: RwSignal<bool>,
    /// Triggered by changes in the search string
    pub triggered_by_changes: RwSignal<bool>,
}

impl Find {
    pub fn new(cx: Scope) -> Self {
        let find = Self {
            rev: cx.create_rw_signal(0),
            visual: cx.create_rw_signal(false),
            search_string: cx.create_rw_signal(None),
            case_matching: cx.create_rw_signal(CaseMatching::CaseInsensitive),
            whole_words: cx.create_rw_signal(false),
            is_regex: cx.create_rw_signal(false),
            replace_active: cx.create_rw_signal(false),
            replace_focus: cx.create_rw_signal(false),
            triggered_by_changes: cx.create_rw_signal(false),
        };

        {
            let find = find.clone();
            cx.create_effect(move |_| {
                find.is_regex.track();
                // A regex is made for one kind of case.
                find.case_matching.track();
                let search = find.search_string.get_untracked();
                if let Some(search) = search
                    && (search.regex.is_some() || find.is_regex.get_untracked())
                {
                    find.search_for(&search.content);
                }
            });
        }

        {
            let find = find.clone();
            cx.create_effect(move |_| {
                find.search_string.track();
                find.case_matching.track();
                find.whole_words.track();
                find.rev.update(|rev| {
                    *rev += 1;
                });
            });
        }

        find
    }

    /// Returns `true` if case sensitive, otherwise `false`
    pub fn case_sensitive(&self, tracked: bool) -> bool {
        match if tracked {
            self.case_matching.get()
        } else {
            self.case_matching.get_untracked()
        } {
            CaseMatching::Exact => true,
            CaseMatching::CaseInsensitive => false,
        }
    }

    /// Sets find case sensitivity.
    pub fn set_case_sensitive(&self, case_sensitive: bool) {
        if self.case_sensitive(false) == case_sensitive {
            return;
        }

        let case_matching = if case_sensitive {
            CaseMatching::Exact
        } else {
            CaseMatching::CaseInsensitive
        };
        self.case_matching.set(case_matching);
    }

    pub fn set_find(&self, search_string: &str) {
        if search_string.is_empty() {
            self.search_string.set(None);
            return;
        }

        if !self.visual.get_untracked() {
            self.visual.set(true);
        }

        let is_regex = self.is_regex.get_untracked();

        let search_string_unchanged = self.search_string.with_untracked(|search| {
            if let Some(s) = search {
                s.content == search_string && s.regex.is_some() == is_regex
            } else {
                false
            }
        });

        if search_string_unchanged {
            return;
        }

        self.search_for(search_string);
    }

    fn search_for(&self, search_string: &str) {
        // create regex from untrusted input
        let regex = match self.is_regex.get_untracked() {
            false => None,
            true => RegexBuilder::new(search_string)
                .size_limit(REGEX_SIZE_LIMIT)
                .case_insensitive(!self.case_sensitive(false))
                .build()
                .ok(),
        };
        self.triggered_by_changes.set(true);
        self.search_string.set(Some(FindSearchString {
            content: search_string.to_string(),
            regex,
        }));
    }

    /// The match after `offset`, or before it if `reverse`. With `wrap` the search goes on from the
    /// other end of `text`.
    pub fn next(
        &self,
        text: &Rope,
        offset: usize,
        reverse: bool,
        wrap: bool,
    ) -> Option<(usize, usize)> {
        if !self.visual.get_untracked() {
            self.visual.set(true);
        }
        let case_matching = self.case_matching.get_untracked();
        let whole_words = self.whole_words.get_untracked();
        self.search_string.with_untracked(|search| {
            let search = search.as_ref()?;
            let matches =
                |from: usize, on_match: &mut dyn FnMut((usize, usize)) -> bool| {
                    each_match(
                        text,
                        search,
                        from,
                        case_matching,
                        whole_words,
                        on_match,
                    )
                };
            let (mut before, mut after, mut first) = (None, None, None);
            if reverse {
                matches(0, &mut |found| {
                    if found.0 < offset {
                        before = Some(found);
                    } else if found.0 > offset {
                        after = Some(found);
                    }
                    found.0 < offset || (wrap && before.is_none())
                });
                return before.or(after.filter(|_| wrap));
            }
            matches(offset, &mut |found| {
                after = (found.0 > offset).then_some(found);
                after.is_none()
            });
            if after.is_none() && wrap {
                matches(0, &mut |found| {
                    first = Some(found);
                    false
                });
            }
            after.or(first)
        })
    }

    /// All matches in `text`.
    pub fn find(
        text: &Rope,
        search: &FindSearchString,
        case_matching: CaseMatching,
        whole_words: bool,
    ) -> Selection {
        let mut occurrences = Selection::new();
        each_match(text, search, 0, case_matching, whole_words, &mut |found| {
            let (start, end) = found;
            occurrences.add_range_distinct(SelRegion::new(
                start,
                end,
                CursorAffinity::Backward,
                None,
            ));
            true
        });
        occurrences
    }
}

/// Gives the matches to `on_match` one after the other, until that returns `false`. Those before
/// `from` can be left out, and only those: where lines are searched one by one it begins with the
/// line of `from`.
fn each_match(
    text: &Rope,
    search: &FindSearchString,
    from: usize,
    case_matching: CaseMatching,
    whole_words: bool,
    on_match: &mut dyn FnMut((usize, usize)) -> bool,
) {
    let mut on_match = |start, end| {
        (whole_words && !is_whole_words(text, start, end)) || on_match((start, end))
    };
    let pattern = &search.content;
    if pattern.is_empty() {
        return;
    }
    let spans_lines = match &search.regex {
        Some(_) => is_multiline_regex(pattern),
        None => pattern.contains(['\n', '\r']),
    };
    let from = match spans_lines {
        true => 0,
        false => text.offset_of_line(text.line_of_offset(from)),
    };
    let Some(regex) = &search.regex else {
        // Its scan for a first letter beyond ASCII takes the pattern to be in lower case.
        let lower = match case_matching {
            CaseMatching::CaseInsensitive => pattern.to_lowercase(),
            CaseMatching::Exact => pattern.clone(),
        };
        let mut cursor = Cursor::new(text, from);
        // Of use to a regex alone.
        let mut lines = text.lines_raw(0..0);
        while let Some(start) =
            find(&mut cursor, &mut lines, case_matching, &lower, None)
        {
            if !on_match(start, cursor.pos()) {
                return;
            }
        }
        return;
    };

    if spans_lines {
        let text = text.slice_to_cow(0..text.len());
        regex
            .find_iter(&text)
            .all(|found| on_match(found.start(), found.end()));
        return;
    }
    let mut start = from;
    // The last line can be empty, and is none of the raw ones then.
    let lines = text.lines_raw(from..text.len()).chain([Cow::from("")]);
    for line in lines {
        let is_last = line.is_empty();
        let ends_a_line =
            |text: &Rope| Cursor::new(text, start).prev_codepoint() == Some('\n');
        if is_last && start > 0 && !ends_a_line(text) {
            return;
        }
        let content = line.strip_suffix('\n').unwrap_or(&line);
        let content = match content.len() < line.len() {
            true => content.strip_suffix('\r').unwrap_or(content),
            false => content,
        };
        for found in regex.find_iter(content) {
            if !on_match(start + found.start(), start + found.end()) {
                return;
            }
        }
        start += line.len();
    }
}

/// Whether a match begins and ends with a letter of a word, and those beside it are none.
fn is_whole_words(text: &Rope, start: usize, end: usize) -> bool {
    let is_of_word = |letter: Option<char>| {
        letter.is_some_and(|c| get_char_property(c) == CharClassification::Other)
    };
    let mut at_start = Cursor::new(text, start);
    let mut at_end = Cursor::new(text, end);
    let beside = [at_start.prev_codepoint(), at_end.next_codepoint()];
    at_start.set(start);
    at_end.set(end);
    let within = [at_start.next_codepoint(), at_end.prev_codepoint()];
    start < end
        && within.into_iter().all(is_of_word)
        && !beside.into_iter().any(is_of_word)
}

#[derive(Clone)]
pub struct FindResult {
    /// Counts the changes of the text and of what is searched for, so that no search of before one
    /// is taken for one of now.
    pub turn: RwSignal<u64>,
    pub find_rev: RwSignal<u64>,
    pub progress: RwSignal<FindProgress>,
    pub occurrences: RwSignal<Selection>,
    pub search_string: RwSignal<Option<FindSearchString>>,
    pub case_matching: RwSignal<CaseMatching>,
    pub whole_words: RwSignal<bool>,
    pub is_regex: RwSignal<bool>,
}

impl FindResult {
    pub fn new(cx: Scope) -> Self {
        Self {
            turn: cx.create_rw_signal(0),
            find_rev: cx.create_rw_signal(0),
            progress: cx.create_rw_signal(FindProgress::Started),
            occurrences: cx.create_rw_signal(Selection::new()),
            search_string: cx.create_rw_signal(None),
            case_matching: cx.create_rw_signal(CaseMatching::Exact),
            whole_words: cx.create_rw_signal(false),
            is_regex: cx.create_rw_signal(false),
        }
    }

    pub fn reset(&self) {
        self.turn.update(|turn| *turn += 1);
        self.progress.set(FindProgress::Started);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use floem::reactive::{Scope, SignalUpdate};

    use super::*;

    fn search(pattern: &str, is_regex: bool) -> FindSearchString {
        FindSearchString {
            content: pattern.to_string(),
            regex: is_regex.then(|| Regex::new(pattern).unwrap()),
        }
    }

    fn all(
        text: &str,
        search: &FindSearchString,
        whole: bool,
    ) -> Vec<(usize, usize)> {
        let found =
            Find::find(&Rope::from(text), search, CaseMatching::Exact, whole);
        let regions = found.regions().iter();
        regions.map(|region| (region.start, region.end)).collect()
    }

    /// The match that is gone to from each place of `text`, in 20 seconds.
    fn next_of_each(
        text: &str,
        search: &FindSearchString,
        whole: bool,
        reverse: bool,
    ) -> Vec<Option<(usize, usize)>> {
        let (send, sent) = mpsc::channel();
        let (text, search) = (text.to_string(), search.clone());
        std::thread::spawn(move || {
            let find = Find::new(Scope::new());
            find.case_matching.set(CaseMatching::Exact);
            find.whole_words.set(whole);
            find.search_string.set(Some(search));
            let rope = Rope::from(&text);
            let places = (0..=text.len()).filter(|at| text.is_char_boundary(*at));
            let next = |at| find.next(&rope, at, reverse, true);
            send.send(places.map(next).collect()).unwrap();
        });
        sent.recv_timeout(std::time::Duration::from_secs(20))
            .expect("it ends")
    }

    #[test]
    fn whole_words_are_found_beside_letters_beyond_ascii() {
        let find = |text, word| all(text, &search(word, false), true);
        assert_eq!(find("a cafe b", "cafe"), [(2, 6)]);
        assert_eq!(find("a café b", "café"), [(2, 7)]);
        assert_eq!(find("a éab b", "éab"), [(2, 6)]);
        assert_eq!(find("中文 中文字 (中文)", "中文"), [(0, 6), (18, 24)]);
        assert_eq!(find("cafés café", "café"), [(7, 12)]);
        assert_eq!(find("é", "é"), [(0, 2)]);
        assert_eq!(find("a(b)", "(b)"), []);
        let nothing = all("abc", &search("x*", true), true);
        assert_eq!(nothing, [], "nothing is no word");
    }

    #[test]
    fn a_regex_that_matches_nothing_is_found_between_letters() {
        let find = |text| all(text, &search("x*", true), false);
        assert_eq!(find("abc"), [(0, 0), (1, 1), (2, 2), (3, 3)]);
        assert_eq!(find("aéxc"), [(0, 0), (1, 1), (3, 4), (5, 5)]);
        assert_eq!(find("é\n\n中\n"), [0, 2, 3, 4, 7, 8].map(|at| (at, at)));
    }

    #[test]
    fn next_goes_on_from_a_match_of_nothing() {
        let (search, text) = (search("x*", true), "aéb");
        let at = |places: [usize; 4]| places.map(|at| Some((at, at))).to_vec();
        assert_eq!(next_of_each(text, &search, false, false), at([1, 3, 4, 0]));
        assert_eq!(next_of_each(text, &search, false, true), at([4, 0, 1, 3]));
    }

    #[test]
    fn a_line_starts_once() {
        assert_eq!(all("aaa\nab", &search("^a", true), false), [(0, 1), (4, 5)]);
        let next = next_of_each("aaa\nab", &search("^a", true), false, false);
        let line = |at| Some((at, at + 1));
        assert_eq!(
            next,
            [[4; 4].map(line).to_vec(), [0; 3].map(line).to_vec()].concat()
        );
    }

    #[test]
    fn a_line_is_searched_without_its_break() {
        let find = |text, pattern| all(text, &search(pattern, true), false);
        for (text, second) in [("foo\na foo\n", 4), ("foo\r\na foo\r\n", 5)] {
            let ends = [(0, 3), (second + 2, second + 5)];
            assert_eq!(find(text, "foo$"), ends, "{text:?}");
            assert_eq!(find(text, "\\s"), [(second + 1, second + 2)], "{text:?}");
            let letters = find(text, "[^a]");
            assert_eq!(letters.len(), 7, "{text:?}: {letters:?}");
        }
        assert_eq!(find("ab\ncd", "^"), [(0, 0), (3, 3)]);
        assert_eq!(find("ab\ncd\n", "$"), [(2, 2), (5, 5), (6, 6)]);
        assert_eq!(find("a\nb", "\\s*"), [0, 1, 2, 3].map(|at| (at, at)));
        // A break is of the text where nothing ends a line with it.
        assert_eq!(find("a\rb\n", "\\s"), [(1, 2)]);
        assert_eq!(find("foo\nbar\n", "o\\nb"), [(2, 5)], "a named break");
    }

    /// What a regex that names no line break finds in each line alone.
    fn in_each_line(regex: &Regex, text: &str) -> Vec<(usize, usize)> {
        let mut start = 0;
        let mut found = Vec::new();
        for line in text.split_inclusive('\n').chain(
            // The line after the last break.
            (text.is_empty() || text.ends_with('\n')).then_some(""),
        ) {
            let content = line.strip_suffix("\r\n").or(line.strip_suffix('\n'));
            let matches = regex.find_iter(content.unwrap_or(line));
            found.extend(matches.map(|m| (start + m.start(), start + m.end())));
            start += line.len();
        }
        found
    }

    #[test]
    fn a_first_letter_beyond_ascii_is_found_in_any_case() {
        let (text, search) = ("école École ÉCOLE", search("École", false));
        let found =
            Find::find(&text.into(), &search, CaseMatching::CaseInsensitive, false);
        assert_eq!(found.regions().len(), 3);
    }

    struct Random(u64);

    impl Random {
        fn below(&mut self, count: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % count as u64) as usize
        }

        fn text(&mut self, letters: &[&str], longest: usize) -> String {
            let count = self.below(longest + 1);
            (0..count)
                .map(|_| letters[self.below(letters.len())])
                .collect()
        }
    }

    fn is_word(text: &str, (start, end): (usize, usize)) -> bool {
        let of_word = |c: Option<char>| {
            c.is_some_and(|c| get_char_property(c) == CharClassification::Other)
        };
        let found = &text[start..end];
        of_word(found.chars().next())
            && of_word(found.chars().last())
            && !of_word(text[..start].chars().last())
            && !of_word(text[end..].chars().next())
    }

    /// What is found in any text is what the regex, or `str`, finds.
    #[test]
    fn any_search_finds_all_there_is() {
        let letters = [
            "a",
            "b",
            "x",
            " ",
            "(",
            ".",
            "\n",
            "\r\n",
            "é",
            "e\u{301}",
            "中",
            "文",
            "😀",
            "👨\u{200d}👩\u{200d}👧",
        ];
        let regexes = [
            "x*",
            "a|",
            "|a",
            "é*",
            "[a中]+",
            "(中文)*",
            ".",
            "[^ab]",
            "b?",
            "\\w+",
            "\\b",
            "\\B",
            "^",
            "$",
            "^$",
            "b$",
            "\\s",
            "\\s*",
            "x*\\n",
            "\\n*",
        ];
        let mut random = Random(0x9e37_79b9_7f4a_7c15);
        for _ in 0..3000 {
            let text = random.text(&letters, 12);
            let is_regex = random.below(2) == 0;
            let pattern = match is_regex {
                true => regexes[random.below(regexes.len())].to_string(),
                false => random.text(&letters, 2),
            };
            if pattern.is_empty() {
                continue;
            }
            let search = search(&pattern, is_regex);
            for whole in [false, true] {
                let mut expected: Vec<_> = match &search.regex {
                    Some(regex) if !is_multiline_regex(&pattern) => {
                        in_each_line(regex, &text)
                    }
                    Some(regex) => regex
                        .find_iter(&text)
                        .map(|m| (m.start(), m.end()))
                        .collect(),
                    None => text
                        .match_indices(&pattern)
                        .map(|(at, _)| (at, at + pattern.len()))
                        .collect(),
                };
                expected.retain(|found| !whole || is_word(&text, *found));
                let when = format!(
                    "{pattern:?}, regex {is_regex}, whole {whole}, in {text:?}"
                );
                assert_eq!(all(&text, &search, whole), expected, "{when}");
                let places =
                    || (0..=text.len()).filter(|at| text.is_char_boundary(*at));
                let after = |at| {
                    expected
                        .iter()
                        .find(|found| found.0 > at)
                        .or(expected.first())
                };
                let next: Vec<_> = places().map(|at| after(at).copied()).collect();
                assert_eq!(
                    next_of_each(&text, &search, whole, false),
                    next,
                    "{when}"
                );
                let before = |at| {
                    let mut from_end = expected.iter().rev();
                    from_end
                        .clone()
                        .find(|found| found.0 < at)
                        .or(from_end.find(|found| found.0 > at))
                };
                let next: Vec<_> = places().map(|at| before(at).copied()).collect();
                assert_eq!(
                    next_of_each(&text, &search, whole, true),
                    next,
                    "{when}"
                );
            }
        }
    }
}
