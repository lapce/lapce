//! The work there is in a repository: its branches with changes, and its worktrees with changes.

use std::{
    cell::{OnceCell, RefCell},
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, HashSet, hash_map},
    ops::Deref,
    path::{Path, PathBuf},
    rc::Rc,
    thread,
    time::{Duration, Instant, SystemTime},
    vec,
};

use anyhow::Result;
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};
use git2::{Commit, ErrorCode, Oid, Patch, Repository, Sort};
use lapce_rpc::{
    core::{CoreNotification, CoreRpcHandler},
    source_control::{
        AllWork, ChangedLines, ListedWork, ReadAt, ReviewBase, ReviewError,
        ReviewFile, StandsOn, WorkContent, WorkFiles, WorkId, WorkName,
    },
};
use parking_lot::Mutex;

use crate::{
    dispatch::{WorkspaceRepository, git_message},
    github::{Base, Bases, LastBases},
    new_worktree::{Known, is_being_made},
    piece_of_work::{Entry, name_of, read_log, without_links},
    review::{
        Changed, Failing, Now, Reading, Seen, all_default_branches, changed_files,
        changed_work, commit_behind, default_branches, if_there, is_no_repository,
        last_commit, name_of_default, seconds_since_1970, work_files,
    },
};

/// The shortest pause between two looks at worktrees that nothing is heard of.
pub(crate) const PAUSE: Duration = Duration::from_secs(2);

/// The same while the app is behind another.
const SELDOM: Duration = Duration::from_secs(5);

/// How many times as long as a look took the pause after it is, as long as that is no longer than
/// [`LONGEST_PAUSE`].
const PAUSE_BY_LOOK: u32 = 10;
const LONGEST_PAUSE: Duration = Duration::from_secs(30);

/// How many times as long it is at least, however long the look took.
const LEAST_BY_LOOK: u32 = 5;

/// How long lines that were counted wait for others, to be told together.
const TOGETHER: Duration = Duration::from_millis(100);

/// How long the default branch is read at once, before what else is to be told and looked at.
const READS_FOR: Duration = Duration::from_millis(250);

/// How long the looks fail before it is told: git can be at work, and the next one finds all.
const FAILS_FOR: Duration = Duration::from_secs(3);

/// How many of the default branch's last commits are looked through for what another changes.
const LOOKED_THROUGH: usize = 1_000;

enum News {
    /// The app asks with the bases that a person chose, or asks no more.
    Want(Option<Vec<(WorkId, ReviewBase)>>),
    /// The app wants looks seldom, or as often as before.
    Seldom(bool),
    Git,
    /// The app asks for one piece of work, whether it asks for the list or not.
    Files(WorkAsked),
}

/// One piece of work that is asked for as it is now.
pub(crate) struct WorkAsked {
    pub(crate) id: WorkId,
    /// Whether with its files, or by what it is known alone.
    pub(crate) has_files: bool,
    pub(crate) answer: Box<dyn FnOnce(Result<Option<WorkFiles>>) + Send>,
}

/// Tells the app of all work while it asks for it, on a thread of its own that ends with this.
#[derive(Default)]
pub struct TellsAllWork {
    thread: Mutex<Option<Sender<News>>>,
    at_github: LastBases,
}

impl TellsAllWork {
    pub(crate) fn new(at_github: LastBases) -> Self {
        Self {
            thread: Mutex::default(),
            at_github,
        }
    }

    pub fn want(
        &self,
        bases: Option<Vec<(WorkId, ReviewBase)>>,
        workspace: &Path,
        core_rpc: &CoreRpcHandler,
    ) {
        if bases.is_none() && self.thread.lock().is_none() {
            return;
        }
        self.send_to_thread(News::Want(bases), workspace, core_rpc);
    }

    pub(crate) fn files_of(
        &self,
        asked: WorkAsked,
        workspace: &Path,
        core_rpc: &CoreRpcHandler,
    ) {
        self.send_to_thread(News::Files(asked), workspace, core_rpc);
    }

    fn send_to_thread(
        &self,
        news: News,
        workspace: &Path,
        core_rpc: &CoreRpcHandler,
    ) {
        let mut thread = self.thread.lock();
        let sender = thread.get_or_insert_with(|| {
            let (sender, receiver) = unbounded();
            let looker = Looker::new(workspace);
            let (at_github, core_rpc) = (self.at_github.clone(), core_rpc.clone());
            thread::spawn(move || run(looker, receiver, &at_github, &core_rpc));
            sender
        });
        if let Err(err) = sender.send(news) {
            tracing::error!("{err:?}");
        }
    }

    /// Something in the workspace's repository or its files is another.
    pub fn has_news(&self) {
        self.send(News::Git);
    }

    pub fn look_seldom(&self, is_seldom: bool) {
        self.send(News::Seldom(is_seldom));
    }

    fn send(&self, news: News) {
        if let Some(sender) = &*self.thread.lock()
            && let Err(err) = sender.send(news)
        {
            tracing::error!("{err:?}");
        }
    }
}

fn run(
    mut looker: Looker,
    news: Receiver<News>,
    at_github: &LastBases,
    core_rpc: &CoreRpcHandler,
) {
    let mut is_asked = false;
    let mut is_left = false;
    let mut is_reading = false;
    let mut was_own = false;
    let mut rest = PAUSE;
    let mut next_look = Instant::now();
    let mut told_at = Instant::now();
    loop {
        let first = if !is_asked {
            match news.recv() {
                Ok(news) => Some(news),
                Err(_) => return,
            }
        } else {
            let wait = match is_left {
                true => Duration::ZERO,
                false => next_look.saturating_duration_since(Instant::now()),
            };
            match news.recv_timeout(wait) {
                Ok(news) => Some(news),
                Err(RecvTimeoutError::Timeout) => {
                    #[cfg(test)]
                    thread::sleep(looker.late);
                    None
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        };
        let mut asked = Vec::new();
        let mut answers = false;
        let mut is_news = false;
        for news in first.into_iter().chain(news.try_iter()) {
            match news {
                News::Want(bases) => {
                    is_news = true;
                    is_asked = bases.is_some();
                    tracing::trace!("the list is asked for: {is_asked}");
                    answers = is_asked;
                    looker.bases = bases.into_iter().flatten().collect();
                    looker.has_news = true;
                }
                News::Seldom(is_seldom) => {
                    rest = if is_seldom { SELDOM } else { PAUSE };
                    next_look = next_look.min(Instant::now() + rest);
                }
                News::Files(of) => asked.push(of),
                News::Git => {
                    is_news = true;
                    looker.has_news = true;
                }
            }
        }
        for of in asked {
            looker.at_github = at_github.now();
            looker.answer(of);
        }
        if !is_asked {
            continue;
        }
        if is_news {
            looker.at_github = at_github.now();
            match (looker.look_at_branches(), answers) {
                (Ok(()), true) => core_rpc.notification(looker.all()),
                (Ok(()), false) => looker.tell_changes(core_rpc),
                (Err(err), _) => looker.tell_error(&err, answers, core_rpc),
            }
            is_left = true;
            told_at = Instant::now();
        }
        let begun = Instant::now();
        let mut is_to_tell = false;
        // While something writes in this window's own worktree there is news of it all the time.
        let gives_way = is_reading || was_own;
        let has_looked = if is_left && !(gives_way && begun >= next_look) {
            let is_to_stop = || !news.is_empty() || begun.elapsed() >= READS_FOR;
            let done = looker.go_on(&is_to_stop);
            is_left = done != Done::All;
            is_reading = done == Done::Reading;
            was_own |= done == Done::OwnWorktree;
            is_to_tell = done == Done::OwnWorktree;
            done == Done::Worktree
        } else if begun >= next_look {
            if let Err(err) = looker.look_at_branches() {
                looker.tell_error(&err, false, core_rpc);
            }
            looker.look_at_next();
            is_left = true;
            is_reading = false;
            was_own = false;
            true
        } else {
            false
        };
        if has_looked {
            let took = begun.elapsed();
            let pause = pause_after(took, rest);
            tracing::trace!("looked for {took:?}, and rests for {pause:?}");
            next_look = Instant::now() + pause;
        }
        if has_looked || is_to_tell || !is_left || told_at.elapsed() >= TOGETHER {
            looker.tell_changes(core_rpc);
            told_at = Instant::now();
        }
    }
}

/// `rest` is the shortest one.
pub(crate) fn pause_after(took: Duration, rest: Duration) -> Duration {
    let pause = (took * PAUSE_BY_LOOK).min(LONGEST_PAUSE);
    pause.max(took * LEAST_BY_LOOK).max(rest)
}

#[derive(PartialEq)]
enum Done {
    Worktree,
    /// That of the window.
    OwnWorktree,
    Some,
    /// It stopped, and goes on from there the next time.
    Reading,
    /// Nothing is left.
    All,
}

pub(crate) struct Looker {
    workspace: PathBuf,
    bases: HashMap<WorkId, ReviewBase>,
    /// What the branches stand on by their pull requests. One that a person chose goes before.
    pub(crate) at_github: Bases,
    /// Whether the workspace's own worktree is to be looked at.
    has_news: bool,
    refs: Option<Refs>,
    /// The repository, while something is left to be found.
    files: Option<WorkspaceRepository>,
    /// The folder that all worktrees have in common.
    repository: PathBuf,
    rows: Vec<Row>,
    worktrees: HashMap<PathBuf, Looked>,
    looks: u64,
    /// By the default branch's last commit, its first-parent line, the newest first.
    lines_of_default: HashMap<Oid, Line>,
    /// Where the work of a merged branch began, by its last commit.
    begun: HashMap<Oid, Option<Oid>>,
    /// Those of them for which something could not be read.
    guessed: HashSet<Oid>,
    /// Whether the last commit of a branch or a worktree was away as the refs were read.
    is_one_away: bool,
    /// Whether something could not be read for the rows or for where the work of one began, so that they
    /// are to be found again though no branch moves.
    has_gaps: bool,
    gaps: Failing,
    /// Whether all that a branch has done is in the default one by what it changes, by their last
    /// commits.
    is_in_by_content: HashMap<(Oid, Oid), bool>,
    /// Those that could not be compared. Till they can be they are taken not to be in it.
    not_compared: HashMap<(Oid, Oid), NotCompared>,
    /// Whether one more was found to be in it since the rows were.
    is_to_arrange: bool,
    contents: HashMap<Oid, Option<Content>>,
    /// Of merges, whether they have work of their own.
    own_merges: HashMap<Oid, bool>,
    changed_by: Option<ChangedBy>,
    /// The branch that is compared with it now.
    compared: Option<Compared>,
    /// By the two commits.
    counts: HashMap<(Option<Oid>, Oid), Counted>,
    /// Whether each branch and worktree was looked at once, and whether the app knows that.
    is_all: bool,
    told_is_all: bool,
    /// Which the app has. None till it was answered.
    told: Option<HashMap<WorkId, ListedWork>>,
    /// When the refs were read as they are.
    refs_read: ReadAt,
    /// Which the app has instead of them.
    told_error: Option<ReviewError>,
    /// Since when no look has found the branches.
    failing_since: Option<Instant>,
    failing: Failing,
    /// Of worktrees whose branch cannot be read.
    nameless: Failing,
    #[cfg(test)]
    counted: usize,
    /// How often it was found out which commits a branch has beside the default one.
    #[cfg(test)]
    walked: usize,
    /// How long after a wait without news it is looked for once more.
    #[cfg(test)]
    late: Duration,
    /// Called before each commit that is read for what it changes.
    #[cfg(test)]
    pub(crate) reads: Option<Box<dyn Fn() + Send>>,
}

pub(crate) enum Settled {
    On(Option<StandsOn>),
    /// Something else is to be done first.
    Stopped,
}

/// What the rows come from. Nothing in them is another while this is the same.
#[derive(PartialEq, Clone)]
struct Refs {
    /// The local branches by their full names.
    branches: Vec<(String, Oid)>,
    /// Those that can be the default one: the full name, the short one and the last commit.
    defaults: Vec<(String, String, Oid)>,
    worktrees: Vec<Worktree>,
    bases: HashMap<WorkId, ReviewBase>,
    at_github: Bases,
}

#[derive(PartialEq, Clone)]
struct Worktree {
    folder: PathBuf,
    is_this_windows: bool,
    name: WorkName,
    head: Option<Oid>,
}

struct Row {
    id: WorkId,
    name: WorkName,
    short: String,
    worktree: Option<PathBuf>,
    is_this_windows: bool,
    /// The title of the last commit that is no merge beside those of what it stands on, if it has
    /// commits beside them.
    own: Option<Option<String>>,
    /// The last commit's.
    time: Option<i64>,
    /// What is compared, or what the files of its worktree are changes of.
    head: Option<Oid>,
    /// Whether it is an entry even if nothing in its worktree is changed.
    has_commits: bool,
    is_default: bool,
    merged: Merged,
    base: ReviewBase,
    base_short: String,
    commit: Option<Oid>,
    /// The one that it has by itself, where a person chose another base.
    own_commit: Option<Option<Oid>>,
    /// Whether that is the base of its pull request, so that git's logs are not asked for another.
    is_by_github: bool,
}

/// What is found of a local branch for who would delete it.
pub(crate) struct Branch {
    pub(crate) id: WorkId,
    pub(crate) tip: Oid,
    pub(crate) is_default: bool,
    pub(crate) in_default: InDefault,
    /// The names of those that stand on it.
    pub(crate) below: Vec<String>,
}

pub(crate) enum InDefault {
    /// It has commits of its own, which came in by a merge.
    Merged,
    /// The default branch has its last commit, and not by a merge.
    OnLine,
    /// It has nothing in common with a default branch, or none is known.
    Apart,
    /// It has what they change, in other commits.
    ByContent,
    /// The branch of this name lacks some of them, and what they change if that was asked for.
    Lacks(String),
}

#[derive(Clone, Copy, PartialEq)]
enum Merged {
    No,
    /// It is in the default branch at this commit, by a merge.
    By(Oid),
    /// This default branch lacks it, but can have all that it changes.
    ByContentOf(Oid),
}

/// Where one piece of work is, and what it is compared with.
struct PlaceOfWork {
    row: usize,
    folder: PathBuf,
    commit: Option<Oid>,
    head: Option<Oid>,
    now: Now,
}

impl PlaceOfWork {
    fn files(&self) -> Result<Option<WorkFiles>> {
        let files = WorkspaceRepository::open(&self.folder)?;
        work_files(&files, self.commit, self.head, self.now)
    }
}

/// What was found of a commit against another.
#[derive(Default)]
struct Counted {
    /// None if there are none to count.
    lines: Option<ChangedLines>,
    content: Option<WorkContent>,
    /// Which of the looks it was that could not count all of it.
    failed: Option<u64>,
    failing: Failing,
}

#[derive(Default)]
struct NotCompared {
    /// Which of the looks it was.
    look: u64,
    failing: Failing,
}

/// What was found of a worktree.
#[derive(Default)]
struct Looked {
    /// The head and the commit that its files were compared with, and the one of its content.
    with: Option<(Option<Oid>, Option<Oid>, Option<Oid>)>,
    has_changes: bool,
    /// When the newest of the changed files was written.
    newest: Option<i64>,
    lines: Option<ChangedLines>,
    content: Option<WorkContent>,
    read: ReadAt,
    /// Which of the looks it was.
    look: u64,
    has_failed: bool,
    failing: Failing,
    of_head: Seen,
    of_base: Seen,
    of_own_base: Seen,
}

#[derive(Default)]
struct Line {
    commits: Vec<Oid>,
    places: HashMap<Oid, usize>,
    /// Whether it ends where a commit could not be read.
    is_cut: bool,
}

/// A repository that goes on without what it cannot read. What is found by it is a guess then, and is
/// to be found again.
pub(crate) struct Reads<'a> {
    repo: &'a Repository,
    failed: RefCell<Option<String>>,
}

impl Deref for Reads<'_> {
    type Target = Repository;

    fn deref(&self) -> &Repository {
        self.repo
    }
}

impl<'a> Reads<'a> {
    pub(crate) fn new(repo: &'a Repository) -> Self {
        Self {
            repo,
            failed: RefCell::new(None),
        }
    }

    pub(crate) fn has_failed(&self) -> bool {
        self.failed.borrow().is_some()
    }

    fn fails(&self, why: String) {
        self.failed.borrow_mut().get_or_insert(why);
    }

    fn known<T>(&self, found: Result<T, git2::Error>) -> Option<T> {
        found.map_err(|err| self.fails(err.to_string())).ok()
    }

    /// Whether `commit` is in the history of `of`.
    fn has(&self, of: Oid, commit: Oid) -> bool {
        of == commit
            || self.known(self.repo.graph_descendant_of(of, commit)) == Some(true)
    }

    fn log_of(&self, name: &str) -> Vec<Entry> {
        self.known(read_log(self.repo, name)).unwrap_or_default()
    }
}

/// What a commit changes, wherever it is.
#[derive(PartialEq, Eq, Hash, Clone)]
struct Content {
    patch: Oid,
    /// libgit2 tells neither the bytes of binary files apart nor the modes.
    others: Vec<(PathBuf, Oid, Oid, u32, u32)>,
}

/// The commits of a default branch by what they change, as far as it is read.
struct ChangedBy {
    tip: Oid,
    left: vec::IntoIter<Oid>,
    by_content: HashMap<Content, Vec<Oid>>,
}

/// How far the commits of a branch are looked for in a default one.
struct Compared {
    /// Its head, and the tip of the default one.
    is_of: (Oid, Oid),
    left: vec::IntoIter<Oid>,
    has_any: bool,
    without_content: Vec<Oid>,
}

/// The commits that a default branch lacks, with their parents.
struct Lacking {
    short: String,
    tip: Oid,
    name: String,
    commits: HashMap<Oid, Vec<Oid>>,
}

impl Lacking {
    /// Those that `from` has.
    fn of(&self, from: Oid) -> HashSet<Oid> {
        let mut found = HashSet::new();
        let mut left = vec![from];
        while let Some(commit) = left.pop() {
            if let Some(parents) = self.commits.get(&commit)
                && found.insert(commit)
            {
                left.extend(parents);
            }
        }
        found
    }

    /// Those that a branch had at `commit`, which can be in none any more.
    fn had_at(&self, repo: &Reads, commit: Oid) -> HashSet<Oid> {
        if self.commits.contains_key(&commit) {
            return self.of(commit);
        }
        let had = walk(repo, commit, self.tip).and_then(|had| had.collect());
        repo.known(had).unwrap_or_default()
    }

    /// Where `from`, which has `own` alone, parted. None if they have nothing in common.
    fn parting(&self, repo: &Reads, from: Oid, own: &HashSet<Oid>) -> Option<Oid> {
        if own.is_empty() {
            return Some(from);
        }
        let parents = own.iter().flat_map(|commit| &self.commits[commit]);
        let edge: HashSet<_> = parents.filter(|of| !own.contains(of)).collect();
        match edge.len() {
            0 => None,
            1 => edge.into_iter().next().copied(),
            _ => repo.known(if_there(repo.merge_base(from, self.tip)))?,
        }
    }
}

/// Where a head parts from the default branch.
#[derive(Clone)]
struct Parted<'a> {
    from: &'a Lacking,
    own: Rc<HashSet<Oid>>,
    commit: Oid,
}

/// By `find_base`'s rule: the one that lacks the fewest commits, the first where several do. Only
/// from those that are `base`, if one is.
fn parted<'a>(
    repo: &Reads,
    lacking: &'a [Lacking],
    branch: Option<&str>,
    base: Option<&Base>,
    head: Oid,
) -> Option<Parted<'a>> {
    let mut nearest: Option<Parted> = None;
    let base = base.filter(|base| is_default(lacking, base));
    for from in lacking {
        if branch == Some(&from.name)
            || base.is_some_and(|base| !base.is(&from.name))
        {
            continue;
        }
        let own = from.of(head);
        if nearest
            .as_ref()
            .is_some_and(|nearest| nearest.own.len() <= own.len())
        {
            continue;
        }
        if let Some(commit) = from.parting(repo, head, &own) {
            nearest = Some(Parted {
                from,
                own: Rc::new(own),
                commit,
            });
        }
    }
    nearest
}

fn is_default(lacking: &[Lacking], base: &Base) -> bool {
    lacking.iter().any(|from| base.is(&from.name))
}

/// Where the work of `branch` parted from the base of its pull request, by what that branch is here
/// and at its remotes: from the one that the work is nearest to, as one can have commits that are not
/// pushed or not fetched. By the commit that GitHub names where no remote has it. None if neither is
/// here, and where the base has all of the work. With how many commits it has since.
fn parted_from_base(
    repo: &Reads,
    branch: &str,
    head: Oid,
    base: &Base,
) -> Result<Option<(usize, ReviewBase, Oid)>> {
    let tip_of = |full: String| {
        let found = repo.known(if_there(repo.find_reference(&full)))??;
        Some((full, repo.known(found.peel_to_commit())?.id()))
    };
    let here = format!("refs/heads/{}", base.name);
    let mut all: Vec<_> = base.at_remotes().filter_map(tip_of).collect();
    if all.is_empty()
        && let Ok(commit) = Oid::from_str(&base.commit)
        && repo.find_commit(commit).is_ok()
    {
        all.push((here.clone(), commit));
    }
    if here != branch
        && let Some(here) = tip_of(here)
    {
        all.insert(0, here);
    }
    let mut nearest: Option<(usize, ReviewBase, Oid)> = None;
    for (full, tip) in all {
        let Some(commit) = fork_point(repo, head, &full, tip)? else {
            continue;
        };
        let (ahead, _) = repo.graph_ahead_behind(head, commit)?;
        if nearest.as_ref().is_none_or(|(known, ..)| ahead < *known) {
            nearest = Some((ahead, ReviewBase::Named(full), commit));
        }
    }
    Ok(nearest.filter(|(ahead, ..)| *ahead > 0))
}

/// Where the work of `head` parted from the branch `base` that it was made of: the newest commit it
/// has that is, or by git's log was, the last one of that branch. As `git merge-base --fork-point`,
/// and the merge base where that finds none. Of several, one that the default branch lacks.
pub(crate) fn fork_point(
    repo: &Reads,
    head: Oid,
    base: &str,
    tip: Oid,
) -> Result<Option<Oid>> {
    let mut own = repo.revwalk()?;
    own.set_sorting(Sort::TOPOLOGICAL)?;
    own.push(head)?;
    own.hide(tip)?;
    let own = own.collect::<Result<Vec<_>, _>>()?;
    let commits = own.iter().copied().collect();
    let was_at = was_at(repo, &repo.log_of(base), &commits);
    let mut found: Vec<_> = own
        .into_iter()
        .filter(|commit| was_at.contains_key(commit))
        .collect();
    if let Some(bases) = if_there(repo.merge_bases(head, tip))? {
        found.extend(bases.iter());
    }
    if found.len() < 2 {
        return Ok(found.pop());
    }
    let mut defaults = all_default_branches(repo)?;
    defaults.retain(|(name, ..)| name != base);
    let is_own =
        |commit: &&Oid| !defaults.iter().any(|(.., tip)| repo.has(*tip, **commit));
    let own = found.iter().find(is_own).copied();
    Ok(own.or(found.first().copied()))
}

/// The [`fork_point`] of a head by what is read of the commits already, from a branch with this log
/// and these commits. None where there is more than one to choose from.
fn known_fork_point(
    parted: &Parted,
    head: Oid,
    log: &HashMap<Oid, FirstAt>,
    of_tip: &HashSet<Oid>,
) -> Option<Oid> {
    let alone = || parted.own.iter().filter(|commit| !of_tip.contains(*commit));
    let mut was_at = alone().filter(|commit| log.contains_key(*commit));
    if let Some(commit) = was_at.next() {
        return was_at.next().is_none().then_some(*commit);
    }
    if of_tip.contains(&head) {
        return Some(head);
    }
    let parents = alone().flat_map(|commit| &parted.from.commits[commit]);
    let common: HashSet<_> =
        parents.filter(|parent| of_tip.contains(*parent)).collect();
    let mut common = common.into_iter();
    common.next().filter(|_| common.next().is_none()).copied()
}

/// Whether every default branch lacks `commit`, but for the one that is `base`.
fn is_in_no_default(lacking: &[Lacking], base: &str, commit: &Oid) -> bool {
    let mut others = lacking.iter().filter(|of| of.name != base);
    others.all(|of| of.commits.contains_key(commit))
}

/// When a branch was first at a commit, and whether it only came to it, as by a reset, so that the
/// commit was made elsewhere. The least of all branches is the one whose commit it is.
type FirstAt = (i64, bool);

/// Those of `commits` that a branch was at by its log, but for those that it went back from: they are
/// not its own any more unless it has them again.
fn was_at(
    repo: &Reads,
    log: &[Entry],
    commits: &HashSet<Oid>,
) -> HashMap<Oid, FirstAt> {
    let went_back = |(from, to): &(Oid, Oid)| {
        // Nearly all go on by one commit, and this reads nothing that is not known.
        let after = repo.known(repo.find_commit(*to));
        let goes_on =
            after.is_some_and(|after| after.parent_ids().any(|of| of == *from));
        from != to && !goes_on && repo.has(*from, *to)
    };
    let mut found: HashMap<Oid, FirstAt> = HashMap::new();
    let mut went_back_to: Vec<Oid> = Vec::new();
    // Those between the last one that was asked for and this one, which most logs have many of.
    let mut moves = Vec::new();
    let mut after: Option<Oid> = None;
    // The newest entry is the first.
    for entry in log {
        moves.extend(after.replace(entry.new).map(|after| (entry.new, after)));
        if !commits.contains(&entry.new) {
            continue;
        }
        let first = (entry.at, came_to(entry));
        if let Some(known) = found.get_mut(&entry.new) {
            *known = first.min(*known);
            continue;
        }
        let back = moves.drain(..).filter(went_back).map(|(_, to)| to);
        went_back_to.extend(back);
        let was_left = went_back_to.iter().any(|to| repo.has(entry.new, *to));
        if !was_left || repo.has(log[0].new, entry.new) {
            found.insert(entry.new, first);
        }
    }
    found
}

/// Where a branch, or a HEAD that is on none, began last by its log: as it was made, rebased, or moved
/// to a commit that did not come of its own. What it has taken in since is none of what it stands on.
struct Began {
    /// The commit that it had then.
    with: Oid,
    at: i64,
}

impl Began {
    /// None if the log does not tell.
    fn from_log(repo: &Reads, log: &[Entry]) -> Option<Self> {
        // As git has it for `rebase`, `pull --rebase`, and the branches between with `--update-refs`.
        // Those of HEAD have "checkout" and "rebase (start)".
        let begins = [
            "branch: created",
            "branch: copied",
            "rebase finished:",
            "rewritten during rebase",
            "checkout:",
            "rebase (start)",
        ];
        // Those go on from where it is, but for one that is amended, which stands where it stood.
        let go_on = ["commit", "merge ", "pull", "cherry-pick", "revert", "am:"];
        let starts = |words: &str, all: &[&str]| {
            all.iter().any(|start| words.starts_with(start))
        };
        // The newest entry is the first.
        let mut began = log.iter().position(|entry| {
            // That of a new worktree has no words.
            entry.old.is_zero()
                || starts(&entry.words.to_lowercase(), &begins)
                || entry.words.contains(" (finish): ")
        });
        for n in (0..began.unwrap_or(log.len())).rev() {
            let (entry, words) = (&log[n], log[n].words.to_lowercase());
            let since = &log[n + 1..log.len().min(began.unwrap_or(log.len()) + 1)];
            let Some(before) = since.first().filter(|_| !starts(&words, &go_on))
            else {
                continue;
            };
            let is_set_at_first = || {
                starts(&words, &["reset:", "branch: reset"]) && began == Some(n + 1)
            };
            if (!repo.has(entry.new, before.new) || is_set_at_first())
                && !since.iter().any(|before| repo.has(before.new, entry.new))
            {
                began = Some(n);
            }
        }
        began.map(|n| Self {
            with: log[n].new,
            at: log[n].at,
        })
    }
}

/// Whether the commit was there before the branch was at it.
fn came_to(entry: &Entry) -> bool {
    let words = entry.words.to_lowercase();
    let made_elsewhere = ["branch: reset", "reset:"];
    // The first entry can be that of a fetch, which has "storing head".
    entry.old.is_zero()
        || made_elsewhere.iter().any(|start| words.starts_with(start))
        || words.trim_end().ends_with("fast-forward")
}

fn short_of(branch: &str) -> &str {
    branch.strip_prefix("refs/heads/").unwrap_or(branch)
}

impl Looker {
    pub(crate) fn new(workspace: &Path) -> Self {
        Self {
            workspace: workspace.to_path_buf(),
            bases: HashMap::new(),
            at_github: Bases::default(),
            has_news: true,
            refs: None,
            files: None,
            repository: PathBuf::new(),
            rows: Vec::new(),
            worktrees: HashMap::new(),
            looks: 0,
            lines_of_default: HashMap::new(),
            begun: HashMap::new(),
            guessed: HashSet::new(),
            is_one_away: false,
            has_gaps: false,
            gaps: Failing::default(),
            is_in_by_content: HashMap::new(),
            not_compared: HashMap::new(),
            is_to_arrange: false,
            contents: HashMap::new(),
            own_merges: HashMap::new(),
            changed_by: None,
            compared: None,
            counts: HashMap::new(),
            is_all: false,
            told_is_all: false,
            told: None,
            refs_read: ReadAt::default(),
            told_error: None,
            failing_since: None,
            failing: Failing::default(),
            nameless: Failing::default(),
            #[cfg(test)]
            counted: 0,
            #[cfg(test)]
            walked: 0,
            #[cfg(test)]
            late: Duration::ZERO,
            #[cfg(test)]
            reads: None,
        }
    }

    /// The local branches as they are now, with the bases that a person chose.
    pub(crate) fn branches(
        workspace: &Path,
        bases: HashMap<WorkId, ReviewBase>,
        at_github: Bases,
        by_content: &HashSet<WorkId>,
    ) -> Result<Vec<Branch>> {
        let mut looker = Self {
            bases,
            at_github,
            ..Self::new(workspace)
        };
        looker.look_at_branches()?;
        let repo = WorkspaceRepository::open(workspace)?.repo;
        let mut is_in = HashSet::new();
        for n in 0..looker.rows.len() {
            let row = &looker.rows[n];
            if by_content.contains(&row.id)
                && let (Merged::ByContentOf(tip), Some(head)) =
                    (row.merged, row.head)
                && looker.is_in_by_content(&repo, head, tip, &|| false)?
                    == Some(true)
            {
                is_in.insert(head);
            }
        }
        let Self { rows, refs, .. } = &looker;
        let refs = refs.as_ref().expect("they were looked at");
        let repo = Reads::new(&repo);
        let is_in_another = |name: &str, tip: Oid| {
            let mut others =
                refs.defaults.iter().filter(|(other, ..)| other != name);
            others.any(|(.., of)| repo.has(*of, tip))
        };
        let found = refs.branches.iter().filter_map(|(name, tip)| {
            let id = WorkId::Branch(name.clone());
            let row = rows.iter().find(|row| row.id == id)?;
            let in_default = match row.merged {
                Merged::By(_) => InDefault::Merged,
                Merged::No if is_in_another(name, *tip) => InDefault::OnLine,
                Merged::No => InDefault::Apart,
                Merged::ByContentOf(_) if is_in.contains(tip) => {
                    InDefault::ByContent
                }
                Merged::ByContentOf(of) => {
                    let mut all = refs.defaults.iter();
                    let default = all.find(|(.., tip)| *tip == of)?;
                    InDefault::Lacks(default.1.clone())
                }
            };
            let on_it = ReviewBase::Named(name.clone());
            let below = rows.iter().filter(|row| row.base == on_it);
            Some(Branch {
                id,
                tip: *tip,
                is_default: row.is_default,
                in_default,
                below: below.map(|row| row.short.clone()).collect(),
            })
        });
        let found = found.collect();
        if let Some(why) = repo.failed.take() {
            anyhow::bail!(why);
        }
        Ok(found)
    }

    /// The answer to the app, with all that is known by now.
    fn all(&mut self) -> CoreNotification {
        let mut list = self.list();
        list.sort_by_key(|work| Reverse(work.changed));
        let told = list.iter().map(|work| (work.id.clone(), work.clone()));
        self.told = Some(told.collect());
        self.told_is_all = self.is_all;
        CoreNotification::AllWork {
            all: Ok(AllWork {
                repository: self.repository.clone(),
                list,
                is_all: self.is_all,
            }),
            now: seconds_since_1970(),
        }
    }

    /// Tells why nothing is found, if the app asks for it or has not heard it yet.
    fn tell_error(
        &mut self,
        err: &anyhow::Error,
        is_asked: bool,
        core_rpc: &CoreRpcHandler,
    ) {
        self.failing.says(format!("{err:?}"));
        let begun = *self.failing_since.get_or_insert_with(Instant::now);
        // What is not found can also be a branch that git deletes just now.
        let error = match WorkspaceRepository::open(&self.workspace) {
            Err(err) if is_no_repository(&err) => ReviewError::NoRepository,
            _ => ReviewError::Git(git_message(err)),
        };
        let stays =
            error == ReviewError::NoRepository || begun.elapsed() >= FAILS_FOR;
        if !is_asked && (!stays || self.told_error.as_ref() == Some(&error)) {
            return;
        }
        self.told_error = Some(error.clone());
        if error == ReviewError::NoRepository {
            self.is_all = false;
        }
        // All is told once there is a repository again.
        self.told = None;
        self.refs = None;
        core_rpc.notification(CoreNotification::AllWork {
            all: Err(error),
            now: seconds_since_1970(),
        });
    }

    fn tell_changes(&mut self, core_rpc: &CoreRpcHandler) {
        if self.refs.is_none() {
            return;
        }
        if self.is_to_arrange
            && let Some(files) = self.files.take()
        {
            self.arrange_again(&files.repo);
            self.files = Some(files);
        }
        if self.told.is_none() {
            core_rpc.notification(self.all());
            return;
        }
        let list = self.list();
        let told = self.told.as_mut().expect("it was answered");
        let there: HashSet<_> = list.iter().map(|work| work.id.clone()).collect();
        let gone: Vec<_> = told
            .keys()
            .filter(|id| !there.contains(id))
            .cloned()
            .collect();
        for id in &gone {
            told.remove(id);
        }
        let mut changed = Vec::new();
        for work in list {
            let is_as_told = told.get(&work.id).is_some_and(|before| {
                let read = work.read;
                work == ListedWork {
                    read,
                    ..before.clone()
                }
            });
            if !is_as_told {
                told.insert(work.id.clone(), work.clone());
                changed.push(work);
            }
        }
        let is_news = self.told_is_all != self.is_all;
        if !changed.is_empty() || !gone.is_empty() || is_news {
            self.told_is_all = self.is_all;
            core_rpc.notification(CoreNotification::WorkChanged {
                changed,
                gone,
                is_all: self.is_all,
                now: seconds_since_1970(),
            });
        }
    }

    fn list(&self) -> Vec<ListedWork> {
        let listed = |row: &Row| {
            let folder = row.worktree.as_ref();
            let looked = folder.and_then(|folder| self.worktrees.get(folder));
            if !row.has_commits && !looked.is_some_and(|looked| looked.has_changes) {
                return None;
            }
            let stands_on = self.stands_on_of(row);
            let has_changes = looked.is_some_and(|looked| looked.has_changes);
            let (lines, content, read) = match looked {
                // Its files can have been compared with those of another branch.
                Some(looked) if looked.with == self.commits_of(row) => {
                    (looked.lines, looked.content.clone(), looked.read)
                }
                None if folder.is_none() => {
                    let counted = |commit| self.counts.get(&(commit?, row.head?));
                    let lines = counted(self.commit_of(row));
                    let content = counted(self.own_commit_of(row));
                    (
                        lines.and_then(|of| of.lines),
                        content.and_then(|of| of.content.clone()),
                        self.refs_read,
                    )
                }
                _ => (None, None, ReadAt::default()),
            };
            // Those of before stay till there are others.
            let lines = lines
                .or_else(|| self.told.as_ref()?.get(&row.id).and_then(|w| w.lines));
            Some(ListedWork {
                id: row.id.clone(),
                name: row.name.clone(),
                short: row.short.clone(),
                worktree: row.worktree.clone(),
                is_this_windows: row.is_this_windows,
                has_commits: row.own.is_some(),
                is_default: row.is_default,
                title: row.own.clone().flatten(),
                stands_on,
                changed: row
                    .time
                    .max(looked.and_then(|looked| looked.newest))
                    .unwrap_or_default(),
                is_merged: self.is_in_default(row) && !has_changes,
                has_changes,
                lines,
                content,
                read,
            })
        };
        self.rows.iter().filter_map(listed).collect()
    }

    fn stands_on_of(&self, row: &Row) -> StandsOn {
        let commit = self.commit_of(row).flatten();
        let base = match (row.merged, commit) {
            // By git the default branch has none of these commits.
            (Merged::ByContentOf(_), Some(commit)) if self.goes_on(row) => {
                ReviewBase::Named(commit.to_string())
            }
            _ => row.base.clone(),
        };
        StandsOn {
            base,
            short: row.base_short.clone(),
            commit: commit.map(|commit| commit.to_string()),
        }
    }

    /// What a review of the workspace's own work compares with, by what is found so far of what the
    /// default branch has. It is what the entry stands on, but for work that is merged: that has
    /// nothing left to review but what is not committed.
    pub(crate) fn stands_on(&mut self) -> Result<Option<StandsOn>> {
        self.look_at_branches()?;
        let files = WorkspaceRepository::open(&self.workspace)?;
        self.fill_gaps(&files.repo);
        Ok(self.own_stands_on(&files.repo))
    }

    fn own_stands_on(&mut self, repo: &Repository) -> Option<StandsOn> {
        if self.is_to_arrange {
            self.arrange_again(repo);
        }
        let n = self.own_row()?;
        // Without a commit of its own, at the last one of a branch.
        let below = self.row_below(n);
        let at = below.filter(|lower| self.rows[*lower].head == self.rows[n].head);
        if at.is_none() && !self.is_in_default(&self.rows[n]) {
            return Some(self.stands_on_of(&self.rows[n]));
        }
        self.look_at_worktree(n);
        let row = &self.rows[n];
        let looked = row.worktree.as_ref().and_then(|of| self.worktrees.get(of));
        let has_changes = looked.is_some_and(|looked| looked.has_changes);
        if let Some(lower) = at {
            let of = if has_changes { n } else { lower };
            return Some(self.stands_on_of(&self.rows[of]));
        }
        let (base, short) = match has_changes {
            true => (ReviewBase::Named("HEAD".into()), "HEAD".to_string()),
            false => (row.base.clone(), row.base_short.clone()),
        };
        let commit = row.head.map(|head| head.to_string());
        Some(StandsOn {
            base,
            short,
            commit,
        })
    }

    /// As [`Self::stands_on`], once it is found out whether the default branch has the changes of the
    /// work, or of what that stands on. The first time reads many commits, and ends without an answer
    /// once `is_to_stop`: the next time goes on from there.
    pub(crate) fn settle(
        &mut self,
        is_to_stop: &dyn Fn() -> bool,
    ) -> Result<Settled> {
        self.look_at_branches()?;
        let files = WorkspaceRepository::open(&self.workspace)?;
        self.fill_gaps(&files.repo);
        // One that could not be compared is tried once more.
        let mut is_tried = false;
        loop {
            let all = self.to_compare_for_own();
            let is_known = |of: &&_| self.is_in_by_content.contains_key(*of);
            let unknown = all.iter().find(|of| !is_known(of)).copied();
            let next = unknown.or_else(|| {
                let is_first = !std::mem::replace(&mut is_tried, true);
                self.longest_not_compared(&all).filter(|_| is_first)
            });
            let Some((head, tip)) = next else {
                break;
            };
            if !self.find_in_default(&files.repo, head, tip, is_to_stop) {
                return Ok(Settled::Stopped);
            }
            if self.is_to_arrange {
                self.arrange_again(&files.repo);
            }
        }
        Ok(Settled::On(self.own_stands_on(&files.repo)))
    }

    /// Whether [`Self::settle`] can find more though nothing has changed.
    pub(crate) fn has_failed(&self) -> bool {
        // What is not for the workspace's own work, as of a commit that it was at, is not tried again.
        let own = self.to_compare_for_own();
        self.is_one_away
            || self.has_gaps
            || self.longest_not_compared(&own).is_some()
    }

    /// The last commits of the workspace's own work and of what it stands on, each with that of the
    /// default branch that can have all of it.
    fn to_compare_for_own(&self) -> Vec<(Oid, Oid)> {
        let own = self.own_row();
        let lower = own.and_then(|own| self.row_below(own));
        let lowest = lower.and_then(|lower| self.row_below(lower));
        let all = [own, lower, lowest].into_iter().flatten();
        let all = all.filter_map(|n| {
            let row = &self.rows[n];
            match (row.merged, row.head) {
                (Merged::ByContentOf(tip), Some(head)) => Some((head, tip)),
                _ => None,
            }
        });
        all.collect()
    }

    fn longest_not_compared(&self, all: &[(Oid, Oid)]) -> Option<(Oid, Oid)> {
        let failed = all
            .iter()
            .filter_map(|of| Some((self.not_compared.get(of)?.look, *of)));
        failed.min().map(|(_, of)| of)
    }

    /// That of the branch that it stands on.
    fn row_below(&self, n: usize) -> Option<usize> {
        let ReviewBase::Named(lower) = &self.rows[n].base else {
            return None;
        };
        let is_it =
            |row: &Row| matches!(&row.id, WorkId::Branch(name) if name == lower);
        self.rows.iter().position(is_it)
    }

    fn own_row(&self) -> Option<usize> {
        let mut trees = self.refs.iter().flat_map(|refs| &refs.worktrees);
        let tree = trees.find(|tree| tree.is_this_windows)?;
        let at = |of: &dyn Fn(&Row) -> bool| self.rows.iter().position(of);
        let is_in_it = |row: &Row| row.worktree.as_ref() == Some(&tree.folder);
        // Of two on one branch one alone has an entry.
        at(&is_in_it).or_else(|| at(&|row| row.name == tree.name))
    }

    /// Whether the default branch has all that `row` has committed.
    fn is_in_default(&self, row: &Row) -> bool {
        match (row.merged, row.head) {
            (Merged::By(_), _) => true,
            (Merged::ByContentOf(tip), Some(head)) => {
                self.is_in_by_content.get(&(head, tip)) == Some(&true)
            }
            _ => false,
        }
    }

    /// Whether what is in its worktree goes on from what the default branch has.
    fn goes_on(&self, row: &Row) -> bool {
        let looked = row.worktree.as_ref().and_then(|of| self.worktrees.get(of));
        looked.is_some_and(|looked| looked.has_changes)
            && self.is_in_default(row)
            && !self.bases.contains_key(&row.id)
    }

    /// The commit that the lines of `row` are counted from, or None if that is not found yet.
    fn commit_of(&self, row: &Row) -> Option<Option<Oid>> {
        if self.goes_on(row) {
            return Some(row.head);
        }
        match (row.merged, row.head) {
            (Merged::By(_), Some(head)) if row.base == ReviewBase::Automatic => {
                self.begun.get(&head).copied()
            }
            _ => Some(row.commit),
        }
    }

    /// The same against the base that `row` has by itself.
    fn own_commit_of(&self, row: &Row) -> Option<Option<Oid>> {
        row.own_commit.or_else(|| self.commit_of(row))
    }

    /// What the files of its worktree are compared with.
    fn commits_of(
        &self,
        row: &Row,
    ) -> Option<(Option<Oid>, Option<Oid>, Option<Oid>)> {
        Some((row.head, self.commit_of(row)?, self.own_commit_of(row)?))
    }

    /// Finds the rows, if a branch or a worktree is another than it was.
    fn look_at_branches(&mut self) -> Result<()> {
        let files = WorkspaceRepository::open(&self.workspace)?;
        let reading = Reading::begin();
        let refs = self.read_refs(&files)?;
        let read = reading.end();
        if self.refs.as_ref() == Some(&refs) {
            self.refs_read = read;
            self.has_found();
            return Ok(());
        }
        let common = files.repo.commondir();
        self.repository = without_links(common);
        self.arrange(&files.repo, &refs)?;
        self.worktrees.retain(|folder, _| {
            refs.worktrees.iter().any(|tree| tree.folder == *folder)
        });
        self.refs = Some(refs);
        self.refs_read = read;
        self.has_found();
        Ok(())
    }

    fn has_found(&mut self) {
        self.told_error = None;
        self.failing_since = None;
        self.failing = Failing::default();
    }

    fn read_refs(&mut self, files: &WorkspaceRepository) -> Result<Refs> {
        let repo = &files.repo;
        let mut branches = Vec::new();
        let mut is_one_away = false;
        for branch in repo.references_glob("refs/heads/*")? {
            let branch = branch?;
            let commit = last_commit(repo, &branch);
            is_one_away |= commit.is_err();
            // One can name what is no commit, or be in a name that is no UTF-8.
            if let (Ok(name), Ok(Some(commit))) = (branch.name(), commit) {
                branches.push((name.to_string(), commit));
            }
        }
        branches.sort();
        let mut worktrees = Vec::new();
        self.nameless.begin();
        let mut add = |repo: &Repository, folder: PathBuf, is_this_windows| {
            let name = match name_of(repo) {
                Ok(name) => name,
                Err(err) => {
                    is_one_away = true;
                    self.nameless.says(format!("{}: {err}", folder.display()));
                    return;
                }
            };
            let head = repo.head().and_then(|head| head.peel_to_commit());
            worktrees.push(Worktree {
                folder,
                is_this_windows,
                name,
                head: head.ok().map(|head| head.id()),
            });
        };
        add(repo, files.path_of(Path::new("")), true);
        let own = without_links(repo.path());
        let mut add_other = |other: Repository| {
            if without_links(other.path()) != own
                && !is_being_made(other.path())
                && let Some(folder) = other.workdir()
                && folder.is_dir()
            {
                add(&other, folder.components().collect(), false);
            }
        };
        if repo.is_worktree()
            && let Ok(main) = Repository::open(repo.commondir())
        {
            add_other(main);
        }
        for known in Known::all(repo.commondir()) {
            if known.is_there()
                && let Ok(other) = Repository::open(&known.folder)
            {
                add_other(other);
            }
        }
        let (defaults, defaults_away) = default_branches(repo)?;
        self.is_one_away = is_one_away || !defaults_away.is_empty();
        Ok(Refs {
            branches,
            defaults,
            worktrees,
            bases: self.bases.clone(),
            at_github: self.at_github.clone(),
        })
    }

    fn arrange_again(&mut self, repo: &Repository) {
        if let Some(refs) = self.refs.clone()
            && let Err(err) = self.arrange(repo, &refs)
        {
            self.gaps.says(format!("{err:?}"));
        }
    }

    /// Finds again what was found without all that it takes.
    fn fill_gaps(&mut self, repo: &Repository) {
        if !self.has_gaps {
            return;
        }
        for head in std::mem::take(&mut self.guessed) {
            self.begun.remove(&head);
        }
        self.arrange_again(repo);
        self.find_begun(repo);
    }

    /// Without what cannot be read, if that is not all.
    fn arrange(&mut self, repo: &Repository, refs: &Refs) -> Result<()> {
        self.gaps.begin();
        // Where the work of one began is not found anew by this.
        self.has_gaps = !self.guessed.is_empty();
        let Err(err) = self.arrange_all(repo, refs) else {
            return Ok(());
        };
        self.has_gaps = true;
        let can_be_read = |head: Oid| -> Result<bool> {
            let mut walk = repo.revwalk()?;
            walk.push(head)?;
            for (.., tip) in &refs.defaults {
                walk.hide(*tip)?;
            }
            Ok(walk.all(|commit| commit.is_ok()))
        };
        let can_be_read = |head: Oid| can_be_read(head).unwrap_or(false);
        let mut rest = refs.clone();
        rest.branches.retain(|(_, tip)| can_be_read(*tip));
        rest.worktrees
            .retain(|tree| tree.head.is_none_or(can_be_read));
        let count = |refs: &Refs| {
            let trees = refs.worktrees.iter().filter(|tree| tree.head.is_some());
            refs.branches.len() + trees.count()
        };
        if [0, count(refs)].contains(&count(&rest)) {
            return Err(err);
        }
        self.gaps.says(format!("{err:?}"));
        self.arrange_all(repo, &rest)
    }

    fn arrange_all(&mut self, repo: &Repository, refs: &Refs) -> Result<()> {
        let repo = &Reads::new(repo);
        self.is_to_arrange = false;
        let mut heads: HashSet<Oid> =
            refs.branches.iter().map(|(_, tip)| *tip).collect();
        heads.extend(refs.worktrees.iter().filter_map(|tree| tree.head));
        let mut lacking = Vec::new();
        for (name, short, tip) in &refs.defaults {
            let mut walk = repo.revwalk()?;
            for head in &heads {
                walk.push(*head)?;
            }
            walk.hide(*tip)?;
            let mut commits = HashMap::new();
            for commit in walk {
                let commit = commit?;
                let parents = repo.find_commit(commit)?.parent_ids().collect();
                commits.insert(commit, parents);
            }
            lacking.push(Lacking {
                short: short.clone(),
                tip: *tip,
                name: name.clone(),
                commits,
            });
            self.extend_line(repo, *tip);
        }
        let tips: HashSet<_> = refs.defaults.iter().map(|(.., tip)| *tip).collect();
        self.go_on_to(repo, &tips);

        let mut rows = Vec::new();
        // Of what is compared, and of the last commits. While git rebases a branch they differ.
        let mut partings = Vec::new();
        let mut of_tips = Vec::new();
        for (name, tip) in &refs.branches {
            let of = WorkName::Branch(name.clone());
            // Two can be on one branch, by force. This window's comes first.
            let tree = refs.worktrees.iter().find(|tree| tree.name == of);
            let base = refs.at_github.get(name);
            let of_tip = parted(repo, &lacking, Some(name), base, *tip);
            let merged = match &of_tip {
                Some(parted) if parted.own.is_empty() => {
                    let is_on_line = refs.defaults.iter().any(|(other, _, of)| {
                        let line = self.lines_of_default.get(of);
                        other != name
                            && line.is_some_and(|line| line.places.contains_key(tip))
                    });
                    match is_on_line {
                        true => Merged::No,
                        false => Merged::By(parted.from.tip),
                    }
                }
                Some(parted) => Merged::ByContentOf(parted.from.tip),
                None => Merged::No,
            };
            let commit = repo.find_commit(*tip)?;
            let has_commits = merged != Merged::No;
            let head = tree.and_then(|tree| tree.head).unwrap_or(*tip);
            let of_head = match head == *tip {
                true => of_tip.clone(),
                false => parted(repo, &lacking, Some(name), base, head),
            };
            rows.push(Row {
                id: WorkId::Branch(name.clone()),
                name: of,
                short: short_of(name).to_string(),
                worktree: tree.map(|tree| tree.folder.clone()),
                is_this_windows: tree.is_some_and(|tree| tree.is_this_windows),
                own: None,
                time: Some(commit.time().seconds()),
                head: Some(head),
                has_commits,
                is_default: refs
                    .defaults
                    .iter()
                    .any(|(full, ..)| name_of_default(full) == short_of(name)),
                merged,
                base: ReviewBase::Automatic,
                base_short: String::new(),
                commit: None,
                own_commit: None,
                is_by_github: base.is_some_and(|base| is_default(&lacking, base)),
            });
            partings.push(of_head);
            of_tips.push(of_tip);
        }
        for tree in &refs.worktrees {
            let is_known =
                |name: &str| refs.branches.iter().any(|(of, _)| of == name);
            let (id, short, has_commits) = match (&tree.name, tree.head) {
                (WorkName::Branch(name), _) if is_known(name) => continue,
                // One that has no commit yet.
                (WorkName::Branch(name), _) => (
                    WorkId::Branch(name.clone()),
                    short_of(name).to_string(),
                    false,
                ),
                (WorkName::Commit(_), head) => {
                    let name = tree.folder.file_name().unwrap_or_default();
                    (
                        WorkId::Worktree(without_links(&tree.folder)),
                        name.to_string_lossy().into_owned(),
                        head.is_some_and(|head| {
                            repo.known(is_in_no_branch(repo, head)) == Some(true)
                        }),
                    )
                }
            };
            if rows.iter().any(|row: &Row| row.id == id) {
                continue;
            }
            let commit = tree.head.map(|head| repo.find_commit(head)).transpose()?;
            rows.push(Row {
                id,
                name: tree.name.clone(),
                short,
                worktree: Some(tree.folder.clone()),
                is_this_windows: tree.is_this_windows,
                own: None,
                time: commit.as_ref().map(|commit| commit.time().seconds()),
                head: tree.head,
                has_commits,
                is_default: false,
                merged: Merged::No,
                base: ReviewBase::Automatic,
                base_short: String::new(),
                commit: None,
                own_commit: None,
                is_by_github: false,
            });
            partings.push(
                tree.head
                    .and_then(|head| parted(repo, &lacking, None, None, head)),
            );
        }
        for (row, parted) in rows.iter_mut().zip(&partings) {
            (row.base_short, row.commit) = match parted {
                Some(parted) => (parted.from.short.clone(), Some(parted.commit)),
                None => ("HEAD".to_string(), row.head),
            };
        }
        for (row, (name, _)) in rows.iter_mut().zip(&refs.branches) {
            let (Some(base), Some(head)) = (refs.at_github.get(name), row.head)
            else {
                continue;
            };
            // It parts from a default branch already. A state of that which is not among them can be
            // nearer: one here whose name is no usual one, or that of a repository that is no remote.
            let here = format!("refs/heads/{}", base.name);
            let is_among = || lacking.iter().any(|from| from.name == here);
            let is_here = || {
                let of = |(name, _): &(String, Oid)| name.cmp(&here);
                refs.branches.binary_search_by(of).is_ok()
            };
            if row.is_by_github
                && !base.remotes.is_empty()
                && (*name == here || !is_here() || is_among())
            {
                continue;
            }
            let ahead = match row.commit.filter(|_| row.is_by_github) {
                Some(commit) => repo.graph_ahead_behind(head, commit)?.0,
                None => usize::MAX,
            };
            if let Some((nearer, by, commit)) =
                parted_from_base(repo, name, head, base)?
                && nearer < ahead
            {
                if !row.is_by_github {
                    row.base = by;
                }
                row.base_short = base.name.clone();
                row.commit = Some(commit);
                row.is_by_github = true;
            }
        }
        self.stand_on_each_other(
            repo, refs, &mut rows, &partings, &of_tips, &lacking,
        )?;
        for row in &mut rows {
            let Some(base) = refs.bases.get(&row.id) else {
                continue;
            };
            match base {
                ReviewBase::Automatic => {}
                ReviewBase::Named(name) => {
                    // One that is gone is none any more.
                    let named = repo.known(commit_named(repo, name));
                    let Some((full, tip)) = named.flatten() else {
                        continue;
                    };
                    row.own_commit = Some(row.commit);
                    row.commit = match row.head {
                        Some(head) => {
                            Some(fork_point(repo, head, &full, tip)?.unwrap_or(tip))
                        }
                        None => Some(tip),
                    };
                    row.base = base.clone();
                    row.base_short = short_of(name).to_string();
                }
            }
        }
        for (row, parted) in rows.iter_mut().zip(&partings) {
            if row.has_commits {
                row.own = title_of_own(repo, row, parted.as_ref())?;
            }
        }
        rows.sort_by_key(|row| Reverse(row.time));
        self.rows = rows;
        // The rows of before have theirs till here.
        self.lines_of_default.retain(|tip, _| tips.contains(tip));
        if let Some(why) = repo.failed.take() {
            self.gaps.says(why);
            self.has_gaps = true;
        }
        Ok(())
    }

    /// What a default branch had it has as well with commits more.
    fn go_on_to(&mut self, repo: &Repository, tips: &HashSet<Oid>) {
        let is_in = self.is_in_by_content.iter().filter(|(_, is_in)| **is_in);
        let is_in: Vec<_> = is_in.map(|(commits, _)| *commits).collect();
        let before: HashSet<_> = is_in.iter().map(|(_, tip)| *tip).collect();
        for old in before {
            for new in tips {
                if repo.graph_descendant_of(*new, old).unwrap_or(false) {
                    let of_old = is_in.iter().filter(|(_, tip)| *tip == old);
                    let of_new = of_old.map(|(head, _)| ((*head, *new), true));
                    self.is_in_by_content.extend(of_new);
                }
            }
        }
    }

    /// Finds the branches that stand on others.
    fn stand_on_each_other(
        &self,
        repo: &Reads,
        refs: &Refs,
        rows: &mut [Row],
        partings: &[Option<Parted>],
        partings_of_tips: &[Option<Parted>],
        lacking: &[Lacking],
    ) -> Result<()> {
        let parted = partings.iter().flatten();
        let own = parted
            .flat_map(|parted| parted.own.iter().copied())
            .collect();
        let all_logs: Vec<_> = refs
            .branches
            .iter()
            .map(|(name, _)| repo.log_of(name))
            .collect();
        let logs: Vec<_> =
            all_logs.iter().map(|log| was_at(repo, log, &own)).collect();
        // Found for those alone that have commits of another.
        let began: Vec<OnceCell<Option<Began>>> =
            rows.iter().map(|_| OnceCell::new()).collect();
        let began = |n: usize| {
            let began = began[n].get_or_init(|| match all_logs.get(n) {
                Some(log) => Began::from_log(repo, log),
                None => {
                    let folder = rows[n].worktree.as_ref()?;
                    let own = repo.known(Repository::open(folder))?;
                    let log = repo.known(read_log(&own, "HEAD"))?;
                    Began::from_log(repo, &log)
                }
            });
            began.as_ref()
        };
        let mut first: HashMap<Oid, (FirstAt, usize)> = HashMap::new();
        for (n, log) in logs.iter().enumerate() {
            for (commit, at) in log {
                let this = (*at, n);
                let known = first.entry(*commit).or_insert(this);
                *known = this.min(*known);
            }
        }
        // The rows begin with the branches, in the same order.
        let is_lower = |n: usize| {
            matches!(rows[n].merged, Merged::ByContentOf(_))
                && !self.is_in_default(&rows[n])
        };
        let mut at: HashMap<Oid, Vec<usize>> = HashMap::new();
        for (commit, (_, n)) in &first {
            if is_lower(*n) {
                at.entry(*commit).or_default().push(*n);
            }
        }
        for (n, (_, tip)) in refs.branches.iter().enumerate() {
            if is_lower(n) {
                let at = at.entry(*tip).or_default();
                if !at.contains(&n) {
                    at.push(n);
                }
            }
        }
        let never = (i64::MAX, true);
        let mut has: HashMap<(Oid, Oid), usize> = HashMap::new();
        let mut stands: Vec<Option<usize>> = Vec::new();
        for (n, row) in rows.iter().enumerate() {
            let branch = refs.branches.get(n);
            let tip = branch.map(|(_, tip)| *tip);
            // A default branch stands on no work that it has taken in.
            let is_default = branch
                .is_some_and(|(name, _)| lacking.iter().any(|of| of.name == *name));
            let is_known = is_default || row.is_by_github;
            let Some(parted) = partings[n].as_ref().filter(|_| !is_known) else {
                stands.push(None);
                continue;
            };
            // While git rebases it the log is still that of before.
            let is_as_told = tip.is_none() || tip == row.head;
            let had = OnceCell::new();
            let had = |commit: &Oid, began: Oid| {
                let had = had.get_or_init(|| parted.from.had_at(repo, began));
                had.contains(commit)
            };
            let is_below = |lower: usize, commit: Oid| {
                let is_above = || {
                    tip.is_some_and(|tip| {
                        let of_lower = partings_of_tips[lower].as_ref();
                        of_lower.is_some_and(|of| of.own.contains(&tip))
                    })
                };
                if lower == n {
                    return false;
                }
                let Some(began) = began(n).filter(|_| is_as_told) else {
                    return !is_above();
                };
                let first = first.get(&commit);
                let is_first_here = first.is_some_and(|(_, first)| *first == n);
                // Of two that were made of one that is gone, none has made the commit.
                let is_made_here = first.is_some_and(|((_, came), _)| !came);
                !is_first_here
                    && had(&commit, began.with)
                    && !(tip == Some(commit) && !is_made_here && is_above())
            };
            // The nearest is the one that itself has the most of them, so no commit that another
            // branch was at has to be gone past.
            let mut best = None;
            let mut seen = HashSet::new();
            let mut left: Vec<_> = row.head.into_iter().collect();
            while let Some(commit) = left.pop() {
                let Some(parents) = parted.from.commits.get(&commit) else {
                    continue;
                };
                if !seen.insert(commit) {
                    continue;
                }
                let at = at.get(&commit).into_iter().flatten().copied();
                let mut lower =
                    at.filter(|lower| is_below(*lower, commit)).peekable();
                if lower.peek().is_none() {
                    left.extend(parents);
                    continue;
                }
                let has = *has
                    .entry((parted.from.tip, commit))
                    .or_insert_with(|| parted.from.of(commit).len());
                for lower in lower {
                    let first = logs[lower].get(&commit).copied().unwrap_or(never);
                    let this = (Reverse(has), first, lower);
                    if best.is_none_or(|best| this < best) {
                        best = Some(this);
                    }
                }
            }
            stands.push(best.map(|(.., lower)| lower));
        }
        // What a pull request says is certain. So where that has made a circle the first one gives way
        // that stands by its log.
        let by_github = |n: usize| {
            let (name, _) = refs.branches.get(n)?;
            let base = refs.at_github.get(name).filter(|_| rows[n].is_by_github)?;
            let here = format!("refs/heads/{}", base.name);
            refs.branches
                .binary_search_by(|(name, _)| name.cmp(&here))
                .ok()
        };
        for n in 0..all_logs.len() {
            let Some(mut at) = by_github(n) else {
                continue;
            };
            let mut first_by_log = None;
            let mut seen = HashSet::new();
            while at != n && seen.insert(at) {
                let next = by_github(at);
                if next.is_none() {
                    first_by_log = first_by_log.or(Some(at));
                }
                let Some(next) = next.or(stands[at]) else {
                    break;
                };
                at = next;
            }
            if at == n
                && let Some(first) = first_by_log
            {
                stands[first] = None;
            }
        }
        // Two that were each set to the other at times can have commits of each other. The oldest of
        // such a circle stands on none of them.
        let begun = |n: usize| {
            let first = || all_logs[n].last().map(|entry| entry.at);
            began(n).map(|began| began.at).or_else(first)
        };
        for n in 0..all_logs.len() {
            let mut circle = vec![n];
            while let Some(lower) = stands[circle[circle.len() - 1]]
                && !circle.contains(&lower)
            {
                circle.push(lower);
            }
            if stands[circle[circle.len() - 1]] == Some(n) {
                let oldest = circle
                    .into_iter()
                    .min_by_key(|n| (begun(*n).unwrap_or(i64::MAX), *n));
                stands[oldest.unwrap_or(n)] = None;
            }
        }
        let mut of_tips = HashMap::new();
        for ((row, lower), parted) in rows.iter_mut().zip(stands).zip(partings) {
            let (Some(n), Some(head), Some(parted)) = (lower, row.head, parted)
            else {
                continue;
            };
            let (lower, tip) = &refs.branches[n];
            let of_tip = of_tips
                .entry((n, parted.from.tip))
                .or_insert_with(|| parted.from.of(*tip));
            let known = known_fork_point(parted, head, &logs[n], of_tip)
                .filter(|commit| is_in_no_default(lacking, lower, commit));
            #[cfg(test)]
            if known.is_some() {
                assert_eq!(known, fork_point(repo, head, lower, *tip)?, "{lower}");
            }
            let commit = match known {
                Some(commit) => Some(commit),
                None => fork_point(repo, head, lower, *tip)?,
            };
            if let Some(commit) = commit {
                row.base = ReviewBase::Named(lower.clone());
                row.base_short = short_of(lower).to_string();
                row.commit = Some(commit);
            }
        }
        Ok(())
    }

    /// Reads the first-parent line of `tip`, as far as it is not in one that is known.
    fn extend_line(&mut self, repo: &Reads, tip: Oid) {
        let known = self.lines_of_default.get(&tip);
        if known.is_some_and(|line| !line.is_cut) {
            return;
        }
        let mut is_cut = false;
        let mut commits = Vec::new();
        let mut at = Some(tip);
        while let Some(commit) = at {
            let known = self
                .lines_of_default
                .values()
                .filter(|line| !line.is_cut)
                .find_map(|line| Some(&line.commits[*line.places.get(&commit)?..]));
            if let Some(known) = known {
                commits.extend(known);
                break;
            }
            commits.push(commit);
            let commit = repo.known(repo.find_commit(commit));
            is_cut = commit.is_none();
            at = commit.and_then(|commit| commit.parent_id(0).ok());
        }
        let places = commits.iter().enumerate();
        let places = places.map(|(place, commit)| (*commit, place)).collect();
        self.lines_of_default.insert(
            tip,
            Line {
                commits,
                places,
                is_cut,
            },
        );
    }

    /// Does the next thing that is still to be found out.
    fn go_on(&mut self, is_to_stop: &dyn Fn() -> bool) -> Done {
        // One that is opened anew has read nothing of git's packs yet.
        let known = self.files.take();
        let Some(files) =
            known.or_else(|| WorkspaceRepository::open(&self.workspace).ok())
        else {
            return Done::All;
        };
        let done = self.find_next(&files, is_to_stop);
        self.is_all |= done == Done::All && self.refs.is_some();
        self.files = (done != Done::All).then_some(files);
        done
    }

    fn find_next(
        &mut self,
        files: &WorkspaceRepository,
        is_to_stop: &dyn Fn() -> bool,
    ) -> Done {
        let due = self.rows.iter().position(|row| {
            let Some(folder) = &row.worktree else {
                return false;
            };
            let commits = self.commits_of(row);
            if commits.is_none() {
                return false;
            }
            let looked = self.worktrees.get(folder);
            self.has_news && row.is_this_windows
                || looked.is_none_or(|looked| looked.with != commits)
        });
        if self.find_begun(&files.repo) {
            return Done::Some;
        }
        if let Some(due) = due {
            self.look_at_worktree(due);
            return match self.rows[due].is_this_windows {
                true => Done::OwnWorktree,
                false => Done::Worktree,
            };
        }
        // Its row can be away for as long as git cannot read a commit.
        self.has_news &= self.own_row().is_none();
        let to_count = |row: &Row| {
            let head = row
                .head
                .filter(|_| row.worktree.is_none() && row.has_commits)?;
            let all = [self.commit_of(row)?, self.own_commit_of(row)?];
            let mut all = all.into_iter().map(|commit| (commit, head));
            all.find(|commits| !self.counts.contains_key(commits))
        };
        if let Some((commit, head)) = self.rows.iter().find_map(to_count) {
            self.count(files, (commit, head));
            return Done::Some;
        }
        let is_new = |row: &&Row| match (row.merged, row.head) {
            (Merged::ByContentOf(tip), Some(head)) => {
                !self.is_in_by_content.contains_key(&(head, tip))
            }
            _ => false,
        };
        if let Some(row) = self.rows.iter().find(is_new)
            && let (Merged::ByContentOf(tip), Some(head)) = (row.merged, row.head)
        {
            return match self.find_in_default(&files.repo, head, tip, is_to_stop) {
                true => Done::Some,
                false => Done::Reading,
            };
        }
        if self.is_to_arrange {
            self.arrange_again(&files.repo);
            return Done::Some;
        }
        self.forget();
        Done::All
    }

    /// Finds out whether the default branch at `tip` has all that `head` changes. False if it stopped
    /// before that.
    fn find_in_default(
        &mut self,
        repo: &Repository,
        head: Oid,
        tip: Oid,
        is_to_stop: &dyn Fn() -> bool,
    ) -> bool {
        let is_in = match self.is_in_by_content(repo, head, tip, is_to_stop) {
            Ok(None) => return false,
            Ok(Some(is_in)) => {
                self.not_compared.remove(&(head, tip));
                is_in
            }
            Err(err) => {
                self.looks += 1;
                let failed = self.not_compared.entry((head, tip)).or_default();
                failed.look = self.looks;
                failed.failing.begin();
                failed.failing.says(format!("{head}: {err}"));
                false
            }
        };
        self.is_in_by_content.insert((head, tip), is_in);
        // What stood on it stands on the default branch now.
        self.is_to_arrange |= is_in;
        true
    }

    /// Lets go of what is of commits that no row is at any more.
    fn forget(&mut self) {
        let heads: HashSet<_> =
            self.rows.iter().filter_map(|row| row.head).collect();
        let used: HashSet<_> = self
            .rows
            .iter()
            .flat_map(|row| {
                let all = [self.commit_of(row), self.own_commit_of(row)];
                all.map(|commit| Some((commit?, row.head?)))
            })
            .flatten()
            .collect();
        self.counts.retain(|commits, _| used.contains(commits));
        self.begun.retain(|head, _| heads.contains(head));
        self.guessed.retain(|head| heads.contains(head));
        let tips = &self.lines_of_default;
        let is_used =
            |of: &(Oid, Oid)| heads.contains(&of.0) && tips.contains_key(&of.1);
        self.is_in_by_content.retain(|of, _| is_used(of));
        self.not_compared.retain(|of, _| is_used(of));
    }

    fn count(
        &mut self,
        files: &WorkspaceRepository,
        (commit, head): (Option<Oid>, Oid),
    ) {
        #[cfg(test)]
        {
            self.counted += 1;
        }
        let before = self.counts.remove(&(commit, head)).unwrap_or_default();
        let mut failing = before.failing;
        let counted = count(files, commit, head, &mut failing);
        let counted = counted.unwrap_or_else(|err| {
            failing.says(format!("{head}: {err}"));
            Counted {
                failed: Some(0),
                ..Counted::default()
            }
        });
        let failed = counted.failed.map(|_| {
            self.looks += 1;
            self.looks
        });
        let counted = Counted {
            failed,
            failing,
            ..counted
        };
        self.counts.insert((commit, head), counted);
    }

    /// Counts the one anew that failed the longest time ago: git can have been moving its objects.
    fn count_again(&mut self) {
        let failed = self.counts.iter().filter_map(|(of, counted)| {
            let is_used = |row: &Row| {
                let commits = [self.commit_of(row), self.own_commit_of(row)];
                row.worktree.is_none()
                    && row.head == Some(of.1)
                    && commits.contains(&Some(of.0))
            };
            let failed = counted.failed?;
            self.rows.iter().any(is_used).then_some((failed, *of))
        });
        if let Some((_, of)) = failed.min()
            && let Ok(files) = WorkspaceRepository::open(&self.workspace)
        {
            self.count(&files, of);
        }
    }

    /// As [`Self::count_again`], for one that could not be compared with the default branch.
    fn compare_again(&mut self) {
        let all = self
            .rows
            .iter()
            .filter_map(|row| match (row.merged, row.head) {
                (Merged::ByContentOf(tip), Some(head)) => Some((head, tip)),
                _ => None,
            });
        let all: Vec<_> = all.collect();
        if let Some((head, tip)) = self.longest_not_compared(&all)
            && let Ok(files) = WorkspaceRepository::open(&self.workspace)
        {
            let begun = Instant::now();
            let is_to_stop = || begun.elapsed() >= READS_FOR;
            self.find_in_default(&files.repo, head, tip, &is_to_stop);
        }
    }

    /// Looks at the worktree that was not looked at for the longest time, but for the workspace's
    /// own, of which there is news.
    fn look_at_next(&mut self) {
        // While the branches cannot be read as they are, each look tries that again.
        if self.has_gaps
            && self.failing_since.is_none()
            && let Ok(files) = WorkspaceRepository::open(&self.workspace)
        {
            self.fill_gaps(&files.repo);
        }
        self.count_again();
        self.compare_again();
        let of_others = self.rows.iter().enumerate().filter_map(|(n, row)| {
            let looked = self.worktrees.get(row.worktree.as_ref()?);
            // The news of this window's come by themselves, but not that git can read it again.
            let is_due = !row.is_this_windows
                || looked.is_some_and(|looked| looked.has_failed);
            is_due.then(|| (looked.map(|looked| looked.look), n))
        });
        if let Some((_, next)) = of_others.min() {
            self.look_at_worktree(next);
        }
    }

    fn look_at_worktree(&mut self, row: usize) {
        let row = &self.rows[row];
        let Some(folder) = row.worktree.clone() else {
            return;
        };
        if row.is_this_windows {
            self.has_news = false;
        }
        self.looks += 1;
        let commit = self.commit_of(row).flatten();
        let own_commit = self.own_commit_of(row).flatten();
        let mut looked = self.worktrees.remove(&folder).unwrap_or_default();
        // The same is not tried again at once if it fails.
        looked.with = Some((row.head, commit, own_commit));
        looked.look = self.looks;
        let real = |path: &PathBuf| path.canonicalize().ok();
        let trees = self.refs.iter().flat_map(|refs| &refs.worktrees);
        let others = trees.filter_map(|tree| real(&tree.folder)).collect();
        let own = match row.is_this_windows {
            true => &self.workspace,
            false => &folder,
        };
        let reading = Reading::begin();
        let found = looked.look(own, row.head, [commit, own_commit], &others);
        looked.read = reading.end();
        looked.has_failed = !matches!(found, Ok(true));
        tracing::trace!(
            "{}: {:?}, known: {}, failed: {}",
            folder.display(),
            looked.lines,
            looked.content.is_some(),
            looked.has_failed
        );
        looked.failing.begin();
        if let Err(err) = found {
            looked.failing.says(format!("{}: {err}", folder.display()));
            looked.content = None;
        }
        self.worktrees.insert(folder, looked);
    }

    /// Its files are read beside the list, as they can be many.
    fn answer(&mut self, asked: WorkAsked) {
        let WorkAsked {
            id,
            has_files,
            answer,
        } = asked;
        // The row is told with its new times too, as what was there before can be back.
        if !has_files
            && let Some(told) = self.told.as_mut().and_then(|told| told.get_mut(&id))
        {
            told.content = None;
        }
        match self.place_of(&id) {
            Ok(Some(place)) if has_files => {
                thread::spawn(move || answer(place.files()));
            }
            Ok(Some(place)) => answer(self.content_at(&place)),
            Ok(None) => answer(Ok(None)),
            Err(err) => answer(Err(err)),
        }
    }

    /// Where a piece of work is now. None for one that is not here, and that is merged without a
    /// worktree.
    fn place_of(&mut self, id: &WorkId) -> Result<Option<PlaceOfWork>> {
        self.look_at_branches()?;
        let Some(n) = self.rows.iter().position(|row| row.id == *id) else {
            return Ok(None);
        };
        let row = &self.rows[n];
        let is_entry = row.has_commits && !self.is_in_default(row);
        let now = match (&row.worktree, row.head) {
            (Some(_), _) => Now::Disk,
            (None, Some(head)) if is_entry => Now::Commit(head),
            _ => return Ok(None),
        };
        let own = row.worktree.as_ref().filter(|_| !row.is_this_windows);
        Ok(self.own_commit_of(row).map(|commit| PlaceOfWork {
            row: n,
            folder: own.unwrap_or(&self.workspace).clone(),
            commit,
            head: row.head,
            now,
        }))
    }

    /// By what the work at `place` is known, without its files. None too if it cannot be read.
    fn content_at(&mut self, place: &PlaceOfWork) -> Result<Option<WorkFiles>> {
        let files = WorkspaceRepository::open(&place.folder)?;
        let commit = place.commit;
        let mut read = self.refs_read;
        let content = match place.now {
            Now::Disk => {
                self.look_at_worktree(place.row);
                let folder = self.rows[place.row].worktree.as_ref();
                let looked = folder.and_then(|folder| self.worktrees.get(folder));
                let looked = looked.filter(|looked| looked.content.is_some());
                read = looked.map_or(read, |looked| looked.read);
                looked.and_then(|looked| looked.content.clone())
            }
            Now::Commit(head) => {
                let of = (commit, head);
                if let hash_map::Entry::Vacant(counted) = self.counts.entry(of) {
                    let failing = &mut Failing::default();
                    counted.insert(count(&files, commit, head, failing)?);
                }
                self.counts[&of].content.clone()
            }
        };
        Ok(content.map(|content| WorkFiles {
            content: Some(content),
            read,
            root: files.root().to_path_buf(),
            commit: commit.map(|commit| commit.to_string()),
            head: place.head.map(|head| head.to_string()),
            files: Vec::new(),
        }))
    }

    /// Finds for each merged branch where its work began. Gives whether there was one to find.
    fn find_begun(&mut self, repo: &Repository) -> bool {
        let mut wanted: HashMap<Oid, HashSet<Oid>> = HashMap::new();
        for row in &self.rows {
            if let (Merged::By(tip), Some(head)) = (row.merged, row.head)
                && !self.begun.contains_key(&head)
            {
                wanted.entry(tip).or_default().insert(head);
            }
        }
        let is_some = !wanted.is_empty();
        for (tip, heads) in wanted {
            let repo = &Reads::new(repo);
            let line = &self.lines_of_default[&tip];
            let found = merged_at(repo, line, tip, heads.clone());
            let heads_of_it = heads.clone();
            for head in heads {
                let begun = found.get(&head).and_then(|place| {
                    // The commit of the line before the one that brought it.
                    let before = *line.commits.get(place + 1)?;
                    repo.known(if_there(repo.merge_base(before, head)))?
                });
                // What git rebases is at another commit, that can be on the line.
                self.begun.insert(head, begun.or(Some(head)));
            }
            if repo.has_failed() {
                self.guessed.extend(heads_of_it);
                self.has_gaps = true;
            }
        }
        is_some
    }

    /// Whether each commit that `head` has and `tip` lacks is in `tip` by what it changes. None if it
    /// stopped. It has got on by then, and what it has found is kept.
    fn is_in_by_content(
        &mut self,
        repo: &Repository,
        head: Oid,
        tip: Oid,
        is_to_stop: &dyn Fn() -> bool,
    ) -> Result<Option<bool>> {
        let begun = self.compared.take().filter(|of| of.is_of == (head, tip));
        let mut compared = match begun {
            Some(begun) => begun,
            None => {
                #[cfg(test)]
                {
                    self.walked += 1;
                }
                let own = walk(repo, head, tip)?.take(LOOKED_THROUGH + 1);
                let own = own.collect::<Result<Vec<_>, _>>()?;
                if own.len() > LOOKED_THROUGH {
                    return Ok(Some(false));
                }
                Compared {
                    is_of: (head, tip),
                    left: own.into_iter(),
                    has_any: false,
                    without_content: Vec::new(),
                }
            }
        };
        let read = self.changed_by.take().filter(|read| read.tip == tip);
        let mut read = match read {
            Some(read) => read,
            None => {
                let mut walk = repo.revwalk()?;
                walk.push(tip)?;
                let all = walk.take(LOOKED_THROUGH);
                ChangedBy {
                    tip,
                    left: all.collect::<Result<Vec<_>, _>>()?.into_iter(),
                    by_content: HashMap::new(),
                }
            }
        };
        let is_in = self.compare(repo, &mut compared, &mut read, is_to_stop)?;
        self.changed_by = Some(read);
        if is_in.is_none() {
            self.compared = Some(compared);
        }
        Ok(is_in)
    }

    /// Goes on with it. It asks whether to stop only once it has got on: what was before this can
    /// have taken all of the time, and would again.
    fn compare(
        &mut self,
        repo: &Repository,
        compared: &mut Compared,
        read: &mut ChangedBy,
        is_to_stop: &dyn Fn() -> bool,
    ) -> Result<Option<bool>> {
        let (head, tip) = compared.is_of;
        for commit in read.left.by_ref() {
            if let Some(content) = self.content_of(repo, commit)? {
                read.by_content.entry(content).or_default().push(commit);
            }
            if is_to_stop() {
                return Ok(None);
            }
        }
        for commit in compared.left.by_ref() {
            if let Some(content) = self.content_of(repo, commit)? {
                compared.has_any = true;
                let changed_by = read.by_content.get(&content);
                // What both have can have been taken back in the default branch since.
                let mut is_there = false;
                for commit in changed_by.into_iter().flatten() {
                    is_there |= !repo.graph_descendant_of(head, *commit)?;
                    if is_there {
                        break;
                    }
                }
                if !is_there {
                    return Ok(Some(false));
                }
            } else {
                compared.without_content.push(commit);
            }
            if is_to_stop() {
                return Ok(None);
            }
        }
        if !compared.has_any {
            return Ok(Some(false));
        }
        while let Some(commit) = compared.without_content.pop() {
            if self.has_work_of_its_own(repo, commit)? {
                return changes_nothing(repo, head, tip).map(Some);
            }
            if is_to_stop() {
                return Ok(None);
            }
        }
        Ok(Some(true))
    }

    /// Whether `commit` is a merge that has another tree than git makes of its parents. This does
    /// not hang on what the default branch has now.
    fn has_work_of_its_own(
        &mut self,
        repo: &Repository,
        commit: Oid,
    ) -> Result<bool> {
        if let Some(known) = self.own_merges.get(&commit) {
            return Ok(*known);
        }
        let of = repo.find_commit(commit)?;
        let parents: Vec<_> = of.parent_ids().collect();
        let has_work = match parents[..] {
            [] | [_] => false,
            [first, second] => merged(repo, first, second)? != Some(of.tree_id()),
            _ => true,
        };
        self.own_merges.insert(commit, has_work);
        Ok(has_work)
    }

    /// None for a merge, and for a commit that changes nothing.
    fn content_of(&mut self, repo: &Repository, id: Oid) -> Result<Option<Content>> {
        if let Some(known) = self.contents.get(&id) {
            return Ok(known.clone());
        }
        #[cfg(test)]
        if let Some(reads) = &self.reads {
            reads();
        }
        let commit = repo.find_commit(id)?;
        let content = match commit.parent_count() {
            0 | 1 => {
                let parent = (commit.parent_count() == 1).then(|| commit.parent(0));
                let before = parent.transpose()?.map(|parent| parent.tree());
                let before = before.transpose()?;
                let mut diff = repo.diff_tree_to_tree(
                    before.as_ref(),
                    Some(&commit.tree()?),
                    None,
                )?;
                content_of(&mut diff)?
            }
            _ => None,
        };
        self.contents.insert(id, content.clone());
        Ok(content)
    }
}

/// Whether a merge of `head` into `tip` would leave that as it is.
fn changes_nothing(repo: &Repository, head: Oid, tip: Oid) -> Result<bool> {
    Ok(merged(repo, tip, head)? == Some(repo.find_commit(tip)?.tree_id()))
}

/// The tree of a merge of `theirs` into `ours`, or None where git asks a person.
fn merged(repo: &Repository, ours: Oid, theirs: Oid) -> Result<Option<Oid>> {
    // libgit2 writes what it brings together, which stays in memory here.
    let repo = Repository::open(repo.path())?;
    let files = repo.odb()?;
    files.add_new_mempack_backend(1_000)?;
    let [ours, theirs] = [ours, theirs].map(|id| repo.find_commit(id));
    let mut merged = repo.merge_commits(&ours?, &theirs?, None)?;
    if merged.has_conflicts() {
        return Ok(None);
    }
    Ok(Some(merged.write_tree_to(&repo)?))
}

fn content_of(diff: &mut git2::Diff) -> Result<Option<Content>> {
    if diff.deltas().len() == 0 {
        return Ok(None);
    }
    let patch = diff.patchid(None)?;
    let mut others = Vec::new();
    for (n, delta) in diff.deltas().enumerate() {
        let (old, new) = (delta.old_file(), delta.new_file());
        // Known once a patch is made.
        Patch::from_diff(diff, n)?;
        let delta = diff.get_delta(n).expect("it is one of them");
        let modes = (u32::from(old.mode()), u32::from(new.mode()));
        if delta.flags().is_binary() || modes.0 != modes.1 {
            others.push((
                new.path().unwrap_or(Path::new("")).to_path_buf(),
                old.id(),
                new.id(),
                modes.0,
                modes.1,
            ));
        }
    }
    Ok(Some(Content { patch, others }))
}

impl Looked {
    /// Gives whether all files could be counted.
    fn look(
        &mut self,
        folder: &Path,
        head: Option<Oid>,
        [commit, own_commit]: [Option<Oid>; 2],
        worktrees: &HashSet<PathBuf>,
    ) -> Result<bool> {
        let files = WorkspaceRepository::open(folder)?;
        for seen in [&mut self.of_head, &mut self.of_base, &mut self.of_own_base] {
            seen.has_failed = false;
        }
        let of = |commit: Option<Oid>, seen: &mut Seen| match own_commit == commit {
            true => changed_work(&files, commit, Now::Disk, seen, None),
            false => Ok(Changed {
                files: changed_files(&files, commit, seen)?,
                content: None,
            }),
        };
        let Changed {
            files: mut changed,
            mut content,
        } = of(head, &mut self.of_head)?;
        // A worktree can be in the folder of another, which has it as a new repository then.
        changed.retain(|file| {
            let path = file.diff.path().canonicalize();
            !file.is_repository || path.is_ok_and(|path| !worktrees.contains(&path))
        });
        let has_changes = !changed.is_empty();
        let times = changed.iter().filter_map(|file| {
            let file = file.diff.path().symlink_metadata().ok()?;
            let time = file.modified().ok()?;
            let since = time.duration_since(SystemTime::UNIX_EPOCH).ok()?;
            Some(since.as_secs() as i64)
        });
        let newest = times.max();
        let of_base = match commit == head {
            true => changed,
            false => {
                let changed = of(commit, &mut self.of_base)?;
                content = content.or(changed.content);
                changed.files
            }
        };
        if ![head, commit].contains(&own_commit) {
            content = of(own_commit, &mut self.of_own_base)?.content;
        }
        self.has_changes = has_changes;
        self.newest = newest;
        self.lines = Some(sum_from_files(&of_base));
        self.content = content;
        let all = [&self.of_head, &self.of_base, &self.of_own_base];
        Ok(!all.iter().any(|seen| seen.has_failed))
    }
}

/// The commits that `from` has and `lacking` has not.
fn walk(
    repo: &Repository,
    from: Oid,
    lacking: Oid,
) -> Result<git2::Revwalk<'_>, git2::Error> {
    let mut walk = repo.revwalk()?;
    walk.push(from)?;
    walk.hide(lacking)?;
    Ok(walk)
}

/// That of the last commit that `row` has beside those of what it stands on, if it has any. What
/// others have taken in tells nothing of the work, so no merge has one.
fn title_of_own(
    repo: &Repository,
    row: &Row,
    parted: Option<&Parted>,
) -> Result<Option<Option<String>>> {
    let Some(head) = row.head else {
        return Ok(None);
    };
    let Some(parted) = parted.filter(|parted| !parted.own.is_empty()) else {
        // Of one that is merged only the last commit is known: whether all are merges is not.
        let commit = repo.find_commit(head)?;
        let title = match commit.parent_count() {
            0 | 1 => title_of(&commit),
            _ => String::new(),
        };
        return Ok(Some(Some(title)));
    };
    let of_base = row.commit.map(|commit| parted.from.of(commit));
    let of_base = of_base.unwrap_or_default();
    let mut left = BinaryHeap::new();
    let mut seen = HashSet::new();
    let mut add = |left: &mut BinaryHeap<_>, commit: Oid| -> Result<()> {
        let is_own = parted.own.contains(&commit) && !of_base.contains(&commit);
        if is_own && seen.insert(commit) {
            let time = repo.find_commit(commit)?.time().seconds();
            left.push((time, commit));
        }
        Ok(())
    };
    add(&mut left, head)?;
    while let Some((_, commit)) = left.pop() {
        let parents = &parted.from.commits[&commit];
        if parents.len() <= 1 {
            return Ok(Some(Some(title_of(&repo.find_commit(commit)?))));
        }
        for parent in parents {
            add(&mut left, *parent)?;
        }
    }
    Ok((!seen.is_empty()).then_some(None))
}

/// Empty for a commit without words.
fn title_of(commit: &Commit) -> String {
    let title = commit.summary_bytes().unwrap_or_default();
    String::from_utf8_lossy(title).into_owned()
}

/// Neither a local one nor one of a remote.
fn is_in_no_branch(repo: &Repository, commit: Oid) -> Result<bool, git2::Error> {
    let mut walk = repo.revwalk()?;
    walk.push(commit)?;
    walk.hide_glob("refs/heads/*")?;
    walk.hide_glob("refs/remotes/*")?;
    Ok(walk.next().transpose()?.is_some())
}

/// The full name of what a person chose, or that name if it has none, and its commit.
/// None if it names no commit. It is an error if the commit is away.
pub(crate) fn commit_named(
    repo: &Repository,
    name: &str,
) -> Result<Option<(String, Oid)>, git2::Error> {
    let object = match repo.revparse_single(name) {
        Err(err)
            if [ErrorCode::InvalidSpec, ErrorCode::Ambiguous]
                .contains(&err.code()) =>
        {
            None
        }
        found => if_there(found)?,
    };
    let Some(commit) = object.map(|of| commit_behind(&of)).transpose()?.flatten()
    else {
        return Ok(None);
    };
    let full = repo.resolve_reference_from_short_name(name).ok();
    let full = full.and_then(|full| full.name().ok().map(str::to_string));
    Ok(Some((full.unwrap_or_else(|| name.to_string()), commit)))
}

/// For each of `heads` the place of the oldest commit of `line` that has it.
fn merged_at(
    repo: &Reads,
    line: &Line,
    tip: Oid,
    mut heads: HashSet<Oid>,
) -> HashMap<Oid, usize> {
    let mut found = HashMap::new();
    // Each is come to after all that have it, as they are newer.
    let mut left = BinaryHeap::new();
    let mut places = HashMap::from([(tip, 0)]);
    let time = |id| {
        let commit = repo.known(repo.find_commit(id));
        commit.map(|commit| commit.time().seconds())
    };
    left.push((time(tip).unwrap_or_default(), tip));
    while let Some((_, id)) = left.pop() {
        let place = places[&id];
        if heads.remove(&id) {
            found.insert(id, place);
        }
        if heads.is_empty() {
            break;
        }
        let Some(commit) = repo.known(repo.find_commit(id)) else {
            continue;
        };
        for parent in commit.parent_ids() {
            let of_parent = line.places.get(&parent).copied().unwrap_or(place);
            match places.get_mut(&parent) {
                Some(known) => *known = of_parent.max(*known),
                None => {
                    places.insert(parent, of_parent);
                    left.push((time(parent).unwrap_or_default(), parent));
                }
            }
        }
    }
    found
}

/// The lines that differ between two commits.
fn count(
    files: &WorkspaceRepository,
    from: Option<Oid>,
    to: Oid,
    failing: &mut Failing,
) -> Result<Counted> {
    let now = Now::Commit(to);
    let mut seen = Seen::default();
    seen.failing = std::mem::take(failing);
    let changed = changed_work(files, from, now, &mut seen, None);
    *failing = seen.failing;
    let changed = changed?;
    Ok(Counted {
        lines: Some(sum_from_files(&changed.files)),
        content: changed.content,
        failed: seen.has_failed.then_some(0),
        failing: Failing::default(),
    })
}

fn sum_from_files(files: &[ReviewFile]) -> ChangedLines {
    let mut lines = ChangedLines {
        added: 0,
        removed: 0,
    };
    for file in files.iter().filter_map(|file| file.lines) {
        lines.added += file.added;
        lines.removed += file.removed;
    }
    lines
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{
        cell::Cell,
        collections::BTreeMap,
        fs, io,
        path::{Path, PathBuf},
        sync::{
            Arc,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        },
        thread,
        time::{Duration, Instant, UNIX_EPOCH},
    };

    use git2::{Oid, Repository, StatusOptions};
    use lapce_core::process::Start as _;
    use lapce_rpc::{
        core::{CoreNotification, CoreRpc, CoreRpcHandler},
        source_control::{
            ChangedLines, FileDiff, ListedWork, ReadAt, Review, ReviewBase,
            ReviewError, WorkContent, WorkId, WorkName, text_id,
        },
    };
    use parking_lot::Mutex;
    use tracing_subscriber::util::SubscriberInitExt as _;

    #[cfg(unix)]
    use crate::piece_of_work::piece_of_work;

    use super::{
        Done, FAILS_FOR, Looker, News, Reading, Settled, TellsAllWork, WorkAsked,
        run, seconds_since_1970, unbounded,
    };
    use crate::{
        github::{Base, Bases, LastBases},
        piece_of_work::tests::{Repo, assert_is_as_before, contents},
        review::{Reviews, settled},
    };

    impl Looker {
        fn see_all(&mut self) {
            self.has_news = true;
            self.look_at_branches().unwrap();
            while self.go_on(&|| false) != Done::All {}
        }
    }

    /// All that is found of the repository of `folder`, by the short names. It is the same with
    /// what a look before has found, and nothing is written into the repository.
    #[track_caller]
    fn seen(repo: &Repo, folder: &Path) -> BTreeMap<String, ListedWork> {
        let git = repo.root.join(".git");
        let before = contents(&git);
        let mut looker = Looker::new(folder);
        looker.see_all();
        let list = looker.list();
        looker.see_all();
        let but_for_the_reading = |list: Vec<ListedWork>| -> Vec<_> {
            let read = ReadAt::default();
            let list = list.into_iter();
            list.map(|work| ListedWork { read, ..work }).collect()
        };
        assert_eq!(
            but_for_the_reading(looker.list()),
            but_for_the_reading(list.clone()),
            "the second time"
        );
        for work in list.iter().filter(|work| !work.is_merged) {
            assert!(work.content.is_some(), "{}", work.short);
            for has_files in [false, true] {
                let now = looker.place_of(&work.id).unwrap().unwrap();
                let now = match has_files {
                    true => now.files().unwrap(),
                    false => looker.content_at(&now).unwrap(),
                };
                let content = now.and_then(|now| now.content);
                assert_eq!(content, work.content, "{} {has_files}", work.short);
            }
        }
        for work in &list {
            if let Some(tree) = &work.worktree {
                let work = reviewed_as(tree, &list, work);
                assert_counts_as(&settled(tree), work, &work.short);
            }
        }
        assert_is_as_before(&before, &git);
        let count = list.len();
        let by_name: BTreeMap<_, _> = list
            .into_iter()
            .map(|work| (work.short.clone(), work))
            .collect();
        assert_eq!(by_name.len(), count, "one entry for each");
        by_name
    }

    /// The entry that a review by a window on `tree` counts as: its own, or that of the branch below
    /// while it has nothing of its own.
    fn reviewed_as<'a>(
        tree: &Path,
        list: &'a [ListedWork],
        work: &'a ListedWork,
    ) -> &'a ListedWork {
        let ReviewBase::Named(lower) = &work.stands_on.base else {
            return work;
        };
        let repo = Repository::open(tree).unwrap();
        let mut options = StatusOptions::new();
        options.include_untracked(true);
        let is_clean = repo.statuses(Some(&mut options)).unwrap().is_empty();
        let head = repo.head().unwrap().target();
        if repo.refname_to_id(lower).ok() != head || !is_clean {
            return work;
        }
        let id = WorkId::Branch(lower.clone());
        list.iter().find(|work| work.id == id).unwrap_or(work)
    }

    #[track_caller]
    fn assert_counts_as(review: &Review, work: &ListedWork, name: &str) {
        if work.is_merged {
            assert_eq!(review.base, work.stands_on.short, "{name}");
            assert!(review.files.is_empty(), "{name}: {:?}", review.files);
            return;
        }
        assert_eq!(review.commit, work.stands_on.commit, "{name}");
        // Of merged work what is not committed.
        if review.base != "HEAD" {
            assert_eq!(review.base, work.stands_on.short, "{name}");
        }
        let mut lines = ChangedLines {
            added: 0,
            removed: 0,
        };
        for of in review.files.iter().filter_map(|file| file.lines) {
            lines.added += of.added;
            lines.removed += of.removed;
        }
        assert_eq!(Some(lines), work.lines, "{name}");
        if review.content.is_some() {
            assert_eq!(review.content, work.content, "{name}");
        }
    }

    /// Windows has more than one path for a folder.
    fn real(path: &Path) -> PathBuf {
        path.canonicalize().unwrap()
    }

    /// Each as "name on base", with a star if it is merged, and its lines.
    #[track_caller]
    fn told(repo: &Repo) -> Vec<String> {
        let told = |work: &ListedWork| {
            let star = if work.is_merged { "*" } else { "" };
            let lines = work.lines.unwrap();
            let (added, removed) = (lines.added, lines.removed);
            let on = &work.stands_on.short;
            format!("{}{star} on {on} +{added} -{removed}", work.short)
        };
        seen(repo, &repo.root).values().map(told).collect()
    }

    impl Repo {
        pub(crate) fn write(&self, name: &str, text: &str) {
            let path = self.root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        /// A commit of a new file of its own with `lines` lines.
        fn add(&mut self, name: &str, lines: usize) -> String {
            self.write(name, &format!("{name}\n").repeat(lines));
            self.git("add -A");
            self.git(&format!("commit -q -m {name}"));
            self.head()
        }

        /// low with one line, middle on it with two and high on that with four, checked out.
        pub(crate) fn with_stack() -> Self {
            let mut repo = Self::new();
            for (n, name) in ["low", "middle", "high"].iter().enumerate() {
                repo.git(&format!("checkout -q -b {name}"));
                repo.add(name, 1 << n);
            }
            repo
        }
    }

    #[test]
    fn an_entry_tells_what_the_branch_is() {
        let mut repo = Repo::new();
        repo.git("branch no-changes");
        repo.git("checkout -q -b work");
        let base = repo.git("rev-parse main");
        repo.add("first", 3);
        repo.write("first", "first\n");
        repo.git("commit -q -a -m second");
        let time: i64 = repo.git("log -1 --format=%ct").parse().unwrap();
        repo.git("checkout -q main");
        let list = seen(&repo, &repo.root);
        assert_eq!(list.keys().collect::<Vec<_>>(), ["work"]);
        let work = &list["work"];
        assert_eq!(work.id, WorkId::Branch("refs/heads/work".into()));
        assert_eq!(work.name, WorkName::Branch("refs/heads/work".into()));
        assert_eq!(work.title.as_deref(), Some("second"));
        assert_eq!(work.changed, time);
        assert_eq!((&work.worktree, work.is_this_windows), (&None, false));
        assert_eq!(work.stands_on.base, ReviewBase::Automatic);
        assert_eq!(work.stands_on.short, "main");
        assert_eq!(work.stands_on.commit, Some(base));
        assert_eq!(told(&repo), ["work on main +1 -0"]);
    }

    #[test]
    fn a_stack_of_branches_stands_on_itself() {
        let mut repo = Repo::with_stack();
        let stack = ["high on middle +4 -0", "low on main +1 -0"];
        let middle = "middle on low +2 -0";
        assert_eq!(told(&repo), [stack[0], stack[1], middle]);

        // What is above it stays on the lowest, whatever is done with that.
        repo.git("checkout -q low");
        repo.add("more", 8);
        let more = [stack[0], "low on main +9 -0", middle];
        assert_eq!(told(&repo), more, "a commit more");
        repo.git("commit -q --amend -m other");
        assert_eq!(told(&repo), more, "amended");
        repo.git("checkout -q main");
        repo.add("main", 16);
        repo.git("rebase -q main low");
        assert_eq!(told(&repo), more, "rebased");
        let first = repo.git("rev-parse middle~1");
        let middle_now = &seen(&repo, &repo.root)["middle"];
        assert_eq!(middle_now.stands_on.commit, Some(first));
        assert_eq!(
            middle_now.stands_on.base,
            ReviewBase::Named("refs/heads/low".into())
        );

        repo.git("checkout -q main");
        repo.git("merge -q --no-ff --no-edit low");
        let merged = [stack[0], "low* on main +9 -0", "middle on main +3 -0"];
        assert_eq!(told(&repo), merged);
        repo.git("branch -q -D low");
        assert_eq!(told(&repo), [merged[0], merged[2]], "deleted");
    }

    #[test]
    fn the_first_branch_does_not_stand_on_the_one_that_was_made_of_it() {
        let mut repo = Repo::new();
        repo.git("checkout -q -b lower");
        repo.add("l1", 1);
        repo.add("l2", 1);
        repo.git("checkout -q -b upper");
        repo.add("u1", 1);
        repo.git("checkout -q lower");
        repo.add("l3", 1);
        let both = ["lower on main +3 -0", "upper on lower +1 -0"];
        assert_eq!(told(&repo), both);

        // Within the same second, and whatever they are called.
        let mut repo = Repo::new();
        repo.git("checkout -q -b z-lower");
        repo.add("l1", 1);
        repo.now -= 120;
        repo.git("checkout -q -b a-upper");
        repo.add("u1", 1);
        repo.git("checkout -q z-lower");
        repo.add("l3", 1);
        let both = ["a-upper on z-lower +1 -0", "z-lower on main +2 -0"];
        assert_eq!(told(&repo), both);
    }

    #[test]
    fn branches_that_part_from_one_commit_do_not_stand_on_each_other() {
        let mut repo = Repo::new();
        repo.git("checkout -q -b gone");
        repo.add("gone", 1);
        for name in ["one", "two"] {
            repo.git(&format!("checkout -q -b {name} gone"));
        }
        repo.git("branch -q -D gone");
        let same = ["one on main +1 -0", "two on main +1 -0"];
        assert_eq!(told(&repo), same, "two at one commit");
    }

    /// Nothing says then that one was made of the other.
    #[test]
    fn branches_that_came_from_another_clone_do_not_stand_on_each_other() {
        let mut other = Repo::new();
        other.git("checkout -q -b work");
        other.add("work", 1);
        other.git("branch a-copy");
        let mut repo = Repo::new();
        let from = other.root.display().to_string().replace('\\', "/");
        let heads = "refs/heads/work:refs/heads/work";
        repo.git(&format!("fetch -q {from} main {heads}"));
        repo.git("reset -q --hard FETCH_HEAD");
        repo.git(&format!(
            "fetch -q {from} refs/heads/a-copy:refs/heads/a-copy"
        ));
        let same = ["a-copy on main +1 -0", "work on main +1 -0"];
        assert_eq!(told(&repo), same);
        repo.git("branch -q made work");
        let has_it = |of: &String| of.starts_with("made on ");
        assert!(told(&repo).iter().any(has_it), "{:?}", told(&repo));
    }

    #[test]
    fn the_title_is_that_of_the_last_commit_of_its_own_that_is_no_merge() {
        let mut repo = Repo::new();
        repo.git("checkout -q -b low");
        repo.add("low", 1);
        repo.git("checkout -q main");
        repo.add("in-main", 1);
        repo.git("checkout -q -b high low");
        let title = |repo: &Repo, name: &str| {
            let work = &seen(repo, &repo.root)[name];
            (work.has_commits, work.title.clone())
        };
        let of = |title: &str| (true, Some(title.to_string()));
        assert_eq!(title(&repo, "high"), (false, None));
        repo.add("high", 1);
        repo.git("merge -q --no-edit main");
        assert_eq!(title(&repo, "high"), of("high"));
        repo.git("checkout -q low");
        repo.add("lower", 1);
        repo.git("checkout -q high");
        repo.git("merge -q --no-edit low");
        assert_eq!(title(&repo, "high"), of("high"), "not the lower one's");
        repo.git("checkout -q -b merges low");
        repo.git("merge -q --no-ff --no-edit main");
        assert_eq!(title(&repo, "merges"), (true, None), "nothing but a merge");
        repo.add("after", 1);
        assert_eq!(title(&repo, "merges"), of("after"));
        repo.git("commit -q --allow-empty --allow-empty-message --message=");
        assert_eq!(title(&repo, "merges"), of(""), "one without words");
        // Without a branch, and then as one that main has.
        repo.git("checkout -q --detach high");
        repo.add("loose", 1);
        repo.git("merge -q --no-ff --no-edit merges");
        let list = seen(&repo, &repo.root);
        let own = list.values().find(|work| work.is_this_windows).unwrap();
        assert_eq!(own.title.as_deref(), Some("loose"));
        repo.git("checkout -q main");
        repo.git("merge -q --no-ff --no-edit high");
        assert_eq!(title(&repo, "high"), of(""), "of main it is not known");
    }

    #[test]
    fn a_commit_that_two_were_made_of_in_a_second_goes_by_their_names() {
        let mut repo = Repo::new();
        repo.git("checkout -q -b gone");
        repo.add("gone", 1);
        repo.git("branch two");
        repo.now -= 60;
        repo.git("branch one");
        repo.git("checkout -q one");
        repo.git("branch -q -D gone");
        repo.add("o", 2);
        repo.git("checkout -q two");
        repo.add("t", 4);
        assert_eq!(told(&repo), ["one on main +3 -0", "two on one +4 -0"]);
    }

    #[test]
    fn of_two_that_have_commits_of_each_other_the_oldest_is_the_lower_one() {
        let mut repo = Repo::new();
        repo.git("checkout -q -b old");
        repo.add("o1", 1);
        repo.git("checkout -q -b new");
        repo.add("n1", 1);
        repo.git("checkout -q old");
        repo.git("reset -q --hard new");
        repo.add("o2", 1);
        repo.git("checkout -q new");
        repo.add("n2", 1);
        assert_eq!(told(&repo), ["new on old +1 -0", "old on main +3 -0"]);
    }

    #[test]
    fn a_commit_that_was_moved_to_another_branch_is_that_ones() {
        let mut repo = Repo::new();
        repo.git("checkout -q -b one");
        repo.add("one", 1);
        repo.add("two", 2);
        repo.git("branch two");
        repo.git("reset -q --hard HEAD~1");
        repo.add("three", 4);
        assert_eq!(told(&repo), ["one on main +5 -0", "two on one +2 -0"]);
    }

    #[test]
    fn a_branch_that_took_others_in_stands_on_none_of_them() {
        let mut repo = Repo::new();
        repo.git("checkout -q -b work");
        repo.add("own", 1);
        for (name, lines) in [("agent-1", 2), ("agent-2", 4)] {
            repo.git(&format!("checkout -q -b {name} work"));
            repo.add(&format!("{name}-a"), lines);
            repo.add(&format!("{name}-b"), lines);
        }
        repo.git("checkout -q work");
        repo.git("merge -q --ff-only agent-1");
        let agents = ["agent-1 on work +0 -0", "agent-2 on work +8 -0"];
        let all = [agents[0], agents[1], "work on main +5 -0"];
        assert_eq!(told(&repo), all, "one by a fast-forward");
        repo.git("merge -q --no-ff --no-edit agent-2");
        let agents = [agents[0], "agent-2 on work +0 -0"];
        let all = [agents[0], agents[1], "work on main +13 -0"];
        assert_eq!(told(&repo), all, "and one by a merge");
        assert_eq!(settled(&repo.root).files.len(), 5);
        repo.git("checkout -q agent-1");
        repo.add("more", 16);
        let on_work = "agent-1 on work +16 -0";
        assert_eq!(told(&repo), [on_work, all[1], all[2]], "it goes on");

        // Neither is made of the other.
        let mut repo = Repo::new();
        repo.git("checkout -q -b feature");
        repo.add("feature", 1);
        repo.git("checkout -q -b dev main");
        repo.add("dev", 2);
        repo.git("merge -q --no-edit feature");
        let both = ["dev on main +3 -0", "feature on main +1 -0"];
        assert_eq!(told(&repo), both);
        repo.git("reset -q --hard HEAD~1");
        repo.git("reset -q --hard HEAD@{1}");
        assert_eq!(told(&repo), both, "the merge is back");
        repo.git("commit -q --amend -m again");
        assert_eq!(told(&repo), both, "the merge is amended");
    }

    #[test]
    fn a_branch_stands_on_what_it_was_made_or_rebased_on() {
        let mut repo = Repo::with_stack();
        let (low, middle) = ("low on main +1 -0", "middle on low +2 -0");
        repo.git("checkout -q middle");
        repo.add("more", 8);
        repo.git("checkout -q high");
        repo.git("merge -q --no-edit middle");
        let more = "middle on low +10 -0";
        assert_eq!(told(&repo), ["high on middle +4 -0", low, more], "merged");

        let mut repo = Repo::with_stack();
        repo.git("checkout -q -b other main");
        repo.add("other", 16);
        repo.git("rebase -q --onto other middle high");
        let other = "other on main +16 -0";
        let onto = ["high on other +4 -0", low, middle, other];
        assert_eq!(told(&repo), onto, "rebased onto another");
        repo.git("commit -q --amend -m again");
        assert_eq!(told(&repo), onto, "and amended");
        // One that is made of it now is not what it stands on.
        repo.git("branch above");
        repo.add("last", 32);
        assert_eq!(told(&repo)[1], "high on other +36 -0");
        repo.git("reset -q --hard HEAD~1");
        assert_eq!(told(&repo)[1], "high on other +4 -0", "its own commit");
        repo.git("reset -q --hard middle");
        repo.add("new", 64);
        assert_eq!(told(&repo)[1], "high on middle +64 -0", "another's commit");

        // All of a stack at once.
        let mut repo = Repo::with_stack();
        repo.git("checkout -q main");
        repo.add("mains", 16);
        repo.git("rebase -q --update-refs main high");
        assert_eq!(told(&repo), ["high on middle +4 -0", low, middle]);
    }

    #[test]
    fn a_branch_that_was_rebased_onto_a_part_of_it_stands_on_that() {
        let mut repo = Repo::new();
        repo.git("checkout -q -b feature");
        for (n, name) in ["one", "two", "three"].iter().enumerate() {
            repo.add(name, 1 << n);
        }
        repo.git("checkout -q -b part-1 HEAD~2");
        repo.add("more", 8);
        repo.git("rebase -q part-1 feature");
        let both = ["feature on part-1 +6 -0", "part-1 on main +9 -0"];
        assert_eq!(told(&repo), both);
        assert_eq!(settled(&repo.root).files.len(), 2);
        repo.git("checkout -q part-1");
        assert_eq!(settled(&repo.root).files.len(), 2);
    }

    #[test]
    fn a_stack_that_a_tool_has_moved_stands_on_itself() {
        for words in ["", "-m moved "] {
            let mut repo = Repo::with_stack();
            repo.git("branch old high");
            repo.git("checkout -q main");
            repo.add("mains", 16);
            repo.git("checkout -q --detach");
            repo.git("cherry-pick old~2 old~1 old");
            for (n, name) in ["high", "middle", "low"].iter().enumerate() {
                repo.git(&format!("update-ref {words}refs/heads/{name} HEAD~{n}"));
            }
            repo.git("checkout -q high");
            repo.git("branch -q -D old");
            let stack = ["high on middle +4 -0", "low on main +1 -0"];
            let all = [stack[0], stack[1], "middle on low +2 -0"];
            assert_eq!(told(&repo), all, "{words:?}");
            assert_eq!(settled(&repo.root).base, "middle", "{words:?}");
        }
    }

    #[test]
    fn a_branch_that_is_set_on_another_before_its_work_stands_on_that() {
        let mut repo = Repo::with_stack();
        repo.git("checkout -q -b new main");
        repo.git("reset -q --hard low");
        repo.add("new", 8);
        assert_eq!(told(&repo)[3], "new on low +8 -0");
    }

    #[test]
    fn a_worktree_on_no_branch_that_took_others_in_stands_on_none_of_them() {
        let mut repo = Repo::new();
        repo.git("checkout -q -b work");
        repo.add("own", 1);
        for name in ["agent-1", "agent-2"] {
            repo.git(&format!("checkout -q -b {name} work"));
            repo.add(&format!("{name}-a"), 2);
            repo.add(&format!("{name}-b"), 2);
        }
        repo.git("checkout -q main");
        repo.git("worktree add -q --detach ../loose work");
        let loose = repo.root.with_file_name("loose");
        repo.git_in(&loose, "merge -q --no-edit agent-1");
        repo.git_in(&loose, "merge -q --no-edit agent-2");
        let loose_on = |repo: &Repo| {
            let work = seen(repo, &repo.root).remove("loose").unwrap();
            (work.stands_on.short, work.lines.unwrap().added)
        };
        assert_eq!(loose_on(&repo), ("work".to_string(), 8));
        assert_eq!(settled(&loose).files.len(), 4);
        // It goes on from another commit.
        repo.git_in(&loose, "checkout -q agent-1");
        repo.git_in(&loose, "checkout -q --detach");
        fs::write(loose.join("last"), "last\n").unwrap();
        repo.git_in(&loose, "add -A");
        repo.git_in(&loose, "commit -q -m last");
        assert_eq!(loose_on(&repo), ("agent-1".to_string(), 1));
    }

    #[test]
    fn commits_that_were_moved_off_a_branch_are_the_other_ones() {
        for count in 1..=3 {
            let mut repo = Repo::new();
            repo.git("checkout -q -b low");
            repo.add("low", 1);
            for n in 0..count {
                repo.add(&format!("moved-{n}"), 2);
            }
            repo.git("branch high");
            repo.git(&format!("reset -q --hard HEAD~{count}"));
            repo.git("checkout -q high");
            let high = format!("high on low +{} -0", 2 * count);
            assert_eq!(told(&repo), [&high, "low on main +1 -0"]);
            if count > 1 {
                // The last of them is in no branch.
                repo.git("reset -q --hard HEAD~1");
                let high = format!("high on low +{} -0", 2 * (count - 1));
                assert_eq!(told(&repo)[0], high);
            }

            // Off main, which is chosen.
            let mut repo = Repo::new();
            let began = repo.git("rev-parse HEAD");
            for n in 0..count {
                repo.add(&format!("moved-{n}"), 2);
            }
            repo.git("checkout -q -b high");
            repo.git(&format!("branch -f main HEAD~{count}"));
            let mut looker = Looker::new(&repo.root);
            let high = WorkId::Branch("refs/heads/high".into());
            looker.bases = [(high, ReviewBase::Named("main".into()))].into();
            looker.see_all();
            let on = looker.list().remove(0).stands_on;
            assert_eq!(on.commit, Some(began), "{count}");
        }
        // What came back to it is its own again.
        let mut repo = Repo::new();
        repo.git("checkout -q -b low");
        repo.add("one", 1);
        repo.add("two", 2);
        repo.git("checkout -q -b high HEAD~1");
        repo.add("high", 4);
        repo.git("checkout -q low");
        repo.git("reset -q --hard main");
        repo.git("reset -q --hard HEAD@{1}");
        assert_eq!(told(&repo), ["high on low +4 -0", "low on main +3 -0"]);
    }

    #[test]
    fn no_branch_at_the_last_commit_of_one_reviews_the_work_of_that() {
        let mut repo = Repo::with_stack();
        repo.git("checkout -q --detach high");
        let mut reviewed = Reviewed::new();
        let review = reviewed.look(&repo);
        assert_eq!((review.base.as_str(), review.files.len()), ("middle", 1));
        assert_eq!(told(&repo)[0], "high on middle +4 -0");
        // Changes, or a commit, are its own work and not the branch's.
        repo.write("new", "new\n");
        let review = reviewed.look(&repo);
        assert_eq!((review.base.as_str(), review.files.len()), ("high", 1));
        let list = seen(&repo, &repo.root);
        let own = list.values().find(|work| work.is_this_windows).unwrap();
        assert_eq!(own.stands_on.short, "high");
        repo.add("new", 1);
        assert_eq!(reviewed.look(&repo).base, "high");
        repo.git("checkout -q --detach low");
        assert_eq!(reviewed.look(&repo).base, "main");

        // The branch below it is in main, by what it changes.
        repo.git("checkout -q main");
        repo.add("mains", 1);
        repo.git("merge -q --squash low");
        repo.git("commit -q -m low");
        repo.git("checkout -q middle");
        let of_branch = settled(&repo.root);
        assert_eq!(of_branch.base, "main");
        repo.git("checkout -q --detach middle");
        let expected = Review {
            content: None,
            ..of_branch
        };
        assert_eq!(settled(&repo.root), expected);
    }

    fn content_of(repo: &Repo, short: &str) -> WorkContent {
        seen(repo, &repo.root)[short].content.clone().unwrap()
    }

    #[test]
    fn work_is_known_by_its_lines_wherever_they_are() {
        let mut repo = Repo::new();
        let text: String = (0..40).map(|n| format!("line {n}\n")).collect();
        repo.write("a", &text);
        repo.git("add a");
        repo.git("commit -q -m a");
        repo.git("checkout -q -b work");
        repo.write("a", &text.replace("line 30\n", "another\n"));
        repo.write("new", "new\n");
        let first = content_of(&repo, "work");
        repo.git("add -A");
        assert_eq!(content_of(&repo, "work"), first, "it is staged");
        repo.git("commit -q -m work");
        let committed = content_of(&repo, "work");
        assert_eq!(committed.lines, first.lines);
        assert_ne!(committed.state, first.state);
        repo.git("commit -q --amend -m again");
        let amended = content_of(&repo, "work");
        assert_eq!(amended.lines, first.lines);
        assert_ne!(amended.state, committed.state);
        // Lines above them, and a file of its own.
        repo.git("checkout -q main");
        repo.write("a", &text.replace("line 3\n", "3\nand more\n"));
        repo.write("other", "other\n");
        repo.git("add -A");
        repo.git("commit -q -m main");
        assert_eq!(content_of(&repo, "work"), amended, "without a worktree");
        repo.git("checkout -q work");
        repo.git("rebase -q main");
        assert_eq!(content_of(&repo, "work").lines, first.lines);
        repo.write("new", "newer\n");
        let written = content_of(&repo, "work");
        assert_ne!(written.lines, first.lines);
        repo.write("new", "new\n");
        assert_eq!(content_of(&repo, "work").lines, first.lines, "as before");
        repo.git("mv new newer");
        assert_ne!(content_of(&repo, "work").lines, first.lines);
    }

    /// Somebody can write one so that it is taken for the other, which was reviewed.
    #[test]
    fn work_is_not_known_by_what_other_work_can_have() {
        let mut repo = Repo::new();
        repo.write("a", "x+y\nx");
        repo.git("add a");
        repo.git("commit -q -m a");
        repo.git("checkout -q -b work");
        let with = |name: &str, text: &[u8]| {
            fs::write(repo.root.join(name), text).unwrap();
            content_of(&repo, "work")
        };
        let taken = with("a", b"x");
        let changed = with("a", b"x+y\ny\n");
        assert_ne!(taken.lines, changed.lines, "a last line without an end");
        let without_end = with("a", b"x+y\ny");
        assert_ne!(without_end.lines, changed.lines, "it has none now");
        assert_ne!(without_end.lines, with("a", b"x+y\nx\n").lines);

        // As the line that is added is put down.
        let added = with("a", b"x+y\nz\nx");
        let put_down = [&b"+"[..], &2_u64.to_le_bytes(), b"z\n"].concat();
        assert_ne!(with("a", &put_down).lines, added.lines, "a binary file");

        let large = with("a", &vec![0; 3_000_001]);
        let words = with("a", b"3000001 bytes");
        assert_ne!(large.state, words.state, "one that is too large");
        assert_ne!(large.lines, words.lines);
    }

    #[test]
    fn small_texts_have_one_value_where_git_has_one_difference() {
        let mut texts = vec![String::new()];
        for n in 0..40 {
            for letter in ["x", "\n", "+"] {
                texts.push(format!("{}{letter}", texts[n]));
            }
        }
        let mut values = BTreeMap::new();
        for base in ["x\n", "x+\nx"] {
            let mut repo = Repo::new();
            repo.write("a", base);
            repo.git("add a");
            repo.git("commit -q -m a");
            repo.git("checkout -q -b work");
            for text in texts.iter().filter(|text| *text != base) {
                fs::write(repo.root.join("a"), text).unwrap();
                let value = content_of(&repo, "work").lines;
                let of_git = repo.git("diff -U0 --no-color HEAD -- a");
                let lines =
                    of_git.lines().skip_while(|line| !line.starts_with("@@"));
                let lines = lines.filter(|line| !line.starts_with("@@"));
                let lines: Vec<_> = lines.map(str::to_string).collect();
                let known = values.entry(value).or_insert_with(|| lines.clone());
                assert_eq!(*known, lines, "{base:?} to {text:?}");
            }
        }
    }

    /// A link to it is no part of the work before somebody gives it to git.
    #[test]
    fn a_link_to_a_worktree_is_told_once_git_has_it() {
        let mut repo = Repo::new();
        repo.add("old", 1);
        repo.git("checkout -q -b work");
        repo.write("new", "new\n");
        repo.git("add new");
        repo.git("commit -q -m new");
        let first = content_of(&repo, "work");
        repo.git("worktree add -q tree -b other main");
        assert_eq!(content_of(&repo, "work"), first);
        repo.git("-c advice.addEmbeddedRepo=false add tree");
        let staged = content_of(&repo, "work");
        assert_ne!(staged.lines, first.lines);
        assert_ne!(staged.state, first.state);
        repo.git("commit -q -m tree");
        assert_eq!(content_of(&repo, "work").lines, staged.lines);
        repo.git("update-index --force-remove tree");
        assert_eq!(content_of(&repo, "work").lines, first.lines, "taken out");
        repo.git("reset -q --hard");
        repo.git("checkout -q main");
        assert_eq!(content_of(&repo, "work").lines, staged.lines);

        // The base has it, and it was taken out of the index alone.
        repo.git("merge -q --ff-only work");
        repo.git("checkout -q work");
        repo.add("newer", 1);
        let before = content_of(&repo, "work");
        repo.git("update-index --force-remove tree");
        let taken_out = content_of(&repo, "work");
        assert_eq!(taken_out.state, before.state, "it is there");
        let tree = repo.root.join("tree");
        repo.git_in(&tree, "commit -q --allow-empty -m other");
        let moved = content_of(&repo, "work");
        assert_ne!(moved.lines, taken_out.lines);
        assert_ne!(moved.state, taken_out.state);
        repo.git_in(&tree, "commit -q --allow-empty -m another");
        let again = content_of(&repo, "work");
        assert_ne!(again.lines, moved.lines);
        assert_ne!(again.state, moved.state);
    }

    #[test]
    fn a_name_is_not_taken_for_the_end_of_the_one_before() {
        let mut repo = Repo::new();
        for name in ["a", "ab"] {
            repo.write(name, "the same\n");
        }
        repo.git("add -A");
        repo.git("commit -q -m two");
        repo.git("checkout -q -b work");
        repo.git("mv a bc");
        let first = content_of(&repo, "work");
        repo.git("mv bc a");
        repo.git("mv ab c");
        assert_ne!(content_of(&repo, "work").lines, first.lines);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_name_that_is_no_text_is_not_that_of_another_file() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        let mut repo = Repo::new();
        repo.git("checkout -q -b work");
        let of = |name: &[u8]| {
            let path = repo.root.join(OsStr::from_bytes(name));
            fs::write(&path, "new\n").unwrap();
            let content = content_of(&repo, "work");
            fs::remove_file(path).unwrap();
            content
        };
        let (odd, other) = (of(b"\xff"), of(b"\"\\xFF\""));
        assert_ne!(odd.lines, other.lines);
        assert_ne!(odd.state, other.state);
    }

    #[test]
    fn work_that_cannot_be_read_now_is_known_by_nothing() {
        let mut repo = Repo::new();
        repo.git("worktree add -q ../work -b work");
        let folder = repo.root.with_file_name("work");
        fs::write(folder.join("new"), "new\n").unwrap();
        let mut looker = Looker::new(&repo.root);
        looker.see_all();
        let content = |looker: &Looker| {
            let list = looker.list();
            let work = list.iter().find(|work| work.short == "work");
            work.unwrap().content.clone()
        };
        let first = content(&looker);
        assert!(first.is_some());
        let index = repo.root.join(".git/worktrees/work/index");
        let kept = fs::read(&index).unwrap();
        fs::write(&index, "no index").unwrap();
        fs::write(folder.join("new"), "newer\n").unwrap();
        looker.look_at_next();
        assert_eq!(content(&looker), None);
        fs::write(&index, kept).unwrap();
        looker.look_at_next();
        let then = content(&looker);
        assert!(then.is_some() && then != first);
    }

    #[test]
    fn a_text_that_git_does_not_find_for_once_is_counted_the_next_time() {
        // Of a worktree, of the window's own, which is looked at once there is news, and of a
        // branch without one.
        for (place, side) in ["beside", "own", "none"]
            .into_iter()
            .flat_map(|place| ["work", "main"].map(|side| (place, side)))
        {
            let about = format!("{place} {side}");
            let mut repo = Repo::new();
            repo.write("a", "one\n");
            repo.git("add -A");
            repo.git("commit -q -m a");
            repo.git("checkout -q -b work");
            repo.write("a", "one\ntwo\n");
            repo.write("b", "new\n");
            repo.git("add -A");
            repo.git("commit -q -m b");
            if place != "own" {
                repo.git("checkout -q main");
            }
            if place == "beside" {
                repo.git("worktree add -q ../work work");
            }
            let told = |looker: &Looker| {
                let list = looker.list();
                let work = list.into_iter().find(|work| work.short == "work");
                work.map(|work| (work.lines, work.content)).unwrap()
            };
            let mut with_all = Looker::new(&repo.root);
            with_all.see_all();
            let expected = told(&with_all);
            assert_eq!(expected.0.unwrap().added, 2, "{about}");

            let id = repo.git(&format!("rev-parse {side}:a"));
            let (folder, name) = id.trim().split_at(2);
            let object = repo.root.join(".git/objects").join(folder).join(name);
            let away = repo.root.join(".git/away");
            fs::rename(&object, &away).unwrap();
            let mut looker = Looker::new(&repo.root);
            looker.see_all();
            assert_ne!(told(&looker), expected, "{about}");
            looker.look_at_next();
            assert_ne!(told(&looker), expected, "{about}");
            fs::rename(&away, &object).unwrap();
            looker.look_at_next();
            assert_eq!(told(&looker), expected, "{about}");
            looker.see_all();
            assert_eq!(told(&looker), expected, "{about}");
            let before = (looker.looks, looker.counted);
            if place != "beside" {
                looker.look_at_next();
                let now = (looker.looks, looker.counted);
                assert_eq!(now, before, "{about}: no more by time");
            }
        }
    }

    /// How many lines this thread writes in the log of a person, as long as the first one is held.
    pub(crate) fn lines_in_the_log() -> (impl Sized, impl Fn() -> usize) {
        #[derive(Clone, Default)]
        struct Log(Arc<Mutex<Vec<u8>>>);
        impl io::Write for Log {
            fn write(&mut self, text: &[u8]) -> io::Result<usize> {
                self.0.lock().extend(text);
                Ok(text.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let log = Log::default();
        let writer = log.clone();
        let guard = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(move || writer.clone())
            .set_default();
        let lines = move || {
            let text = String::from_utf8(log.0.lock().clone()).unwrap();
            text.lines()
                .filter(|line| line.contains("lapce_proxy"))
                .count()
        };
        (guard, lines)
    }

    /// Where git has the object that `what` names, and a place to hide it at.
    fn object_of(repo: &mut Repo, what: &str) -> [PathBuf; 2] {
        let id = repo.git(&format!("rev-parse {what}"));
        let (folder, name) = id.trim().split_at(2);
        let object = repo.root.join(".git/objects").join(folder).join(name);
        [object, repo.root.join(".git/away")]
    }

    /// What the list has of each row, without when it was read.
    fn all_of(looker: &Looker) -> Vec<ListedWork> {
        let read = ReadAt::default();
        let list = looker.list().into_iter();
        let mut list: Vec<_> =
            list.map(|work| ListedWork { read, ..work }).collect();
        list.sort_by(|a, b| a.short.cmp(&b.short));
        list
    }

    fn look(looker: &mut Looker, has_news: bool) {
        looker.has_news |= has_news;
        let _ = looker.look_at_branches();
        if !has_news {
            looker.look_at_next();
        }
        while looker.go_on(&|| false) != Done::All {}
    }

    /// On `own`, with a branch or a worktree of each kind, and the two commits that main can be at.
    fn of_each_kind() -> (Repo, [String; 2]) {
        let mut repo = Repo::new();
        let text = |name: &str, more: &str| {
            let lines = (0..30).map(|n| format!("{name} {n}\n"));
            lines.collect::<String>() + more
        };
        for name in ["a", "b", "c", "d"] {
            repo.write(name, &text(name, ""));
        }
        repo.git("add -A");
        repo.git("commit -q -m files");
        repo.git("checkout -q -b low");
        repo.add("low", 1);
        repo.git("checkout -q -b high");
        repo.add("high", 2);
        repo.git("checkout -q -b picked main");
        let picked = repo.add("picked", 1);
        repo.git("checkout -q main");
        repo.add("between", 1);
        repo.git(&format!("cherry-pick {picked}"));
        repo.git("checkout -q -b merged");
        repo.add("merged", 1);
        repo.git("checkout -q main");
        repo.git("merge -q --no-ff --no-edit merged");
        repo.git("checkout -q -b renamed");
        fs::remove_file(repo.root.join("b")).unwrap();
        repo.write("b-now", &text("b", "more\n"));
        repo.git("add -A");
        repo.git("commit -q -m renamed");
        for (name, of) in [("beside", "-b beside"), ("loose", "--detach")] {
            repo.git(&format!("worktree add -q {of} ../{name} main"));
            let folder = repo.root.with_file_name(name);
            fs::write(folder.join("c"), text("c", "more\n")).unwrap();
            repo.git_in(&folder, &format!("commit -q -a -m {name}"));
            fs::remove_file(folder.join("d")).unwrap();
            write_long_ago(&folder.join("d-now"), &text("d", "more\n"));
        }
        repo.git("checkout -q main");
        let first = repo.head();
        repo.git("checkout -q --detach");
        repo.add("later", 3);
        repo.add("last", 1);
        let last = repo.head();
        repo.git("checkout -q -b own main");
        repo.write("c", &text("c", "own\n"));
        repo.git("commit -q -a -m own");
        write_long_ago(&repo.root.join("d"), &text("d", "own\n"));
        (repo, [first, last])
    }

    /// So that the time of it is the same each time, and that its count can be kept.
    fn write_long_ago(path: &Path, text: &str) {
        fs::write(path, text).unwrap();
        let file = fs::File::options().write(true).open(path).unwrap();
        let then = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        file.set_modified(then).unwrap();
    }

    /// Each object in turn is away while the list is read for the first time, as main goes on, and as
    /// files are written. `rows` are those that are to be there.
    #[track_caller]
    fn assert_each_is_found_again(
        repo: &Repo,
        mains: &[String; 2],
        (rows, count_merged): (&str, usize),
        is_first_alone: bool,
    ) {
        const LOOKS: usize = 20;
        let main = repo.root.join(".git/refs/heads/main");
        let set_main = |to: &str| fs::write(&main, format!("{to}\n")).unwrap();
        let written =
            [&repo.root, &repo.root.with_file_name("beside")].map(|of| of.join("e"));
        let core_rpc = CoreRpcHandler::new();
        let go_on = |looker: &mut Looker| {
            let end = (0..1000).find(|_| looker.go_on(&|| false) == Done::All);
            assert!(end.is_some(), "it comes to an end");
            looker.tell_changes(&core_rpc);
        };
        // As `run` does with news, and as the time goes by.
        let look_at_branches = |looker: &mut Looker| {
            if let Err(err) = looker.look_at_branches() {
                looker.tell_error(&err, false, &core_rpc);
            }
        };
        let hear = |looker: &mut Looker| {
            looker.has_news = true;
            look_at_branches(looker);
            go_on(looker);
        };
        let look = |looker: &mut Looker| {
            look_at_branches(looker);
            looker.look_at_next();
            go_on(looker);
        };
        let list = |looker: &Looker| -> BTreeMap<String, ListedWork> {
            let read = ReadAt::default();
            let all = looker.list().into_iter();
            all.map(|work| (work.short.clone(), ListedWork { read, ..work }))
                .collect()
        };

        let git = Repository::open(&repo.root).unwrap();
        let mut objects = Vec::new();
        let odb = git.odb().unwrap();
        let all = odb.foreach(|id| {
            objects.push(*id);
            true
        });
        all.unwrap();
        let name_of = |id: Oid| {
            let object = git.find_object(id, None).unwrap();
            let title = object.as_commit().and_then(|of| of.summary().unwrap());
            let text = object.as_blob().map(|of| of.content().to_vec());
            let text = text.map(|of| String::from_utf8(of).unwrap());
            let line = text.as_deref().and_then(|text| text.lines().next());
            let tree = object.as_tree().map(|tree| {
                let names = tree.iter().map(|of| of.name().unwrap().to_string());
                names.collect::<Vec<_>>().join(" ")
            });
            let it = title.or(line).or(tree.as_deref()).unwrap_or_default();
            format!("the {} {it:?}", object.kind().unwrap())
        };
        let away = repo.root.join(".git/away");
        let mut wrong = Vec::new();
        for when in ["first", "main goes on", "files are written"] {
            if when != "first" && is_first_alone {
                break;
            }
            let before = |looker: &mut Looker| match when {
                "main goes on" => {
                    set_main(&mains[0]);
                    hear(looker);
                    set_main(&mains[1]);
                }
                "files are written" => {
                    for path in written.iter().filter(|path| path.exists()) {
                        fs::remove_file(path).unwrap();
                    }
                    hear(looker);
                    for path in &written {
                        write_long_ago(path, "1\n");
                    }
                }
                _ => {}
            };
            before(&mut Looker::new(&repo.root));
            let mut with_all = Looker::new(&repo.root);
            hear(&mut with_all);
            let expected = list(&with_all);
            let names: Vec<_> = expected.keys().map(String::as_str).collect();
            assert_eq!(names.join(" "), rows, "{when}");
            let merged = expected.values().filter(|work| work.is_merged);
            assert_eq!(merged.count(), count_merged, "{when}");
            assert!(!with_all.has_gaps);

            for id in &objects {
                let name = name_of(*id);
                let hex = id.to_string();
                let (folder, rest) = hex.split_at(2);
                let object = repo.root.join(".git/objects").join(folder).join(rest);
                let mut looker = Looker::new(&repo.root);
                before(&mut looker);
                fs::rename(&object, &away).unwrap();
                hear(&mut looker);
                fs::rename(&away, &object).unwrap();
                for _ in 0..LOOKS {
                    if list(&looker) == expected && !looker.has_gaps {
                        break;
                    }
                    look(&mut looker);
                }
                let now = list(&looker);
                if looker.has_gaps || looker.has_news {
                    wrong.push(format!("{when}, {name}: it goes on"));
                }
                for row in now.keys().filter(|row| !expected.contains_key(*row)) {
                    wrong.push(format!("{when}, {name}: {row} is none"));
                }
                for (row, work) in &expected {
                    if now.get(row) != Some(work) {
                        let now = now.get(row).map(|now| (now.lines, now.is_merged));
                        wrong.push(format!("{when}, {name}: {row} is {now:?}"));
                    }
                }
            }
        }
        let count = wrong.len();
        assert!(wrong.is_empty(), "{count} stay:\n{}", wrong.join("\n"));
    }

    /// git moves its objects now and then.
    #[test]
    fn what_git_does_not_find_for_once_is_found_the_next_time() {
        let (repo, mains) = of_each_kind();
        let rows = "beside high loose low merged own picked renamed";
        assert_each_is_found_again(&repo, &mains, (rows, 2), false);
    }

    /// Of these the logs of git tell, by commits that no branch has any more.
    #[test]
    fn a_commit_of_before_that_is_not_found_for_once_is_found_the_next_time() {
        let mut repo = Repo::new();
        repo.add("root", 1);
        // Long ago, as git reads on through those of one time. None but `stale` takes the first ones
        // then.
        let git = Repository::open(&repo.root).unwrap();
        let tree = git.head().unwrap().peel_to_tree().unwrap();
        let mut last = None;
        for n in 0..14 {
            let time = git2::Time::new(1_700_000_000 + n, 0);
            let by = git2::Signature::new("a", "a@example.invalid", &time).unwrap();
            let before = last.map(|id| git.find_commit(id).unwrap());
            let before: Vec<_> = before.iter().collect();
            let title = format!("on-main-{n}");
            let id = git.commit(None, &by, &by, &title, &tree, &before);
            last = Some(id.unwrap());
        }
        repo.git(&format!("update-ref refs/heads/main {}", last.unwrap()));
        // At a commit of main, so there is nothing to list.
        repo.git("branch stale main~10");
        repo.git("checkout -q -b merged");
        for n in 0..8 {
            repo.add(&format!("merged-{n}"), 1);
        }
        repo.git("checkout -q main");
        repo.add("between", 1);
        repo.git("merge -q --no-ff --no-edit merged");
        for n in 0..3 {
            repo.add(&format!("main-{n}"), 1);
        }
        // Both were at a commit that none has any more.
        repo.git("checkout -q -b under");
        repo.add("under", 1);
        repo.add("gone", 1);
        repo.git("checkout -q -b over");
        repo.git("commit -q --amend -m over");
        repo.git("checkout -q under");
        repo.git("reset -q --hard HEAD~1");
        repo.add("under-more", 1);
        // Made on a commit that the lower one has amended since.
        repo.git("checkout -q -b low");
        repo.add("low", 1);
        repo.git("checkout -q -b high");
        repo.add("high", 2);
        repo.git("checkout -q low");
        repo.git("commit -q --amend -m amended");
        // It went back, and on from there.
        repo.git("checkout -q -b back main");
        repo.add("first", 1);
        repo.git("checkout -q -b on-it");
        repo.add("on-it", 1);
        repo.git("checkout -q back");
        repo.add("second", 1);
        repo.git("reset -q --hard HEAD~1");
        repo.add("third", 1);
        // What main was merged into twice parts from it at more than one commit.
        repo.git("checkout -q -b twice main~2");
        repo.add("twice", 1);
        repo.git("merge -q --no-edit main~1");
        repo.add("twice-more", 1);
        repo.git("merge -q --no-edit main");
        repo.git("checkout -q main");
        let mains = [repo.head(), repo.head()];
        let rows = "back high low merged on-it over twice under";
        assert_each_is_found_again(&repo, &mains, (rows, 1), true);
    }

    /// The lists of the others stay, and what is written in the meantime is found.
    #[test]
    fn rows_stay_while_main_cannot_be_read_and_the_own_one_comes_back_as_it_is() {
        let mut repo = Repo::new();
        repo.git("branch other");
        for name in ["first", "second", "third"] {
            repo.add(name, 1);
        }
        repo.git("checkout -q other");
        repo.add("other", 1);
        repo.git("checkout -q -b own main");
        repo.add("one", 1);
        repo.add("two", 1);
        let [between, own] =
            ["main~1", "own~1"].map(|what| object_of(&mut repo, what));
        let mut looker = Looker::new(&repo.root);
        looker.see_all();
        let names = |looker: &Looker| -> Vec<String> {
            all_of(looker).into_iter().map(|work| work.short).collect()
        };
        assert_eq!(names(&looker), ["other", "own"]);

        fs::rename(&between[0], &between[1]).unwrap();
        repo.git("update-ref refs/heads/more own");
        look(&mut looker, true);
        assert_eq!(names(&looker), ["other", "own"]);
        fs::rename(&between[1], &between[0]).unwrap();
        look(&mut looker, false);
        assert_eq!(names(&looker), ["more", "other", "own"]);

        fs::rename(&own[0], &own[1]).unwrap();
        repo.git("update-ref refs/heads/other other~1");
        repo.git("update-ref -d refs/heads/more");
        repo.write("new", "new\n");
        look(&mut looker, true);
        assert_eq!(names(&looker), Vec::<String>::new());
        fs::rename(&own[1], &own[0]).unwrap();
        look(&mut looker, false);
        let mut with_all = Looker::new(&repo.root);
        with_all.see_all();
        assert_eq!(all_of(&with_all)[0].lines.unwrap().added, 3);
        assert_eq!(all_of(&looker), all_of(&with_all));
    }

    /// Where it began can be guessed, and then the rows are arranged for another reason.
    #[test]
    fn a_merged_branch_that_was_away_for_one_step_is_counted_from_where_it_began() {
        let mut repo = Repo::new();
        repo.git("checkout -q -b picked");
        let picked = repo.add("picked", 1);
        repo.git("checkout -q main");
        repo.add("more", 1);
        repo.git(&format!("cherry-pick {picked}"));
        repo.git("checkout -q -b merged");
        repo.add("merged", 1);
        repo.add("merged-more", 1);
        repo.git("checkout -q main");
        repo.add("between", 1);
        repo.git("merge -q --no-ff --no-edit merged");
        let all = repo.git("rev-list --all");
        let other = repo.root.join(".git/refs/heads/other");
        let mains =
            ["main~1", "main~2"].map(|of| repo.git(&format!("rev-parse {of}")));
        let set_other = |to: &str| fs::write(&other, format!("{to}\n")).unwrap();
        set_other(&mains[1]);
        let mut with_all = Looker::new(&repo.root);
        with_all.see_all();
        let expected = all_of(&with_all);
        assert_eq!(expected.iter().filter(|work| work.is_merged).count(), 2);

        for commit in all.lines() {
            let [object, away] = object_of(&mut repo, commit);
            for (step, moves) in (0..8).flat_map(|n| [(n, false), (n, true)]) {
                set_other(&mains[0]);
                let mut looker = Looker::new(&repo.root);
                for n in 0..8 {
                    if n == step {
                        fs::rename(&object, &away).unwrap();
                    }
                    match n {
                        0 => drop(looker.look_at_branches()),
                        _ => drop(looker.go_on(&|| false)),
                    }
                    if n == step {
                        fs::rename(&away, &object).unwrap();
                    }
                }
                while looker.go_on(&|| false) != Done::All {}
                if moves {
                    set_other(&mains[1]);
                }
                for _ in 0..4 {
                    look(&mut looker, false);
                }
                let about = format!("{commit} at {step}, {moves}");
                assert_eq!(all_of(&looker), expected, "{about}");
                assert!(!looker.has_gaps, "{about}");
            }
        }
    }

    #[test]
    fn a_last_commit_that_is_away_is_known() {
        let mut repo = Repo::new();
        repo.add("more", 1);
        let of_main = repo.git("rev-parse HEAD").trim().to_string();
        let tree = repo.git("rev-parse HEAD^{tree}");
        repo.git("remote add origin ../none");
        // These name no commit, and it is no fault of a moment.
        fs::write(repo.root.join(".git/refs/heads/tree"), tree).unwrap();
        repo.git("symbolic-ref refs/heads/to-none refs/heads/none");
        let origin = "refs/remotes/origin";
        repo.git(&format!("symbolic-ref {origin}/HEAD {origin}/none"));
        let own = [
            "checkout -q -b branch".to_string(),
            "checkout -q --detach".to_string(),
            "checkout -q main".to_string(),
        ];
        for (n, checkout) in own.iter().enumerate() {
            repo.git(checkout);
            let last = repo.add(&format!("last-{n}"), 1);
            if n == 2 {
                // Only the remote's `main` has it.
                repo.git(&format!("update-ref {origin}/main {last}"));
                repo.git(&format!("reset -q --hard {of_main}"));
            }
            let [object, away] = object_of(&mut repo, &last);
            let mut looker = Looker::new(&repo.root);
            fs::rename(&object, &away).unwrap();
            drop(looker.look_at_branches());
            assert!(looker.is_one_away, "{checkout}");
            fs::rename(&away, &object).unwrap();
            looker.look_at_branches().unwrap();
            assert!(!looker.is_one_away, "{checkout}");
        }
    }

    #[test]
    fn what_was_not_compared_for_work_that_went_on_has_not_failed() {
        for goes_on in ["", "commit -q --allow-empty -m more", "checkout -q main"] {
            let mut repo = Repo::new();
            repo.git("checkout -q -b picked");
            let picked = repo.add("picked", 1);
            repo.git("checkout -q main");
            repo.add("main", 1);
            repo.git(&format!("cherry-pick {picked}"));
            repo.git("checkout -q picked");
            let mut looker = Looker::new(&repo.root);
            let [object, away] = object_of(&mut repo, "main^:main");
            fs::rename(&object, &away).unwrap();
            looker.settle(&|| false).unwrap();
            assert!(looker.has_failed());
            assert!(!looker.not_compared.is_empty());
            fs::rename(&away, &object).unwrap();
            if !goes_on.is_empty() {
                repo.git(goes_on);
            }
            looker.settle(&|| false).unwrap();
            assert!(!looker.has_failed(), "{goes_on}");
        }
    }

    /// A review asks for it with each news, and there are no looks by time.
    #[test]
    fn what_a_review_stands_on_is_found_again_as_it_is_asked_for() {
        // `over` and `under` were at a commit that none has any more, and `picked` is in main.
        let mut repo = Repo::new();
        repo.git("checkout -q -b picked");
        let picked = repo.add("picked", 1);
        repo.git("checkout -q main");
        repo.add("main", 1);
        repo.git(&format!("cherry-pick {picked}"));
        repo.git("checkout -q -b under");
        repo.add("under", 1);
        repo.add("gone", 1);
        repo.git("checkout -q -b over");
        repo.git("commit -q --amend -m over");
        repo.git("checkout -q under");
        repo.git("reset -q --hard HEAD~1");
        repo.add("under-more", 1);
        let objects = contents(&repo.root.join(".git/objects"));
        let objects: Vec<_> =
            objects.into_iter().filter(|of| of.1.is_some()).collect();
        let away = repo.root.join(".git/away");
        for own in ["picked", "over"] {
            repo.git(&format!("checkout -q {own}"));
            for settles in [false, true] {
                let ask = |looker: &mut Looker| match settles {
                    true => match looker.settle(&|| false) {
                        Ok(Settled::On(on)) => Some(on),
                        _ => None,
                    },
                    false => looker.stands_on().ok(),
                };
                let expected = ask(&mut Looker::new(&repo.root));
                assert!(expected.is_some());
                for (object, _) in &objects {
                    fs::rename(object, &away).unwrap();
                    let mut looker = Looker::new(&repo.root);
                    let first = ask(&mut looker);
                    assert!(
                        first.is_none() || first == expected || looker.has_failed(),
                        "{own} {settles}: no other look comes"
                    );
                    fs::rename(&away, object).unwrap();
                    ask(&mut looker);
                    let now = ask(&mut looker);
                    assert_eq!(
                        now,
                        expected,
                        "{own} {settles} {}",
                        object.display()
                    );
                }
            }
        }
    }

    /// Else one could be told to be gone for good, or to be kept nowhere else.
    #[test]
    fn what_is_told_of_a_branch_that_goes_is_right_or_an_error() {
        let mut repo = Repo::new();
        repo.git("branch stale");
        for name in ["one", "two"] {
            repo.add(name, 1);
        }
        // Another that can be the default one, with work that main lacks and has in it.
        repo.git("checkout -q -b master");
        repo.add("three", 1);
        repo.git("branch on-it");
        repo.add("four", 1);
        repo.git("checkout -q main");
        let of = |root: &Path| {
            let all = Looker::branches(
                root,
                Default::default(),
                Bases::default(),
                &Default::default(),
            );
            let of = |of: &super::InDefault| match of {
                super::InDefault::Merged => "merged".to_string(),
                super::InDefault::OnLine => "on the line".to_string(),
                super::InDefault::Apart => "apart".to_string(),
                super::InDefault::ByContent => "by content".to_string(),
                super::InDefault::Lacks(name) => format!("lacks {name}"),
            };
            all.map(|all| -> BTreeMap<_, _> {
                let all = all
                    .iter()
                    .map(|one| (format!("{:?}", one.id), of(&one.in_default)));
                all.collect()
            })
        };
        let expected = of(&repo.root).unwrap();
        assert_eq!(expected.len(), 4, "{expected:?}");
        let objects = contents(&repo.root.join(".git/objects"));
        let away = repo.root.join(".git/away");
        // Without its last commit a default branch is none for that one time.
        let tips = ["main", "master"].map(|of| object_of(&mut repo, of)[0].clone());
        let objects = objects.iter().filter(|of| of.1.is_some());
        for (object, _) in objects.filter(|of| !tips.contains(of.0)) {
            fs::rename(object, &away).unwrap();
            let found = of(&repo.root);
            fs::rename(&away, object).unwrap();
            for (name, it_is) in found.into_iter().flatten() {
                let about = format!("{name} without {}", object.display());
                assert_eq!(Some(&it_is), expected.get(&name), "{about}");
            }
        }
    }

    /// The rows of before, and the branches as they are now.
    #[test]
    fn two_things_that_fail_at_each_look_are_in_the_log_once() {
        let (_log, lines) = lines_in_the_log();
        let mut repo = Repo::new();
        repo.git("branch left-out");
        repo.git("branch read");
        for name in ["one", "two", "three"] {
            repo.add(name, 1);
        }
        repo.git("checkout -q read");
        repo.add("four", 1);
        repo.git("checkout -q left-out");
        for name in ["five", "six"] {
            repo.add(name, 1);
        }
        let hidden =
            ["left-out~1", "main~1"].map(|of| object_of(&mut repo, of)[0].clone());
        fs::remove_file(&hidden[0]).unwrap();
        let mut looker = Looker::new(&repo.root);
        look(&mut looker, true);
        assert!(looker.has_gaps);
        fs::remove_file(&hidden[1]).unwrap();
        let more = repo.git("rev-parse read");
        fs::write(repo.root.join(".git/refs/heads/more"), more).unwrap();
        let core_rpc = CoreRpcHandler::new();
        let mut look = || {
            let err = looker.look_at_branches().unwrap_err();
            looker.tell_error(&err, false, &core_rpc);
            looker.look_at_next();
            while looker.go_on(&|| false) != Done::All {}
        };
        look();
        let first = lines();
        (0..5).for_each(|_| look());
        assert_eq!(lines(), first);
    }

    /// Its count is known by then, so nothing but the names needs the text.
    #[test]
    fn a_file_is_renamed_though_its_old_text_was_away_as_the_new_one_came() {
        // Of more than 200 and 200 files those alone are paired that have the same text.
        for count in [1, 201] {
            let text = |n: usize| -> String {
                // No other is as long as the first.
                let count = if n == 0 { 50 } else { 40 };
                let lines = (0..count).map(|line| format!("{n} line {line}\n"));
                lines.collect()
            };
            let mut repo = Repo::new();
            for n in 0..count {
                repo.write(&format!("a-{n:03}"), &text(n));
            }
            repo.git("add -A");
            repo.git("commit -q -m a");
            repo.git("checkout -q -b own");
            for n in 0..count {
                fs::remove_file(repo.root.join(format!("a-{n:03}"))).unwrap();
            }
            write_long_ago(&repo.root.join("z"), "z\n");
            let mut looker = Looker::new(&repo.root);
            looker.see_all();
            let [object, away] = object_of(&mut repo, "main:a-000");
            fs::rename(&object, &away).unwrap();
            for n in 0..count {
                let more = if count > 1 && n == 0 { "" } else { "more\n" };
                let path = repo.root.join(format!("c-{n:03}"));
                write_long_ago(&path, &(text(n) + more));
            }
            look(&mut looker, true);
            fs::rename(&away, &object).unwrap();
            look(&mut looker, false);
            let lines = all_of(&looker)[0].lines.unwrap();
            let expected = if count == 1 {
                (2, 0)
            } else {
                (200 * 41 + 1, 200 * 40)
            };
            assert_eq!((lines.added, lines.removed), expected);
        }
    }

    /// Its count is known from before, but not what it is known by.
    #[test]
    fn a_deleted_picture_that_is_away_for_once_is_read_again() {
        let mut repo = Repo::new();
        fs::write(repo.root.join("a.png"), [0, 1, 2, 3]).unwrap();
        repo.git("add -A");
        repo.git("commit -q -m a");
        repo.git("checkout -q -b own");
        fs::remove_file(repo.root.join("a.png")).unwrap();
        let mut looker = Looker::new(&repo.root);
        looker.see_all();
        let [object, away] = object_of(&mut repo, "main:a.png");
        fs::rename(&object, &away).unwrap();
        look(&mut looker, true);
        assert_eq!(all_of(&looker)[0].content, None);
        fs::rename(&away, &object).unwrap();
        look(&mut looker, false);
        assert!(all_of(&looker)[0].content.is_some());
    }

    #[test]
    fn a_repository_in_the_work_whose_commit_is_away_for_once_is_read_again() {
        let mut repo = Repo::new();
        repo.git("checkout -q -b own");
        let inner = repo.root.join("inner");
        fs::create_dir(&inner).unwrap();
        repo.git_in(&inner, "init -q");
        fs::write(inner.join("a"), "a\n").unwrap();
        repo.git_in(&inner, "add -A");
        repo.git_in(&inner, "commit -q -m a");
        let id = repo.git_in(&inner, "rev-parse HEAD");
        let (folder, name) = id.trim().split_at(2);
        let object = inner.join(".git/objects").join(folder).join(name);
        let away = inner.join(".git/away");
        fs::rename(&object, &away).unwrap();
        let mut looker = Looker::new(&repo.root);
        looker.see_all();
        assert_eq!(all_of(&looker)[0].content, None);
        fs::rename(&away, &object).unwrap();
        look(&mut looker, false);
        let mut with_all = Looker::new(&repo.root);
        with_all.see_all();
        assert!(all_of(&with_all)[0].content.is_some());
        assert_eq!(all_of(&looker), all_of(&with_all));
    }

    /// libgit2 does not know what such a one has, and that stays so.
    #[test]
    fn a_repository_in_the_work_that_is_never_opened_leaves_it_as_it_is() {
        let mut repo = Repo::new();
        repo.git("checkout -q -b own");
        let inner = repo.root.join("inner");
        fs::create_dir(&inner).unwrap();
        repo.git_in(&inner, "init -q");
        repo.git_in(&inner, "commit -q --allow-empty -m a");
        repo.git("add inner");
        repo.git("commit -q -m inner");
        // Else what the index says of it is enough.
        fs::remove_file(repo.root.join(".git/index")).unwrap();
        repo.git_in(&inner, "config core.repositoryformatversion 1");
        repo.git_in(&inner, "config extensions.ofLater true");
        assert!(Repository::open(&inner).is_err());
        repo.write("new", "new\n");
        let mut looker = Looker::new(&repo.root);
        looker.see_all();
        let all = all_of(&looker);
        assert!(all[0].content.is_some());
        let before = looker.looks;
        look(&mut looker, false);
        assert_eq!(looker.looks, before, "nothing is to be read again");
    }

    /// What failed against a base that it is not compared with any more.
    #[test]
    fn a_worktree_is_not_read_again_for_what_is_not_asked_for_any_more() {
        let mut repo = Repo::new();
        repo.write("a", "old\n");
        repo.git("add -A");
        repo.git("commit -q -m old");
        repo.git("branch old");
        repo.write("a", "main\n");
        repo.git("commit -q -a -m main");
        repo.git("checkout -q -b own");
        repo.add("own", 1);
        let [object, _] = object_of(&mut repo, "old:a");
        fs::remove_file(object).unwrap();
        let mut looker = Looker::new(&repo.root);
        let id = WorkId::Branch("refs/heads/own".to_string());
        let mut compare_with = |name: &str| {
            let base = ReviewBase::Named(name.to_string());
            looker.bases = [(id.clone(), base)].into();
            looker.see_all();
            let look_of = |looker: &Looker| {
                let all: Vec<_> = looker.worktrees.values().collect();
                assert_eq!(all.len(), 1);
                all[0].look
            };
            let before = look_of(&looker);
            look(&mut looker, false);
            look_of(&looker) > before
        };
        assert!(compare_with("refs/heads/old"));
        assert!(!compare_with("HEAD"));
    }

    #[test]
    fn each_branch_that_could_not_be_read_has_its_turn() {
        let mut repo = Repo::new();
        for name in ["a", "b", "c"] {
            repo.git(&format!("checkout -q -b {name} main"));
            repo.add(name, 1);
            repo.git("checkout -q main");
        }
        // One text makes the count fail, a tree all of it.
        for what in ["a:a", "b^{tree}", "c:c"] {
            let [object, _] = object_of(&mut repo, what);
            fs::remove_file(object).unwrap();
        }
        let mut looker = Looker::new(&repo.root);
        looker.see_all();
        let failed = |looker: &Looker| -> Vec<u64> {
            let all = looker.counts.values().map(|counted| counted.failed);
            let compared = looker.not_compared.values().map(|of| of.look);
            all.map(Option::unwrap).chain(compared).collect()
        };
        assert_eq!(failed(&looker).len(), 6);
        let before = looker.looks;
        for _ in 0..3 {
            look(&mut looker, false);
        }
        let now = failed(&looker);
        assert!(now.iter().all(|look| *look > before), "{now:?} {before}");
    }

    /// As in a clone without the texts of before.
    #[test]
    fn what_fails_again_and_again_is_in_the_log_once() {
        let (_log, lines) = lines_in_the_log();
        let mut repo = Repo::new();
        repo.write("a", "one\n");
        repo.write("b", "b\n");
        repo.git("add -A");
        repo.git("commit -q -m a");
        for name in ["beside", "branch", "own"] {
            repo.git(&format!("checkout -q -b {name} main"));
            repo.write("a", &format!("one\n{name}\n"));
            repo.git("mv b c");
            repo.git(&format!("commit -q -a -m {name}"));
        }
        repo.git("worktree add -q ../beside beside");
        let hidden = ["main:a", "main:b"].map(|what| object_of(&mut repo, what));
        for [object, _] in &hidden {
            fs::rename(object, object.with_extension("away")).unwrap();
        }
        let mut looker = Looker::new(&repo.root);
        looker.see_all();
        let first = lines();
        assert!(first > 0);
        for _ in 0..5 {
            look(&mut looker, false);
            look(&mut looker, true);
        }
        assert_eq!(lines(), first, "it fails in the same way");

        // Again once it was there.
        for [object, _] in &hidden {
            fs::rename(object.with_extension("away"), object).unwrap();
        }
        for _ in 0..5 {
            look(&mut looker, false);
        }
        assert_eq!(lines(), first, "it works");
        let [object, _] = &hidden[0];
        fs::remove_file(object).unwrap();
        repo.write("a", "one\nown\nmore\n");
        look(&mut looker, true);
        let again = lines();
        assert!(again > first, "it fails anew");
        for _ in 0..5 {
            look(&mut looker, false);
        }
        assert_eq!(lines(), again);

        // A folder that is no repository any more, and a default branch without its commit.
        let core_rpc = CoreRpcHandler::new();
        let git = repo.root.join(".git");
        let aside = repo.root.with_file_name("aside");
        fs::rename(&git, &aside).unwrap();
        for _ in 0..5 {
            let err = looker.look_at_branches().unwrap_err();
            looker.tell_error(&err, false, &core_rpc);
        }
        assert_eq!(lines(), again + 1);
        fs::rename(&aside, &git).unwrap();
        let [commit, _] = object_of(&mut repo, "branch");
        fs::remove_file(commit).unwrap();
        looker.look_at_branches().unwrap();
        repo.git("update-ref refs/heads/more main");
        look(&mut looker, true);
        let again = lines();
        for _ in 0..5 {
            look(&mut looker, false);
        }
        assert_eq!(lines(), again, "a branch is left out");
    }

    #[test]
    fn a_shallow_clone_has_all_that_it_can_have() {
        let mut repo = Repo::new();
        for name in ["a", "b", "c"] {
            repo.add(name, 1);
        }
        repo.git("checkout -q -b merged");
        repo.add("d", 1);
        repo.git("checkout -q main");
        repo.git("merge -q --no-ff --no-edit merged");
        let from = repo.root.display().to_string().replace('\\', "/");
        let from = format!("file:///{}", from.trim_start_matches('/'));
        repo.git(&format!("clone -q --depth 2 {from} ../shallow"));
        let shallow = repo.root.with_file_name("shallow");
        repo.git_in(&shallow, "checkout -q -b in main^2");
        fs::write(shallow.join("new"), "new\n").unwrap();
        let mut looker = Looker::new(&shallow);
        looker.see_all();
        assert!(!looker.has_gaps);
        assert_eq!(all_of(&looker).len(), 1);
    }

    #[test]
    fn the_others_are_looked_at_while_something_writes_in_the_own_worktree() {
        let mut repo = Repo::new();
        repo.git("branch own");
        repo.git("checkout -q own");
        repo.git("worktree add -q ../work -b work main");
        let folder = repo.root.with_file_name("work");
        // Each look at it takes longer than till the next news.
        for n in 0..200 {
            repo.write(&format!("new-{n}"), "new\n");
        }
        let core_rpc = CoreRpcHandler::new();
        let looker = Looker::new(&repo.root);
        let (sender, news) = unbounded();
        let tells = core_rpc.clone();
        thread::spawn(move || run(looker, news, &LastBases::default(), &tells));
        sender.send(News::Want(Some(Vec::new()))).unwrap();
        let (own, is_done) = (repo.root.clone(), Arc::new(AtomicBool::new(false)));
        let is_over = is_done.clone();
        let writes = thread::spawn(move || {
            for n in 0.. {
                if is_over.load(Ordering::SeqCst) {
                    return;
                }
                fs::write(own.join("log"), "line\n".repeat(n % 50 + 1)).unwrap();
                sender.send(News::Git).unwrap();
            }
        });
        let has = |lines: usize| {
            move |work: &ListedWork| work.lines.is_some_and(|of| of.added == lines)
        };
        for lines in [1, 2] {
            fs::write(folder.join("new"), "1\n".repeat(lines)).unwrap();
            let is_it = has(lines);
            wait_for(&core_rpc, "the file", |heard| {
                changes(heard, "work").is_some_and(|work| is_it(&work))
            });
        }
        is_done.store(true, Ordering::SeqCst);
        writes.join().unwrap();
    }

    #[test]
    fn the_pause_is_ten_looks_long_and_has_a_bound() {
        let of = |took: f64, rest: Duration| {
            let took = Duration::from_secs_f64(took);
            super::pause_after(took, rest).as_secs_f64()
        };
        for (took, pause) in [
            (0.01, 2.0),
            (0.2, 2.0),
            (1.0, 10.0),
            (3.0, 30.0),
            (6.0, 30.0),
            (14.0, 70.0),
            (17.0, 85.0),
            (100.0, 500.0),
        ] {
            assert_eq!(of(took, super::PAUSE), pause, "after {took}");
        }
        assert_eq!(of(0.01, super::SELDOM), 5.0);
    }

    #[test]
    fn work_says_when_it_was_read_and_is_not_told_again_for_that_alone() {
        let mut repo = Repo::with_stack();
        repo.git("checkout -q main");
        repo.git("worktree add -q ../work -b work middle");
        let folder = repo.root.with_file_name("work");
        fs::write(folder.join("new"), "new\n").unwrap();
        let mut looker = Looker::new(&repo.root);
        let core_rpc = CoreRpcHandler::new();
        let told = || {
            let told = core_rpc.rx().try_iter().map(|told| match told {
                CoreRpc::Notification(told) => match *told {
                    CoreNotification::AllWork { all, .. } => all.unwrap().list,
                    CoreNotification::WorkChanged { changed, .. } => changed,
                    other => panic!("{other:?}"),
                },
                _ => panic!("no notification"),
            });
            told.flatten().collect::<Vec<_>>()
        };
        let before = milliseconds();
        looker.see_all();
        looker.tell_changes(&core_rpc);
        let after = milliseconds();
        let first = told();
        for work in first.iter().filter(|work| work.content.is_some()) {
            let ReadAt { began, ended } = work.read;
            let times = [before, began, ended, after];
            assert!(times.is_sorted(), "{}: {times:?}", work.short);
        }
        assert!(first.iter().any(|work| work.worktree.is_none()));

        thread::sleep(Duration::from_millis(5));
        looker.look_at_next();
        looker.tell_changes(&core_rpc);
        assert_eq!(told(), []);
        fs::write(folder.join("new"), "newer\n").unwrap();
        looker.look_at_next();
        looker.tell_changes(&core_rpc);
        let then = told();
        assert_eq!(then.len(), 1);
        let of = |all: &[ListedWork], name: &str| {
            all.iter().find(|work| work.short == name).unwrap().clone()
        };
        assert!(then[0].read.began > of(&first, "work").read.ended);

        // But if the app asks for it by itself.
        for (name, before) in [("work", &then), ("high", &first)] {
            thread::sleep(Duration::from_millis(5));
            let before = of(before, name);
            looker.answer(WorkAsked {
                id: before.id.clone(),
                has_files: false,
                answer: Box::new(|_| {}),
            });
            looker.tell_changes(&core_rpc);
            let now = told();
            assert_eq!(now.len(), 1, "{name}");
            assert_eq!(now[0].content, before.content);
            assert!(now[0].read.began > before.read.ended, "{name}");
        }
    }

    fn milliseconds() -> i64 {
        let read = Reading::begin().end();
        read.began
    }

    /// What a person compares it with says nothing of the work.
    #[test]
    fn another_base_that_was_chosen_leaves_what_work_is_known_by() {
        let mut repo = Repo::with_stack();
        repo.git("checkout -q main");
        repo.git("worktree add -q ../middle middle");
        let folder = repo.root.with_file_name("middle");
        fs::write(folder.join("new"), "new\n").unwrap();
        let contents = |looker: &Looker| -> BTreeMap<_, _> {
            let list = looker.list().into_iter();
            list.map(|work| (work.short, (work.lines, work.content)))
                .collect()
        };
        let mut looker = Looker::new(&repo.root);
        looker.see_all();
        let own = contents(&looker);
        for name in ["high", "middle"] {
            let id = WorkId::Branch(format!("refs/heads/{name}"));
            let base = ReviewBase::Named("refs/heads/main".to_string());
            looker.bases.insert(id, base);
        }
        looker.see_all();
        // One that has not seen it with the base of its own.
        let mut anew = Looker::new(&repo.root);
        anew.bases = looker.bases.clone();
        anew.see_all();
        for looker in [&looker, &anew] {
            let chosen = contents(looker);
            for name in ["high", "middle"] {
                assert_ne!(chosen[name].0, own[name].0, "{name}: its lines");
                assert!(own[name].1.is_some(), "{name}");
                assert_eq!(chosen[name].1, own[name].1, "{name}");
            }
        }
    }

    /// Also where that is the one that it has by itself.
    #[test]
    fn a_review_against_a_chosen_base_is_known_by_nothing() {
        let repo = Repo::with_stack();
        let mut reviewed = Reviewed::new();
        assert!(reviewed.look(&repo).content.is_some());
        let base = ReviewBase::Named("refs/heads/middle".to_string());
        reviewed.reviews.want(None);
        reviewed.reviews.want(Some(base));
        let review = reviewed.look(&repo);
        assert_eq!(
            (review.base.as_str(), review.files.len()),
            ("refs/heads/middle", 1)
        );
        assert_eq!(review.content, None);
    }

    #[test]
    fn work_that_only_renames_a_file_is_not_known_by_its_text() {
        let mut repo = Repo::new();
        let text: String = (0..40).map(|n| format!("line {n}\n")).collect();
        repo.write("a", &text);
        repo.git("add a");
        repo.git("commit -q -m a");
        repo.git("checkout -q -b work");
        repo.git("mv a b");
        repo.git("commit -q -m work");
        let first = content_of(&repo, "work");
        repo.git("checkout -q main");
        repo.write("a", &text.replace("line 3\n", "3\n"));
        repo.git("commit -q -a -m main");
        repo.git("checkout -q work");
        repo.git("rebase -q main");
        assert_eq!(content_of(&repo, "work").lines, first.lines);
        repo.git("mv b c");
        assert_ne!(content_of(&repo, "work").lines, first.lines);
    }

    /// As on a disk that has none.
    #[cfg(unix)]
    #[test]
    fn a_mode_on_disk_is_not_told_where_git_goes_by_none() {
        use std::os::unix::fs::PermissionsExt;
        let mut repo = Repo::new();
        repo.git("checkout -q -b work");
        repo.git("config core.fileMode false");
        repo.write("a", "new\n");
        let first = content_of(&repo, "work");
        let file = repo.root.join("a");
        let set = |mode| {
            let mode = fs::Permissions::from_mode(mode);
            fs::set_permissions(&file, mode).unwrap();
        };
        set(0o755);
        assert_eq!(content_of(&repo, "work"), first);
        // git has it as one that runs.
        repo.git("add a");
        repo.git("update-index --chmod=+x a");
        repo.write("a", "newer\n");
        let runs = content_of(&repo, "work");
        set(0o644);
        assert_eq!(content_of(&repo, "work"), runs);
        repo.git("config core.fileMode true");
        assert_ne!(content_of(&repo, "work").state, runs.state);
    }

    #[test]
    fn the_files_of_work_are_told_with_what_no_commit_has() {
        let mut repo = Repo::with_stack();
        repo.git("checkout -q main");
        repo.git("worktree add -q ../work -b work middle");
        let folder = repo.root.with_file_name("work");
        let write = |name: &str, text: &[u8]| {
            fs::write(folder.join(name), text).unwrap();
        };
        write("kept", b"kept\n");
        write("old", b"one\ntwo\nthree\nfour\n");
        repo.git_in(&folder, "add -A");
        repo.git_in(&folder, "commit -q -m work");
        write("late", b"late\n");
        write("picture", b"\0\xff");
        fs::rename(folder.join("old"), folder.join("renamed")).unwrap();
        let mut looker = Looker::new(&repo.root);
        let id = |name: &str| WorkId::Branch(format!("refs/heads/{name}"));
        let mut files_of = |name: &str| {
            let work = looker.place_of(&id(name)).unwrap()?.files().unwrap()?;
            let files = work.files.iter().map(|file| {
                let name = file.diff.path().strip_prefix(&work.root).unwrap();
                let [old, new] = file.texts.clone().unwrap();
                let text = file.not_committed.clone();
                assert_eq!(old, None);
                if let Some(text) = &text {
                    assert_eq!(new, Some(text_id(text.as_bytes())));
                }
                (name.display().to_string(), text)
            });
            let files: Vec<_> = files.collect();
            Some((files, work.commit, work.head))
        };
        let (files, commit, head) = files_of("work").unwrap();
        let text = |text: &str| Some(text.to_string());
        let expected = [
            ("kept", None),
            ("late", text("late\n")),
            ("picture", None),
            ("renamed", text("one\ntwo\nthree\nfour\n")),
        ];
        let expected = expected.map(|(name, text)| (name.to_string(), text));
        assert_eq!(files, expected);
        let mut tip = |name: &str| Some(repo.git(&format!("rev-parse {name}")));
        assert_eq!((commit, head), (tip("middle"), tip("work")));

        let (files, commit, head) = files_of("high").unwrap();
        assert!(files.iter().all(|(_, text)| text.is_none()), "{files:?}");
        assert_eq!((files.len(), commit), (1, tip("middle")));
        assert_eq!(head, tip("high"));
        assert_eq!(files_of("nobody"), None);
        repo.git("branch empty main");
        assert_eq!(files_of("empty"), None, "it has nothing");
        repo.git("merge -q --no-ff --no-edit low");
        assert_eq!(files_of("low"), None, "it is merged");
    }

    /// The folder of the window has other files at the paths of a branch without a worktree.
    #[test]
    fn the_texts_of_a_branch_are_those_of_its_commit() {
        let mut repo = Repo::new();
        let text: String = (0..40).map(|n| format!("line {n}\n")).collect();
        for name in ["changed", "gone", "folder/in", "was_file", "link"] {
            repo.write(name, &format!("{name}\n"));
        }
        repo.write("old", &text);
        repo.git("add -A");
        repo.git("commit -q -m main");
        repo.git("checkout -q -b work");
        repo.git("rm -q -r gone folder was_file");
        repo.write("changed", "changed\nmore\n");
        repo.write("folder", "a file now\n");
        repo.write("was_file/in", "a folder now\n");
        repo.write("link", "of the branch\n");
        repo.git("mv old moved");
        repo.write("moved", &text.replace("line 3\n", "3\n"));
        repo.write("new", "new\n");
        repo.write("not_in_main", "of the branch\n");
        repo.git("add -A");
        repo.git("commit -q -m work");
        repo.git("checkout -q main");
        for name in ["moved", "not_in_main"] {
            repo.write(name, "in no commit\n");
        }
        #[cfg(unix)]
        {
            fs::remove_file(repo.root.join("link")).unwrap();
            std::os::unix::fs::symlink("changed", repo.root.join("link")).unwrap();
        }

        let git = Repository::open(&repo.root).unwrap();
        let in_commit = |name: &str, path: &Path| {
            let tree = git.revparse_single(name).unwrap().peel_to_tree().unwrap();
            let blob = git.find_blob(tree.get_path(path).unwrap().id()).unwrap();
            text_id(blob.content())
        };
        let id = WorkId::Branch("refs/heads/work".to_string());
        let texts = |repo: &Repo| {
            let mut looker = Looker::new(&repo.root);
            let place = looker.place_of(&id).unwrap().unwrap();
            let work = place.files().unwrap().unwrap();
            let own =
                |path: &Path| path.strip_prefix(&work.root).unwrap().to_owned();
            let files = work.files.iter().map(|file| {
                let (old, new) = match &file.diff {
                    FileDiff::Added(new) => (None, Some(new)),
                    FileDiff::Deleted(old) => (Some(old), None),
                    FileDiff::Modified(path) => (Some(path), Some(path)),
                    FileDiff::Renamed { old, new, .. } => (Some(old), Some(new)),
                };
                let of_git = [
                    old.map(|old| in_commit("main", &own(old))),
                    new.map(|new| in_commit("work", &own(new))),
                ];
                assert_eq!(file.texts, Some(of_git), "{:?}", file.diff);
                (own(file.diff.path()), file.diff.kind(), file.texts.clone())
            });
            (files.collect::<Vec<_>>(), work.content.clone())
        };
        let without = texts(&repo);
        let names = without.0.iter().map(|(path, ..)| path.to_str().unwrap());
        let mut names: Vec<_> = names.map(|name| name.replace('\\', "/")).collect();
        names.sort();
        let expected = [
            "changed",
            "folder",
            "folder/in",
            "gone",
            "link",
            "moved",
            "new",
            "not_in_main",
            "was_file",
            "was_file/in",
        ];
        assert_eq!(names, expected);
        repo.git("worktree add -q ../work work");
        assert_eq!(texts(&repo), without, "with a worktree");
    }

    /// Files of a program that nobody told git to ignore.
    #[test]
    fn the_texts_of_work_that_is_told_are_not_too_many() {
        let mut repo = Repo::new();
        repo.git("worktree add -q ../work -b work");
        let folder = repo.root.with_file_name("work");
        let large = "a".repeat(1_900_000);
        for n in 10..25 {
            fs::write(folder.join(format!("large-{n}")), &large).unwrap();
        }
        fs::write(folder.join("small"), "small\n").unwrap();
        let mut looker = Looker::new(&repo.root);
        let id = WorkId::Branch("refs/heads/work".to_string());
        let work = looker
            .place_of(&id)
            .unwrap()
            .unwrap()
            .files()
            .unwrap()
            .unwrap();
        assert!(work.files.iter().all(|file| file.texts.is_some()));
        let texts = work.files.iter().map(|file| file.not_committed.as_ref());
        let texts: Vec<_> = texts.map(|text| text.map(String::len)).collect();
        assert_eq!(texts.len(), 16);
        let sum: usize = texts.iter().flatten().sum();
        assert!((18_000_000..=20_000_000).contains(&sum), "{texts:?}");
        assert_eq!((texts[0], texts[15]), (Some(large.len()), Some(6)));
    }

    /// As a sparse checkout does with files that somebody has staged.
    #[test]
    fn the_texts_of_files_that_are_not_on_disk_are_not_too_many() {
        let mut repo = Repo::new();
        repo.git("checkout -q -b work");
        let large = "a".repeat(1_900_000);
        for n in 10..25 {
            repo.write(&format!("large-{n}"), &format!("{n}{large}"));
        }
        repo.write("small", "small\n");
        repo.git("add -A");
        for n in 10..25 {
            repo.git(&format!("update-index --skip-worktree large-{n}"));
            fs::remove_file(repo.root.join(format!("large-{n}"))).unwrap();
        }
        let mut looker = Looker::new(&repo.root);
        let id = WorkId::Branch("refs/heads/work".to_string());
        let work = looker.place_of(&id).unwrap().unwrap();
        let work = work.files().unwrap().unwrap();
        let texts = work.files.iter().map(|file| file.not_committed.as_ref());
        let texts: Vec<_> = texts.map(|text| text.map(String::len)).collect();
        assert_eq!(texts.len(), 16);
        let sum: usize = texts.iter().flatten().sum();
        assert!((18_000_000..=20_000_000).contains(&sum), "{texts:?}");
        assert_eq!((texts[0], texts[15]), (Some(large.len() + 2), Some(6)));
    }

    /// The answer with the files is held up, as where many are read.
    #[test]
    fn the_list_goes_on_while_the_files_of_work_are_read() {
        let repo = Repo::with_stack();
        let core_rpc = CoreRpcHandler::new();
        let tells = TellsAllWork::default();
        let (go_on, goes_on) = unbounded();
        let (sender, answers) = unbounded();
        let without = sender.clone();
        let ask = |has_files, answer| {
            let id = WorkId::Branch("refs/heads/low".to_string());
            let asked = WorkAsked {
                id,
                has_files,
                answer,
            };
            tells.files_of(asked, &repo.root, &core_rpc);
        };
        ask(
            true,
            Box::new(move |_| {
                goes_on.recv().unwrap();
                sender.send("with files").unwrap();
            }),
        );
        ask(false, Box::new(move |_| without.send("without").unwrap()));
        let first = answers.recv_timeout(Duration::from_secs(10));
        go_on.send(()).unwrap();
        assert_eq!(first, Ok("without"));
        let next = answers.recv_timeout(Duration::from_secs(10));
        assert_eq!(next, Ok("with files"));
    }

    #[test]
    fn one_piece_of_work_is_told_of_while_the_list_is_not_asked_for() {
        let repo = Repo::with_stack();
        let core_rpc = CoreRpcHandler::new();
        let tells = TellsAllWork::default();
        let ask_with = |name: &str, has_files| {
            let (sender, answer) = unbounded();
            let asked = WorkAsked {
                id: WorkId::Branch(format!("refs/heads/{name}")),
                has_files,
                answer: Box::new(move |work| sender.send(work).unwrap()),
            };
            tells.files_of(asked, &repo.root, &core_rpc);
            let answer = answer.recv_timeout(Duration::from_secs(20));
            answer.unwrap().unwrap()
        };
        let ask = |name: &str| ask_with(name, false);
        let low = ask("low").unwrap();
        let with_files = ask_with("low", true).unwrap();
        assert_eq!(with_files.content, low.content);
        assert!(!with_files.files.is_empty());
        assert_eq!(
            low.content.as_ref(),
            seen(&repo, &repo.root)["low"].content.as_ref()
        );
        assert_eq!(low.files, []);
        assert_eq!(ask("nobody"), None);
        let before = ask("high").unwrap();
        tells.at_github.put(at_github(&[("high", "low", UNKNOWN)]));
        let after = ask("high").unwrap();
        assert!(
            before.commit != after.commit,
            "GitHub has said another base"
        );
        // SAFETY: it has no conditions.
        #[cfg(unix)]
        if unsafe { libc::getuid() } != 0 {
            // Root reads all files.
            use std::os::unix::fs::PermissionsExt;
            fs::write(repo.root.join("closed"), "closed\n").unwrap();
            let none = fs::Permissions::from_mode(0o0);
            fs::set_permissions(repo.root.join("closed"), none).unwrap();
            let work = ask_with("high", true).unwrap();
            assert_eq!(work.content, None);
            let unread = work.files.iter().filter(|file| file.texts.is_none());
            let unread: Vec<_> = unread.map(|file| file.diff.path()).collect();
            assert_eq!(unread, [&work.root.join("closed")]);
            assert!(work.files.len() > 1);
        }
        assert!(core_rpc.rx().is_empty(), "nobody has asked for the list");
    }

    /// As one that an agent has just been given.
    #[test]
    fn a_branch_without_a_commit_stands_on_what_it_was_made_of() {
        for count in 1..=3 {
            let mut repo = Repo::new();
            repo.git("checkout -q -b low");
            for n in 0..count {
                repo.add(&format!("low-{n}"), 1);
            }
            repo.git("checkout -q -b high");
            let low = format!("low on main +{count} -0");
            assert_eq!(told(&repo), ["high on low +0 -0", &low]);
            // Without a change it has the work of the lower one.
            let mut reviewed = Reviewed::new();
            let review = reviewed.look(&repo);
            assert_eq!((review.base.as_str(), review.files.len()), ("main", count));
            repo.write("new", "new\n");
            let review = reviewed.look(&repo);
            assert_eq!((review.base.as_str(), review.files.len()), ("low", 1));
            repo.add("new", 1);
            let review = reviewed.look(&repo);
            assert_eq!((review.base.as_str(), review.files.len()), ("low", 1));
            assert_eq!(told(&repo), ["high on low +1 -0", &low]);

            // Another that is made there stands on the same one.
            repo.git("branch beside low");
            repo.git("checkout -q low");
            let list = told(&repo);
            assert!(
                list.contains(&"beside on low +0 -0".to_string()),
                "{list:?}"
            );
            assert!(list.contains(&low), "{list:?}");
        }
    }

    #[test]
    fn a_chosen_base_is_taken() {
        let mut repo = Repo::with_stack();
        let mut looker = Looker::new(&repo.root);
        let high = WorkId::Branch("refs/heads/high".into());
        let mut on = |base: &str| {
            looker.bases = [(high.clone(), ReviewBase::Named(base.into()))].into();
            looker.see_all();
            let list = looker.list();
            let work = list.iter().find(|work| work.id == high).unwrap();
            (work.stands_on.short.clone(), work.lines.unwrap().added)
        };
        assert_eq!(on("refs/heads/low"), ("low".into(), 6));
        assert_eq!(on("main"), ("main".into(), 7));
        assert_eq!(on("no-such"), ("middle".into(), 4), "one that is gone");
        // From where it was made of that one, which has another commit since.
        repo.git("checkout -q low");
        repo.git("commit -q --amend -m other");
        assert_eq!(on("low"), ("low".into(), 6));
    }

    /// By the short names of the branches, with the one that the pull request of each is to be merged
    /// into and its commit at GitHub.
    fn at_github(all: &[(&str, &str, &str)]) -> Bases {
        let of = |(name, base, commit): &(&str, &str, &str)| {
            let base = Base {
                name: base.to_string(),
                remotes: vec!["origin".to_string()],
                commit: commit.to_string(),
            };
            (format!("refs/heads/{name}"), base)
        };
        Arc::new(all.iter().map(of).collect())
    }

    /// What `high` stands on by that, its lines that are added and the commit that these are counted
    /// from. The review of it says the same, as does a look that has found it otherwise before.
    #[track_caller]
    fn high_on(repo: &mut Repo, bases: Bases) -> (ReviewBase, String, u64, String) {
        let high = WorkId::Branch("refs/heads/high".into());
        let of = |looker: &mut Looker| {
            looker.see_all();
            let list = looker.list();
            let work = list.into_iter().find(|work| work.id == high).unwrap();
            let on = work.stands_on;
            let added = work.lines.unwrap().added as u64;
            (on.base, on.short, added, on.commit.unwrap())
        };
        let mut looker = Looker::new(&repo.root);
        looker.at_github = bases.clone();
        let first = of(&mut looker);
        let mut again = Looker::new(&repo.root);
        of(&mut again);
        again.at_github = bases.clone();
        assert_eq!(of(&mut again), first, "after another look");
        repo.git("checkout -q high");
        let last = LastBases::default();
        last.put(bases);
        let mut reviewed = Reviewed::with(last);
        let review = reviewed.look(repo);
        assert_eq!(
            (&review.base, review.commit.as_ref()),
            (&first.1, Some(&first.3))
        );
        first
    }

    const UNKNOWN: &str = "1234567890123456789012345678901234567890";

    #[test]
    fn the_base_of_a_pull_request_goes_before_the_logs() {
        let mut repo = Repo::with_stack();
        let named = |name: &str| ReviewBase::Named(name.to_string());
        let [main, low, middle] = ["main", "low", "middle"]
            .map(|name| repo.git(&format!("rev-parse {name}")));
        let by_logs = high_on(&mut repo, Bases::default());
        let expected = (
            named("refs/heads/middle"),
            "middle".into(),
            4,
            middle.clone(),
        );
        assert_eq!(by_logs, expected);
        let on = high_on(&mut repo, at_github(&[("high", "low", UNKNOWN)]));
        assert_eq!(on, (named("refs/heads/low"), "low".into(), 6, low.clone()));
        let on = high_on(&mut repo, at_github(&[("high", "main", UNKNOWN)]));
        let on_main = (ReviewBase::Automatic, "main".into(), 7, main);
        assert_eq!(on, on_main);
        let on = high_on(&mut repo, at_github(&[("high", "gone", UNKNOWN)]));
        assert_eq!(on, by_logs, "neither the branch nor the commit is here");
        let on = high_on(&mut repo, at_github(&[("high", "gone", &low)]));
        assert_eq!(
            on,
            (named("refs/heads/gone"), "gone".into(), 6, low.clone())
        );

        // One that a person chose goes before it.
        let mut looker = Looker::new(&repo.root);
        looker.at_github = at_github(&[("high", "low", UNKNOWN)]);
        let high = WorkId::Branch("refs/heads/high".into());
        looker.bases = [(high.clone(), named("main"))].into();
        looker.see_all();
        let list = looker.list();
        let work = list.iter().find(|work| work.id == high).unwrap();
        assert_eq!(
            (&*work.stands_on.short, work.lines.unwrap().added),
            ("main", 7)
        );

        // At the remote alone.
        repo.git("update-ref refs/remotes/origin/low low");
        repo.git("branch -q -D low");
        let on = high_on(&mut repo, at_github(&[("high", "low", UNKNOWN)]));
        assert_eq!(on, (named("refs/remotes/origin/low"), "low".into(), 6, low));
        // What a remote has goes before a commit that this clone has by chance.
        let on = high_on(&mut repo, at_github(&[("high", "low", &middle)]));
        assert_eq!(on.2, 6);
        // It has all of the work: that would leave nothing.
        repo.git("update-ref refs/remotes/origin/low high");
        let on = high_on(&mut repo, at_github(&[("high", "low", UNKNOWN)]));
        assert_eq!(on, by_logs);
    }

    #[test]
    fn the_work_parts_from_the_nearer_state_of_the_base() {
        for is_here in [true, false] {
            let mut repo = Repo::with_stack();
            // The one that has a commit more, which the work is moved onto.
            let (newer, older) = match is_here {
                true => ("refs/heads/low", "refs/remotes/origin/low"),
                false => ("refs/remotes/origin/low", "refs/heads/low"),
            };
            repo.git("checkout -q low");
            let old = repo.git("rev-parse low");
            repo.add("more", 8);
            let new = repo.git("rev-parse low");
            repo.git("checkout -q high");
            repo.git("rebase -q low");
            repo.git(&format!("update-ref {newer} {new}"));
            repo.git(&format!("update-ref {older} {old}"));
            let on = high_on(&mut repo, at_github(&[("high", "low", UNKNOWN)]));
            assert_eq!(on, (ReviewBase::Named(newer.into()), "low".into(), 6, new));
        }
    }

    #[test]
    fn no_branch_stands_on_one_that_stands_on_it_by_its_pull_request() {
        let mut repo = Repo::new();
        repo.git("checkout -q -b high");
        for name in ["one", "two", "three", "four"] {
            repo.add(name, 1);
        }
        repo.git("branch low high~2");
        let told = |repo: &Repo| {
            let mut looker = Looker::new(&repo.root);
            looker.at_github = at_github(&[("high", "low", UNKNOWN)]);
            looker.see_all();
            let on = |work: ListedWork| {
                let added = work.lines.unwrap().added;
                format!("{} on {} +{added}", work.short, work.stands_on.short)
            };
            let mut told: Vec<_> = looker.list().into_iter().map(on).collect();
            told.sort();
            told
        };
        assert_eq!(told(&repo), ["high on low +2", "low on main +2"]);
        // Over another one, which stays where its log has it.
        let mut repo = Repo::new();
        for name in ["high", "middle", "low"] {
            repo.git(&format!("checkout -q -b {name}"));
            repo.add(name, 1);
        }
        repo.git("checkout -q high");
        repo.add("more", 1);
        let all = ["high on low +1", "low on main +3", "middle on high +1"];
        assert_eq!(told(&repo), all);
    }

    #[test]
    fn a_clone_of_the_fork_alone_goes_by_the_commit_too() {
        let mut repo = Repo::new();
        repo.git("remote add origin https://github.com/me/lapce");
        repo.git("update-ref refs/remotes/origin/main main");
        repo.git("checkout -q --detach");
        repo.add("theirs", 4);
        let of_theirs = repo.git("rev-parse HEAD");
        repo.git("checkout -q -b high");
        repo.add("high", 2);
        let on = |repo: &mut Repo, commit: &str| {
            let base = Base {
                name: "main".to_string(),
                remotes: Vec::new(),
                commit: commit.to_string(),
            };
            let of_high = ("refs/heads/high".to_string(), base);
            let on = high_on(repo, Arc::new([of_high].into()));
            assert_eq!(on.0, ReviewBase::Automatic);
            (on.1, on.2)
        };
        assert_eq!(on(&mut repo, UNKNOWN), ("origin/main".to_string(), 6));
        assert_eq!(on(&mut repo, &of_theirs), ("main".to_string(), 2));
        // The fork's goes further than what GitHub said last.
        repo.git(&format!("update-ref refs/remotes/origin/main {of_theirs}"));
        let old = repo.git("rev-parse main");
        assert_eq!(on(&mut repo, &old), ("origin/main".to_string(), 2));
    }

    #[test]
    fn of_two_default_branches_it_is_that_of_the_pull_request() {
        let mut repo = Repo::new();
        repo.git("remote add origin https://github.com/lapce/lapce");
        repo.git("checkout -q -b develop");
        repo.add("develop", 1);
        repo.git("update-ref refs/remotes/origin/develop develop");
        let head = "refs/remotes/origin/HEAD";
        repo.git(&format!("symbolic-ref {head} refs/remotes/origin/develop"));
        repo.git("checkout -q -b high");
        repo.add("high", 2);
        let on = high_on(&mut repo, Bases::default());
        assert_eq!((&*on.1, on.2), ("origin/develop", 2));
        let to_develop = at_github(&[("high", "develop", UNKNOWN)]);
        let on = high_on(&mut repo, to_develop.clone());
        let is_automatic = on.0 == ReviewBase::Automatic;
        assert_eq!((is_automatic, &*on.1, on.2), (true, "origin/develop", 2));
        let on = high_on(&mut repo, at_github(&[("high", "main", UNKNOWN)]));
        assert_eq!((on.0, &*on.1, on.2), (ReviewBase::Automatic, "main", 3));
        // The default branch goes on here, and is not pushed.
        repo.git("checkout -q develop");
        repo.add("more", 4);
        repo.git("rebase -q develop high");
        let on = high_on(&mut repo, to_develop);
        // As a row on the default branch it does not say so.
        assert_eq!((on.0, &*on.1, on.2), (ReviewBase::Automatic, "develop", 2));
    }

    #[test]
    fn a_review_keeps_its_base_till_it_is_opened_anew() {
        let mut repo = Repo::with_stack();
        let last = LastBases::default();
        let mut reviewed = Reviewed::with(last.clone());
        assert_eq!(reviewed.look(&repo).base, "middle");
        let known_by = reviewed.look(&repo).content.clone();
        assert!(known_by.is_some());
        // GitHub says the same, and then another than it is compared with.
        last.put(at_github(&[
            ("high", "middle", UNKNOWN),
            ("low", "x", UNKNOWN),
        ]));
        assert_eq!(reviewed.look(&repo).content, known_by);
        last.put(at_github(&[("high", "low", UNKNOWN)]));
        assert_eq!(reviewed.look(&repo).base, "middle");
        assert_eq!(reviewed.look(&repo).content, None);
        // Also as it is looked for anew.
        repo.git("commit -q --amend -m other");
        repo.git("rebase -q --onto main low");
        repo.git("branch -q -f middle HEAD~1");
        assert_eq!(reviewed.look(&repo).base, "middle");
        let open = |reviewed: &Reviewed| {
            reviewed.reviews.want(None);
            reviewed.reviews.want(Some(ReviewBase::Automatic));
        };
        open(&reviewed);
        assert_eq!(reviewed.look(&repo).base, "low");
        assert!(reviewed.look(&repo).content.is_some());
        last.put(Bases::default());
        assert_eq!(reviewed.look(&repo).base, "low");
        assert_eq!(reviewed.look(&repo).content, None);

        // Another branch has what is known by then.
        last.put(at_github(&[("other", "low", UNKNOWN)]));
        repo.git("checkout -q -b other");
        repo.add("own", 1);
        assert_eq!(reviewed.look(&repo).base, "low");
        last.put(Bases::default());
        open(&reviewed);
        assert_eq!(reviewed.look(&repo).base, "high");
    }

    #[test]
    fn a_branch_of_which_the_default_one_has_all_is_merged() {
        let mut repo = Repo::new();
        for name in ["by-merge", "by-rebase", "by-squash", "forward"] {
            repo.git(&format!("checkout -q -b {name} main"));
            repo.add(&format!("{name}-1"), 1);
            repo.add(&format!("{name}-2"), 2);
        }
        repo.git("checkout -q main");
        repo.git("merge -q --ff-only forward");
        repo.git("merge -q --no-ff --no-edit by-merge");
        repo.git("cherry-pick by-rebase~2..by-rebase");
        repo.git("merge -q --squash by-squash");
        repo.git("commit -q -m squash");
        repo.add("after", 1);
        let list = told(&repo);
        assert_eq!(
            list,
            [
                "by-merge* on main +3 -0",
                "by-rebase* on main +3 -0",
                "by-squash on main +3 -0"
            ]
        );
        let titles = seen(&repo, &repo.root);
        assert_eq!(titles["by-merge"].title.as_deref(), Some("by-merge-2"));

        // What is changed there now is open work.
        for (name, n) in [("by-merge", 1), ("by-rebase", 2)] {
            repo.git(&format!("worktree add -q ../{name} {name}"));
            let folder = repo.root.with_file_name(name);
            fs::write(folder.join("new"), "new\n".repeat(n)).unwrap();
        }
        let list = told(&repo);
        assert_eq!(
            list[..2],
            ["by-merge on main +1 -0", "by-rebase on main +2 -0"]
        );
        // A review by that base has the same.
        let base = &seen(&repo, &repo.root)["by-rebase"].stands_on.base;
        let ReviewBase::Named(base) = base else {
            panic!("{base:?}")
        };
        assert_eq!(*base, repo.git("rev-parse by-rebase"));
    }

    #[test]
    fn only_the_same_changes_are_the_same_work() {
        let mut repo = Repo::new();
        for (name, bytes) in [("one", 1), ("two", 2)] {
            repo.git(&format!("checkout -q -b {name} main"));
            fs::write(repo.root.join("picture"), [0, bytes]).unwrap();
            repo.git("add -A");
            repo.commit();
        }
        repo.git("checkout -q -b empty main");
        repo.commit();
        repo.git("checkout -q main");
        repo.git("cherry-pick one");
        let list = seen(&repo, &repo.root);
        let is_merged = |name: &str| list[name].is_merged;
        assert!(is_merged("one"));
        assert!(!is_merged("two"), "the same file with other bytes");
        assert!(!is_merged("empty"), "it changes nothing");
    }

    #[test]
    fn a_default_branch_is_known_as_one() {
        let mut repo = Repo::new();
        repo.git("checkout -q -b develop");
        repo.git("remote add origin https://example.invalid/of/lapce");
        repo.git("update-ref refs/remotes/origin/develop HEAD");
        repo.git("branch side");
        let is_default = |repo: &mut Repo, name: &str| {
            repo.git(&format!("checkout -q {name}"));
            fs::write(repo.root.join("new"), "1\n").unwrap();
            let work = seen(repo, &repo.root).remove(name).unwrap();
            assert!(!work.has_commits, "{name}");
            work.is_default
        };
        assert!(is_default(&mut repo, "main"));
        assert!(!is_default(&mut repo, "develop"));
        assert!(!is_default(&mut repo, "side"));
        let head = "refs/remotes/origin/HEAD refs/remotes/origin/develop";
        repo.git(&format!("symbolic-ref {head}"));
        assert!(is_default(&mut repo, "develop"));
        assert!(!is_default(&mut repo, "side"));
    }

    #[test]
    fn a_worktree_is_an_entry_with_its_changes() {
        let mut repo = Repo::new();
        repo.git("worktree add -q ../work -b work");
        let folder = repo.root.with_file_name("work");
        let now = |repo: &Repo| seen(repo, &repo.root).remove("work");
        assert_eq!(now(&repo), None);
        fs::write(folder.join("new"), "1\n2\n").unwrap();
        assert!(now(&repo).unwrap().has_changes);
        let time = |time| {
            let file = fs::File::options().write(true).open(folder.join("new"));
            let time = std::time::UNIX_EPOCH + Duration::from_secs(time);
            file.unwrap().set_modified(time).unwrap();
        };
        time(1_800_000_000);
        let work = now(&repo).unwrap();
        assert_eq!(real(&work.worktree.unwrap()), real(&folder));
        assert_eq!((work.title, work.changed), (None, 1_800_000_000));
        assert!(!work.has_commits);
        assert_eq!(work.lines.unwrap().added, 2);
        assert!(!work.is_this_windows);
        time(1_000_000_000);
        let commit: i64 = repo.git("log -1 --format=%ct").parse().unwrap();
        assert_eq!(now(&repo).unwrap().changed, commit, "the later of both");

        // What is committed and what is not are counted together, once.
        repo.git_in(&folder, "add -A");
        repo.git_in(&folder, "commit -q -m new");
        fs::write(folder.join("new"), "1\n3\n").unwrap();
        fs::write(folder.join("other"), "1\n").unwrap();
        assert_eq!(told(&repo), ["work on main +3 -0"]);
        // It is this window's in a window of that folder, which has the links of that window's path.
        let here = seen(&repo, &folder).remove("work").unwrap();
        assert!(here.is_this_windows);
        assert_eq!(here.worktree, Some(folder.clone()));

        repo.git("worktree lock ../work");
        assert_eq!(told(&repo), ["work on main +3 -0"], "locked");
        fs::remove_dir_all(&folder).unwrap();
        let work = now(&repo).unwrap();
        assert_eq!(work.worktree, None, "its folder is gone");
        assert_eq!(told(&repo), ["work on main +2 -0"]);
    }

    #[test]
    fn what_stands_at_the_place_of_a_worktree_is_not_taken_for_it() {
        let mut repo = Repo::new();
        for name in ["work", "other"] {
            repo.git(&format!("worktree add -q ../{name} -b {name}"));
            let folder = repo.root.with_file_name(name);
            fs::write(folder.join(name), "1\n").unwrap();
            repo.git_in(&folder, "add -A");
            repo.git_in(&folder, "commit -q -m its");
        }
        let place = |name: &str| repo.root.with_file_name(name);
        let [work, other, away] = ["work", "other", "away"].map(place);
        let is_none = |repo: &Repo| {
            let all = ["other on main +1 -0", "work on main +1 -0"];
            assert_eq!(told(repo), all);
            let work = seen(repo, &repo.root).remove("work").unwrap();
            assert_eq!(work.worktree, None);
        };
        fs::rename(&work, &away).unwrap();
        // A clone on the same branch, and then with a commit that is nowhere else.
        repo.git("clone -q -b work . ../work");
        fs::write(work.join("new"), "1\n").unwrap();
        is_none(&repo);
        repo.git_in(&work, "add -A");
        repo.git_in(&work, "commit -q -m new");
        is_none(&repo);
        repo.git_in(&work, "checkout -q --detach");
        is_none(&repo);
        fs::remove_dir_all(&work).unwrap();
        fs::rename(&other, &work).unwrap();
        fs::write(work.join("new"), "1\n").unwrap();
        is_none(&repo);
        fs::rename(&work, &other).unwrap();
        fs::rename(&away, &work).unwrap();
        let folder = seen(&repo, &repo.root).remove("work").unwrap().worktree;
        assert_eq!(real(&folder.unwrap()), real(&work));
    }

    #[test]
    fn work_that_cannot_be_read_empties_no_list() {
        let mut repo = Repo::new();
        repo.git("checkout -q -b good");
        repo.add("good", 1);
        for name in ["bad", "loose"] {
            repo.git(&format!("checkout -q -b {name} main"));
            let lost = repo.add(name, 1);
            repo.add("last", 1);
            let lost = format!(".git/objects/{}/{}", &lost[..2], &lost[2..]);
            fs::remove_file(repo.root.join(lost)).unwrap();
        }
        repo.git("checkout -q good");
        repo.git("worktree add -q --detach ../loose loose");
        repo.git("branch -q -D loose");
        assert_eq!(told(&repo), ["good on main +1 -0"]);
    }

    /// While git writes its files, each that is not there yet would count as a deleted one.
    #[test]
    fn a_worktree_that_git_still_makes_is_none_yet() {
        let mut repo = Repo::new();
        repo.git("branch work");
        repo.git("worktree add -q ../work work");
        let folder = repo.root.with_file_name("work");
        fs::write(folder.join("new"), "1\n").unwrap();
        repo.git_in(&folder, "add -A");
        repo.git_in(&folder, "commit -q -m new");
        repo.git("worktree add -q --detach ../loose");
        let loose = repo.root.with_file_name("loose");
        for folder in [&folder, &loose] {
            fs::write(folder.join("not-committed"), "1\n").unwrap();
        }
        let own = repo.root.join(".git/worktrees");
        let all = ["loose on main +1 -0", "work on main +2 -0"];
        assert_eq!(told(&repo), all);
        for name in ["work", "loose"] {
            let own = own.join(name);
            fs::write(own.join("locked"), "initializing").unwrap();
            fs::rename(own.join("index"), own.join("kept")).unwrap();
        }
        assert_eq!(told(&repo), ["work on main +1 -0"]);
        assert_eq!(seen(&repo, &repo.root)["work"].worktree, None);
        for name in ["work", "loose"] {
            fs::rename(own.join(name).join("kept"), own.join(name).join("index"))
                .unwrap();
        }
        assert_eq!(told(&repo), all, "a person can lock one too");
    }

    #[test]
    fn a_worktree_without_a_branch_has_an_entry_for_what_no_branch_has() {
        let mut repo = Repo::with_stack();
        repo.git("worktree add -q --detach ../loose middle");
        let folder = repo.root.with_file_name("loose");
        let now = |repo: &Repo| seen(repo, &repo.root).remove("loose");
        assert_eq!(now(&repo), None);
        fs::write(folder.join("new"), "1\n").unwrap();
        let work = now(&repo).unwrap();
        let id = work.id;
        assert_eq!(id, WorkId::Worktree(real(&work.worktree.clone().unwrap())));
        #[cfg(unix)]
        {
            let link = repo.root.with_file_name("link");
            std::os::unix::fs::symlink(&folder, &link).unwrap();
            let work = piece_of_work(&link, &ReviewBase::Automatic);
            assert_eq!(WorkId::from(&work.unwrap().unwrap()), id);
        }
        assert_eq!(real(&work.worktree.unwrap()), real(&folder));
        assert_eq!(work.title, None);
        let list = told(&repo);
        assert_eq!(list[1], "loose on middle +1 -0");

        repo.git_in(&folder, "add -A");
        repo.git_in(&folder, "commit -q -m new");
        let work = now(&repo).unwrap();
        assert_eq!(work.id, id, "the row is the same");
        assert_eq!(work.title.as_deref(), Some("new"));
        repo.git_in(&folder, "update-ref refs/remotes/origin/new HEAD");
        assert_eq!(now(&repo), None, "a remote's branch has it");
    }

    #[test]
    fn a_worktree_in_the_folder_of_another_is_no_change_of_that() {
        let mut repo = Repo::new();
        repo.git("worktree add -q .claude/worktrees/inner -b inner");
        assert!(told(&repo).is_empty(), "{:?}", told(&repo));
        repo.write(".claude/worktrees/inner/new", "1\n");
        assert_eq!(told(&repo), ["inner on main +1 -0"]);
        repo.write("new", "1\n");
        assert_eq!(told(&repo), ["inner on main +1 -0", "main on HEAD +1 -0"]);
    }

    #[test]
    fn a_branch_is_one_entry_while_git_rebases_it() {
        let mut repo = Repo::new();
        repo.commit_file("base\n");
        repo.git("checkout -q -b work");
        repo.add("own", 2);
        repo.commit_file("work\n");
        repo.git("checkout -q main");
        repo.add("mains", 32);
        repo.commit_file("main\n");
        repo.git("checkout -q work");
        let root = repo.root.clone();
        assert!(!repo.run(&root, "rebase main").0, "it stops");
        let list = seen(&repo, &repo.root);
        assert_eq!(list.keys().collect::<Vec<_>>(), ["work"]);
        let work = &list["work"];
        assert!(work.is_this_windows && work.title.is_some());
        let lines = work.lines.unwrap();
        // The file in the conflict has git's marks. What came of main is none of its work.
        assert!((3..12).contains(&lines.added), "{lines:?}");

        // Onto what is another now than the one it was made of.
        let mut repo = Repo::new();
        repo.git("checkout -q -b low");
        repo.commit_file("low\n");
        repo.git("checkout -q -b high");
        repo.commit_file("high\n");
        repo.git("checkout -q low");
        repo.commit_file("more\n");
        repo.git("reset -q --soft main");
        repo.git("commit -q -m again");
        repo.git("checkout -q high");
        let root = repo.root.clone();
        assert!(!repo.run(&root, "rebase low").0, "it stops");
        assert_eq!(seen(&repo, &repo.root)["high"].stands_on.short, "low");
        assert_eq!(
            seen(&repo, &repo.root)["high"].stands_on.commit,
            Some(repo.git("rev-parse low"))
        );
    }

    #[test]
    fn it_does_without_a_remote_a_commit_or_a_default_branch() {
        let mut repo = Repo::new();
        repo.git("remote add origin https://example.invalid/a.git");
        repo.git("update-ref refs/remotes/origin/main main");
        repo.add("new", 1);
        // main has what its remote's has not.
        assert_eq!(told(&repo), ["main on origin/main +1 -0"]);
        repo.git("checkout -q -b work");
        repo.add("more", 2);
        let both = ["main on origin/main +1 -0", "work on main +2 -0"];
        assert_eq!(told(&repo), both);

        let mut repo = Repo::new();
        repo.git("checkout -q --orphan pages");
        repo.commit();
        assert!(told(&repo).is_empty(), "it has nothing in common with main");
        repo.git("branch -D main");
        repo.git("checkout -q -b other");
        repo.add("new", 1);
        assert!(told(&repo).is_empty(), "there is none to be compared with");
        repo.write("new", "new\nmore\n");
        assert_eq!(told(&repo), ["other on HEAD +1 -0"]);

        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("empty");
        fs::create_dir(&root).unwrap();
        repo.git_in(&root, "init -q -b first");
        let mut looker = Looker::new(&root);
        looker.see_all();
        assert!(looker.list().is_empty());
        fs::write(root.join("new"), "1\n2\n").unwrap();
        looker.see_all();
        let list = looker.list();
        assert_eq!(list[0].id, WorkId::Branch("refs/heads/first".into()));
        assert_eq!(list[0].lines.unwrap().added, 2);
        assert_eq!((&list[0].title, list.len()), (&None, 1));
    }

    #[test]
    fn a_submodule_is_a_repository_of_its_own() {
        let mut inner = Repo::new();
        inner.add("inner", 1);
        let mut repo = Repo::new();
        let from = inner.root.display();
        repo.git(&format!(
            "-c protocol.file.allow=always submodule -q add {from} sub"
        ));
        repo.git("commit -q -m sub");
        assert!(told(&repo).is_empty());
        let sub = repo.root.join("sub");
        repo.git_in(&sub, "checkout -q -b work");
        repo.write("sub/new", "1\n");
        repo.git_in(&sub, "add -A");
        repo.git_in(&sub, "commit -q -m new");
        assert_eq!(told(&repo), ["main on HEAD +1 -1"], "another commit of it");
        let list = seen(&repo, &sub);
        let work = &list["work"];
        assert_eq!(work.worktree.as_deref(), Some(&*sub));
        assert_eq!(list.len(), 1);
    }

    /// xorshift, so that a failure can be made again.
    struct Random(u64);

    impl Random {
        fn below(&mut self, end: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % end as u64) as usize
        }
    }

    #[test]
    fn no_branches_stand_on_each_other_whatever_was_done() {
        // Of 111 two would stand on each other. 21 and 24 have work of which the commit that it began
        // at is known only by asking git: of several, or since a default branch has one.
        for (seed, has_remote) in [
            (1, false),
            (2, false),
            (3, false),
            (4, false),
            (111, false),
            (21, true),
            (24, true),
        ] {
            let mut random = Random(seed * 0x9E37_79B9);
            let mut repo = Repo::new();
            repo.commit();
            if has_remote {
                repo.git("remote add origin nowhere");
            }
            let mut names = vec!["main".to_string()];
            let mut done = Vec::new();
            for step in 0..30 {
                let name = names[random.below(names.len())].clone();
                let other = names[random.below(names.len())].clone();
                repo.git(&format!("checkout -q {name}"));
                // Some of it is done within the same second.
                if random.below(2) == 0 {
                    repo.now -= 60;
                }
                let what = match random.below(if has_remote { 10 } else { 9 }) {
                    0..3 => {
                        repo.add(&format!("file-{step}"), 1);
                        continue;
                    }
                    3 | 4 => {
                        names.push(format!("b{step}"));
                        format!("checkout -q -b b{step}")
                    }
                    5 => format!("commit -q --amend --allow-empty -m a{step}"),
                    6 if name != "main" => format!("rebase -q {other}"),
                    7 => format!("merge -q --no-edit {other}"),
                    // The default branch of the remote is at another commit.
                    9 => format!("update-ref refs/remotes/origin/main {other}"),
                    _ => format!("reset -q --hard {other}"),
                };
                let root = repo.root.clone();
                let (is_ok, words) = repo.run(&root, &what);
                assert!(is_ok, "{what}: {words}");
                done.push(format!("{name}: {what}"));
                let mut looker = Looker::new(&repo.root);
                looker.look_at_branches().unwrap();
                let git = git2::Repository::open(&repo.root).unwrap();
                let main = git.revparse_single("main").unwrap().id();
                for row in &looker.rows {
                    if let ReviewBase::Named(_) = row.base
                        && !has_remote
                    {
                        let (commit, head) =
                            (row.commit.unwrap(), row.head.unwrap());
                        let has = |of, commit| {
                            of == commit
                                || git.graph_descendant_of(of, commit).unwrap()
                        };
                        assert!(
                            has(head, commit) && !has(main, commit),
                            "seed {seed}: {} {done:#?}",
                            row.short
                        );
                    }
                }
                let on: BTreeMap<_, _> = looker
                    .rows
                    .iter()
                    .map(|row| (row.short.clone(), row.base_short.clone()))
                    .collect();
                for start in on.keys() {
                    let mut at = start;
                    for _ in 0..on.len() {
                        let Some(next) = on.get(at) else { break };
                        assert_ne!(next, start, "seed {seed}: {on:?} {done:#?}");
                        at = next;
                    }
                }
            }
        }
    }

    /// What an app that asks for the review hears after each step, as its last word.
    struct Reviewed {
        reviews: Arc<Reviews>,
        core_rpc: CoreRpcHandler,
        last: Option<Review>,
    }

    impl Reviewed {
        fn new() -> Self {
            Self::with(LastBases::default())
        }

        fn with(at_github: LastBases) -> Self {
            let reviews = Arc::new(Reviews::new(at_github));
            reviews.want(Some(ReviewBase::Automatic));
            Self {
                reviews,
                core_rpc: CoreRpcHandler::new(),
                last: None,
            }
        }

        fn look(&mut self, repo: &Repo) -> &Review {
            self.reviews.look(&repo.root, &self.core_rpc);
            for heard in self.core_rpc.rx().try_iter() {
                if let CoreRpc::Notification(heard) = heard
                    && let CoreNotification::Review { review, .. } = *heard
                {
                    self.last = Some(review.unwrap());
                }
            }
            self.last.as_ref().unwrap()
        }
    }

    #[test]
    fn a_review_follows_the_branch_that_its_work_stands_on() {
        let mut repo = Repo::new();
        repo.git("checkout -q -b low");
        repo.add("low", 1);
        repo.git("checkout -q -b high");
        repo.add("high", 1);
        let mut reviewed = Reviewed::new();
        let mut is_on = |repo: &mut Repo, base: &str, commit: &str, when: &str| {
            let commit = repo.git(&format!("rev-parse {commit}"));
            let review = reviewed.look(repo);
            assert_eq!(review.base, base, "{when}");
            assert_eq!(review.commit.as_ref(), Some(&commit), "{when}");
        };
        let old = repo.git("rev-parse low");
        is_on(&mut repo, "low", "low", "at first");
        repo.add("own", 1);
        is_on(&mut repo, "low", "low", "it goes on");
        repo.git("checkout -q low");
        repo.add("more", 1);
        repo.git("checkout -q high");
        is_on(&mut repo, "low", &old, "the lower one goes on");
        repo.git("rebase -q low");
        is_on(&mut repo, "low", "low", "it is rebased");
        let old = repo.git("rev-parse low");
        repo.git("checkout -q low");
        repo.git("commit -q --amend --allow-empty -m other");
        repo.git("checkout -q high");
        is_on(&mut repo, "low", &old, "the lower one is amended");
        repo.git("rebase -q --onto low high~3");
        repo.git("checkout -q main");
        repo.git("merge -q --no-ff --no-edit low");
        repo.git("checkout -q high");
        is_on(&mut repo, "main", "low", "the lower one is merged");
        repo.git("branch -D low");
        is_on(&mut repo, "main", "main^2", "the lower one is gone");
    }

    #[test]
    fn a_review_of_merged_work_has_what_is_not_committed_alone() {
        for merge in ["merge -q --no-ff --no-edit work", "merge -q --squash work"] {
            let mut repo = Repo::new();
            repo.git("checkout -q -b work");
            repo.add("own", 1);
            repo.git("checkout -q main");
            repo.add("other", 1);
            repo.git(merge);
            repo.git("commit -q --allow-empty -m merged");
            repo.git("checkout -q work");
            let mut reviewed = Reviewed::new();
            let head = Some(repo.head());
            let review = reviewed.look(&repo);
            assert_eq!((review.base.as_str(), &review.commit), ("main", &head));
            assert!(review.files.is_empty(), "{merge}: {review:?}");
            repo.write("new", "new\n");
            let review = reviewed.look(&repo);
            assert_eq!((review.base.as_str(), &review.commit), ("HEAD", &head));
            assert_eq!(review.files.len(), 1, "{merge}: {review:?}");
            // It is open work again.
            repo.add("new", 1);
            let review = reviewed.look(&repo);
            assert_eq!(review.base, "main", "{merge}");
        }
    }

    #[test]
    fn a_review_says_the_same_as_the_entry_whatever_was_done() {
        for seed in 1..=4 {
            let mut random = Random(seed * 0x9E37_79B9);
            let mut repo = Repo::new();
            repo.commit();
            let mut names = vec!["main".to_string()];
            let mut reviewed = Reviewed::new();
            let mut done = Vec::new();
            for step in 0..30 {
                let other = names[random.below(names.len())].clone();
                let what = match random.below(12) {
                    0..3 => {
                        repo.add(&format!("file-{step}"), step % 5);
                        "add".to_string()
                    }
                    3 | 4 => {
                        names.push(format!("b{step}"));
                        format!("checkout -q -b b{step}")
                    }
                    5 => format!("commit -q --amend --allow-empty -m a{step}"),
                    6 => format!("rebase -q {other}"),
                    7 => format!("merge -q --no-edit {other}"),
                    8 => format!("merge -q --squash {other}"),
                    9 => format!("reset -q --hard {other}"),
                    _ => format!("checkout -q {other}"),
                };
                if what != "add" {
                    let root = repo.root.clone();
                    // What stands in the way of a step is part of the test.
                    repo.run(&root, &what);
                }
                done.push(what);
                let mut looker = Looker::new(&repo.root);
                looker.see_all();
                let list = looker.list();
                let review = reviewed.look(&repo);
                if let Some(own) = list.iter().find(|work| work.is_this_windows) {
                    let when = format!("seed {seed}: {done:#?}");
                    let own = reviewed_as(&repo.root, &list, own);
                    assert_counts_as(review, own, &when);
                }
            }
        }
    }

    /// Windows moves no folder while a file in it is open, as while it is looked at.
    #[track_caller]
    fn move_folder(from: &Path, to: &Path) {
        let end = Instant::now() + Duration::from_secs(20);
        while let Err(err) = fs::rename(from, to) {
            // 32 is a sharing violation, where the folder itself is open.
            let is_open = err.kind() == io::ErrorKind::PermissionDenied
                || cfg!(windows) && err.raw_os_error() == Some(32);
            assert!(is_open && Instant::now() < end, "{from:?}: {err}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// What the app hears, till `is_it` is said of it.
    fn wait_for(
        core_rpc: &CoreRpcHandler,
        what: &str,
        mut is_it: impl FnMut(&CoreNotification) -> bool,
    ) -> CoreNotification {
        let end = Instant::now() + Duration::from_secs(20);
        let mut all = Vec::new();
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let heard = core_rpc.rx().recv_timeout(left);
            let Ok(heard) = heard else {
                panic!("{what} is not told, but: {all:#?}")
            };
            if let CoreRpc::Notification(heard) = heard {
                if is_it(&heard) {
                    return *heard;
                }
                all.push(format!("{heard:?}").chars().take(300).collect::<String>());
            }
        }
    }

    fn changes(heard: &CoreNotification, name: &str) -> Option<ListedWork> {
        let list = match heard {
            CoreNotification::AllWork { all: Ok(all), .. } => &all.list,
            CoreNotification::WorkChanged { changed, .. } => changed,
            _ => return None,
        };
        list.iter().find(|work| work.short == name).cloned()
    }

    #[test]
    fn the_app_is_told_what_is_another_while_it_asks() {
        let mut repo = Repo::with_stack();
        repo.git("checkout -q main");
        repo.git("worktree add -q ../work -b work main");
        let folder = repo.root.with_file_name("work");
        let core_rpc = CoreRpcHandler::new();
        let tells = TellsAllWork::default();
        tells.has_news();
        assert!(core_rpc.rx().is_empty(), "it has not asked");
        tells.want(Some(Vec::new()), &repo.root, &core_rpc);
        let first = core_rpc.rx().recv_timeout(Duration::from_secs(20));
        let Ok(CoreRpc::Notification(first)) = first else {
            panic!()
        };
        let CoreNotification::AllWork { all: Ok(all), .. } = &*first else {
            panic!("{first:?}")
        };
        let names: Vec<_> = all.list.iter().map(|work| &work.short).collect();
        assert_eq!(names, ["high", "middle", "low"], "the newest first");
        wait_for(&core_rpc, "its lines", |heard| {
            changes(heard, "low").is_some_and(|low| low.lines.is_some())
        });

        // Of a file in another worktree there is no news but by a look.
        fs::write(folder.join("new"), "1\n").unwrap();
        wait_for(&core_rpc, "the file", |heard| {
            changes(heard, "work").is_some_and(|work| work.lines.is_some())
        });
        repo.git("checkout -q low");
        repo.add("more", 1);
        tells.has_news();
        let heard = wait_for(&core_rpc, "the commit", |heard| {
            changes(heard, "low").is_some_and(|low| low.title.is_some())
        });
        let CoreNotification::WorkChanged { changed, .. } = heard else {
            panic!("{heard:?}")
        };
        assert!(
            changed.iter().all(|work| work.short != "high"),
            "{changed:?}"
        );
        repo.git("checkout -q main");
        repo.git("branch -D low");
        tells.has_news();
        let low = WorkId::Branch("refs/heads/low".into());
        wait_for(&core_rpc, "that it is gone", |heard| {
            matches!(heard, CoreNotification::WorkChanged { gone, .. }
                if gone.contains(&low))
        });

        tells.want(None, &repo.root, &core_rpc);
        thread::sleep(Duration::from_millis(300));
        while core_rpc.rx().try_recv().is_ok() {}
        fs::write(folder.join("new"), "1\n2\n").unwrap();
        tells.has_news();
        let heard = core_rpc.rx().recv_timeout(Duration::from_secs(3));
        assert!(heard.is_err(), "it asks no more");
        tells.want(Some(Vec::new()), &repo.root, &core_rpc);
        let heard = wait_for(&core_rpc, "all again", |_| true);
        assert!(changes(&heard, "work").unwrap().lines.is_some(), "as known");
    }

    /// So that the app can tell what came since from what it had not heard of yet.
    #[test]
    fn the_app_is_told_once_all_was_looked_at() {
        let mut repo = Repo::with_stack();
        repo.git("checkout -q main");
        // With nothing but what is not committed, so that only a look at it finds it.
        repo.git("worktree add -q ../work -b work main");
        fs::write(repo.root.with_file_name("work").join("new"), "1\n").unwrap();
        let core_rpc = CoreRpcHandler::new();
        let tells = TellsAllWork::default();
        tells.want(Some(Vec::new()), &repo.root, &core_rpc);
        let is_all = |heard: &CoreNotification| match heard {
            CoreNotification::AllWork { all: Ok(all), .. } => all.is_all,
            CoreNotification::WorkChanged { is_all, .. } => *is_all,
            _ => panic!("{heard:?}"),
        };
        let mut has_work = false;
        let mut told = 0;
        wait_for(&core_rpc, "that it is all", |heard| {
            told += 1;
            has_work |= changes(heard, "work").is_some();
            is_all(heard)
        });
        assert!(has_work && told > 1, "after {told}");
        repo.git("branch -q later high");
        tells.has_news();
        let heard = wait_for(&core_rpc, "the later one", |heard| {
            changes(heard, "later").is_some()
        });
        assert!(is_all(&heard));
        tells.want(Some(Vec::new()), &repo.root, &core_rpc);
        wait_for(&core_rpc, "all again", |heard| {
            matches!(heard, CoreNotification::AllWork { .. }) && is_all(heard)
        });
    }

    #[test]
    fn all_is_looked_at_anew_in_a_repository_that_comes_back() {
        let mut repo = Repo::with_stack();
        repo.git("checkout -q main");
        let core_rpc = CoreRpcHandler::new();
        let tells = TellsAllWork::default();
        tells.want(Some(Vec::new()), &repo.root, &core_rpc);
        let is_all = |heard: &CoreNotification| {
            matches!(heard, CoreNotification::WorkChanged { is_all: true, .. })
        };
        wait_for(&core_rpc, "that it is all", is_all);
        let [git, away] = [".git", "away"].map(|name| repo.root.join(name));
        move_folder(&git, &away);
        wait_for(&core_rpc, "that it is gone", |heard| {
            matches!(heard, CoreNotification::AllWork { all: Err(_), .. })
        });
        move_folder(&away, &git);
        wait_for(&core_rpc, "that it is back", |heard| {
            matches!(heard, CoreNotification::AllWork { all: Ok(all), .. }
                if !all.is_all)
        });
        wait_for(&core_rpc, "that it is all again", is_all);
    }

    #[test]
    fn that_all_was_looked_at_is_told_without_a_change() {
        let repo = Repo::new();
        let core_rpc = CoreRpcHandler::new();
        let tells = TellsAllWork::default();
        tells.want(Some(Vec::new()), &repo.root, &core_rpc);
        let mut heard = Vec::new();
        wait_for(&core_rpc, "that it is all", |of| {
            heard.push(format!("{of:?}"));
            matches!(of, CoreNotification::WorkChanged { is_all: true, .. })
        });
        assert_eq!(heard.len(), 2, "{heard:?}");
        let more = core_rpc.rx().recv_timeout(Duration::from_secs(1));
        assert!(more.is_err(), "it is told once");
    }

    /// As with a file that is written while git reads it.
    #[test]
    fn a_look_that_fails_leaves_the_row_as_it_is_and_is_made_again() {
        let mut repo = Repo::with_stack();
        repo.git("checkout -q low");
        repo.write("new", "1\n");
        let core_rpc = CoreRpcHandler::new();
        let tells = TellsAllWork::default();
        tells.want(Some(Vec::new()), &repo.root, &core_rpc);
        let lines_of = |heard: &_| changes(heard, "low")?.lines.map(|of| of.added);
        let mut before = 0;
        wait_for(&core_rpc, "its lines", |heard| {
            before = lines_of(heard).unwrap_or(before);
            before > 0
        });
        let index = repo.root.join(".git/index");
        let as_it_was = fs::read(&index).unwrap();
        fs::write(&index, "no index").unwrap();
        repo.write("new", "1\n2\n");
        tells.has_news();
        thread::sleep(Duration::from_secs(1));
        for heard in core_rpc.rx().try_iter() {
            if let CoreRpc::Notification(heard) = heard {
                let is_same = lines_of(&heard).is_none_or(|now| now == before);
                assert!(is_same, "{heard:?}");
            }
        }
        fs::write(&index, as_it_was).unwrap();
        wait_for(&core_rpc, "the other line", |heard| {
            lines_of(heard) == Some(before + 1)
        });
    }

    #[test]
    fn what_came_by_content_stays_merged_as_the_default_branch_goes_on() {
        let mut repo = Repo::new();
        for name in ["done", "up"] {
            repo.git(&format!("checkout -q -b {name}"));
            repo.add(name, 1);
        }
        repo.git("checkout -q main");
        repo.git("cherry-pick done");
        let core_rpc = CoreRpcHandler::new();
        let tells = TellsAllWork::default();
        tells.want(Some(Vec::new()), &repo.root, &core_rpc);
        let is_up = |heard: &CoreNotification| {
            changes(heard, "up")
                .is_some_and(|up| up.stands_on.short == "main" && up.lines.is_some())
        };
        wait_for(&core_rpc, "that done is merged", is_up);
        thread::sleep(Duration::from_millis(500));
        while core_rpc.rx().try_recv().is_ok() {}

        repo.add("more", 1);
        repo.git("checkout -q -b later");
        repo.add("later", 1);
        tells.has_news();
        wait_for(&core_rpc, "the new branch", |heard| {
            for name in ["done", "up"] {
                assert_eq!(changes(heard, name), None);
            }
            // A look can come between the file and its commit, which is of another year.
            let committed = seconds_since_1970() - 86_400;
            changes(heard, "later").is_some_and(|later| {
                later.lines.is_some() && later.changed < committed
            })
        });
        let heard = core_rpc.rx().recv_timeout(Duration::from_secs(1));
        if let Ok(CoreRpc::Notification(heard)) = heard {
            panic!("{heard:?}");
        }
    }

    #[test]
    fn what_only_a_merge_of_a_branch_has_is_not_merged() {
        let mut repo = Repo::new();
        let lines: Vec<_> = (0..30).map(|n| format!("{n}\n")).collect();
        let with = |changed: &[usize]| {
            let mut lines = lines.clone();
            changed.iter().for_each(|n| lines[*n] = "other\n".into());
            lines.concat()
        };
        repo.write("shared", &with(&[]));
        repo.git("add -A");
        repo.commit();
        for name in ["plain", "with-a-file", "mended"] {
            repo.git(&format!("checkout -q -b {name} main"));
            repo.add(name, 1);
        }
        repo.git("checkout -q -b both main");
        repo.write("shared", &with(&[2]));
        repo.git("commit -q -a -m both");
        repo.git("checkout -q main");
        repo.write("shared", &with(&[15]));
        repo.git("commit -q -a -m middle");
        for name in ["plain", "with-a-file", "mended", "both"] {
            repo.git(&format!("checkout -q {name}"));
            repo.git("merge -q --no-commit main");
            match name {
                "with-a-file" => repo.write("own", "own\n"),
                "mended" => repo.write("shared", &with(&[15, 16])),
                _ => {}
            }
            repo.git("add -A");
            repo.git("commit -q -m merge");
        }
        repo.git("checkout -q main");
        for name in ["plain", "with-a-file", "mended", "both"] {
            repo.git(&format!("cherry-pick {name}~1"));
        }
        // Which git has to bring together with what the branches have.
        repo.write("shared", &with(&[2, 15, 28]));
        repo.git("commit -q -a -m end");
        let list = seen(&repo, &repo.root);
        let merged = list.values().filter(|work| work.is_merged);
        let merged: Vec<_> = merged.map(|work| &work.short).collect();
        assert_eq!(merged, ["both", "plain"]);
    }

    #[test]
    fn a_default_branch_stands_on_no_branch_that_it_has_taken_in() {
        let mut repo = Repo::new();
        repo.git("remote add origin nowhere");
        repo.git("update-ref refs/remotes/origin/main main");
        repo.git("checkout -q -b work");
        repo.add("work", 1);
        repo.git("checkout -q main");
        repo.git("merge -q --ff-only work");
        repo.git("checkout -q work");
        repo.add("more", 1);
        assert_eq!(
            told(&repo),
            ["main on origin/main +1 -0", "work on main +1 -0"]
        );
    }

    /// As by the "Update branch" of a pull request.
    #[test]
    fn a_merge_of_the_default_branch_is_no_work_of_a_branch() {
        let mut repo = Repo::new();
        let lines: Vec<_> = (0..30).map(|n| format!("{n}\n")).collect();
        let commit = |repo: &mut Repo, changed: &[(usize, &str)]| {
            let mut lines = lines.clone();
            changed
                .iter()
                .for_each(|(n, to)| lines[*n] = to.to_string());
            repo.write("shared", &lines.concat());
            repo.git("add -A");
            repo.commit();
        };
        commit(&mut repo, &[]);
        repo.git("checkout -q -b fix");
        commit(&mut repo, &[(2, "fixed\n")]);
        repo.git("checkout -q main");
        commit(&mut repo, &[(15, "other\n")]);
        repo.git("checkout -q fix");
        repo.git("merge -q --no-edit main");
        repo.git("checkout -q -b up");
        repo.add("up", 1);
        repo.git("checkout -q main");
        repo.git("cherry-pick fix~1");
        assert_eq!(told(&repo), ["fix* on main +1 -1", "up on main +2 -1"]);
        commit(&mut repo, &[(2, "fixed anew\n"), (15, "other\n")]);
        let list = seen(&repo, &repo.root);
        assert!(list["fix"].is_merged, "{list:?}");
        assert_eq!(list["up"].stands_on.short, "main");
    }

    #[test]
    fn the_list_goes_on_while_the_default_branch_is_read() {
        let mut repo = Repo::new();
        repo.git("worktree add -q ../work -b work main");
        let folder = repo.root.with_file_name("work");
        repo.git("checkout -q -b picked");
        let picked = repo.add("picked", 1);
        repo.git("checkout -q main");
        repo.git(&format!("cherry-pick {picked}"));
        for n in 0..98 {
            repo.git(&format!("commit -q --allow-empty -m c{n}"));
        }
        repo.git("checkout -q -b own");
        repo.add("own", 1);
        repo.git("checkout -q main");
        // With the first one and the picked one twice.
        let to_read = 100 + 2;

        let core_rpc = CoreRpcHandler::new();
        let mut looker = Looker::new(&repo.root);
        let read = Arc::new(AtomicUsize::new(0));
        let count = read.clone();
        let has_seen = Arc::new(AtomicBool::new(false));
        let is_quick = has_seen.clone();
        looker.reads = Some(Box::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
            if !is_quick.load(Ordering::SeqCst) {
                thread::sleep(super::READS_FOR);
            }
        }));
        let (sender, news) = unbounded();
        let tells = core_rpc.clone();
        thread::spawn(move || run(looker, news, &LastBases::default(), &tells));
        sender.send(News::Want(Some(Vec::new()))).unwrap();
        let wait = |what: &str, name: &str, is_it: &dyn Fn(&ListedWork) -> bool| {
            wait_for(&core_rpc, what, |heard| {
                changes(heard, name).is_some_and(|work| is_it(&work))
            });
            read.load(Ordering::SeqCst)
        };
        let has_lines = |work: &ListedWork| work.lines.is_some();
        let at = wait("the lines", "own", &has_lines);
        assert!(at < to_read, "only after all was read");
        repo.git("checkout -q own");
        repo.add("more", 1);
        sender.send(News::Git).unwrap();
        let is_more = |work: &ListedWork| work.title.as_deref() == Some("more");
        let at = wait("the commit", "own", &is_more);
        assert!(at < to_read, "only after all was read");
        // Of a file in another worktree there is no news but by a look.
        fs::write(folder.join("new"), "1\n").unwrap();
        let at = wait("the file", "work", &has_lines);
        assert!(at < to_read, "only after all was read");
        has_seen.store(true, Ordering::SeqCst);
        wait("that it is merged", "picked", &|work| work.is_merged);
        // The commit that was made meanwhile is one more.
        let at = read.load(Ordering::SeqCst);
        assert!(at <= to_read + 1, "{at}: none is read twice");
    }

    #[test]
    fn each_step_gets_on_however_short_it_is() {
        let mut repo = Repo::new();
        repo.git("checkout -q -b own");
        repo.add("own", 1);
        repo.git("checkout -q -b picked main");
        let picked = repo.add("picked", 1);
        repo.git("checkout -q main");
        for name in ["a", "b", "c"] {
            repo.add(name, 1);
            repo.git("checkout -q picked");
            repo.git("merge -q --no-edit main");
            repo.git("checkout -q main");
        }
        repo.git(&format!("cherry-pick {picked}"));

        let mut looker = Looker::new(&repo.root);
        looker.has_news = true;
        looker.look_at_branches().unwrap();
        for step in 0.. {
            if looker.go_on(&|| true) == Done::All {
                break;
            }
            assert!(step < 100, "it does not get on");
        }
        let list = looker.list();
        let merged = list.iter().filter(|work| work.is_merged);
        assert_eq!(
            merged.map(|work| &work.short).collect::<Vec<_>>(),
            ["picked"]
        );
        assert_eq!(looker.walked, 2, "once for each branch");
    }

    #[test]
    fn what_was_begun_for_a_branch_is_not_taken_for_another() {
        let mut repo = Repo::new();
        repo.git("checkout -q -b own");
        repo.add("own", 1);
        repo.git("checkout -q -b picked main");
        let picked = repo.add("picked", 1);
        repo.git("checkout -q main");
        repo.git(&format!("cherry-pick {picked}"));
        let opened = Repository::open(&repo.root).unwrap();
        let [own, picked, tip] = ["own", "picked", "main"]
            .map(|name| opened.revparse_single(name).unwrap().id());
        for steps in 0..6 {
            let mut looker = Looker::new(&repo.root);
            let mut find = |head: git2::Oid, stops: bool| {
                looker
                    .is_in_by_content(&opened, head, tip, &|| stops)
                    .unwrap()
            };
            for _ in 0..steps {
                if find(picked, true).is_some() {
                    break;
                }
            }
            assert_eq!(find(own, false), Some(false), "after {steps} steps");
            assert_eq!(find(picked, false), Some(true), "after {steps} steps");
        }
    }

    #[test]
    fn a_folder_without_a_repository_is_told_as_that() {
        let repo = Repo::with_stack();
        let core_rpc = CoreRpcHandler::new();
        let tells = TellsAllWork::default();
        let is_told = |heard: &CoreNotification| changes(heard, "low").is_some();
        tells.want(Some(Vec::new()), &repo.root, &core_rpc);
        wait_for(&core_rpc, "all", is_told);
        let git = repo.root.join(".git");
        let away = repo.root.with_file_name("away");
        move_folder(&git, &away);
        tells.want(Some(Vec::new()), &repo.root, &core_rpc);
        wait_for(&core_rpc, "that there is none", |heard| {
            matches!(
                heard,
                CoreNotification::AllWork { all: Err(err), .. }
                    if *err == ReviewError::NoRepository
            )
        });
        // The answer can come after a look that has told of it already.
        let end = Instant::now() + Duration::from_secs(3);
        while let Ok(heard) = core_rpc.rx().recv_deadline(end) {
            let CoreRpc::Notification(heard) = heard else {
                continue;
            };
            let is_none = |err: &ReviewError| *err == ReviewError::NoRepository;
            assert!(is_error(&heard, is_none), "of what was there: {heard:?}");
        }
        move_folder(&away, &git);
        wait_for(&core_rpc, "all again", is_told);
    }

    fn is_error(heard: &CoreNotification, is_it: fn(&ReviewError) -> bool) -> bool {
        matches!(heard, CoreNotification::AllWork { all: Err(err), .. } if is_it(err))
    }

    #[test]
    fn a_question_that_comes_as_a_wait_ends_is_answered() {
        let repo = Repo::with_stack();
        let core_rpc = CoreRpcHandler::new();
        let (sender, news) = unbounded();
        let mut looker = Looker::new(&repo.root);
        looker.late = Duration::from_millis(300);
        let tells = core_rpc.clone();
        let thread =
            thread::spawn(move || run(looker, news, &LastBases::default(), &tells));
        for _ in 0..5 {
            sender.send(News::Want(Some(Vec::new()))).unwrap();
            wait_for(&core_rpc, "all", |heard| {
                matches!(heard, CoreNotification::AllWork { .. })
            });
            thread::sleep(Duration::from_millis(100));
        }
        drop(sender);
        thread.join().unwrap();
    }

    #[test]
    fn a_repository_that_goes_is_told_of_without_a_question() {
        let repo = Repo::with_stack();
        let core_rpc = CoreRpcHandler::new();
        let tells = TellsAllWork::default();
        let is_told = |heard: &CoreNotification| changes(heard, "low").is_some();
        tells.want(Some(Vec::new()), &repo.root, &core_rpc);
        wait_for(&core_rpc, "all", is_told);
        let git = repo.root.join(".git");
        let away = repo.root.with_file_name("away");
        for has_news in [true, false] {
            move_folder(&git, &away);
            if has_news {
                tells.has_news();
            }
            wait_for(&core_rpc, "that there is none", |heard| {
                is_error(heard, |err| *err == ReviewError::NoRepository)
            });
            let heard = core_rpc.rx().recv_timeout(Duration::from_secs(5));
            assert!(heard.is_err(), "it is told once");
            move_folder(&away, &git);
            wait_for(&core_rpc, "all again", is_told);
        }
    }

    #[test]
    fn an_error_that_is_another_is_told_once_it_stays() {
        let repo = Repo::with_stack();
        let core_rpc = CoreRpcHandler::new();
        let tells = TellsAllWork::default();
        let is_told = |heard: &CoreNotification| changes(heard, "low").is_some();
        let is_of_git = |err: &ReviewError| matches!(err, ReviewError::Git(_));
        let config = repo.root.join(".git/config");
        let as_it_was = fs::read(&config).unwrap();
        let git = repo.root.join(".git");
        let away = repo.root.with_file_name("away");
        tells.want(Some(Vec::new()), &repo.root, &core_rpc);
        wait_for(&core_rpc, "all", |heard| {
            changes(heard, "low").is_some_and(|low| low.lines.is_some())
        });
        while core_rpc.rx().recv_timeout(Duration::from_secs(1)).is_ok() {}

        fs::write(&config, "[no config").unwrap();
        tells.has_news();
        thread::sleep(Duration::from_millis(500));
        fs::write(&config, &as_it_was).unwrap();
        tells.has_news();
        let heard = core_rpc.rx().recv_timeout(Duration::from_secs(1));
        assert!(heard.is_err(), "one that passes takes nothing away");

        fs::write(&config, "[no config").unwrap();
        wait_for(&core_rpc, "what git said", |heard| {
            is_error(heard, is_of_git)
        });
        move_folder(&git, &away);
        wait_for(&core_rpc, "that there is none", |heard| {
            is_error(heard, |err| *err == ReviewError::NoRepository)
        });
        move_folder(&away, &git);
        wait_for(&core_rpc, "what git said again", |heard| {
            is_error(heard, is_of_git)
        });
        let heard = core_rpc.rx().recv_timeout(Duration::from_secs(5));
        assert!(heard.is_err(), "it is told once");
        fs::write(&config, &as_it_was).unwrap();
        wait_for(&core_rpc, "all again", is_told);
    }

    /// The errors that were told since this was asked last.
    fn errors(core_rpc: &CoreRpcHandler) -> Vec<ReviewError> {
        let heard = core_rpc.rx().try_iter().filter_map(|heard| match heard {
            CoreRpc::Notification(heard) => match *heard {
                CoreNotification::AllWork { all: Err(err), .. } => Some(err),
                _ => None,
            },
            _ => None,
        });
        heard.collect()
    }

    #[test]
    fn a_look_that_succeeds_ends_the_time_that_git_fails_for() {
        let mut repo = Repo::with_stack();
        let core_rpc = CoreRpcHandler::new();
        let mut looker = Looker::new(&repo.root);
        looker.look_at_branches().unwrap();
        let config = repo.root.join(".git/config");
        let as_it_was = fs::read(&config).unwrap();
        let fail = |looker: &mut Looker, is_asked: bool, for_long: bool| {
            fs::write(&config, "[no config").unwrap();
            let err = looker.look_at_branches().unwrap_err();
            fs::write(&config, &as_it_was).unwrap();
            looker.tell_error(&err, is_asked, &core_rpc);
            if for_long {
                looker.failing_since = Instant::now().checked_sub(FAILS_FOR);
            }
            errors(&core_rpc).len()
        };
        assert_eq!(fail(&mut looker, false, true), 0);
        looker.look_at_branches().unwrap();
        assert_eq!(fail(&mut looker, false, true), 0, "nothing was another");
        repo.git("branch another");
        looker.look_at_branches().unwrap();
        assert_eq!(fail(&mut looker, false, true), 0, "a branch was new");
        assert_eq!(fail(&mut looker, false, false), 1);
        assert_eq!(fail(&mut looker, false, false), 0, "it is told once");
        assert_eq!(fail(&mut looker, true, false), 1, "each question has one");
        assert_eq!(fail(&mut looker, true, false), 1, "each question has one");
    }

    #[test]
    fn only_a_folder_without_a_repository_is_told_as_that() {
        let repo = Repo::with_stack();
        let core_rpc = CoreRpcHandler::new();
        let mut looker = Looker::new(&repo.root);
        looker.look_at_branches().unwrap();
        // As of a branch that is deleted between its name and its commit.
        let code = git2::ErrorCode::NotFound;
        let gone = git2::Error::new(code, git2::ErrorClass::Reference, "gone");
        looker.tell_error(&gone.into(), true, &core_rpc);
        let heard = errors(&core_rpc);
        assert!(matches!(heard[..], [ReviewError::Git(_)]), "{heard:?}");

        move_folder(&repo.root.join(".git"), &repo.root.with_file_name("away"));
        let err = looker.look_at_branches().unwrap_err();
        looker.failing_since = None;
        looker.tell_error(&err, false, &core_rpc);
        assert_eq!(errors(&core_rpc), [ReviewError::NoRepository], "at once");
    }

    #[test]
    fn a_worktree_is_looked_at_less_often_behind_another_app() {
        let mut repo = Repo::with_stack();
        repo.git("worktree add -q ../work -b work main");
        let folder = repo.root.with_file_name("work");
        let core_rpc = CoreRpcHandler::new();
        let tells = TellsAllWork::default();
        tells.want(Some(Vec::new()), &repo.root, &core_rpc);
        wait_for(&core_rpc, "all", |heard| changes(heard, "low").is_some());
        let lines = Cell::new(0);
        let told_after = || {
            lines.set(lines.get() + 1);
            fs::write(folder.join("new"), "line\n".repeat(lines.get())).unwrap();
            let begun = Instant::now();
            wait_for(&core_rpc, "the file", |heard| {
                changes(heard, "work").is_some_and(|work| {
                    work.lines.is_some_and(|told| told.added == lines.get())
                })
            });
            begun.elapsed()
        };
        told_after();
        tells.look_seldom(true);
        told_after();
        for _ in 0..2 {
            let after = told_after();
            assert!(after >= Duration::from_secs(4), "{after:?}");
        }
        tells.look_seldom(false);
        told_after();
        let after = told_after();
        assert!(after < Duration::from_secs(4), "{after:?}");
    }

    #[test]
    fn git_can_stage_files_in_a_worktree_that_is_looked_at() {
        let mut repo = Repo::new();
        repo.git("worktree add -q ../work -b work");
        let folder = repo.root.with_file_name("work");
        for n in 0..200 {
            fs::write(folder.join(format!("file-{n}")), "1\n").unwrap();
        }
        repo.git_in(&folder, "add -A");
        repo.git_in(&folder, "commit -q -m files");
        // With other times than the index has, which a `git status` would write there.
        for n in 0..200 {
            fs::write(folder.join(format!("file-{n}")), "1\n").unwrap();
        }
        let index = repo.root.join(".git/worktrees/work/index");
        let before = fs::read(&index).unwrap();
        let mut looker = Looker::new(&repo.root);
        looker.see_all();
        assert!(fs::read(&index).unwrap() == before, "the index was written");

        let is_over = Arc::new(AtomicBool::new(false));
        let looks = Arc::new(AtomicUsize::new(0));
        let looker = thread::spawn({
            let (is_over, root) = (is_over.clone(), repo.root.clone());
            let looks = looks.clone();
            move || {
                let mut looker = Looker::new(&root);
                looker.see_all();
                while !is_over.load(Ordering::Relaxed) {
                    looker.look_at_next();
                    looks.fetch_add(1, Ordering::Relaxed);
                }
            }
        });
        // A loaded machine comes to few looks in 60.
        let mut n = 0;
        while n < 60 || looks.load(Ordering::Relaxed) <= 10 {
            assert!(!looker.is_finished() && n < 10_000, "after {n}");
            fs::write(folder.join("again"), format!("{n}\n")).unwrap();
            repo.git_in(&folder, "add -A");
            n += 1;
        }
        is_over.store(true, Ordering::Relaxed);
        looker.join().unwrap();
    }

    #[test]
    fn lines_are_counted_once_for_the_same_commits() {
        let mut repo = Repo::with_stack();
        repo.git("checkout -q main");
        let mut looker = Looker::new(&repo.root);
        looker.see_all();
        assert_eq!(looker.counted, 3);
        repo.git("checkout -q -b more main");
        repo.add("more", 1);
        repo.git("checkout -q main");
        looker.see_all();
        assert_eq!(looker.counted, 4);
        assert_eq!(looker.counts.len(), 4);
        repo.git("branch -D more");
        looker.see_all();
        assert_eq!(looker.counts.len(), 3, "what is gone is let go of");
    }

    /// Run with `--release --run-ignored only`: how long it takes in a repository with 1,000
    /// branches and 15 worktrees.
    #[test]
    #[ignore = "it measures"]
    fn times_of_many_branches() {
        let mut repo = Repo::new();
        for n in 0..300 {
            repo.write(
                &format!("folder-{}/file-{n}", n % 20),
                &"line\n".repeat(200),
            );
        }
        repo.git("add -A");
        repo.commit();
        let mut stream = String::new();
        let mut now = 1_700_100_000;
        let mut commit = |branch: &str,
                          from: &str,
                          file: &str,
                          stream: &mut String| {
            now += 60;
            let text = format!("{file} {now}\n").repeat(20);
            stream.push_str(&format!(
                "commit refs/heads/{branch}\ncommitter F <f@example.invalid> {now} +0000\n\
                 data 1\nm\n{from}M 100644 inline {file}\ndata {}\n{text}\n",
                text.len()
            ));
        };
        for n in 0..5_000 {
            let from = if n == 0 {
                "from refs/heads/main^0\n"
            } else {
                ""
            };
            commit(
                "main",
                from,
                &format!("folder-1/main-{}", n % 50),
                &mut stream,
            );
            if n % 5 == 0 {
                let from = "from refs/heads/main\n".to_string();
                let branch = format!("branch-{}", n / 5);
                commit(&branch, &from, &format!("own-{n}"), &mut stream);
                commit(&branch, "", &format!("own-{n}"), &mut stream);
            }
        }
        let path = repo.root.with_file_name("stream");
        fs::write(&path, stream).unwrap();
        let status = std::process::Command::new("git")
            .args(["fast-import", "--quiet"])
            .current_dir(&repo.root)
            .stdin(fs::File::open(path).unwrap())
            .start_for_status();
        assert!(status.unwrap().success());
        repo.git("reset -q --hard");
        for n in 0..14 {
            repo.git(&format!("worktree add -q ../tree-{n} branch-{}", n * 70));
        }
        let mut looker = Looker::new(&repo.root);
        let begun = Instant::now();
        looker.look_at_branches().unwrap();
        let names = looker.list().len();
        println!("{names} names: {:?}", begun.elapsed());
        let begun = Instant::now();
        while looker.go_on(&|| false) == Done::Worktree {}
        println!("15 worktrees: {:?}", begun.elapsed());
        while looker.counted < 30 {
            looker.go_on(&|| false);
        }
        println!("the lines of 30: {:?}", begun.elapsed());
        while looker.is_in_by_content.is_empty() {
            looker.go_on(&|| false);
        }
        println!("the lines of all: {:?}", begun.elapsed());
        while looker.go_on(&|| false) != Done::All {}
        println!("what is merged: {:?}", begun.elapsed());
        let begun = Instant::now();
        looker.see_all();
        println!("again: {:?}", begun.elapsed());
        assert_eq!(names, 1_000);
    }

    /// Run as that: the names with 20 branches on one of 2,000 commits that is not the default one.
    #[test]
    #[ignore = "it measures"]
    fn times_of_many_branches_on_a_long_one() {
        let mut repo = Repo::new();
        repo.git("checkout -q -b dev");
        let mut log = String::new();
        let mut before = repo.head();
        let tree = repo.git("rev-parse HEAD^{tree}");
        for n in 0..2_000 {
            let now = repo.git(&format!("commit-tree {tree} -p {before} -m m"));
            log += &format!(
                "{before} {now} F <f@example.invalid> {} +0000\tcommit: m\n",
                1_700_000_060 + n
            );
            if n % 100 == 50 {
                repo.git(&format!("branch on-{n} {now}"));
            }
            before = now;
        }
        repo.git(&format!("update-ref refs/heads/dev {before}"));
        let path = repo.root.join(".git/logs/refs/heads/dev");
        let first = fs::read_to_string(&path).unwrap();
        let first = first.lines().next().unwrap();
        fs::write(&path, format!("{first}\n{log}")).unwrap();
        repo.git("reset -q --hard");
        for n in 0..20 {
            repo.git(&format!("checkout -q on-{}", n * 100 + 50));
            repo.add(&format!("own-{n}"), 1);
        }
        repo.git("checkout -q main");
        let mut looker = Looker::new(&repo.root);
        let begun = Instant::now();
        looker.look_at_branches().unwrap();
        println!("names on a long branch: {:?}", begun.elapsed());
        let on = |name| {
            looker
                .list()
                .iter()
                .filter(|w| w.stands_on.short == name)
                .count()
        };
        assert_eq!((on("dev"), on("main")), (20, 1));
    }
}
