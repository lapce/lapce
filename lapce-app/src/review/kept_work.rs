//! What a person has looked at and what they have reviewed, of each piece of work of a repository.

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet, hash_map::Entry},
    path::{Path, PathBuf},
};

use floem::reactive::SignalWith;
use floem_store::Store;
use lapce_rpc::source_control::{
    FileDiff, PieceOfWork, ReadAt, TextIds, WorkBefore, WorkContent, WorkFile,
    WorkFiles, WorkId, WorkName, text_id,
};
use serde::{Deserialize, Serialize};

use super::{
    all_kept::{AllKept, WorkKept},
    all_marks::{WayBack, WorkMarks},
    comment::now,
    kept_folder::{Kept, Texts},
    mark::NEW,
    name_in, old_path,
};

pub type AllKeptWork = AllKept<KeptWork>;

/// That of all work of a repository, in one file.
pub type KeptOfRepository = WorkKept<KeptWork>;

const DAY: i64 = 24 * 60 * 60 * 1000;

/// How long what is kept of work that is gone stays.
const STAYS: i64 = 90 * DAY;

/// How old the note that a piece of work is there gets, as each is a write.
const THERE_FOR: i64 = 7 * DAY;

/// What a piece of work has, by which it is told from what it had.
#[derive(
    Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct Content {
    /// The same as long as the changed lines are, whatever they are compared with.
    pub lines: String,
    /// The same as long as nobody has written anything.
    pub state: String,
}

impl From<&WorkContent> for Content {
    fn from(content: &WorkContent) -> Self {
        Self {
            lines: content.lines.clone(),
            state: content.state.clone(),
        }
    }
}

/// The pull request of a piece of work as somebody looked at it.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize,
)]
pub enum PullRequestThen {
    /// GitHub had not told yet. The first that it tells of was there.
    #[default]
    NotTold,
    None,
    One(String),
}

/// Compared by `at` first, as the later one of two Lapces wins.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Looked {
    /// In milliseconds since 1970.
    pub at: i64,
    /// None till it is told for the first time, which counts as looked at.
    pub content: Option<Content>,
    /// When the reading of it began, by the clock that [`ReadAt`] has. 0 if that is not known.
    #[serde(default)]
    pub read_at: i64,
    pub pull_request: PullRequestThen,
}

impl Looked {
    /// Whether what was read at `read` is of before, and so tells nothing new. `now` is by the same
    /// clock, which can have been set back since.
    pub fn is_after(&self, read: ReadAt, now: i64) -> bool {
        read.ended < self.read_at && self.read_at <= now
    }
}

/// What somebody sees of a piece of work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub id: WorkId,
    /// None where it is not told now, and then what was seen last stays.
    pub content: Option<Content>,
    /// When the reading of it began.
    pub read_at: i64,
    /// As `content`, where it is [`PullRequestThen::NotTold`].
    pub pull_request: PullRequestThen,
}

/// Compared as [`Looked`] is.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Reviewed {
    /// In milliseconds since 1970.
    pub at: i64,
    /// Whether a Review has its marks. It is before the rest, so that it wins over the same one
    /// without them.
    pub is_marked: bool,
    /// None where it was taken off.
    pub content: Option<Content>,
    /// The id of the text that has [`FilesThen`], till a Review marks them.
    pub files: Option<String>,
    /// The texts of these that git does not have.
    pub texts: Vec<String>,
}

/// The changed files of a piece of work as they were reviewed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesThen {
    /// The commit that has the old texts.
    pub commit: Option<String>,
    /// The one that has the new texts, but for those that are not committed.
    pub head: Option<String>,
    pub files: Vec<ReviewedFile>,
}

impl FilesThen {
    /// The files that can have no mark, as they cannot be read or have a name that is no text.
    pub fn left_out(work: &WorkFiles) -> Vec<PathBuf> {
        let is_out = |file: &&WorkFile| {
            file.texts.is_none() || names_of(&work.root, &file.diff).is_none()
        };
        let files = work.files.iter().filter(is_out);
        files.map(|file| file.diff.path().clone()).collect()
    }

    /// With the texts that are not committed, but without what is [`Self::left_out`].
    pub fn from_work(work: WorkFiles) -> (Self, HashMap<String, String>) {
        let mut not_committed = HashMap::new();
        let files = work.files.into_iter().filter_map(|file| {
            let texts = file.texts?;
            let (path, base_path) = names_of(&work.root, &file.diff)?;
            let uncommitted = file.not_committed.and_then(|text| {
                let id = texts[NEW].clone()?;
                not_committed.insert(id.clone(), text);
                Some(id)
            });
            Some(ReviewedFile {
                path,
                base_path,
                texts,
                uncommitted,
            })
        });
        let then = Self {
            files: files.collect(),
            commit: work.commit,
            head: work.head,
        };
        (then, not_committed)
    }
}

/// The name of a file, and the one that it has in the base if that is another.
fn names_of(root: &Path, diff: &FileDiff) -> Option<(String, Option<String>)> {
    let path = name_in(root, diff.path())?;
    let base_path = match old_path(diff) {
        old if old == diff.path() => None,
        old => Some(name_in(root, old)?),
    };
    Some((path, base_path))
}

/// A changed file as it was reviewed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewedFile {
    /// From the root of the repository, with slashes.
    pub path: String,
    /// The one that it has in the base, if that is another.
    pub base_path: Option<String>,
    pub texts: TextIds,
    /// The id of its new text where that is not committed.
    pub uncommitted: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KeptId {
    /// Of the repository itself, which is there once Lapce knows it.
    Repository,
    /// A worktree that is on no branch by its folder, as its commit moves.
    Work(WorkId),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Store)]
pub struct KeptWork {
    #[store(key, rename = key)]
    pub id: KeptId,
    /// When it was seen in the repository last, in milliseconds since 1970.
    pub there: i64,
    pub looked: Option<Looked>,
    pub reviewed: Option<Reviewed>,
}

/// What a row says of the lines that are there now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dot {
    None,
    Shown,
    /// There is none, and what is there now is to be kept as looked at.
    TakenOver,
}

impl KeptWork {
    fn new(id: KeptId, there: i64) -> Self {
        Self {
            id,
            there,
            looked: None,
            reviewed: None,
        }
    }

    /// The later of each, whichever Lapce it is of.
    fn join(&mut self, other: Self) {
        self.there = self.there.max(other.there);
        self.looked = self.looked.take().max(other.looked);
        self.reviewed = self.reviewed.take().max(other.reviewed);
    }

    fn look(&mut self, seen: Seen) {
        let then = self.looked.as_ref();
        let (content, read_at) = match (seen.content, then) {
            (Some(content), _) => (Some(content), seen.read_at),
            (None, Some(then)) => (then.content.clone(), then.read_at),
            (None, None) => (None, 0),
        };
        let pull_request = match (seen.pull_request, then) {
            (PullRequestThen::NotTold, Some(then)) => then.pull_request.clone(),
            (now, _) => now,
        };
        if then.is_some_and(|then| {
            (&then.content, &then.pull_request) == (&content, &pull_request)
                && read_at <= then.read_at
        }) {
            return;
        }
        self.looked = Some(Looked {
            at: after(then.map(|then| then.at)),
            content,
            read_at,
            pull_request,
        });
    }

    /// Of work that is not kept yet it is [`Dot::Shown`] once it has a content.
    pub fn dot(
        looked: Option<&Looked>,
        content: Option<&Content>,
        pull_request: &PullRequestThen,
    ) -> Dot {
        let Some(looked) = looked else {
            return match content {
                Some(_) => Dot::Shown,
                None => Dot::None,
            };
        };
        let is_first_content = looked.content.is_none() && content.is_some();
        let (has_other_lines, has_other_state) = match (&looked.content, content) {
            (Some(then), Some(now)) => {
                (then.lines != now.lines, then.state != now.state)
            }
            _ => (false, false),
        };
        let has_come = match (&looked.pull_request, pull_request) {
            (PullRequestThen::NotTold, _) => false,
            (then, PullRequestThen::One(_)) => then != pull_request,
            _ => false,
        };
        // With the same state only what it is compared with is another.
        if has_come || has_other_lines && has_other_state {
            return Dot::Shown;
        }
        let is_first_told = looked.pull_request == PullRequestThen::NotTold
            && *pull_request != PullRequestThen::NotTold;
        match is_first_content || is_first_told || has_other_lines || has_other_state
        {
            true => Dot::TakenOver,
            false => Dot::None,
        }
    }

    pub fn find<'a>(all: &'a [Self], id: &WorkId) -> Option<&'a Self> {
        let is_it = |one: &&Self| matches!(&one.id, KeptId::Work(of) if of == id);
        all.iter().find(is_it)
    }

    /// Whether these are the lines that were reviewed.
    pub fn is_reviewed(
        reviewed: Option<&Reviewed>,
        content: Option<&Content>,
    ) -> bool {
        let then = reviewed.and_then(|reviewed| reviewed.content.as_ref());
        then.zip(content)
            .is_some_and(|(then, now)| then.lines == now.lines)
    }
}

fn joined(all: Vec<KeptWork>, others: Vec<KeptWork>) -> Vec<KeptWork> {
    let mut joined: Vec<KeptWork> = Vec::with_capacity(all.len());
    let mut places = HashMap::new();
    for one in all.into_iter().chain(others) {
        match places.entry(one.id.clone()) {
            Entry::Occupied(at) => {
                let at: &usize = at.get();
                joined[*at].join(one);
            }
            Entry::Vacant(at) => {
                at.insert(joined.len());
                joined.push(one);
            }
        }
    }
    joined
}

/// What a window has beside them.
#[derive(Default)]
pub struct BesideWork {
    unwritten: HashSet<KeptId>,
    /// The texts that this Lapce has brought. An undo can need one that the disk has no more.
    texts: Texts,
    /// What takes back the marks that were made of what was kept, by when that was.
    made: HashMap<(WorkId, i64), Vec<(WorkMarks, WayBack)>>,
    /// Since when that is kept which came back as something after it was taken back.
    renewed: HashMap<(WorkId, i64), i64>,
    /// What was taken back. A Review can still make marks of it.
    taken_back: HashSet<(WorkId, i64)>,
    /// What a person did last to the marks or the box, by its number.
    acts: HashMap<WorkId, u64>,
    /// How a person has looked last, by its number.
    looks: HashMap<WorkId, u64>,
    number: u64,
}

impl BesideWork {
    fn next_number(&mut self) -> u64 {
        self.number += 1;
        self.number
    }
}

/// Those that were changed, and the texts of these.
pub struct WorkChange {
    changed: Vec<KeptWork>,
    texts: Texts,
}

impl Kept for KeptWork {
    const NAME: &'static str = "work";
    const VERSION: u32 = 1;
    const TEXTS: &'static str = "reviewed-texts";
    const IS_READ_WITH_TEXTS: bool = false;
    // One that is lost gives no mark.
    const HAS_SAFE_TEXTS: bool = false;

    type Beside = BesideWork;
    type Change = WorkChange;

    fn to_write(all: &[Self], beside: &mut BesideWork) -> WorkChange {
        let unwritten = std::mem::take(&mut beside.unwritten);
        let changed = all.iter().filter(|one| unwritten.contains(&one.id));
        let changed: Vec<_> = changed.cloned().collect();
        let texts = changed.iter().flat_map(Kept::texts);
        let texts = texts
            .filter_map(|id| Some((id.to_string(), beside.texts.get(id)?.clone())))
            .collect();
        WorkChange { changed, texts }
    }

    fn both(before: WorkChange, after: WorkChange) -> WorkChange {
        let mut texts = before.texts;
        texts.extend(after.texts);
        WorkChange {
            changed: joined(before.changed, after.changed),
            texts,
        }
    }

    fn texts_with(change: &WorkChange) -> HashMap<&str, Cow<'_, str>> {
        let texts = change.texts.iter();
        texts
            .map(|(id, text)| (id.as_str(), Cow::Borrowed(&**text)))
            .collect()
    }

    fn changed(
        on_disk: Vec<Self>,
        change: &WorkChange,
        _: &(dyn Fn(&str) -> Option<String> + Sync),
    ) -> Vec<Self> {
        let mut all = joined(on_disk, change.changed.clone());
        let since = now() - STAYS;
        all.retain(|one| one.id == KeptId::Repository || one.there >= since);
        all
    }

    fn taken_in(
        ours: Vec<Self>,
        on_disk: Vec<Self>,
        _: bool,
        _: &mut BesideWork,
        _: Texts,
    ) -> Vec<Self> {
        joined(ours, on_disk)
    }

    fn joined(all: Vec<Self>, others: &[Self]) -> Vec<Self> {
        joined(all, others.to_vec())
    }

    fn texts(&self) -> impl Iterator<Item = &str> {
        let reviewed = self.reviewed.iter();
        reviewed.flat_map(|of| {
            let files = of.files.iter();
            files.chain(&of.texts).map(String::as_str)
        })
    }

    // The repository has no other name to go on from. Its work goes on in `carry`.
    fn was_there(&self, _: &WorkBefore) -> bool {
        false
    }

    fn is_gone(&self) -> bool {
        false
    }

    fn goes_along(&mut self) -> bool {
        false
    }

    fn give_numbers(_: &mut [Self], _: Option<u32>) -> Option<u32> {
        None
    }
}

impl AllKeptWork {
    /// That of the repository with this common folder on `machine`.
    pub fn open_repository(
        &self,
        machine: String,
        repository: PathBuf,
    ) -> KeptOfRepository {
        let all_work = PieceOfWork {
            real_root: PathBuf::new(),
            root: PathBuf::new(),
            repository,
            // No branch has an empty name.
            name: WorkName::Branch(String::new()),
            before: Vec::new(),
        };
        self.open(machine, &all_work, now() / 1000)
    }
}

/// Later than `then` too where the clock was set back.
fn after(then: Option<i64>) -> i64 {
    then.map_or(i64::MIN, |then| then + 1).max(now())
}

/// What was kept of a piece of work before somebody changed that.
#[derive(Clone, Debug)]
pub struct KeptBefore {
    id: WorkId,
    reviewed: Option<Reviewed>,
    texts: Texts,
    /// Since when that is kept as reviewed which was put in its place, if that was.
    changed_at: Option<i64>,
    looked: Option<Looked>,
    /// The number of the last act then, and that of the last look.
    act: u64,
    look: u64,
}

impl KeptOfRepository {
    fn with_one<R>(
        &self,
        id: &WorkId,
        read: impl FnOnce(Option<&KeptWork>) -> R,
    ) -> R {
        self.all().with_untracked(|all| {
            read(KeptWork::find(all.as_deref().unwrap_or_default(), id))
        })
    }

    /// All by the ids of the work. Nothing is read before they are.
    pub fn with_all<R: Default>(
        &self,
        read: impl FnOnce(&HashMap<&WorkId, &KeptWork>) -> R,
    ) -> R {
        self.all().with_untracked(|all| {
            let Some(all) = all else {
                return R::default();
            };
            let works = all.iter().filter_map(|one| match &one.id {
                KeptId::Work(id) => Some((id, one)),
                KeptId::Repository => None,
            });
            read(&works.collect())
        })
    }

    /// Does nothing before they are read.
    fn change(&self, changes: Vec<(KeptId, impl FnOnce(&mut KeptWork))>) {
        let Some(mut all) = self.all().with_untracked(Clone::clone) else {
            return;
        };
        let mut has_changed = false;
        for (id, change) in changes {
            let at = all.iter().position(|one| one.id == id);
            let mut one = match at {
                Some(at) => all[at].clone(),
                None => KeptWork::new(id.clone(), now()),
            };
            change(&mut one);
            match at {
                Some(at) if all[at] == one => continue,
                Some(at) => all[at] = one,
                None => all.push(one),
            }
            self.beside.borrow_mut().unwritten.insert(id);
            has_changed = true;
        }
        if has_changed {
            self.all().patch(Some(all));
            self.has_changed();
        }
    }

    /// Takes in which work there is. What there is as Lapce sees the repository for the first time
    /// counts as looked at, till `is_all` of it was told.
    pub fn are_there(&self, works: impl IntoIterator<Item = WorkId>, is_all: bool) {
        let known = self.all().with_untracked(|all| {
            let all = all.as_ref()?.iter();
            Some(all.map(|one| (one.id.clone(), one.there)).collect())
        });
        let Some(known): Option<HashMap<KeptId, i64>> = known else {
            return;
        };
        let now = now();
        let is_first = !known.contains_key(&KeptId::Repository);
        let mut ids = Vec::new();
        ids.extend((is_first && is_all).then_some(KeptId::Repository));
        ids.extend(works.into_iter().map(KeptId::Work).filter(|id| {
            match known.get(id) {
                Some(there) => now - there > THERE_FOR,
                None => is_first,
            }
        }));
        let change = |id: KeptId| {
            let is_work = id != KeptId::Repository;
            let change = move |one: &mut KeptWork| {
                one.there = one.there.max(now);
                if is_first && is_work && one.looked.is_none() {
                    one.looked = Some(Looked {
                        at: now,
                        content: None,
                        read_at: 0,
                        pull_request: PullRequestThen::NotTold,
                    });
                }
            };
            (id, change)
        };
        self.change(ids.into_iter().map(change).collect());
    }

    /// Somebody has looked at these, or what they have now is taken over.
    pub fn look(&self, all: impl IntoIterator<Item = Seen>) {
        let change = |seen: Seen| {
            let id = KeptId::Work(seen.id.clone());
            (id, move |one: &mut KeptWork| one.look(seen))
        };
        self.change(all.into_iter().map(change).collect());
    }

    /// What a person does to the marks or the box of `id` counts from now on as the last act, which
    /// alone can be taken back.
    pub fn has_acted(&self, id: &WorkId) -> u64 {
        let beside = &mut self.beside.borrow_mut();
        let number = beside.next_number();
        beside.acts.insert(id.clone(), number);
        number
    }

    pub fn last_act(&self, id: &WorkId) -> u64 {
        self.beside.borrow().acts.get(id).copied().unwrap_or(0)
    }

    /// A person has looked at it, and not only at its row.
    pub fn has_looked(&self, id: &WorkId) {
        let beside = &mut self.beside.borrow_mut();
        let number = beside.next_number();
        beside.looks.insert(id.clone(), number);
    }

    pub fn looked(&self, id: &WorkId) -> Option<Looked> {
        self.with_one(id, |one| one?.looked.clone())
    }

    fn last_look(&self, id: &WorkId) -> u64 {
        self.beside.borrow().looks.get(id).copied().unwrap_or(0)
    }

    /// What is kept now.
    pub fn now(&self, id: &WorkId) -> KeptBefore {
        let one = self.with_one(id, |one| one.cloned());
        let (looked, reviewed) =
            one.map_or((None, None), |one| (one.looked, one.reviewed));
        let its_texts = reviewed
            .iter()
            .flat_map(|of| of.files.iter().chain(&of.texts));
        let its_texts = its_texts
            .filter_map(|id| Some((id.clone(), self.text(id)?)))
            .collect();
        KeptBefore {
            id: id.clone(),
            reviewed,
            texts: its_texts,
            changed_at: None,
            looked,
            act: self.last_act(id),
            look: self.last_look(id),
        }
    }

    /// Keeps these lines as reviewed, or with None that it was taken off. `files` are the changed ones
    /// where no Review marks them, with the texts of them that are not committed. Gives what takes it
    /// back.
    pub fn review(
        &self,
        id: &WorkId,
        content: Option<Content>,
        files: Option<(FilesThen, HashMap<String, String>)>,
    ) -> KeptBefore {
        let mut before = self.now(id);
        let (mut texts, mut ids) = (Texts::new(), Vec::new());
        let files = files.and_then(|(files, not_committed)| {
            for (id, text) in not_committed {
                ids.push(id.clone());
                texts.insert(id, text.into());
            }
            let files = serde_json::to_string(&files).ok()?;
            let id = text_id(files.as_bytes());
            texts.insert(id.clone(), files.into());
            Some(id)
        });
        ids.sort();
        let now = Reviewed {
            at: 0,
            is_marked: files.is_none(),
            content,
            files,
            texts: ids,
        };
        before.changed_at = Some(self.put(id, now, texts));
        before
    }

    /// Has what is kept be as it was before, with the dot unless somebody has looked since. Gives
    /// what takes back the marks that were made since of what was kept.
    pub fn take_back(&self, before: KeptBefore) -> Vec<(WorkMarks, WayBack)> {
        let mut made = Vec::new();
        {
            let beside = &mut *self.beside.borrow_mut();
            let mut at = before.changed_at;
            while let Some(since) = at {
                let kept = (before.id.clone(), since);
                made.extend(beside.made.remove(&kept).into_iter().flatten());
                at = beside.renewed.remove(&kept);
                beside.taken_back.insert(kept);
            }
            beside.acts.insert(before.id.clone(), before.act);
        }
        let was_at = before.reviewed.as_ref().map(|reviewed| reviewed.at);
        let reviewed = before.reviewed.unwrap_or(Reviewed {
            at: 0,
            is_marked: true,
            content: None,
            files: None,
            texts: Vec::new(),
        });
        let at = self.put(&before.id, reviewed, before.texts);
        if let Some(was_at) = was_at {
            let renewed = &mut self.beside.borrow_mut().renewed;
            renewed.insert((before.id.clone(), was_at), at);
        }
        if self.last_look(&before.id) == before.look {
            self.look_as_before(before.id, before.looked);
        }
        made
    }

    fn look_as_before(&self, id: WorkId, looked: Option<Looked>) {
        // Another Lapce takes the later one, so that there is none for one that has never looked. No
        // work has this content.
        let looked = looked.unwrap_or_else(|| Looked {
            at: 0,
            content: Some(Content {
                lines: String::new(),
                state: String::new(),
            }),
            read_at: 0,
            pull_request: PullRequestThen::NotTold,
        });
        let change = move |one: &mut KeptWork| {
            let is_it = |now: &Looked| {
                (&now.content, &now.pull_request)
                    == (&looked.content, &looked.pull_request)
            };
            if !one.looked.as_ref().is_some_and(is_it) {
                let at = after(one.looked.as_ref().map(|now| now.at));
                one.looked = Some(Looked { at, ..looked });
            }
        };
        self.change(vec![(KeptId::Work(id), change)]);
    }

    /// Gives when that was.
    fn put(&self, id: &WorkId, reviewed: Reviewed, texts: Texts) -> i64 {
        self.beside.borrow_mut().texts.extend(texts);
        let at = self.with_one(id, |one| {
            after(one.and_then(|one| Some(one.reviewed.as_ref()?.at)))
        });
        let change = |one: &mut KeptWork| {
            one.reviewed = Some(Reviewed { at, ..reviewed });
        };
        self.change(vec![(KeptId::Work(id.clone()), change)]);
        at
    }

    /// Whether what was kept as reviewed at that time still stands.
    pub fn is_kept(&self, id: &WorkId, at: i64) -> bool {
        self.with_one(id, |one| {
            let reviewed = one.and_then(|one| one.reviewed.as_ref());
            reviewed.is_some_and(|reviewed| reviewed.at == at)
        })
    }

    /// A Review has the marks of what was kept at that time, which is reviewed no more unless all files
    /// have them. Gives them back if that was taken back meanwhile.
    pub fn has_marks(
        &self,
        id: &WorkId,
        at: i64,
        has_all: bool,
        marks: WorkMarks,
        way_back: WayBack,
    ) -> WayBack {
        let kept = (id.clone(), at);
        {
            let beside = &mut *self.beside.borrow_mut();
            if beside.taken_back.contains(&kept) {
                return way_back;
            }
            if !way_back.is_empty() {
                beside.made.entry(kept).or_default().push((marks, way_back));
            }
        }
        self.is_marked(id, at, has_all);
        WayBack::new()
    }

    fn is_marked(&self, id: &WorkId, at: i64, has_all: bool) {
        if !self.is_kept(id, at) {
            return;
        }
        let change = |one: &mut KeptWork| {
            if let Some(reviewed) = &mut one.reviewed {
                reviewed.is_marked = true;
                reviewed.files = None;
                reviewed.texts.clear();
                reviewed.content = reviewed.content.take().filter(|_| has_all);
            }
        };
        self.change(vec![(KeptId::Work(id.clone()), change)]);
    }

    pub(super) fn text(&self, id: &str) -> Option<std::sync::Arc<str>> {
        let known = self.beside.borrow().texts.get(id).cloned();
        known.or_else(|| Some(self.folder().text(self.work(), id)?.into()))
    }

    /// The files that were reviewed while no Review was open. None if a Review has marked them, or if
    /// they cannot be read.
    pub fn files_then(&self, reviewed: &Reviewed) -> Option<FilesThen> {
        let files = self.text(reviewed.files.as_ref()?)?;
        serde_json::from_str(&files).ok()
    }

    /// Work that has nothing of its own yet goes on with what the nearest had that it came from.
    pub fn carry(&self, work: &PieceOfWork) {
        let has_any = |one: Option<&KeptWork>| {
            one.is_some_and(|one| one.looked.is_some() || one.reviewed.is_some())
        };
        let id = WorkId::from(work);
        if self.with_one(&id, has_any) {
            return;
        }
        let before = work.before.iter().find_map(|before| {
            let of = WorkId::from(&PieceOfWork {
                name: before.name.clone(),
                before: Vec::new(),
                ..work.clone()
            });
            self.with_one(&of, |one| one.filter(|one| has_any(Some(one))).cloned())
        });
        if let Some(before) = before {
            let change = |one: &mut KeptWork| {
                one.looked = before.looked;
                one.reviewed = before.reviewed;
            };
            self.change(vec![(KeptId::Work(id), change)]);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::review::{
        all_marks::{Act, AllMarks},
        kept_folder::KeptFolder,
    };

    fn branch(name: &str) -> WorkId {
        WorkId::Branch(format!("refs/heads/{name}"))
    }

    fn content(lines: &str, state: &str) -> Content {
        Content {
            lines: lines.to_string(),
            state: state.to_string(),
        }
    }

    fn seen(
        name: &str,
        content: Option<Content>,
        pull_request: PullRequestThen,
    ) -> Seen {
        Seen {
            id: branch(name),
            content,
            read_at: 0,
            pull_request,
        }
    }

    fn one(number: u64) -> PullRequestThen {
        PullRequestThen::One(format!("github.com/lapce/lapce#{number}"))
    }

    fn looked(content: Option<Content>, pull_request: PullRequestThen) -> Looked {
        Looked {
            at: 1,
            content,
            read_at: 0,
            pull_request,
        }
    }

    #[test]
    fn a_dot_is_there_for_other_lines_that_somebody_wrote() {
        let then = looked(Some(content("l", "s")), PullRequestThen::None);
        let dot = |lines: &str, state: &str| {
            let now = content(lines, state);
            KeptWork::dot(Some(&then), Some(&now), &PullRequestThen::None)
        };
        assert_eq!(dot("l", "s"), Dot::None);
        assert_eq!(dot("other", "other"), Dot::Shown);
        // A rebase or an amend, and then another base alone.
        assert_eq!(dot("l", "other"), Dot::TakenOver);
        assert_eq!(dot("other", "s"), Dot::TakenOver);
        let not_told = KeptWork::dot(Some(&then), None, &PullRequestThen::NotTold);
        assert_eq!(not_told, Dot::None);
    }

    #[test]
    fn a_dot_is_there_for_a_pull_request_that_has_come() {
        let lines = content("l", "s");
        let dot = |then: PullRequestThen, now: PullRequestThen| {
            let then = looked(Some(lines.clone()), then);
            KeptWork::dot(Some(&then), Some(&lines), &now)
        };
        assert_eq!(dot(PullRequestThen::None, one(1)), Dot::Shown);
        assert_eq!(dot(one(1), one(2)), Dot::Shown);
        assert_eq!(dot(one(1), one(1)), Dot::None);
        assert_eq!(dot(one(1), PullRequestThen::None), Dot::None);
        assert_eq!(dot(one(1), PullRequestThen::NotTold), Dot::None);
        // GitHub tells of it later than git of the lines.
        assert_eq!(dot(PullRequestThen::NotTold, one(1)), Dot::TakenOver);
        assert_eq!(
            dot(PullRequestThen::NotTold, PullRequestThen::NotTold),
            Dot::None
        );
    }

    #[test]
    fn work_that_comes_later_has_a_dot_and_the_first_has_none() {
        let now = content("l", "s");
        let none = PullRequestThen::None;
        assert_eq!(KeptWork::dot(None, Some(&now), &none), Dot::Shown);
        assert_eq!(KeptWork::dot(None, None, &none), Dot::None);
        let first = looked(None, PullRequestThen::NotTold);
        let dot = KeptWork::dot(Some(&first), Some(&now), &one(1));
        assert_eq!(dot, Dot::TakenOver);
        let dot = KeptWork::dot(Some(&first), None, &PullRequestThen::NotTold);
        assert_eq!(dot, Dot::None);
    }

    #[test]
    fn the_box_is_there_for_the_lines_that_were_reviewed() {
        let reviewed = |content| Reviewed {
            at: 1,
            is_marked: true,
            content,
            files: None,
            texts: Vec::new(),
        };
        let then = reviewed(Some(content("l", "s")));
        let is = |then: &Reviewed, now: Option<&Content>| {
            KeptWork::is_reviewed(Some(then), now)
        };
        assert!(is(&then, Some(&content("l", "s"))));
        assert!(is(&then, Some(&content("l", "after a rebase"))));
        assert!(!is(&then, Some(&content("other", "s"))));
        assert!(!is(&then, None));
        assert!(!is(&reviewed(None), Some(&content("l", "s"))));
        assert!(!KeptWork::is_reviewed(None, Some(&content("l", "s"))));
    }

    /// Those of a repository in a folder, as they are once the disk has told of them.
    struct Lapce {
        all: AllKeptWork,
        kept: KeptOfRepository,
    }

    impl Lapce {
        fn new(disk: &Path) -> Self {
            let all = AllKeptWork::new(disk.to_path_buf());
            let kept =
                all.open_repository("Local".to_string(), PathBuf::from("/r/.git"));
            let lapce = Self { all, kept };
            lapce.kept.all().patch(Some(lapce.on_disk()));
            lapce
        }

        fn on_disk(&self) -> Vec<KeptWork> {
            let folder = self.kept.folder();
            folder.open(self.kept.work(), &[]).unwrap().0
        }

        fn write(&self) {
            self.all.flush();
        }

        fn one(&self, name: &str) -> Option<KeptWork> {
            self.kept.with_one(&branch(name), |one| one.cloned())
        }

        fn has_dot(&self, name: &str, now: &Content) -> bool {
            let one = self.one(name);
            let looked = one.as_ref().and_then(|one| one.looked.as_ref());
            KeptWork::dot(looked, Some(now), &PullRequestThen::None) == Dot::Shown
        }

        fn is_reviewed(&self, name: &str, now: &Content) -> bool {
            let one = self.one(name);
            let reviewed = one.as_ref().and_then(|one| one.reviewed.as_ref());
            KeptWork::is_reviewed(reviewed, Some(now))
        }
    }

    #[test]
    fn what_is_there_at_first_counts_as_looked_at() {
        let disk = tempfile::tempdir().unwrap();
        let lapce = Lapce::new(disk.path());
        let now = content("l", "s");
        lapce.kept.are_there([branch("a")], true);
        assert!(!lapce.has_dot("a", &now));
        lapce.kept.are_there([branch("a"), branch("b")], true);
        assert!(!lapce.has_dot("a", &now) && lapce.has_dot("b", &now));
        lapce.write();
        // Also one that has no work at all at first.
        let lapce = Lapce::new(disk.path());
        lapce
            .kept
            .are_there([branch("a"), branch("b"), branch("c")], true);
        assert!(!lapce.has_dot("a", &now) && lapce.has_dot("c", &now));
        let disk = tempfile::tempdir().unwrap();
        let lapce = Lapce::new(disk.path());
        lapce.kept.are_there([], true);
        lapce.kept.are_there([branch("a")], true);
        assert!(lapce.has_dot("a", &now));
    }

    /// Git takes its time over the first look, in which Lapce can end.
    #[test]
    fn what_is_told_of_before_all_is_was_there_at_first() {
        let disk = tempfile::tempdir().unwrap();
        let now = content("l", "s");
        let lapce = Lapce::new(disk.path());
        lapce.kept.are_there([branch("a")], false);
        lapce.kept.are_there([branch("a"), branch("b")], false);
        assert!(!lapce.has_dot("a", &now) && !lapce.has_dot("b", &now));
        lapce.write();
        let lapce = Lapce::new(disk.path());
        let all = ["a", "b", "c"].map(branch);
        lapce.kept.are_there(all.clone(), false);
        lapce.kept.are_there(all.clone(), true);
        lapce
            .kept
            .are_there(all.into_iter().chain([branch("d")]), true);
        assert!(!lapce.has_dot("b", &now) && !lapce.has_dot("c", &now));
        assert!(lapce.has_dot("d", &now));
    }

    #[test]
    fn what_one_has_looked_at_stays_over_a_restart() {
        let disk = tempfile::tempdir().unwrap();
        let lapce = Lapce::new(disk.path());
        let (first, then) = (content("l", "s"), content("m", "t"));
        lapce.kept.look([seen("a", Some(first.clone()), one(1))]);
        // What is not told is as before.
        lapce.kept.look([seen("a", None, PullRequestThen::NotTold)]);
        let kept = lapce.one("a").unwrap().looked.unwrap();
        assert_eq!((kept.content, kept.pull_request), (Some(first), one(1)));
        lapce
            .kept
            .look([seen("a", Some(then.clone()), PullRequestThen::None)]);
        lapce.write();
        let lapce = Lapce::new(disk.path());
        assert!(!lapce.has_dot("a", &then));
        assert!(lapce.has_dot("a", &content("n", "u")));
    }

    #[test]
    fn two_lapces_do_not_undo_each_other() {
        let disk = tempfile::tempdir().unwrap();
        let [one, other] = [Lapce::new(disk.path()), Lapce::new(disk.path())];
        let now = content("l", "s");
        let none = PullRequestThen::None;
        one.kept.look([seen("a", Some(now.clone()), none.clone())]);
        one.kept.review(&branch("a"), Some(now.clone()), None);
        one.write();
        // It has read none of it.
        other
            .kept
            .look([seen("b", Some(now.clone()), none.clone())]);
        other.kept.look([seen("a", Some(now.clone()), none)]);
        other.write();
        let after = Lapce::new(disk.path());
        assert!(!after.has_dot("a", &now) && !after.has_dot("b", &now));
        assert!(after.is_reviewed("a", &now));
        after.kept.review(&branch("a"), None, None);
        after.write();
        one.kept.look([seen("a", None, one_more())]);
        one.write();
        assert!(!Lapce::new(disk.path()).is_reviewed("a", &now));
    }

    fn one_more() -> PullRequestThen {
        one(9)
    }

    #[test]
    fn a_box_is_taken_back_with_its_files() {
        let disk = tempfile::tempdir().unwrap();
        let lapce = Lapce::new(disk.path());
        let now = content("l", "s");
        let file = |uncommitted: Option<&str>| ReviewedFile {
            path: "a.txt".to_string(),
            base_path: None,
            texts: [None, Some(text_id(b"new"))],
            uncommitted: uncommitted.map(|text| text_id(text.as_bytes())),
        };
        let a = branch("a");
        let then = FilesThen {
            commit: Some("c".to_string()),
            head: None,
            files: vec![file(Some("new"))],
        };
        let texts = HashMap::from([(text_id(b"new"), "new".to_string())]);
        let files = (then.clone(), texts);
        let none = lapce.kept.review(&a, Some(now.clone()), Some(files));
        lapce.write();
        let lapce = Lapce::new(disk.path());
        let files = |lapce: &Lapce| {
            let reviewed = lapce.one("a").unwrap().reviewed.unwrap();
            let then = lapce.kept.files_then(&reviewed)?;
            let id = then.files[0].uncommitted.as_ref().unwrap();
            assert_eq!(lapce.kept.text(id).as_deref(), Some("new"));
            Some(then)
        };
        assert_eq!(files(&lapce), Some(then.clone()));
        // The disk has no text any more that nothing is about.
        let before = lapce.kept.review(&a, None, None);
        lapce.write();
        assert!(!lapce.is_reviewed("a", &now) && files(&lapce).is_none());
        let texts = lapce.kept.folder().texts_folder(lapce.kept.work());
        assert_eq!(std::fs::read_dir(texts).unwrap().count(), 0);
        lapce.kept.take_back(before);
        lapce.write();
        let lapce = Lapce::new(disk.path());
        assert!(lapce.is_reviewed("a", &now));
        assert_eq!(files(&lapce), Some(then));
        lapce.kept.take_back(none);
        assert!(!lapce.is_reviewed("a", &now));
    }

    /// A Review reads the texts of the first while a person sets the box anew.
    #[test]
    fn marks_of_what_was_kept_before_leave_the_files_of_now() {
        let disk = tempfile::tempdir().unwrap();
        let lapce = Lapce::new(disk.path());
        let a = branch("a");
        let review = |commit: &str| {
            let files = FilesThen {
                commit: Some(commit.to_string()),
                head: None,
                files: Vec::new(),
            };
            let of = Some((files, HashMap::new()));
            lapce.kept.review(&a, Some(content("l", "s")), of);
            lapce.one("a").unwrap().reviewed.unwrap().at
        };
        let commit = || {
            let reviewed = lapce.one("a").unwrap().reviewed.unwrap();
            lapce.kept.files_then(&reviewed)?.commit
        };
        let marks = AllMarks::new(disk.path().to_path_buf()).open(
            "Local".to_string(),
            &work("a"),
            0,
        );
        let (first, second) = (review("c"), review("d"));
        lapce
            .kept
            .has_marks(&a, first, true, marks.clone(), Vec::new());
        assert_eq!(commit().as_deref(), Some("d"));
        lapce.kept.has_marks(&a, second, true, marks, Vec::new());
        assert_eq!(commit(), None);
    }

    fn work(name: &str) -> PieceOfWork {
        PieceOfWork {
            real_root: "/r".into(),
            root: "/r".into(),
            repository: "/r/.git".into(),
            name: WorkName::Branch(format!("refs/heads/{name}")),
            before: Vec::new(),
        }
    }

    fn way_back(name: &str) -> WayBack {
        vec![(name.to_string(), Act::TakeBack(Default::default()))]
    }

    /// Space, Space and `u`, a Review that marks it, and `u`.
    #[test]
    fn a_box_that_came_back_takes_the_marks_of_it_along() {
        let disk = tempfile::tempdir().unwrap();
        let lapce = Lapce::new(disk.path());
        let (kept, a) = (&lapce.kept, branch("a"));
        let now = content("l", "s");
        let marks = AllMarks::new(disk.path().to_path_buf());
        let marks = marks.open("Local".to_string(), &work("a"), 0);
        let at = || lapce.one("a").unwrap().reviewed.unwrap().at;
        let first = kept.review(&a, Some(now.clone()), None);
        let was_at = at();
        let second = kept.review(&a, None, None);
        assert!(kept.take_back(second).is_empty());
        assert!(lapce.is_reviewed("a", &now));
        let of_now = way_back("a.txt");
        assert!(
            kept.has_marks(&a, at(), true, marks.clone(), of_now)
                .is_empty()
        );
        assert_eq!(kept.take_back(first).len(), 1);
        assert!(!lapce.is_reviewed("a", &now));
        // Those that a Review was still at.
        let late = way_back("b.txt");
        assert_eq!(kept.has_marks(&a, was_at, true, marks, late).len(), 1);
    }

    #[test]
    fn a_dot_comes_back_with_the_box_unless_somebody_has_looked() {
        for (is_known, looks) in
            [(true, false), (false, false), (true, true), (false, true)]
        {
            let disk = tempfile::tempdir().unwrap();
            let lapce = Lapce::new(disk.path());
            let (kept, a) = (&lapce.kept, branch("a"));
            let now = content("l", "s");
            let looked = |content: Content| {
                kept.look([seen("a", Some(content), PullRequestThen::None)]);
            };
            if is_known {
                looked(content("before", "before"));
            }
            assert!(lapce.has_dot("a", &now));
            let before = kept.review(&a, Some(now.clone()), None);
            looked(now.clone());
            assert!(!lapce.has_dot("a", &now));
            if looks {
                kept.has_looked(&a);
            }
            kept.take_back(before);
            assert_eq!(lapce.has_dot("a", &now), !looks);
            lapce.write();
            assert_eq!(Lapce::new(disk.path()).has_dot("a", &now), !looks);
        }
    }

    #[test]
    fn a_renamed_branch_has_what_it_had() {
        let disk = tempfile::tempdir().unwrap();
        let lapce = Lapce::new(disk.path());
        let (now, later) = (content("l", "s"), content("m", "t"));
        let none = PullRequestThen::None;
        lapce.kept.are_there([], true);
        lapce
            .kept
            .look([seen("old", Some(now.clone()), none.clone())]);
        lapce.kept.review(&branch("old"), Some(now.clone()), None);
        let before = |name: &str| WorkBefore {
            name: WorkName::Branch(format!("refs/heads/{name}")),
            until: 0,
            is_of_base: false,
        };
        let work = PieceOfWork {
            repository: PathBuf::from("/r/.git"),
            real_root: PathBuf::from("/r"),
            root: PathBuf::from("/r"),
            name: WorkName::Branch("refs/heads/new".to_string()),
            before: vec![before("unknown"), before("old")],
        };
        lapce.kept.carry(&work);
        assert!(!lapce.has_dot("new", &now) && lapce.is_reviewed("new", &now));
        // It has its own by now.
        lapce.kept.look([seen("old", Some(later.clone()), none)]);
        lapce.kept.carry(&work);
        assert!(lapce.has_dot("new", &later));
    }

    #[test]
    fn what_is_gone_for_long_is_not_kept() {
        let disk = tempfile::tempdir().unwrap();
        let folder =
            KeptFolder::<KeptWork>::new(disk.path(), "Local", Path::new("/r/.git"));
        let there = |id: KeptId, days: i64| KeptWork::new(id, now() - days * DAY);
        let work = |name: &str| KeptId::Work(branch(name));
        let change = WorkChange {
            changed: vec![
                there(KeptId::Repository, 200),
                there(work("gone"), 91),
                there(work("here"), 89),
            ],
            texts: Texts::new(),
        };
        let name = WorkName::Branch(String::new());
        let (kept, _) = folder.join(&name, &change).unwrap();
        let ids: Vec<_> = kept.into_iter().map(|one| one.id).collect();
        assert_eq!(ids, [KeptId::Repository, work("here")]);
        // What is there is noted again now and then.
        let lapce = Lapce::new(disk.path());
        lapce.kept.are_there([branch("here")], true);
        assert!(now() - lapce.one("here").unwrap().there < DAY);
    }
}
