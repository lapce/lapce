//! The parses of a text that is edited while they run.

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use lapce_xi_rope::{
    Rope, RopeDelta,
    delta::{DeltaElement, Transformer},
};

use super::{Error, Syntax, edit::SyntaxEdit, is_cancelled};

/// How many edits are kept. Past them the next parse is one of the whole text.
const MOST_EDITS: usize = 1000;

/// One parse of the text runs at a time. An edit does not end it: its colours are moved along by
/// the edits that came meanwhile, and the next one is of the newest text.
#[derive(Default)]
pub struct Parses {
    /// How often it began anew. The answer of a parse from before that is thrown away.
    round: u64,
    /// Ends the parse that runs.
    running: Option<Arc<AtomicUsize>>,
    /// Those since the text of the last tree, or of the parse that runs, each with the revision it
    /// made.
    edits: Vec<(u64, SyntaxEdit, RopeDelta)>,
}

/// A parse to run on another thread.
pub struct Parse {
    round: u64,
    rev: u64,
    text: Rope,
    syntax: Syntax,
    edits: Vec<SyntaxEdit>,
}

/// What came of a [`Parse`].
pub struct Parsed {
    round: u64,
    rev: u64,
    syntax: Option<Syntax>,
}

impl Parses {
    /// The text has another revision by an edit.
    pub fn edited(&mut self, rev: u64, edit: SyntaxEdit, delta: RopeDelta) {
        if self.edits.len() == MOST_EDITS {
            self.begin_anew();
            return;
        }
        self.edits.push((rev, edit, delta));
    }

    /// The text or its language is another one than by an edit. The parse that runs is ended, and
    /// the next is one of the whole text.
    pub fn begin_anew(&mut self) {
        if let Some(running) = self.running.take() {
            running.store(1, Ordering::Relaxed);
        }
        self.edits.clear();
        self.round += 1;
    }

    /// The parse of `text`, whose tree before it `syntax` has, or `None` while one runs.
    pub fn next(&mut self, syntax: &Syntax, rev: u64, text: Rope) -> Option<Parse> {
        if self.running.is_some() {
            return None;
        }
        let mut syntax = syntax.clone();
        syntax.cancel_flag = Arc::default();
        self.running = Some(syntax.cancel_flag.clone());
        let edits = self.edits.iter().map(|(_, edit, _)| edit.clone());
        Some(Parse {
            round: self.round,
            rev,
            text,
            syntax,
            edits: edits.collect(),
        })
    }

    /// Asks the tree of `syntax` about `offset` in the text at `rev`, and gives the offsets it answers
    /// with as they are in that text. `None` where the edits between the two are not known.
    pub fn ask_tree(
        &self,
        syntax: &Syntax,
        rev: u64,
        offset: usize,
        ask: impl FnOnce(&Syntax, usize) -> Option<Vec<usize>>,
    ) -> Option<Vec<usize>> {
        if rev.checked_sub(syntax.rev) != Some(self.edits.len() as u64) {
            return None;
        }
        let deltas = self.edits.iter().map(|(_, _, delta)| delta);
        let in_tree = deltas.clone().rev().fold(offset, offset_before);
        let answers = ask(syntax, in_tree)?.into_iter().map(|offset| {
            deltas.clone().fold(offset, |offset, delta| {
                Transformer::new(delta).transform(offset, true)
            })
        });
        Some(answers.collect())
    }

    /// The syntax that came of the parse that ran, with its colours at their places in the newest
    /// text. Its tree and its revision are those of the text that was parsed.
    pub fn ended(&mut self, parsed: Parsed) -> Option<Syntax> {
        if parsed.round != self.round {
            return None;
        }
        self.running = None;
        let Some(mut syntax) = parsed.syntax else {
            // It can be the tree, or an edit of it, that the parse failed by.
            self.edits.clear();
            return None;
        };
        self.edits.retain(|(rev, ..)| *rev > parsed.rev);
        if let Some(styles) = &mut syntax.styles {
            for (_, _, delta) in &self.edits {
                styles.apply_shape(delta);
            }
        }
        Some(syntax)
    }
}

/// Where in the text before `delta` that is, or would be, what is at `offset` after it.
fn offset_before(offset: usize, delta: &RopeDelta) -> usize {
    let mut after = 0;
    let mut in_what_is_new = false;
    for element in &delta.els {
        match element {
            DeltaElement::Copy(from, _) if in_what_is_new => return *from,
            DeltaElement::Copy(from, to) => {
                if offset < after + (to - from) {
                    return from + (offset - after);
                }
                after += to - from;
            }
            DeltaElement::Insert(new) => {
                after += new.len();
                in_what_is_new = offset < after;
            }
        }
    }
    delta.base_len
}

impl Drop for Parses {
    fn drop(&mut self) {
        self.begin_anew();
    }
}

impl Parse {
    pub fn run(self) -> Parsed {
        let Parse {
            round,
            rev,
            text,
            mut syntax,
            edits,
        } = self;
        // A panic has its report by then. Without an answer no other parse would run.
        let parsed = catch_unwind(AssertUnwindSafe(|| {
            let edits = (!edits.is_empty()).then_some(edits.as_slice());
            let parsed = syntax.parse(rev, text, edits);
            if let Err(err) = &parsed
                && *err != Error::Cancelled
            {
                tracing::error!("{:?}", err);
            }
            // A short text is parsed before the flag is looked at.
            (parsed.is_ok() && !is_cancelled(&syntax.cancel_flag)).then_some(syntax)
        }));
        Parsed {
            round,
            rev,
            syntax: parsed.unwrap_or(None),
        }
    }
}

impl Parsed {
    /// The revision of the text that was parsed.
    pub fn rev(&self) -> u64 {
        self.rev
    }
}

#[cfg(test)]
mod tests {
    use lapce_xi_rope::{
        Delta, DeltaBuilder, Interval, Rope, RopeDelta, spans::Spans,
    };

    use super::{MOST_EDITS, Parse, Parses};
    use crate::syntax::{Syntax, edit::SyntaxEdit, tests::json};

    /// A text with its colours, as a document has them.
    struct Edited {
        text: Rope,
        rev: u64,
        syntax: Syntax,
        parses: Parses,
        running: Option<Parse>,
    }

    impl Edited {
        fn new(text: &str) -> Edited {
            let mut edited = Edited {
                text: Rope::from(text),
                rev: 1,
                syntax: json(text),
                parses: Parses::default(),
                running: None,
            };
            edited.start();
            edited
        }

        fn start(&mut self) {
            let text = self.text.clone();
            if let Some(parse) = self.parses.next(&self.syntax, self.rev, text) {
                self.running = Some(parse);
            }
        }

        fn edit(&mut self, from: usize, to: usize, new: &str) {
            let interval = Interval::new(from, to);
            let new = Rope::from(new);
            self.change(Delta::simple_edit(interval, new, self.text.len()));
        }

        /// Types at each of the places at once.
        fn type_at(&mut self, places: &[usize], new: &str) {
            let mut delta = DeltaBuilder::new(self.text.len());
            for at in places {
                delta.replace(Interval::new(*at, *at), Rope::from(new));
            }
            self.change(delta.build());
        }

        fn change(&mut self, delta: RopeDelta) {
            let edit = SyntaxEdit::from_delta(&self.text, delta.clone());
            self.text = delta.apply(&self.text);
            self.rev += 1;
            if let Some(styles) = &mut self.syntax.styles {
                styles.apply_shape(&delta);
            }
            self.parses.edited(self.rev, edit, delta);
            self.start();
        }

        /// The parse that runs comes to its end.
        fn end(&mut self) {
            let Some(parse) = self.running.take() else {
                return;
            };
            let parsed = parse.run();
            let rev = parsed.rev();
            if let Some(syntax) = self.parses.ended(parsed) {
                assert_eq!(syntax.rev, rev);
                self.syntax = syntax;
            }
            if rev != self.rev {
                self.start();
            }
        }

        #[track_caller]
        fn assert_colours_fit(&self, when: &str) {
            let text = self.text.to_string();
            for (range, _) in self.syntax.styles.iter().flat_map(Spans::iter) {
                assert!(
                    text.get(range.start()..range.end()).is_some(),
                    "{when}: {range} in {text:?}"
                );
            }
        }

        fn colours(&self) -> Vec<(usize, usize, Option<String>)> {
            let styles = self.syntax.styles.iter().flat_map(Spans::iter);
            styles
                .map(|(range, style)| {
                    (range.start(), range.end(), style.fg_color.clone())
                })
                .collect()
        }

        #[track_caller]
        fn assert_as_parsed_anew(&self, when: &str) {
            let text = self.text.to_string();
            let anew = Edited::new(&text);
            let tree = |edited: &Edited| {
                let tree = edited.syntax.layers.as_ref().unwrap().try_tree();
                tree.unwrap().root_node().to_sexp()
            };
            assert_eq!(tree(self), tree(&anew), "{when}: {text:?}");
            assert_eq!(self.colours(), anew.colours(), "{when}: {text:?}");
            assert_eq!(self.syntax.rev, self.rev, "{when}");
        }
    }

    /// The numbers of `seed`.
    struct Random(u64);

    impl Random {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as usize % n
        }
    }

    /// What a list can have, each with a comma. The text in a string is JSON of its own.
    const ITEMS: [&str; 8] = [
        "1, ",
        "[2, 3], ",
        "\"\u{5b57}\u{2192}\", ",
        "\"a\u{f6}\",\n",
        "\"[7, 8]\", ",
        "\"12\", ",
        "\"\u{5b57}[4, 5]\",\n",
        "\n",
    ];
    /// What makes the text no JSON, until it is taken away again.
    const BREAKS: [&str; 5] = ["\"", "[", "\u{5b57}", "]", "x\n\u{f6}"];

    #[test]
    fn edits_while_a_parse_runs_leave_the_colours_of_the_text() {
        for seed in 1..=150 {
            let mut random = Random(0x9e37_79b9_7f4a_7c15_u64.wrapping_mul(seed));
            let mut items: Vec<String> = (0..20)
                .map(|_| ITEMS[random.below(ITEMS.len())].to_string())
                .collect();
            let mut edited = Edited::new(&format!("[{}0]", items.concat()));
            let mut broken: Option<(usize, usize)> = None;
            for step in 0..80 {
                let when = format!("seed {seed}, step {step}");
                let choice = random.below(10);
                if choice > 6 {
                    edited.end();
                } else if let Some((from, to)) = broken.take() {
                    edited.edit(from, to, "");
                } else if choice == 0 {
                    let text = edited.text.to_string();
                    let ends: Vec<_> = text.char_indices().collect();
                    let from = ends[random.below(ends.len())].0;
                    let new = BREAKS[random.below(BREAKS.len())];
                    edited.edit(from, from, new);
                    broken = Some((from, from + new.len()));
                } else if choice < 4 {
                    let digit = "6";
                    let mut places = Vec::new();
                    for _ in 0..1 + random.below(3) {
                        let item = random.below(items.len().max(1));
                        let beside: Vec<_> = items
                            .get(item)
                            .into_iter()
                            .flat_map(|text| text.match_indices(char::is_numeric))
                            .flat_map(|(at, _)| [at, at + 1])
                            .collect();
                        if !beside.is_empty() {
                            places.push((item, beside[random.below(beside.len())]));
                        }
                    }
                    places.sort();
                    places.dedup();
                    if places.is_empty() {
                        continue;
                    }
                    let offsets: Vec<_> = places
                        .iter()
                        .map(|(item, at)| 1 + items[..*item].concat().len() + at)
                        .collect();
                    edited.type_at(&offsets, digit);
                    for (item, at) in places.into_iter().rev() {
                        items[item].insert_str(at, digit);
                    }
                } else {
                    let first = random.below(items.len() + 1);
                    let gone = random.below(3).min(items.len() - first);
                    let from = 1 + items[..first].concat().len();
                    let to = from + items[first..first + gone].concat().len();
                    let new = ITEMS[random.below(ITEMS.len())];
                    edited.edit(from, to, new);
                    items.splice(first..first + gone, [new.to_string()]);
                }
                edited.assert_colours_fit(&when);
            }
            if let Some((from, to)) = broken {
                edited.edit(from, to, "");
            }
            while edited.running.is_some() {
                edited.end();
                edited.assert_colours_fit(&format!("seed {seed}, at the end"));
            }
            edited.assert_as_parsed_anew(&format!("seed {seed}"));
        }
    }

    /// The list around each line is where a new parse finds it, as long as the brackets are not
    /// touched.
    #[test]
    fn a_tree_of_an_older_text_is_asked_for_a_place_in_the_newer_one() {
        let mut edited = Edited::new("[\n1,\n[2,\n\"\u{5b57}\"], [\n3,\n4]\n]");
        edited.end();
        let list = |edited: &Edited, offset| {
            let around = |syntax: &Syntax, offset| {
                let tree = syntax.layers.as_ref()?.try_tree()?;
                let mut node =
                    tree.root_node().descendant_for_byte_range(offset, offset)?;
                while node.kind() != "array" {
                    node = node.parent()?;
                }
                Some(vec![node.start_byte()])
            };
            edited
                .parses
                .ask_tree(&edited.syntax, edited.rev, offset, around)
        };
        for (from, gone, new) in [
            ("1,", 0, "\u{2192}\u{2192}, "),
            ("[2,", 0, "\u{f6}"),
            ("2,", 0, "5,\n6,"),
            ("5,", 3, ""),
            ("3,", 1, "77"),
            ("4]", 1, "\u{f6}, 8"),
        ] {
            let text = edited.text.to_string();
            let from = text.find(from).unwrap();
            edited.edit(from, from + gone, new);
            let text = edited.text.to_string();
            let mut anew = Edited::new(&text);
            anew.end();
            let places = text.match_indices(['1', '2', '3', '\u{5b57}', '7']);
            for at in places.map(|(at, _)| at).chain([text.len()]) {
                assert_eq!(list(&edited, at), list(&anew, at), "{at} in {text:?}");
            }
        }
        // What is not known is not asked.
        edited.parses.begin_anew();
        assert_eq!(list(&edited, 3), None);
    }

    #[test]
    fn what_began_anew_takes_no_answer_from_before() {
        let mut edited = Edited::new("[1, 2]");
        let before = edited.running.take().unwrap();
        edited.parses.begin_anew();
        edited.text = Rope::from("[\"another\"]");
        edited.rev = 1;
        edited.start();
        let parsed = before.run();
        assert!(parsed.syntax.is_none(), "it was ended");
        assert!(edited.parses.ended(parsed).is_none());
        assert!(edited.parses.running.is_some(), "the other one goes on");
        edited.end();
        edited.assert_as_parsed_anew("began anew");
    }

    #[test]
    fn a_parse_that_fails_is_followed_by_one_of_the_whole_text() {
        let mut edited = Edited::new("[1, 2]");
        edited.end();
        edited.edit(1, 1, "\"a\", ");
        edited
            .running
            .as_mut()
            .unwrap()
            .syntax
            .cancel_flag
            .store(1, std::sync::atomic::Ordering::Relaxed);
        edited.edit(1, 1, "\"b\", ");
        edited.end();
        assert!(edited.running.as_ref().unwrap().edits.is_empty());
        edited.end();
        edited.assert_as_parsed_anew("after a failure");
    }

    #[test]
    fn a_parse_that_panics_is_followed_by_another() {
        let mut edited = Edited::new("[1, 2]");
        let running = &mut edited.running.as_mut().unwrap().syntax;
        running.layers.as_mut().unwrap().layers.clear();
        edited.edit(1, 1, "\"a\", ");
        edited.end();
        assert!(edited.running.is_some());
        edited.end();
        edited.assert_as_parsed_anew("after a panic");
    }

    #[test]
    fn edits_beyond_the_bound_are_not_kept() {
        let mut edited = Edited::new("[1, 2]");
        let first = edited.running.take().unwrap();
        for _ in 0..MOST_EDITS + 5 {
            edited.edit(1, 1, "3, ");
            assert!(edited.parses.edits.len() <= MOST_EDITS);
        }
        assert!(edited.parses.ended(first.run()).is_none());
        while edited.running.is_some() {
            edited.end();
        }
        edited.assert_as_parsed_anew("past the bound");
    }

    #[test]
    fn a_text_that_is_dropped_ends_its_parse() {
        let mut edited = Edited::new("[1, 2]");
        let parse = edited.running.take().unwrap();
        drop(edited);
        assert!(parse.run().syntax.is_none());
    }
}
