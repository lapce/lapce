//! The marks of all windows of a Lapce, and what a person does to them.

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap, HashSet},
};

use floem::reactive::SignalWith;
use floem_rope::Rope;
use lapce_rpc::source_control::WorkBefore;
use rayon::iter::{IntoParallelIterator, IntoParallelRefIterator, ParallelIterator};

use super::{
    all_kept::{AllKept, WorkKept},
    comment::now,
    kept_folder::{Kept, Texts},
    mark::{
        FileMarks, Given, Lines, MarkedTexts, NEW, OLD, Shown, ShownLines,
        ShownText, joined,
    },
};

pub type AllMarks = AllKept<FileMarks>;

pub type WorkMarks = WorkKept<FileMarks>;

/// What is done to the marks of a file.
#[derive(Clone, Debug)]
pub enum Act {
    Mark(Shown, [Lines; 2]),
    TakeOff(Shown, [Lines; 2]),
    TakeBack(Given),
    /// Lines that have lost their marks get them again.
    PutBack(Shown, [Lines; 2]),
}

impl Act {
    /// The lines that it is about. There are none in a file that is marked as a whole.
    pub fn lines(&self) -> ShownLines {
        match self {
            Self::TakeBack(given) => given.lines.clone(),
            Self::Mark(shown, lines)
            | Self::TakeOff(shown, lines)
            | Self::PutBack(shown, lines) => [OLD, NEW].map(|side| {
                let text = shown.texts[side].clone()?;
                Some((text, lines[side].clone()))
            }),
        }
    }
}

/// Something that a person did to the marks of a file. That is what is written, and not what came
/// of it, as another Lapce can have written other marks.
#[derive(Clone, Debug)]
pub struct MarkChange {
    /// The name that the file has now.
    pub file: String,
    /// The one that its marks go by, if that is another.
    pub was: Option<String>,
    pub act: Act,
    /// In milliseconds since 1970.
    at: i64,
}

impl MarkChange {
    pub fn new(file: String, was: Option<String>, act: Act) -> Self {
        let was = was.filter(|was| *was != file);
        let at = now();
        Self { file, was, act, at }
    }

    fn texts(&self) -> impl Iterator<Item = &ShownText> {
        let shown = match &self.act {
            Act::Mark(shown, _)
            | Act::TakeOff(shown, _)
            | Act::PutBack(shown, _) => Some(&shown.texts),
            Act::TakeBack(_) => None,
        };
        shown.into_iter().flatten().flatten()
    }

    /// The name that its marks go by among `all`.
    fn key(&self, has: impl Fn(&str) -> bool) -> &str {
        let was = self.was.as_deref();
        was.filter(|was| has(was)).unwrap_or(&self.file)
    }

    /// The marks after it, what takes it back if it has marked anything or taken marks off, and
    /// whether it has changed any.
    fn on(
        &self,
        before: Option<&FileMarks>,
        text: &dyn Fn(&str) -> Option<Rope>,
    ) -> (FileMarks, Option<Act>, bool) {
        let new = || FileMarks::new(self.file.clone());
        let mut marks = before.cloned().unwrap_or_else(new);
        marks.path.clone_from(&self.file);
        let texts: MarkedTexts = marks
            .texts()
            .filter_map(|id| Some((id.to_string(), text(id)?)))
            .collect();
        let way_back = match &self.act {
            Act::Mark(shown, lines) => {
                let given = marks.mark(shown, lines, self.at, &texts);
                (!given.is_empty()).then_some(Act::TakeBack(given))
            }
            Act::TakeOff(shown, lines) => {
                let taken = marks.take_off(&shown.texts, lines, self.at, &texts);
                (!taken.is_empty())
                    .then(|| Act::PutBack(shown.clone(), taken.into_lines()))
            }
            Act::TakeBack(given) => {
                let has_changed = marks.take_back(given, self.at, &texts);
                return (marks, None, has_changed);
            }
            Act::PutBack(shown, lines) => {
                let was = marks.clone();
                marks.put_back(shown.clone(), lines.clone(), self.at, &texts);
                let has_changed = marks != was;
                return (marks, None, has_changed);
            }
        };
        let has_changed = way_back.is_some();
        (marks, way_back, has_changed)
    }
}

/// Has `after` take the place of the marks at `key`. Nothing stays there but that it was changed.
fn put(all: &mut BTreeMap<String, FileMarks>, key: &str, after: FileMarks) {
    if key != after.path
        && let Some(before) = all.get_mut(key)
    {
        *before = FileMarks {
            path: key.to_string(),
            changed: after.changed,
            ..Default::default()
        };
    }
    all.insert(after.path.clone(), after);
}

fn by_path(all: Vec<FileMarks>) -> BTreeMap<String, FileMarks> {
    all.into_iter().map(|of| (of.path.clone(), of)).collect()
}

fn has_any(all: &BTreeMap<String, FileMarks>, key: &str) -> bool {
    all.get(key).is_some_and(FileMarks::has_any)
}

/// What a window has beside the marks that it shows.
#[derive(Default)]
pub struct BesideMarks {
    unwritten: Vec<MarkChange>,
    /// Texts that may not be on the disk yet.
    texts: HashMap<String, Rope>,
}

impl Kept for FileMarks {
    const NAME: &'static str = "marks";
    const VERSION: u32 = 1;
    const TEXTS: &'static str = "marked-texts";
    const IS_READ_WITH_TEXTS: bool = false;
    // One for each file that is marked is too many to wait for.
    const HAS_SAFE_TEXTS: bool = false;

    type Beside = BesideMarks;
    type Change = Vec<MarkChange>;

    fn to_write(_: &[Self], beside: &mut BesideMarks) -> Vec<MarkChange> {
        std::mem::take(&mut beside.unwritten)
    }

    fn both(mut before: Vec<MarkChange>, after: Vec<MarkChange>) -> Vec<MarkChange> {
        before.extend(after);
        before
    }

    fn texts_with(changes: &Vec<MarkChange>) -> HashMap<&str, Cow<'_, str>> {
        let texts = changes.iter().flat_map(MarkChange::texts);
        let texts = texts.filter_map(|of| {
            let text = of.text.as_ref()?.to_string();
            Some((of.id.as_str(), Cow::Owned(text)))
        });
        texts.collect()
    }

    fn changed(
        on_disk: Vec<Self>,
        changes: &Vec<MarkChange>,
        text: &(dyn Fn(&str) -> Option<String> + Sync),
    ) -> Vec<Self> {
        let texts = changes.iter().flat_map(MarkChange::texts);
        let texts: HashMap<&str, &Rope> = texts
            .filter_map(|of| Some((of.id.as_str(), of.text.as_ref()?)))
            .collect();
        let text = |id: &str| {
            let known = texts.get(id).map(|text| (*text).clone());
            known.or_else(|| text(id).map(Rope::from))
        };
        let mut all = by_path(on_disk);
        // Each file is changed once in a run, so that all of a run can be worked out at once.
        let mut rest = changes.as_slice();
        while !rest.is_empty() {
            let mut names = HashSet::new();
            let run = rest.iter().take_while(|change| {
                let was = change.was.as_deref();
                names.insert(change.file.as_str())
                    && was.is_none_or(|was| names.insert(was))
            });
            let run = run.count();
            let (now, later) = rest.split_at(run.max(1));
            rest = later;
            let after: Vec<_> = now
                .par_iter()
                .filter_map(|change| {
                    let key = change.key(|key| has_any(&all, key));
                    let (after, _, has_changed) = change.on(all.get(key), &text);
                    has_changed.then_some((key, after))
                })
                .collect();
            for (key, after) in after {
                put(&mut all, key, after);
            }
        }
        all.into_values().collect()
    }

    fn taken_in(
        ours: Vec<Self>,
        on_disk: Vec<Self>,
        has_changed: bool,
        beside: &mut BesideMarks,
        _: Texts,
    ) -> Vec<Self> {
        // An answer to the later change is still to come, and has this one.
        if has_changed {
            return ours;
        }
        beside.texts.clear();
        on_disk
    }

    fn joined(all: Vec<Self>, others: &[Self]) -> Vec<Self> {
        joined(all, others)
    }

    fn texts(&self) -> impl Iterator<Item = &str> {
        self.texts()
    }

    fn was_there(&self, _: &WorkBefore) -> bool {
        // They hold only where the lines are the same, so it does no harm.
        true
    }

    fn is_gone(&self) -> bool {
        !self.has_any()
    }

    fn goes_along(&mut self) -> bool {
        false
    }

    fn give_numbers(_: &mut [Self], _: Option<u32>) -> Option<u32> {
        None
    }
}

/// What takes back an act, by the names of the files in which it has changed a mark.
pub type WayBack = Vec<(String, Act)>;

pub fn changes_back(way_back: WayBack) -> Vec<MarkChange> {
    let changes = way_back.into_iter();
    changes
        .map(|(name, act)| MarkChange::new(name, None, act))
        .collect()
}

/// A change with what takes it back, the name that the marks go by, and those before and after. None
/// after it if it changes none.
type Found = (
    MarkChange,
    Option<Act>,
    String,
    Option<FileMarks>,
    Option<FileMarks>,
);

/// Hears what takes it back, and whether any mark is another now.
type Done = Box<dyn FnOnce(WayBack, bool)>;

impl WorkMarks {
    /// Does all of `changes` for all windows, and on the disk within a second. `done` hears of it
    /// once the windows show it. Before the marks are read there is nothing to do it to.
    pub fn act(
        &self,
        changes: Vec<MarkChange>,
        done: impl FnOnce(WayBack) + 'static,
    ) {
        self.act_and_tell(changes, Box::new(|way_back, _| done(way_back)));
    }

    /// As [`Self::act`]. `done` hears whether there was anything to take back.
    pub fn take_back(
        &self,
        changes: Vec<MarkChange>,
        done: impl FnOnce(bool) + 'static,
    ) {
        self.act_and_tell(changes, Box::new(|_, has_changed| done(has_changed)));
    }

    fn act_and_tell(&self, changes: Vec<MarkChange>, done: Done) {
        if self.all().with_untracked(Option::is_none) {
            return done(Vec::new(), false);
        }
        {
            let beside = &mut self.beside.borrow_mut();
            let texts = changes.iter().flat_map(MarkChange::texts);
            let texts = texts
                .filter_map(|of| Some((of.id.clone(), of.text.as_ref()?.clone())));
            beside.texts.extend(texts);
            beside.unwritten.extend(changes.iter().cloned());
        }
        self.has_changed();
        let changes = changes.into_iter().map(|of| (of, None));
        self.show(changes.collect(), (Vec::new(), false), done);
    }

    /// Works out what comes of `changes`, each with what was found to take it back before.
    fn show(
        &self,
        changes: Vec<(MarkChange, Option<Act>)>,
        (mut shown, mut has_changed): (WayBack, bool),
        done: Done,
    ) {
        let all = self.all().with_untracked(|all| {
            by_path(all.as_ref().map_or_else(Vec::new, Clone::clone))
        });
        let with_before = changes.into_iter().map(|(change, way_back)| {
            let key = change.key(|key| has_any(&all, key)).to_string();
            let before = all.get(&key).cloned();
            (change, way_back, key, before)
        });
        let with_before: Vec<_> = with_before.collect();
        let text = self.text();
        let work = self.clone();
        let send = self.scope().create_sender(move |found: Vec<Found>| {
            let mut all = work.all().with_untracked(|all| {
                by_path(all.as_ref().map_or_else(Vec::new, Clone::clone))
            });
            let mut again = Vec::new();
            for (change, way_back, key, before, after) in found {
                // The disk can be the one that has it by the second time.
                has_changed |= after.is_some();
                let is_there = after.as_ref() == all.get(&change.file);
                if !is_there && before.as_ref() != all.get(&key) {
                    again.push((change, way_back));
                    continue;
                }
                if let Some(after) = after.filter(|_| !is_there) {
                    put(&mut all, &key, after);
                }
                shown.extend(way_back.map(|act| (change.file, act)));
            }
            work.all().patch(Some(all.into_values().collect()));
            match again.is_empty() {
                true => done(shown, has_changed),
                false => work.show(again, (shown, has_changed), done),
            }
        });
        rayon::spawn(move || {
            let found = with_before.into_par_iter();
            let found = found.map(|(change, way_back, key, before)| {
                let (after, now, has_changed) = change.on(before.as_ref(), &text);
                // The disk can have told of it already, and then it changes nothing any more.
                let way_back = now.or(way_back);
                (change, way_back, key, before, has_changed.then_some(after))
            });
            send(found.collect());
        });
    }

    /// Reads the texts that marks were made on, on any thread.
    pub(super) fn text(
        &self,
    ) -> impl Fn(&str) -> Option<Rope> + Send + Sync + use<> {
        let texts = self.beside.borrow().texts.clone();
        let (folder, work) = (self.folder().clone(), self.work().clone());
        move |id| {
            let known = texts.get(id).cloned();
            known.or_else(|| folder.text(&work, id).map(Rope::from))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        cell::{Cell, RefCell},
        fs,
        path::Path,
        rc::Rc,
        thread,
        time::Instant,
    };

    use floem::{
        headless::{HeadlessHarness, TestRoot},
        reactive::SignalUpdate,
        views::Empty,
    };
    use lapce_rpc::source_control::{PieceOfWork, WorkName};

    use super::*;
    use crate::review::{
        kept_folder::KeptFolder,
        mark::{Reviewed, ids},
    };

    fn folder_in(folder: &Path) -> KeptFolder<FileMarks> {
        KeptFolder::new(folder, "Local", Path::new("/r/.git"))
    }

    fn branch(name: &str) -> WorkName {
        WorkName::Branch(format!("refs/heads/{name}"))
    }

    fn shown(texts: [&str; 2]) -> Shown {
        Shown {
            base: "main".into(),
            base_path: Some("a.txt".into()),
            texts: texts.map(|text| Some(ShownText::from(Rope::from(text)))),
        }
    }

    fn mark(file: &str, texts: [&str; 2], lines: [Lines; 2]) -> MarkChange {
        MarkChange::new(file.into(), None, Act::Mark(shown(texts), lines))
    }

    fn all() -> [Lines; 2] {
        [Lines::all(), Lines::all()]
    }

    fn new_lines(lines: std::ops::Range<usize>) -> [Lines; 2] {
        [Lines::default(), lines.into()]
    }

    fn numbered(word: &str, lines: usize) -> String {
        (0..lines).map(|n| format!("{word} {n}\n")).collect()
    }

    /// How many new lines of a file are marked, by what the disk has.
    fn marked(
        folder: &KeptFolder<FileMarks>,
        work: &WorkName,
        file: &str,
        texts: [&str; 2],
    ) -> usize {
        let all = folder.open(work, &[]).unwrap().0;
        let Some(marks) = all.iter().find(|of| of.path == file) else {
            return 0;
        };
        let text = |id: &str| folder.text(work, id).map(Rope::from);
        let known = marks.texts().map(|id| Some((id.to_string(), text(id)?)));
        let known = known.flatten().collect();
        marks.judge(&shown(texts).texts, &known).marked[NEW].len()
    }

    #[test]
    fn marks_that_are_put_back_leave_those_of_a_newer_text() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let work = branch("work");
        let texts = ["", &*numbered("a", 40)];
        let newer = numbered("a", 40).replace("a 5\n", "b 5\n");
        let newer = ["", &*newer];
        let join = |change| folder.join(&work, &vec![change]).unwrap();
        join(mark("a.txt", newer, new_lines(5..6)));
        let act = Act::PutBack(shown(texts), new_lines(0..10));
        join(MarkChange::new("a.txt".into(), None, act));
        assert_eq!(marked(&folder, &work, "a.txt", newer), 10);
    }

    #[test]
    fn only_marks_that_were_there_come_back_after_a_take_off() {
        let texts = ["", &*numbered("a", 9)];
        let new = |of: &FileMarks| {
            let known = [(shown(texts).texts[NEW].clone().unwrap().id, texts[1])];
            let known = known.map(|(id, text)| (id, Rope::from(text)));
            of.judge(&shown(texts).texts, &known.into()).marked[NEW].clone()
        };
        let text = |_: &str| Some(Rope::from(texts[1]));
        let (marked, ..) = mark("a.txt", texts, new_lines(2..5)).on(None, &text);
        let off = Act::TakeOff(shown(texts), all());
        let off = MarkChange::new("a.txt".into(), None, off);
        let (none, back, has_changed) = off.on(Some(&marked), &text);
        assert!(has_changed);
        assert_eq!(new(&none), Lines::default());
        let back = MarkChange::new("a.txt".into(), None, back.unwrap());
        let (again, _, has_changed) = back.on(Some(&none), &text);
        assert!(has_changed);
        assert_eq!(new(&again), Lines::from(2..5));
        // Nothing was there to be taken off.
        let (_, back, has_changed) = off.on(Some(&none), &text);
        assert!(back.is_none() && !has_changed);
    }

    /// As when the disk has told of it before it is shown.
    #[test]
    fn a_mark_that_is_there_already_has_nothing_to_take_back() {
        let texts = ["", &*numbered("a", 9)];
        let text = |_: &str| Some(Rope::from(texts[1]));
        let change = mark("a.txt", texts, new_lines(2..5));
        let (marked, back, has_changed) = change.on(None, &text);
        assert!(back.is_some() && has_changed);
        let (_, back, has_changed) = change.on(Some(&marked), &text);
        assert!(back.is_none() && !has_changed);
    }

    /// The disk tells of the marks, with those of another Lapce, before it is worked out what comes of
    /// the act.
    #[test]
    fn a_mark_that_the_disk_tells_of_first_is_still_taken_back() {
        let mut harness = HeadlessHarness::new(TestRoot::new(), Empty::new());
        let disk = tempfile::tempdir().unwrap();
        let work = PieceOfWork {
            repository: "/r/.git".into(),
            real_root: "/r".into(),
            root: "/r".into(),
            name: branch("a"),
            before: Vec::new(),
        };
        let all = AllMarks::new(disk.path().join("kept"));
        let work = all.open("Local".into(), &work, 0);
        let begun = Instant::now();
        while work.all().with_untracked(Option::is_none) {
            assert!(begun.elapsed().as_secs() < 20, "the marks are not read");
            harness.settle().unwrap();
        }
        let texts = ["", &*numbered("a", 9)];
        let text = |_: &str| Some(Rope::from(texts[1]));
        let (ours, theirs) = (
            mark("a.txt", texts, new_lines(2..5)),
            mark("a.txt", texts, new_lines(6..7)),
        );
        let marked = |work: &WorkMarks| {
            work.all().with_untracked(|all| {
                let known = all.as_ref()?.first()?.texts();
                let known = known.map(|id| (id.to_string(), text(id).unwrap()));
                let judged = all.as_ref()?.first()?;
                Some(judged.judge(&shown(texts).texts, &known.collect()))
                    .map(|judged| judged.marked[NEW].len())
            })
        };
        let way_back = Rc::new(RefCell::new(None));
        work.act(vec![ours.clone()], {
            let way_back = way_back.clone();
            move |found| {
                way_back.replace(Some(found));
            }
        });
        let on_disk = ours.on(None, &text).0;
        let on_disk = theirs.on(Some(&on_disk), &text).0;
        work.all().set(Some(vec![on_disk]));
        let begun = Instant::now();
        while way_back.borrow().is_none() {
            assert!(begun.elapsed().as_secs() < 20, "nothing comes of it");
            harness.settle().unwrap();
        }
        assert_eq!(marked(&work), Some(4));
        let found = way_back.take().unwrap();
        assert_eq!(found.len(), 1, "there is no way back");
        let changes = found
            .into_iter()
            .map(|(file, act)| MarkChange::new(file, None, act));
        let is_done = Rc::new(Cell::new(false));
        work.take_back(changes.collect(), {
            let is_done = is_done.clone();
            move |_| is_done.set(true)
        });
        while !is_done.get() {
            assert!(begun.elapsed().as_secs() < 20, "it is not taken back");
            harness.settle().unwrap();
        }
        assert_eq!(marked(&work), Some(1), "those of the other stay");
    }

    #[test]
    fn two_lapces_that_mark_one_file_lose_nothing() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let work = branch("work");
        let texts = ["", &*numbered("a", 40)];
        folder
            .join(&work, &vec![mark("a.txt", texts, new_lines(0..10))])
            .unwrap();
        // The other one has never heard of these.
        folder
            .join(&work, &vec![mark("a.txt", texts, new_lines(20..21))])
            .unwrap();
        assert_eq!(marked(&folder, &work, "a.txt", texts), 11);
        // One of them has an older text.
        let later = numbered("a", 40).replace("a 5\n", "b 5\n");
        let later = ["", &*later];
        folder
            .join(&work, &vec![mark("a.txt", later, new_lines(5..6))])
            .unwrap();
        folder
            .join(&work, &vec![mark("a.txt", texts, new_lines(30..31))])
            .unwrap();
        assert_eq!(marked(&folder, &work, "a.txt", later), 11);
        thread::scope(|scope| {
            for n in 0..8 {
                let (folder, work, texts) = (&folder, &work, &texts);
                scope.spawn(move || {
                    for m in 0..5 {
                        let line = n * 5 + m;
                        let lines = new_lines(line..line + 1);
                        let change = vec![mark("b.txt", *texts, lines)];
                        folder.join(work, &change).unwrap();
                    }
                });
            }
        });
        assert_eq!(marked(&folder, &work, "b.txt", texts), 40);
    }

    #[test]
    fn what_was_marked_by_turns_is_written_at_once() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let work = branch("work");
        let texts = ["", &*numbered("a", 9)];
        let off = Act::TakeOff(shown(texts), new_lines(2..4));
        let changes = vec![
            mark("a.txt", texts, all()),
            mark("b.txt", texts, all()),
            MarkChange::new("a.txt".into(), None, off),
            // It is renamed, and one more is marked again.
            MarkChange::new(
                "c.txt".into(),
                Some("a.txt".into()),
                Act::Mark(shown(texts), new_lines(3..4)),
            ),
        ];
        folder.join(&work, &changes).unwrap();
        let of = |file: &str| marked(&folder, &work, file, texts);
        assert_eq!([of("a.txt"), of("b.txt"), of("c.txt")], [0, 9, 8]);
    }

    /// An agent has written between two marks that go to the disk together.
    #[test]
    fn what_was_marked_in_two_texts_is_written_at_once() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let work = branch("work");
        let text = numbered("a", 9);
        let later = format!("above\n{text}");
        let changes = vec![
            mark("a.txt", ["", &*text], new_lines(0..3)),
            mark("a.txt", ["", &*later], new_lines(8..9)),
        ];
        folder.join(&work, &changes).unwrap();
        assert_eq!(marked(&folder, &work, "a.txt", ["", &*later]), 4);
    }

    #[test]
    fn an_older_and_a_newer_lapce_mark_side_by_side() {
        let disk = tempfile::tempdir().unwrap();
        let work = branch("work");
        let old = folder_in(disk.path());
        let new = folder_in(disk.path()).of_version(FileMarks::VERSION + 1);
        let texts = ["", &*numbered("a", 9)];
        let others = ["", &*numbered("b", 9)];
        old.join(&work, &vec![mark("a.txt", texts, new_lines(0..2))])
            .unwrap();
        new.join(&work, &vec![mark("b.txt", others, new_lines(0..3))])
            .unwrap();
        assert_eq!(marked(&new, &work, "a.txt", texts), 2);
        old.join(&work, &vec![mark("a.txt", texts, new_lines(4..5))])
            .unwrap();
        assert_eq!(marked(&old, &work, "b.txt", others), 0);
        // Neither takes away a text of the other.
        assert_eq!(marked(&new, &work, "a.txt", texts), 3);
        assert_eq!(marked(&new, &work, "b.txt", others), 3);
        // The older one does not learn that they are off, and does not bring them back.
        let off = Act::TakeOff(shown(texts), all());
        new.join(&work, &vec![MarkChange::new("a.txt".into(), None, off)])
            .unwrap();
        assert_eq!(marked(&new, &work, "a.txt", texts), 0);
    }

    #[test]
    fn each_new_branch_gets_all_marks_of_the_one_it_came_from() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let [main, first, second] = ["main", "first", "second"].map(branch);
        let texts = ["", &*numbered("a", 9)];
        folder
            .join(&main, &vec![mark("a.txt", texts, all())])
            .unwrap();
        let before = WorkBefore {
            name: main.clone(),
            // They were made later than it went on.
            until: 0,
            is_of_base: true,
        };
        for work in [first, second] {
            folder.open(&work, std::slice::from_ref(&before)).unwrap();
            assert_eq!(marked(&folder, &work, "a.txt", texts), 9);
        }
    }

    #[test]
    fn a_text_that_was_lost_with_the_power_has_no_marks() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let work = branch("work");
        let texts = ["", &*numbered("a", 9)];
        let change = vec![mark("a.txt", texts, all())];
        folder.join(&work, &change).unwrap();
        let now = ["", &*format!("{}more\n", texts[1])];
        assert_eq!(marked(&folder, &work, "a.txt", now), 9);
        let text = fs::read_dir(folder.texts_folder(&work)).unwrap().next();
        let text = text.unwrap().unwrap().path();
        let length = fs::metadata(&text).unwrap().len() as usize;
        for lost in [Vec::new(), vec![0; length]] {
            fs::write(&text, lost).unwrap();
            let id = text.file_name().unwrap().to_str().unwrap();
            assert_eq!(folder.text(&work, id), None);
            assert_eq!(marked(&folder, &work, "a.txt", now), 0);
            // Then it is written again.
            folder.join(&work, &change).unwrap();
            assert_eq!(marked(&folder, &work, "a.txt", now), 9);
        }
    }

    fn many(files: usize) -> Vec<[String; 2]> {
        let text = |n: usize, word: &str| {
            let line = |line: usize| match line % 10 {
                0 => format!("    {word} {n} {line} is one that has changed;\n"),
                _ => format!("    line {n} {line} stays as it was before;\n"),
            };
            (0..500).map(line).collect()
        };
        (0..files)
            .map(|n| ["old", "new"].map(|of| text(n, of)))
            .collect()
    }

    /// A start knows them without a text: there is none any more.
    #[test]
    fn many_files_that_are_marked_need_no_text_at_a_start() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let work = branch("work");
        let files = many(320);
        let texts = |n: usize| files[n].each_ref().map(String::as_str);
        let changes = (0..files.len())
            .map(|n| mark(&n.to_string(), texts(n), all()))
            .collect();
        folder.join(&work, &changes).unwrap();
        fs::remove_dir_all(folder.texts_folder(&work)).unwrap();
        let (marks, read) = folder.open(&work, &[]).unwrap();
        assert_eq!((marks.len(), read.len()), (320, 0));
        for of in marks {
            let texts = shown(texts(of.path.parse().unwrap())).texts;
            assert_eq!(of.seen(&ids(&texts)), Some(Reviewed::All));
        }
    }

    /// Prints them for a person who asks.
    #[test]
    #[ignore = "it measures alone"]
    fn times_of_320_files() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let work = branch("work");
        let files = many(320);
        let time = |what: &str, begun: Instant| {
            println!("{what}: {:?}", begun.elapsed());
        };
        let change = |texts: &dyn Fn(usize) -> [String; 2]| -> Vec<_> {
            let of = |n: usize| {
                let texts = texts(n);
                mark(&n.to_string(), texts.each_ref().map(String::as_str), all())
            };
            (0..files.len()).map(of).collect()
        };
        let changes = change(&|n| files[n].clone());
        let begun = Instant::now();
        let on = |change: &MarkChange| change.on(None, &|_| None).0;
        let shown: Vec<_> = changes.par_iter().map(on).collect();
        time("worked out to be shown", begun);
        assert_eq!(shown.len(), 320);
        let begun = Instant::now();
        folder.join(&work, &changes).unwrap();
        time("all marked, on the disk", begun);
        let begun = Instant::now();
        let one = vec![changes[0].clone()];
        folder.join(&work, &one).unwrap();
        time("one more mark, on the disk", begun);
        let begun = Instant::now();
        let marks = folder.open(&work, &[]).unwrap().0;
        time("a start", begun);
        // The base has gone on, and with it both texts of each file.
        let rebased =
            |n: usize| files[n].each_ref().map(|text| format!("above {n}\n{text}"));
        let begun = Instant::now();
        let judged = marks.par_iter().filter(|of| {
            let texts = rebased(of.path.parse().unwrap());
            let texts = self::shown(texts.each_ref().map(String::as_str)).texts;
            let known = of.texts();
            let known = known
                .map(|id| (id.to_string(), folder.text(&work, id).unwrap().into()));
            of.judge(&texts, &known.collect()).reviewed == Reviewed::All
        });
        assert_eq!(judged.count(), 320);
        time("judged after a rebase", begun);
        let begun = Instant::now();
        folder.join(&work, &change(&rebased)).unwrap();
        time("all looked at again after it, on the disk", begun);
    }
}
