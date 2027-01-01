//! The lines of a file that a person has reviewed, and which of them that holds for once the file
//! or what it is compared with is another.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ops::Range,
    sync::{Arc, atomic::AtomicU64},
};

use floem_rope::Rope;
use floem_store::Store;
use lapce_core::buffer::{diff::DiffLines, rope_text::RopeText};
use lapce_rpc::source_control::{TextIds, text_id};
use serde::{Deserialize, Serialize};

use super::place::{NewLines, says_something, text};
use crate::editor::diff_lines::diff_lines;

/// Where the old text is in a pair of both.
pub const OLD: usize = 0;

/// Where the new text is in a pair of both.
pub const NEW: usize = 1;

/// How many bases are remembered.
const BASES: usize = 4;

/// Lines of a text, each once.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lines(Vec<Range<usize>>);

impl Lines {
    /// Those of any text.
    pub fn all() -> Self {
        Self(std::iter::once(0..usize::MAX).collect())
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(Range::is_empty)
    }

    pub fn len(&self) -> usize {
        self.0.iter().map(Range::len).sum()
    }

    pub fn contains(&self, line: usize) -> bool {
        let at = self.0.partition_point(|lines| lines.end <= line);
        self.0.get(at).is_some_and(|lines| lines.contains(&line))
    }

    /// Runs of lines, in their order, none beside another.
    pub fn runs(&self) -> &[Range<usize>] {
        &self.0
    }

    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.0.iter().cloned().flatten()
    }

    fn within(&self, lines: &Range<usize>) -> impl Iterator<Item = usize> + '_ {
        let (from, to) = (lines.start, lines.end);
        let runs = self.0.iter();
        runs.flat_map(move |run| run.start.max(from)..run.end.min(to))
    }

    fn and(&self, others: &Self) -> Self {
        let runs = self.0.iter();
        runs.flat_map(|run| others.within(run)).collect()
    }

    fn without(&self, others: &Self) -> Self {
        self.iter().filter(|line| !others.contains(*line)).collect()
    }

    pub fn or(&self, others: &Self) -> Self {
        let mut runs = [&self.0[..], &others.0[..]].concat();
        runs.sort_by_key(|run| run.start);
        // By runs: `all` has more lines than can be counted out.
        let joined = runs.into_iter().fold(Vec::new(), |mut runs, run| {
            match runs.last_mut() {
                Some(Range { end, .. }) if *end >= run.start => {
                    *end = run.end.max(*end);
                }
                _ if run.is_empty() => {}
                _ => runs.push(run),
            }
            runs
        });
        Self(joined)
    }
}

impl FromIterator<usize> for Lines {
    fn from_iter<I: IntoIterator<Item = usize>>(lines: I) -> Self {
        let lines: BTreeSet<_> = lines.into_iter().collect();
        let mut runs: Vec<Range<usize>> = Vec::new();
        for line in lines {
            match runs.last_mut() {
                Some(last) if last.end == line => last.end += 1,
                _ => runs.push(line..line + 1),
            }
        }
        Self(runs)
    }
}

impl From<Range<usize>> for Lines {
    fn from(lines: Range<usize>) -> Self {
        lines.collect()
    }
}

/// How much of what is changed in a file is marked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reviewed {
    #[default]
    None,
    Part,
    All,
}

/// The marked lines of the new side, with the id of the text that they were marked in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewMarks {
    pub text: String,
    pub lines: Lines,
}

/// What is marked in a file against one of the bases that were chosen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgainstBase {
    /// Its name.
    pub base: String,
    /// The path that the file has there, if it is there.
    pub path: Option<String>,
    /// The id of the text that `lines` are lines of.
    pub text: Option<String>,
    pub lines: Lines,
    /// The file is marked as a whole, as it has no changed lines to show.
    pub is_whole: bool,
    /// How far the file was reviewed with the new text of this id. None if that is to be found out.
    pub seen: Option<(Option<String>, Reviewed)>,
}

/// What is marked in one file. One without a mark stays, as an older Lapce can still have some.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Store)]
pub struct FileMarks {
    /// From the root of the repository, with slashes. Of a deleted file it is that in the base.
    #[store(key, rename = key)]
    pub path: String,
    /// In milliseconds since 1970.
    pub changed: i64,
    pub new: Option<NewMarks>,
    /// The base that was marked against last is at the end.
    pub old: Vec<AgainstBase>,
}

/// A text of a file, as it was shown.
#[derive(Clone, Debug)]
pub struct ShownText {
    pub id: String,
    /// None for what is no text, or is too large.
    pub text: Option<Rope>,
}

/// Both texts of a file, None for a side that has no such file.
pub type ShownTexts = [Option<ShownText>; 2];

/// The texts that marks were made on, by their ids.
pub type MarkedTexts = HashMap<String, Rope>;

/// What is changed in a file, and what of it is marked, on each side.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Judged {
    pub changed: [Lines; 2],
    pub marked: [Lines; 2],
    pub reviewed: Reviewed,
}

/// Lines of each side, with the text that they are of.
pub type ShownLines = [Option<(ShownText, Lines)>; 2];

/// Where `lines` are in the texts of now. Those that are gone are left out.
pub fn lines_now(lines: &ShownLines, now: [&Rope; 2]) -> [Lines; 2] {
    [OLD, NEW].map(|side| {
        let Some((of, lines)) = &lines[side] else {
            return Lines::default();
        };
        match &of.text {
            Some(was) => lines_of([&places_now([was, now[side]], lines)]),
            None => Lines::default(),
        }
    })
}

/// What one act has marked in a file that had no mark before, or has taken the marks off.
#[derive(Clone, Debug, Default)]
pub struct Given {
    pub(super) lines: ShownLines,
    whole: Option<TextIds>,
}

impl From<Rope> for ShownText {
    fn from(text: Rope) -> Self {
        Self {
            id: text_id(text.to_string().as_bytes()),
            text: Some(text),
        }
    }
}

impl Given {
    pub fn is_empty(&self) -> bool {
        self.whole.is_none() && self.lines.iter().all(Option::is_none)
    }

    /// The lines of each side. A file without any is known by its texts alone.
    pub fn into_lines(self) -> [Lines; 2] {
        let lines = |of: Option<(ShownText, Lines)>| of.map(|(_, lines)| lines);
        self.lines.map(|of| lines(of).unwrap_or_default())
    }
}

/// A file as it was shown to who marks it.
#[derive(Clone, Debug)]
pub struct Shown {
    /// The name of the base.
    pub base: String,
    /// The path that the file has there, if it is there.
    pub base_path: Option<String>,
    pub texts: ShownTexts,
}

/// The marked lines of a text that are there now, each with its place.
type Held = BTreeMap<usize, usize>;

/// The marks of a file against its texts of now.
struct Holds {
    judged: Judged,
    has_lines: bool,
    new: Held,
    /// Of each base.
    old: Vec<Held>,
}

pub fn ids(of: &ShownTexts) -> TextIds {
    of.each_ref()
        .map(|text| text.as_ref().map(|text| text.id.clone()))
}

fn changes(texts: [&Rope; 2]) -> Vec<DiffLines> {
    diff_lines(texts, 0, &Arc::new(AtomicU64::new(0)))
        .expect("nothing else counts it on")
}

/// The lines that are changed on each side. None where there are none to show.
fn changed_lines(now: &ShownTexts) -> Option<[Lines; 2]> {
    let nothing = Rope::default();
    let mut texts = [&nothing; 2];
    for (text, now) in texts.iter_mut().zip(now) {
        if let Some(now) = now {
            *text = now.text.as_ref()?;
        }
    }
    let mut lines = [Vec::new(), Vec::new()];
    for change in changes(texts) {
        match change {
            DiffLines::Left(left) => lines[OLD].push(left),
            DiffLines::Right(right) => lines[NEW].push(right),
            DiffLines::Both(_) => {}
        }
    }
    let lines = lines.map(|runs| runs.into_iter().flatten().collect::<Lines>());
    lines.iter().any(|lines| !lines.is_empty()).then_some(lines)
}

/// Where the marked `lines` of the text `id` are in `now`.
fn held(
    id: Option<&String>,
    lines: &Lines,
    now: Option<&ShownText>,
    texts: &MarkedTexts,
) -> Held {
    let (Some(id), Some(now)) = (id, now) else {
        return Held::new();
    };
    let Some(text) = &now.text else {
        return Held::new();
    };
    if *id == now.id {
        let all = 0..text.last_line() + 1;
        return lines.within(&all).map(|line| (line, line)).collect();
    }
    let was = texts.get(id);
    was.map_or_else(Held::new, |was| places_now([was, text], lines))
}

impl FileMarks {
    pub fn new(path: String) -> Self {
        Self {
            path,
            ..Default::default()
        }
    }

    pub fn has_any(&self) -> bool {
        self.new.is_some()
            || self
                .old
                .iter()
                .any(|of| of.is_whole || !of.lines.is_empty())
    }

    /// The ids of the texts that its lines are of.
    pub fn texts(&self) -> impl Iterator<Item = &str> {
        let old = self.old.iter().filter(|of| !of.lines.is_empty());
        let old = old.filter_map(|of| of.text.as_deref());
        self.new.iter().map(|new| new.text.as_str()).chain(old)
    }

    /// How far a file with the texts of these ids is reviewed, where that is known without them.
    pub fn seen(&self, [old, new]: &TextIds) -> Option<Reviewed> {
        if !self.has_any() {
            return Some(Reviewed::None);
        }
        let seen = self.old.iter().filter(|of| of.text == *old);
        seen.filter_map(|of| of.seen.as_ref())
            .find(|(with, _)| with == new)
            .map(|(_, reviewed)| *reviewed)
    }

    /// What is marked now. `texts` are those of [`Self::texts`]: marks in one that is not there do
    /// not hold.
    pub fn judge(&self, now: &ShownTexts, texts: &MarkedTexts) -> Judged {
        self.holds(now, texts).judged
    }

    fn holds(&self, now: &ShownTexts, texts: &MarkedTexts) -> Holds {
        let changed = changed_lines(now);
        let new = self.new.as_ref().map_or_else(Held::new, |of| {
            held(Some(&of.text), &of.lines, now[NEW].as_ref(), texts)
        });
        let old = self.old.iter();
        let old = old
            .map(|of| held(of.text.as_ref(), &of.lines, now[OLD].as_ref(), texts));
        let old: Vec<_> = old.collect();
        let has_lines = changed.is_some();
        let judged = match changed {
            Some(changed) => judged(changed, [lines_of(&old), lines_of([&new])]),
            None => Judged {
                reviewed: match self.is_whole(&ids(now)) {
                    true => Reviewed::All,
                    false => Reviewed::None,
                },
                ..Default::default()
            },
        };
        Holds {
            judged,
            has_lines,
            new,
            old,
        }
    }

    fn is_whole(&self, texts: &TextIds) -> bool {
        self.old.iter().any(|of| of.is_whole_with(texts))
    }

    /// Marks those of `lines` that are changed, or the file as it is where there are none to show.
    pub fn mark(
        &mut self,
        shown: &Shown,
        lines: &[Lines; 2],
        at: i64,
        texts: &MarkedTexts,
    ) -> Given {
        let now = &shown.texts;
        let holds = self.holds(now, texts);
        let mut given = Given::default();
        let mut against = AgainstBase {
            base: shown.base.clone(),
            path: shown.base_path.clone(),
            text: ids(now)[OLD].clone(),
            lines: Lines::default(),
            is_whole: !holds.has_lines,
            seen: None,
        };
        if !holds.has_lines {
            if holds.judged.reviewed == Reviewed::None {
                against.seen = Some((ids(now)[NEW].clone(), Reviewed::All));
                self.put(against);
                self.changes(at);
                given.whole = Some(ids(now));
            }
            return given;
        }
        for (side, given) in given.lines.iter_mut().enumerate() {
            let more = lines[side]
                .and(&holds.judged.changed[side])
                .without(&holds.judged.marked[side]);
            if let Some(text) = &now[side]
                && !more.is_empty()
            {
                *given = Some((text.clone(), more));
            }
        }
        if given.is_empty() {
            return given;
        }
        // Those on lines that are not changed now count again with another base.
        let more = given
            .lines
            .each_ref()
            .map(|of| of.as_ref().map(|(_, more)| more));
        if let (Some(text), Some(more)) = (&now[NEW], more[NEW]) {
            self.new = Some(NewMarks {
                text: text.id.clone(),
                lines: lines_of([&holds.new]).or(more),
            });
        }
        against.lines = lines_of(&holds.old);
        if let Some(more) = more[OLD] {
            against.lines = against.lines.or(more);
        }
        self.put(against);
        self.changes(at);
        self.see(now, texts);
        given
    }

    /// Marks lines again that have lost their marks, as [`Self::mark`] does. If a newer text was
    /// marked since they get them there, as a line that only that one has would lose its own else.
    pub fn put_back(
        &mut self,
        mut shown: Shown,
        mut lines: [Lines; 2],
        at: i64,
        texts: &MarkedTexts,
    ) {
        let marked = self.new.as_ref().map(|new| new.text.clone());
        let was = shown.texts[NEW].as_ref();
        if let (Some(marked), Some(was)) = (marked, was)
            && marked != was.id
            && let (Some(before), Some(now)) = (&was.text, texts.get(&marked))
        {
            let new = lines_of([&places_now([before, now], &lines[NEW])]);
            let now = now.clone();
            // The text that was marked can still have a line that is removed in this one.
            lines[NEW] = Lines::default();
            self.mark(&shown, &lines, at, texts);
            if new.is_empty() {
                return;
            }
            lines = [Lines::default(), new];
            shown.texts[NEW] = Some(ShownText {
                id: marked,
                text: Some(now),
            });
        }
        self.mark(&shown, &lines, at, texts);
    }

    /// Takes their marks from `lines`, in each old text that they hold for.
    pub fn take_off(
        &mut self,
        now: &ShownTexts,
        lines: &[Lines; 2],
        at: i64,
        texts: &MarkedTexts,
    ) -> Given {
        let holds = self.holds(now, texts);
        let mut taken = Given::default();
        if !holds.has_lines {
            taken.whole = Some(ids(now)).filter(|ids| self.take_off_whole(ids, at));
            return taken;
        }
        let marked = &holds.judged.marked;
        let off = [OLD, NEW].map(|side| lines[side].and(&marked[side]));
        if off.iter().all(Lines::is_empty) {
            return taken;
        }
        let left = |lines: &Lines, held: &Held, off: &Lines| {
            let is_off = held.iter().filter(|(_, now)| off.contains(**now));
            lines.without(&is_off.map(|(was, _)| *was).collect())
        };
        if let Some(new) = &mut self.new {
            new.lines = left(&new.lines, &holds.new, &off[NEW]);
        }
        for (of, held) in self.old.iter_mut().zip(&holds.old) {
            of.lines = left(&of.lines, held, &off[OLD]);
        }
        self.new.take_if(|new| new.lines.is_empty());
        self.changes(at);
        self.see(now, texts);
        for (side, lines) in off.into_iter().enumerate() {
            let text = now[side].clone().filter(|_| !lines.is_empty());
            taken.lines[side] = text.map(|text| (text, lines));
        }
        taken
    }

    fn take_off_whole(&mut self, texts: &TextIds, at: i64) -> bool {
        let had = self.old.len();
        self.old.retain(|of| !of.is_whole_with(texts));
        let has_changed = had != self.old.len();
        if has_changed {
            self.changes(at);
        }
        has_changed
    }

    /// Takes back what one act has marked, where that still is. Whether any was left.
    pub fn take_back(
        &mut self,
        given: &Given,
        at: i64,
        texts: &MarkedTexts,
    ) -> bool {
        if let Some(whole) = &given.whole {
            return self.take_off_whole(whole, at);
        }
        let mut has_changed = false;
        let mut take = |id: Option<&String>, lines: &mut Lines, side: usize| {
            let (Some(id), Some((of, given))) = (id, &given.lines[side]) else {
                return;
            };
            let there = match (of.text.as_ref(), texts.get(id)) {
                _ if of.id == *id => given.clone(),
                (Some(was), Some(text)) => {
                    lines_of([&places_now([was, text], given)])
                }
                _ => return,
            };
            let left = lines.without(&there);
            has_changed |= left != *lines;
            *lines = left;
        };
        if let Some(new) = &mut self.new {
            take(Some(&new.text), &mut new.lines, NEW);
        }
        for of in &mut self.old {
            take(of.text.as_ref(), &mut of.lines, OLD);
        }
        if has_changed {
            self.new.take_if(|new| new.lines.is_empty());
            self.changes(at);
            self.forget_seen();
        }
        has_changed
    }

    /// Has `against` be the last one, and the only one of its base.
    fn put(&mut self, against: AgainstBase) {
        self.old.retain(|of| of.base != against.base);
        self.old.push(against);
        let more = self.old.len().saturating_sub(BASES);
        self.old.drain(..more);
    }

    fn forget_seen(&mut self) {
        for of in self.old.iter_mut().filter(|of| !of.is_whole) {
            of.seen = None;
        }
    }

    /// Finds out how far the file is reviewed against each base now.
    fn see(&mut self, now: &ShownTexts, texts: &MarkedTexts) {
        self.forget_seen();
        if !self.has_any() {
            self.old.clear();
            return;
        }
        let new_id = ids(now)[NEW].clone();
        // Lines were marked in these just now.
        let mut texts = texts.clone();
        for of in now.iter().flatten() {
            if let Some(text) = &of.text {
                texts.insert(of.id.clone(), text.clone());
            }
        }
        for n in 0..self.old.len() {
            let of = &self.old[n];
            if of.is_whole {
                continue;
            }
            let old = match &of.text {
                None => None,
                id if *id == ids(now)[OLD] => now[OLD].clone(),
                Some(id) => {
                    let Some(text) = texts.get(id) else {
                        continue;
                    };
                    Some(ShownText {
                        id: id.clone(),
                        text: Some(text.clone()),
                    })
                }
            };
            let judged = self.judge(&[old, now[NEW].clone()], &texts);
            self.old[n].seen = Some((new_id.clone(), judged.reviewed));
        }
    }

    fn changes(&mut self, at: i64) {
        // The clock can be set back.
        self.changed = at.max(self.changed + 1);
    }
}

impl AgainstBase {
    fn is_whole_with(&self, [old, new]: &TextIds) -> bool {
        let seen = self.seen.as_ref().map(|(new, _)| new);
        self.is_whole && self.text == *old && seen == Some(new)
    }
}

/// The files of both, each once: the later change wins.
pub fn joined(all: Vec<FileMarks>, others: &[FileMarks]) -> Vec<FileMarks> {
    let mut by_path: BTreeMap<String, FileMarks> = BTreeMap::new();
    for file in all.into_iter().chain(others.iter().cloned()) {
        let known = by_path.get(&file.path);
        if known.is_none_or(|known| known.changed < file.changed) {
            by_path.insert(file.path.clone(), file);
        }
    }
    by_path.into_values().collect()
}

/// Where they are now.
fn lines_of<'a>(held: impl IntoIterator<Item = &'a Held>) -> Lines {
    held.into_iter().flat_map(Held::values).copied().collect()
}

/// `marked` can have more than what is changed.
fn judged(changed: [Lines; 2], marked: [Lines; 2]) -> Judged {
    let marked = [OLD, NEW].map(|side| marked[side].and(&changed[side]));
    let count = |of: &[Lines; 2]| of.iter().map(Lines::len).sum::<usize>();
    let reviewed = match count(&marked) {
        0 => Reviewed::None,
        n if n == count(&changed) => Reviewed::All,
        _ => Reviewed::Part,
    };
    Judged {
        changed,
        marked,
        reviewed,
    }
}

/// Where the marked `lines` of the text `was` are in `now`: those that are kept, and the blocks
/// that stand somewhere else.
fn places_now([was, now]: [&Rope; 2], lines: &Lines) -> Held {
    let changes = changes([was, now]);
    let mut held = Held::new();
    for change in &changes {
        if let DiffLines::Both(both) = change {
            let places = lines.within(&both.left).map(|line| {
                let at = both.right.start + line - both.left.start;
                (line, at)
            });
            // Beside the last line of a side there may be none.
            held.extend(places.filter(|(_, at)| both.right.contains(at)));
        }
    }
    let kept: HashSet<usize> = held.keys().copied().collect();
    let is_kept = |line: &usize| kept.contains(line);
    let lines: Vec<_> = lines.within(&(0..was.last_line() + 1)).collect();
    if lines.iter().all(is_kept) {
        return held;
    }
    let new_lines = NewLines::from_changes(now, &changes);
    let mut moved = |block: &[usize]| {
        let lines = block[0]..block[block.len() - 1] + 1;
        let start = new_lines.place_of(was, &lines, |line| is_kept(&line));
        if let Some(start) = start {
            for line in block {
                held.insert(*line, start + line - lines.start);
            }
        }
        start.is_some()
    };
    // A bracket or an empty line is found in any text, so that a moved block can seem to be kept
    // there.
    let ends = |line: &usize| is_kept(line) && says_something(was, *line);
    let is_one = |a: &usize, b: &usize| *b == a + 1 && !ends(a) && !ends(b);
    for block in lines.chunk_by(is_one) {
        if block.iter().all(is_kept) {
            continue;
        }
        if moved(block) {
            continue;
        }
        // One of those beside each other can have moved alone.
        let parts = block.chunk_by(|a, b| is_kept(a) == is_kept(b));
        for part in parts.filter(|part| !is_kept(&part[0])) {
            moved(part);
        }
    }
    // Of brackets, which are all alike, it is not sure which one went where. Where one came to the
    // place of another, one of the two goes where the line beside it is. So there are never more
    // marks than there were.
    let mut shared: HashMap<usize, usize> = HashMap::new();
    for place in held.values() {
        *shared.entry(*place).or_default() += 1;
    }
    let there: Vec<_> = held.keys().copied().collect();
    let after = there.iter().map(|line| (*line, false));
    let before = there.iter().rev().map(|line| (*line, true));
    for (line, is_before) in after.chain(before) {
        let beside = match is_before {
            true => held.get(&(line + 1)).and_then(|at| at.checked_sub(1)),
            false => line
                .checked_sub(1)
                .and_then(|line| Some(held.get(&line)? + 1)),
        };
        let at = held[&line];
        if let Some(beside) = beside
            && shared[&at] > 1
            && !shared.contains_key(&beside)
            && beside <= now.last_line()
            && text(was, line) == text(now, beside)
        {
            *shared.entry(at).or_default() -= 1;
            shared.insert(beside, 1);
            held.insert(line, beside);
        }
    }
    held
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Texts by turns that are as those of another run with the same seed.
    struct Random(u64);

    impl Random {
        fn below(&mut self, n: usize) -> usize {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            ((z ^ (z >> 31)) % n as u64) as usize
        }
    }

    /// Another tab has marked a newer text in between, which has lines that this one never saw.
    #[test]
    fn marks_are_put_back_into_the_text_that_was_marked_since() {
        let old = "a\nb\n";
        let was = "a\nnew\nkept\nb\n";
        let newer = "a\nof the agent\nkept\nb\n";
        let mut file = File::default();
        file.mark_all("main", [old, was]);
        let shown = file.shown("main", [Some(old), Some(was)]);
        let kept = file.kept();
        let taken = file.marks.take_off(&shown.texts, &all(), 9, &kept);
        file.mark("main", [old, newer], [Lines::default(), Lines::from(1..2)]);
        let texts = [old, newer];
        assert!(file.is_marked(texts, "of the agent"));
        let kept = file.kept();
        file.marks.put_back(shown, taken.into_lines(), 10, &kept);
        assert!(file.is_marked(texts, "of the agent"));
        assert!(file.is_marked(texts, "kept"));
        assert_eq!(file.judge(texts).reviewed, Reviewed::All);
    }

    #[test]
    fn a_removed_line_gets_its_mark_back_where_it_was_removed() {
        let old = "a\nb\nc\nd\ne\n";
        let first = "a\nadded\nb\nc\nd\ne\n";
        let second = "a\nadded\nb\nc\ne\n";
        let mut file = File::default();
        file.mark_all("main", [old, first]);
        let removed = [Lines::from(3..4), Lines::default()];
        file.mark("main", [old, second], removed.clone());
        assert_eq!(file.judge([old, second]).reviewed, Reviewed::All);
        let shown = file.shown("main", [Some(old), Some(second)]);
        let kept = file.kept();
        let taken = file.marks.take_off(&shown.texts, &removed, 9, &kept);
        assert_eq!(file.judge([old, second]).reviewed, Reviewed::Part);
        file.marks.put_back(shown, taken.into_lines(), 10, &kept);
        assert_eq!(file.judge([old, second]).reviewed, Reviewed::All);
    }

    #[test]
    fn lines_are_joined_by_their_runs() {
        let mut random = Random(1);
        for _ in 0..500 {
            let [one, other] = [(); 2].map(|_| {
                let lines = (0..12).filter(|_| random.below(2) == 0);
                lines.collect::<Lines>()
            });
            let joined: Lines = one.iter().chain(other.iter()).collect();
            assert_eq!(one.or(&other), joined);
            assert_eq!(one.or(&Lines::all()), Lines::all());
        }
    }

    fn shown(text: &str) -> Option<ShownText> {
        Some(ShownText::from(Rope::from(text)))
    }

    /// A file and what is remembered of the texts that it was marked in.
    #[derive(Default)]
    struct File {
        marks: FileMarks,
        texts: MarkedTexts,
        at: i64,
    }

    impl File {
        /// Those that are on the disk then.
        fn kept(&self) -> MarkedTexts {
            let mut kept = self.texts.clone();
            kept.retain(|id, _| self.marks.texts().any(|of| of == id));
            kept
        }

        fn shown(&mut self, base: &str, [old, new]: [Option<&str>; 2]) -> Shown {
            for text in [old, new].into_iter().flatten() {
                self.texts.insert(text_id(text.as_bytes()), text.into());
            }
            self.at += 1;
            Shown {
                base: base.into(),
                base_path: old.map(|_| "a".into()),
                texts: [old, new].map(|text| shown(text?)),
            }
        }

        fn mark(
            &mut self,
            base: &str,
            texts: [&str; 2],
            lines: [Lines; 2],
        ) -> Given {
            let shown = self.shown(base, texts.map(Some));
            let texts = self.kept();
            self.marks.mark(&shown, &lines, self.at, &texts)
        }

        fn mark_all(&mut self, base: &str, texts: [&str; 2]) -> Given {
            self.mark(base, texts, all())
        }

        fn take_off(&mut self, texts: [&str; 2], lines: [Lines; 2]) -> bool {
            let shown = self.shown("", texts.map(Some)).texts;
            let texts = self.kept();
            let taken = self.marks.take_off(&shown, &lines, self.at, &texts);
            !taken.is_empty()
        }

        fn judge(&self, texts: [&str; 2]) -> Judged {
            let of = |text: &str| (text_id(text.as_bytes()), Rope::from(text));
            let judged = self.marks.judge(&texts.map(shown), &self.kept());
            let ids = texts.map(|text| Some(of(text).0));
            if let Some(seen) = self.marks.seen(&ids) {
                assert_eq!(seen, judged.reviewed, "{texts:?}");
            }
            judged
        }

        fn is_marked(&self, texts: [&str; 2], line: &str) -> bool {
            let judged = self.judge(texts);
            [OLD, NEW].into_iter().any(|side| {
                let at = texts[side].lines().position(|of| of == line);
                at.is_some_and(|at| judged.marked[side].contains(at))
            })
        }
    }

    fn all() -> [Lines; 2] {
        [Lines::all(), Lines::all()]
    }

    fn at(side: usize, lines: &[usize]) -> [Lines; 2] {
        let mut both = [Lines::default(), Lines::default()];
        both[side] = lines.iter().copied().collect();
        both
    }

    fn numbered(word: &str, lines: Range<usize>) -> String {
        lines.map(|n| format!("{word} {n}\n")).collect()
    }

    fn function(name: &str, lines: usize) -> String {
        let of = |n| format!("    {name}.step({n});\n");
        let body: String = (0..lines).map(of).collect();
        format!("fn {name}() {{\n{body}}}\n\n")
    }

    #[test]
    fn lines_are_kept_as_runs() {
        let lines: Lines = [7, 3, 4, 3, 8].into_iter().collect();
        assert_eq!(lines.runs(), [3..5, 7..9]);
        assert_eq!(lines.len(), 4);
        let there: Vec<_> = (0..10).filter(|line| lines.contains(*line)).collect();
        assert_eq!(there, [3, 4, 7, 8]);
        assert_eq!(lines.within(&(4..8)).collect::<Vec<_>>(), [4, 7]);
        assert!(!Lines::default().contains(0));
    }

    #[test]
    fn a_line_has_its_mark_till_it_is_written_again() {
        let mut random = Random(1);
        for round in 0..400 {
            let mut fresh = 0;
            let mut new_line = |of: &mut Vec<(usize, String)>, at: usize| {
                fresh += 1;
                of.insert(at, (fresh, format!("line {fresh}")));
            };
            let edit =
                |random: &mut Random,
                 of: &mut Vec<(usize, String)>,
                 new_line: &mut dyn FnMut(&mut Vec<_>, usize)| {
                    match random.below(4) {
                        0 => new_line(of, random.below(of.len() + 1)),
                        1 if !of.is_empty() => {
                            let at = random.below(of.len());
                            of.remove(at);
                            new_line(of, at);
                        }
                        2 if !of.is_empty() => {
                            of.remove(random.below(of.len()));
                        }
                        // What goes in one place is written anew in another one.
                        3 if of.len() > 20 => {
                            let (_, text) = of.remove(random.below(of.len() / 2));
                            let to = of.len() / 2 + 4 + random.below(of.len() / 4);
                            new_line(of, to);
                            of[to].1 = text;
                        }
                        _ => {}
                    }
                };
            let text = |of: &[(usize, String)]| -> String {
                of.iter().map(|(_, line)| format!("{line}\n")).collect()
            };
            let mut old = Vec::new();
            for _ in 0..random.below(40) {
                new_line(&mut old, 0);
            }
            let mut new = old.clone();
            for _ in 0..random.below(12) {
                edit(&mut random, &mut new, &mut new_line);
            }
            let mut file = File::default();
            let [old_text, new_text] = [text(&old), text(&new)];
            let judged = file.judge([&old_text, &new_text]);
            let mut wanted = [Lines::default(), Lines::default()];
            for (wanted, changed) in wanted.iter_mut().zip(&judged.changed) {
                *wanted = changed.iter().filter(|_| random.below(2) == 0).collect();
            }
            file.mark("base", [&old_text, &new_text], wanted.clone());
            let ids = |of: &[(usize, String)], lines: &Lines| -> HashSet<usize> {
                lines.iter().map(|line| of[line].0).collect()
            };
            let marked = [ids(&old, &wanted[OLD]), ids(&new, &wanted[NEW])];

            let before = file.judge([&old_text, &new_text]);
            assert_eq!(before.marked, wanted);
            let (mut old_now, mut new_now) = (old.clone(), new.clone());
            for _ in 0..random.below(6) {
                edit(&mut random, &mut new_now, &mut new_line);
            }
            for _ in 0..random.below(3) {
                edit(&mut random, &mut old_now, &mut new_line);
            }
            let judged = file.judge([&text(&old_now), &text(&new_now)]);
            for (side, now) in [(OLD, &old_now), (NEW, &new_now)] {
                for line in judged.changed[side].iter() {
                    assert_eq!(
                        judged.marked[side].contains(line),
                        marked[side].contains(&now[line].0),
                        "round {round}, line {line} of {side}:\n{}\n{}",
                        text([&old, &new][side]),
                        text(now),
                    );
                }
            }
            // It is edited back.
            assert_eq!(file.judge([&old_text, &new_text]), before);
        }
    }

    #[test]
    fn equal_lines_have_no_more_marks_than_they_had() {
        let mut random = Random(2);
        let words = ["a();", "b();", "}", ""];
        for _ in 0..2_000 {
            let mut lines = |n: usize| -> Vec<&str> {
                (0..n).map(|_| words[random.below(4)]).collect()
            };
            let was = lines(12);
            let mut now = was.clone();
            for line in lines(3) {
                now.insert(random.below(now.len() + 1), line);
                now.remove(random.below(now.len()));
            }
            let text = |of: &[&str]| of.join("\n");
            let mut file = File::default();
            let marked: Vec<_> = (0..12).filter(|_| random.below(2) == 0).collect();
            file.mark("base", ["", &text(&was)], at(NEW, &marked));
            let judged = file.judge(["", &text(&now)]);
            for word in words {
                let count = |of: &[&str], lines: &mut dyn Iterator<Item = usize>| {
                    lines.filter(|line| of[*line] == word).count()
                };
                let before = count(&was, &mut marked.iter().copied());
                // The text can end in an empty line that is none of a change.
                let after = count(&now, &mut judged.marked[NEW].iter());
                assert!(after <= before, "{word:?}: {was:?} {marked:?} {now:?}");
            }
        }
    }

    #[test]
    fn a_moved_function_keeps_its_marks() {
        let names = ["one", "two", "three", "four", "five"];
        let of = |names: &[&str]| -> String {
            names.iter().map(|name| function(name, 6)).collect()
        };
        let was = of(&names);
        let now = of(&["one", "three", "four", "two", "five"]);
        // All is new, and the whole of it is marked.
        let mut file = File::default();
        file.mark_all("base", ["", &was]);
        let judged = file.judge(["", &now]);
        assert_eq!(judged.reviewed, Reviewed::All, "{judged:?}");
        // One is marked alone, with the lines that end it.
        let mut file = File::default();
        file.mark("base", ["", &was], at(NEW, &Vec::from_iter(9..18)));
        let judged = file.judge(["", &now]);
        let two = now.lines().position(|line| line == "fn two() {").unwrap();
        let marked: Vec<_> = judged.marked[NEW].iter().collect();
        let says = |line: &usize| says_something(&Rope::from(&*now), *line);
        assert_eq!(
            marked.into_iter().filter(says).collect::<Vec<_>>(),
            Vec::from_iter(two..two + 7)
        );
        // One of its lines.
        let mut file = File::default();
        file.mark("base", ["", &was], at(NEW, &[13]));
        assert!(file.is_marked(["", &now], "    two.step(3);"));
        // One that was written is among those that moved.
        let mut file = File::default();
        file.mark_all("base", ["", &was]);
        let edited = now.replace("two.step(3)", "two.other()");
        let judged = file.judge(["", &edited]);
        assert_eq!(judged.reviewed, Reviewed::Part);
        assert!(!file.is_marked(["", &edited], "    two.other();"));
        // It moves to the start, where no function ends before it.
        let first = of(&["two", "one", "three", "four", "five"]);
        let mut file = File::default();
        file.mark_all("base", ["", &was]);
        let judged = file.judge(["", &first]);
        assert_eq!(judged.reviewed, Reviewed::All, "{judged:?}");
        // The one before it is written again.
        let after_other = now.replace("one.step", "one.other");
        let judged = file.judge(["", &after_other]);
        assert_eq!(judged.changed[NEW].len() - judged.marked[NEW].len(), 6);
        assert!(file.is_marked(["", &after_other], "    two.step(3);"));
        // The old side of one that moves in the base.
        let mut file = File::default();
        file.mark_all("base", [&was, ""]);
        assert_eq!(file.judge([&now, ""]).reviewed, Reviewed::All);
    }

    #[test]
    fn a_short_line_that_is_written_anew_elsewhere_has_no_mark() {
        let [one, two] = ["one", "two"].map(|name| function(name, 4));
        let with = |of: &str| of.replace("}\n", "    return Ok(());\n}\n");
        let was = format!("{}{two}", with(&one));
        let now = format!("{one}{}", with(&two));
        let mut file = File::default();
        file.mark_all("base", ["", &was]);
        assert!(!file.is_marked(["", &now], "    return Ok(());"));
        assert!(file.is_marked(["", &now], "    one.step(3);"));
    }

    #[test]
    fn a_block_that_stands_twice_has_no_marks() {
        let two = function("two", 5);
        let was = format!("{two}{}", numbered("a", 0..10));
        let now =
            |between: &str| format!("{}{two}{between}{two}", numbered("a", 0..10));
        let mut file = File::default();
        let lines = Vec::from_iter(0..7);
        file.mark("base", ["", &was], at(NEW, &lines));
        let judged = file.judge(["", &now("between\n")]);
        assert_eq!(judged.marked[NEW].len(), 0, "{judged:?}");
    }

    #[test]
    fn a_block_that_was_there_without_its_marks_gets_none() {
        let (one, two) = ("x 1\nx 2\n", "x 3\n");
        let [a, b] = ["a", "b"].map(|word| numbered(word, 0..9));
        let was = format!("{one}{two}{a}{one}{b}");
        let mut file = File::default();
        file.mark("base", ["", &was], at(NEW, &[0, 1, 2]));
        // Its lines can be new somewhere else too.
        for more in ["", "x 2\nx 1\n\nx 2\nx 1\n"] {
            let now = format!("{a}{one}{two}{b}{more}");
            let judged = file.judge(["", &now]);
            assert_eq!(judged.marked[NEW].len(), 0, "{judged:?}");
        }
    }

    #[test]
    fn a_rebase_and_an_amend_keep_what_they_do_not_touch() {
        let base = numbered("line", 0..60);
        let new = base
            .replace("line 5\n", "ours 5\n")
            .replace("line 40\n", "ours 40\n");
        let mut file = File::default();
        file.mark_all("main", [&base, &new]);
        assert_eq!(file.judge([&base, &new]).reviewed, Reviewed::All);
        // The base has gone on, above and between the two.
        let theirs =
            |of: &str| of.replace("line 1\n", "").replace("line 20\n", "t\nu\n");
        let rebased = [theirs(&base), theirs(&new)];
        let judged = file.judge([&rebased[0], &rebased[1]]);
        assert_eq!(judged.reviewed, Reviewed::All, "{judged:?}");
        // An agent has written one of them again.
        let amended = rebased[1].replace("ours 40", "theirs 40");
        let judged = file.judge([&rebased[0], &amended]);
        assert_eq!(judged.reviewed, Reviewed::Part);
        assert!(!file.is_marked([&rebased[0], &amended], "theirs 40"));
        for kept in ["ours 5", "line 5", "line 40"] {
            assert!(file.is_marked([&rebased[0], &amended], kept), "{kept}");
        }
    }

    #[test]
    fn six_commits_with_marks_between_take_nothing_from_the_review_of_the_branch() {
        let main = numbered("line", 0..80);
        let mut head = main.replace("line 0\n", "ours 0\n");
        let mut file = File::default();
        file.mark_all("main", [&main, &head]);
        for commit in 1..7 {
            let line = format!("line {}\n", commit * 10);
            let now = head.replace(&line, &format!("ours {}\n", commit * 10));
            assert_eq!(file.judge([&main, &now]).reviewed, Reviewed::Part);
            file.mark_all("HEAD", [&head, &now]);
            assert_eq!(file.judge([&head, &now]).reviewed, Reviewed::All);
            assert!(file.is_marked([&main, &now], "line 0"));
            head = now;
        }
        assert_eq!(file.marks.old.len(), 2);
        // The new lines are those of all, and the old ones were marked where they went.
        assert!(file.is_marked([&main, &head], "ours 60"));
        // The old text that a base had before is not needed any more.
        assert_eq!(file.marks.texts().count(), 3);
    }

    #[test]
    fn a_mark_with_another_base_counts_again_where_its_line_is_changed() {
        let main = numbered("line", 0..30);
        let head = main.replace("line 3\n", "committed 3\n");
        let now = head.replace("line 20\n", "written 20\n");
        let mut file = File::default();
        file.mark_all("main", [&main, &now]);
        let judged = file.judge([&head, &now]);
        assert_eq!(judged.reviewed, Reviewed::All);
        assert_eq!(judged.marked[NEW].len(), 1);
        // A mark that is taken off there is off here too, and none of the others.
        assert!(file.take_off([&head, &now], all()));
        assert!(!file.take_off([&head, &now], all()));
        let judged = file.judge([&main, &now]);
        assert_eq!(judged.reviewed, Reviewed::Part);
        for (line, is_marked) in [
            ("line 3", true),
            ("committed 3", true),
            ("line 20", false),
            ("written 20", false),
        ] {
            assert_eq!(file.is_marked([&main, &now], line), is_marked, "{line}");
        }
        file.mark_all("HEAD", [&head, &now]);
        assert_eq!(file.judge([&main, &now]).reviewed, Reviewed::All);
        assert_eq!(file.judge([&main, &main]), Judged::default());
    }

    #[test]
    fn marks_of_the_old_side_go_on_with_their_base() {
        let base = numbered("line", 0..30);
        let new = base.replace("line 3\n", "").replace("line 20\n", "");
        let mut file = File::default();
        file.mark("main", [&base, &new], at(OLD, &[3]));
        let on = |text: &str| format!("above\n{text}");
        let [base, new] = [on(&base), on(&new)];
        file.mark("main", [&base, &new], at(OLD, &[21]));
        let judged = file.judge([&base, &new]);
        assert_eq!(judged.marked[OLD].iter().collect::<Vec<_>>(), [4, 21]);
        assert_eq!(file.marks.old.len(), 1);
    }

    #[test]
    fn a_mark_is_taken_off_in_each_old_text() {
        let main = numbered("line", 0..30);
        let head = main.replace("line 9\n", "ours 9\n");
        let now = head.replace("line 20\n", "").replace("line 25\n", "");
        let mut file = File::default();
        file.mark("main", [&main, &now], at(OLD, &[20, 25]));
        // One more there, so that this one has them too.
        let more = now.replace("line 28\n", "");
        file.mark("HEAD", [&head, &more], at(OLD, &[28]));
        assert_eq!(file.marks.old.len(), 2);
        assert!(file.take_off([&head, &more], at(OLD, &[20])));
        for old in [&main, &head] {
            assert!(!file.is_marked([old, &more], "line 20"));
            assert!(file.is_marked([old, &more], "line 25"));
        }
    }

    #[test]
    fn what_was_seen_with_a_base_does_not_outlive_another_mark() {
        let main = numbered("line", 0..30);
        let head = main.replace("line 3\n", "ours 3\n");
        let now = head.replace("line 20\n", "written 20\n");
        let mut file = File::default();
        file.mark("main", [&main, &now], at(NEW, &[3]));
        file.mark_all("HEAD", [&head, &now]);
        let both = [&main, &now].map(|text| Some(text_id(text.as_bytes())));
        // Its old text has no mark, and is not kept to look at.
        assert_eq!(file.marks.seen(&both), None);
        assert!(file.take_off([&head, &now], all()));
        assert_eq!(file.judge([&main, &now]).reviewed, Reviewed::Part);
    }

    #[test]
    fn the_last_four_bases_are_remembered() {
        let mut file = File::default();
        for n in 0..6 {
            let old = format!("old {n}\n");
            file.mark_all(&format!("base {n}"), [&old, "new\n"]);
        }
        let of = |n: usize| file.judge([&format!("old {n}\n"), "new\n"]).reviewed;
        assert_eq!([0, 1, 2, 3, 4, 5].map(of), {
            let (part, all) = (Reviewed::Part, Reviewed::All);
            [part, part, all, all, all, all]
        });
    }

    #[test]
    fn a_file_without_a_changed_line_is_marked_as_it_is() {
        let picture = |id: &str| {
            Some(ShownText {
                id: id.into(),
                text: None,
            })
        };
        let empty = || shown("");
        for (texts, other) in [
            ([picture("1"), picture("2")], [picture("1"), picture("3")]),
            ([picture("1"), picture("2")], [picture("0"), picture("2")]),
            ([None, picture("2")], [None, picture("3")]),
            ([shown("a\n"), shown("a\n")], [shown("b\n"), shown("b\n")]),
            ([None, empty()], [empty(), None]),
        ] {
            let mut file = File::default();
            let mut shown = file.shown("main", [None, None]);
            shown.texts = texts.clone();
            let mark = |file: &mut File| {
                file.marks.mark(&shown, &all(), file.at, &file.texts)
            };
            let judge = |file: &File, texts| {
                file.marks.judge(texts, &MarkedTexts::new()).reviewed
            };
            let given = mark(&mut file);
            assert!(!given.is_empty());
            assert!(mark(&mut file).is_empty(), "it has its mark");
            assert_eq!(judge(&file, &texts), Reviewed::All);
            assert_eq!(judge(&file, &other), Reviewed::None);
            assert_eq!(file.marks.seen(&ids(&texts)), Some(Reviewed::All));
            assert_eq!(file.marks.seen(&ids(&other)), None);
            let taken = file.marks.take_off(&texts, &all(), 9, &MarkedTexts::new());
            assert!(!taken.is_empty());
            assert!(!file.marks.has_any());
            assert!(!mark(&mut file).is_empty());
            let texts = MarkedTexts::new();
            assert!(file.marks.take_back(&given, 9, &texts));
            assert!(!file.marks.has_any());
            assert!(!file.marks.take_back(&given, 9, &texts));
        }
    }

    #[test]
    fn what_was_marked_at_once_is_taken_back_where_it_still_is() {
        let old = numbered("line", 0..20);
        let new = old
            .replace("line 3\n", "ours 3\n")
            .replace("line 9\n", "ours 9\n")
            .replace("line 15\n", "ours 15\n");
        let mut file = File::default();
        file.mark("main", [&old, &new], at(NEW, &[3]));
        let given = file.mark_all("main", [&old, &new]);
        assert!(file.mark_all("main", [&old, &new]).is_empty());
        // One is written again, one is marked again in another text, and the base goes on.
        let later = new.replace("ours 9\n", "again 9\n").replace("line 1\n", "");
        let base = old.replace("line 1\n", "");
        file.mark_all("main", [&base, &later]);
        let texts = file.texts.clone();
        assert!(file.marks.take_back(&given, 99, &texts));
        for (line, is_marked) in [
            ("ours 3", true),
            ("line 3", false),
            ("again 9", true),
            ("line 9", false),
            ("ours 15", false),
        ] {
            let is = file.is_marked([&base, &later], line);
            assert_eq!(is, is_marked, "{line}");
        }
        assert!(!file.marks.take_back(&given, 99, &texts));
    }
}
