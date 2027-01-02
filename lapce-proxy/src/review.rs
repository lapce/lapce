//! What a branch would change if all that is on disk were committed now: the work since it began,
//! committed or not.

mod content;
mod work_files;

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs::{self, FileType},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result};
use git2::{
    AttrCheckFlags, AttrValue, Delta, Diff, DiffDelta, DiffFile, DiffFindOptions,
    DiffOptions, ErrorClass, ErrorCode, FileMode, Index, IndexEntryExtendedFlag,
    IndexEntryFlag, Object, ObjectType, Oid, Patch, Repository, Tree,
};
use lapce_rpc::{
    core::{CoreNotification, CoreRpcHandler},
    source_control::{
        ChangedLines, FileDiff, INDEX, PieceOfWork, ReadAt, Reference,
        ReferenceKind, Review, ReviewBase, ReviewError, ReviewFile, ReviewText,
        StandsOn, TextIds, WorkContent, WorkName, text_id, text_id_of,
    },
};
use parking_lot::{Mutex, MutexGuard};

use self::content::{Content, OnDisk, id_from_patch};
pub(crate) use self::work_files::work_files;
use crate::dispatch::{
    COMPARED_AT_MOST, WorkspaceRepository, git_message, has_no_head, id_in_version,
    index_entry, is_taken_as_unchanged, is_worktree_of_it,
};
use crate::{
    all_work::{
        Looker, PAUSE as LEAST_PAUSE, Reads, Settled, commit_named, fork_point,
        pause_after,
    },
    github::{Bases, LastBases},
    piece_of_work::{name_of, piece_of_work},
};

/// The lines of a file with more bytes than this on a side are not counted.
pub(crate) const LARGEST_COUNTED: i64 = 2_000_000;

/// No text of a file with more bytes than this is read for its id.
const LARGEST_READ: u64 = 64_000_000;

/// No more files than this are counted.
pub(crate) const COUNTED_AT_MOST: usize = 5_000;

#[derive(Default)]
pub struct Reviews {
    wanted: Mutex<Wanted>,
    /// How many looks have been asked for.
    looks: AtomicU64,
    work: Mutex<Work>,
    /// How many wait for that.
    waiting: AtomicUsize,
    /// Whether one waits to look again by time.
    is_to_look_again: AtomicBool,
}

#[derive(Default, Clone)]
struct Wanted {
    base: Option<ReviewBase>,
    /// The one of the last review, by which a branch is told from the one it was made of.
    last_base: Option<ReviewBase>,
    /// The files whose texts it is told of, from the root of the repository.
    commented: Vec<String>,
    /// How often the app has asked. It is told at first, whatever it was told before.
    times: u64,
}

/// The files that have comments, each with the id of its text on disk.
type Texts = Vec<(String, Option<String>)>;

/// An answer, for which time the app had asked.
type Told = Option<(u64, Result<Review, ReviewError>, Texts)>;

/// What the work stands on, as it was found last.
struct Found {
    on: StandsOn,
    /// The name of the work then.
    name: WorkName,
    /// The last HEAD that was seen to go on from there.
    head: Option<Oid>,
}

#[derive(Default)]
struct Work {
    /// What the app was told last, for which time it had asked.
    told: Told,
    told_work: Option<(u64, Option<PieceOfWork>)>,
    ids: Ids,
    partings: Partings,
    stands_on: Option<Found>,
    last_bases: LastBases,
    /// What GitHub had said as the review was opened, for which time the app had asked: what comes
    /// while a person reads does not change what they read.
    at_github: Option<(u64, Bases)>,
    /// Finds that.
    looker: Option<Looker>,
    seen: Seen,
    /// Since when each look has failed.
    failing: Option<Instant>,
    /// In what finds the name of the work, and what it stands on.
    lines: Failing,
    #[cfg(test)]
    runs: usize,
    #[cfg(test)]
    failed: usize,
}

/// A file that is written while git reads it can fail a look. An error of git is told once each look
/// has failed for this long.
const STAYS: Duration = Duration::from_secs(3);

/// The pause before the first look after one that failed. Those after it are as long as all before.
const PAUSE: Duration = Duration::from_millis(100);

impl Reviews {
    pub(crate) fn new(at_github: LastBases) -> Self {
        Self {
            work: Mutex::new(Work {
                last_bases: at_github,
                ..Work::default()
            }),
            ..Self::default()
        }
    }

    pub fn want(&self, base: Option<ReviewBase>) {
        let mut wanted = self.wanted.lock();
        if base.is_some() {
            wanted.last_base = base.clone();
        }
        wanted.base = base;
        wanted.times += 1;
    }

    /// Has the answers tell of the texts of `files` too.
    pub fn tell_texts_of(&self, files: Vec<String>) {
        self.wanted.lock().commented = files;
    }

    /// Tells the app of the piece of work and of the review, if it wants one, where they are others
    /// than it was told last.
    pub fn look(self: &Arc<Self>, workspace: &Path, core_rpc: &CoreRpcHandler) {
        let look = self.looks.fetch_add(1, Ordering::SeqCst) + 1;
        let mut work = self.lock_work();
        // One that was asked for since waits for the lock, and sees all that this one would.
        if self.looks.load(Ordering::SeqCst) != look {
            return;
        }
        let begun_at = Instant::now();
        work.lines.begin();
        let wanted = self.wanted.lock().clone();
        // What was told holds if the work cannot be read now.
        let last_base = wanted.last_base.unwrap_or(ReviewBase::Automatic);
        let mut has_failed = false;
        let told_work = match piece_of_work(workspace, &last_base) {
            Ok(piece) => Some((wanted.times, piece)),
            Err(err) => {
                has_failed = true;
                work.lines.says(format!("{err:?}"));
                work.told_work.clone()
            }
        };
        if work.told_work != told_work {
            let now = self.wanted.lock();
            if now.times != wanted.times {
                return;
            }
            if let Some((_, piece)) = &told_work {
                core_rpc.notification(CoreNotification::PieceOfWork {
                    work: piece.clone(),
                    now: seconds_since_1970(),
                });
            }
            drop(now);
            work.told_work = told_work;
        }
        let look_again = || {
            let took = begun_at.elapsed();
            self.look_by_time(pause_after(took, LEAST_PAUSE), workspace, core_rpc);
        };
        let Some(base) = wanted.base else {
            work.failing = None;
            if has_failed {
                look_again();
            }
            return;
        };
        work.know_bases(wanted.times, workspace);
        work.ids.begin();
        let begun = Reading::begin();
        let review = review(workspace, &base, &mut work);
        let read = begun.end();
        let root = match &work.told_work {
            Some((_, Some(piece))) => piece.root.clone(),
            _ => workspace.to_path_buf(),
        };
        let texts = texts_of(&root, wanted.commented, &mut work.ids);
        work.ids.end();
        if let Err(ReviewError::Git(why)) = &review {
            #[cfg(test)]
            {
                work.failed += 1;
            }
            let failing = work.failing.get_or_insert_with(Instant::now).elapsed();
            if failing < STAYS {
                tracing::debug!("no review yet: {why}");
                drop(work);
                self.look_after(failing.max(PAUSE), look, workspace, core_rpc);
                return;
            }
        } else {
            work.failing = None;
        }
        let told = Some((wanted.times, review, texts));
        if work.told != told
            && !self.tell(wanted.times, base.clone(), &told, read, core_rpc)
        {
            return;
        }
        has_failed |= work.seen.has_failed
            || work.partings.is_guess
            || matches!(&told, Some((_, Err(ReviewError::Git(_)), _)));
        work.told = told;
        if base != ReviewBase::Automatic {
            if has_failed {
                look_again();
            }
            return;
        }
        // It is told before, as this can take a while. Whoever waits comes first.
        let is_waited_for = || self.waiting.load(Ordering::SeqCst) > 0;
        loop {
            // Who waits can be not at the lock yet as it is let go of, and each step reads something.
            if !is_waited_for() {
                let settled = work.settle(&is_waited_for).unwrap_or_else(|err| {
                    has_failed = true;
                    work.lines.says(format!("{err:?}"));
                    Some(false)
                });
                match settled {
                    Some(false) => {
                        let looker = work.looker.as_ref();
                        if has_failed || looker.is_some_and(Looker::has_failed) {
                            look_again();
                        }
                        return;
                    }
                    Some(true) => break,
                    None => {}
                }
            }
            MutexGuard::unlock_fair(work);
            if self.looks.load(Ordering::SeqCst) != look {
                return;
            }
            work = self.lock_work();
        }
        drop(work);
        self.look(workspace, core_rpc);
    }

    fn lock_work(&self) -> MutexGuard<'_, Work> {
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let work = self.work.lock();
        self.waiting.fetch_sub(1, Ordering::SeqCst);
        work
    }

    /// The name of what [`ReviewBase::Automatic`] comes to.
    pub(crate) fn automatic(&self, workspace: &Path) -> Result<String> {
        let mut work = self.lock_work();
        let wanted = self.wanted.lock().times;
        work.know_bases(wanted, workspace);
        let files = WorkspaceRepository::open(workspace)?;
        let on = work.automatic(workspace, &files.repo)?;
        Ok(on.map_or_else(|| "HEAD".to_string(), |on| on.short))
    }

    /// Whether the app still wants what it had asked for as the one of these `times`.
    fn tell(
        &self,
        times: u64,
        base: ReviewBase,
        told: &Told,
        read: ReadAt,
        core_rpc: &CoreRpcHandler,
    ) -> bool {
        // Held until it is told, so that nothing comes for a base the app has left.
        let now = self.wanted.lock();
        if now.times != times {
            return false;
        }
        if let Some((_, review, texts)) = told {
            core_rpc.notification(CoreNotification::Review {
                base,
                review: review.clone(),
                read,
                texts: texts.clone(),
            });
        }
        true
    }

    /// Looks again after `pause`, as nothing tells when git can read again what it could not. One waits
    /// for all, so that many looks that fail ask for no more than one.
    fn look_by_time(
        self: &Arc<Self>,
        pause: Duration,
        workspace: &Path,
        core_rpc: &CoreRpcHandler,
    ) {
        if self.is_to_look_again.swap(true, Ordering::SeqCst) {
            return;
        }
        let reviews = Arc::downgrade(self);
        let workspace = workspace.to_path_buf();
        let core_rpc = core_rpc.clone();
        thread::spawn(move || {
            thread::sleep(pause);
            if let Some(reviews) = reviews.upgrade() {
                reviews.is_to_look_again.store(false, Ordering::SeqCst);
                reviews.look(&workspace, &core_rpc);
            }
        });
    }

    /// Looks again after `pause`, if none has looked since `look`.
    fn look_after(
        self: &Arc<Self>,
        pause: Duration,
        look: u64,
        workspace: &Path,
        core_rpc: &CoreRpcHandler,
    ) {
        let reviews = self.clone();
        let workspace = workspace.to_path_buf();
        let core_rpc = core_rpc.clone();
        thread::spawn(move || {
            thread::sleep(pause);
            if reviews.looks.load(Ordering::SeqCst) == look {
                reviews.look(&workspace, &core_rpc);
            }
        });
    }
}

pub(crate) fn seconds_since_1970() -> i64 {
    milliseconds_since_1970() / 1000
}

fn milliseconds_since_1970() -> i64 {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    now.map_or(0, |now| now.as_millis() as i64)
}

/// One that has begun, for [`ReadAt`].
pub(crate) struct Reading(i64);

impl Reading {
    pub(crate) fn begin() -> Self {
        Self(milliseconds_since_1970())
    }

    pub(crate) fn end(self) -> ReadAt {
        ReadAt {
            began: self.0,
            ended: milliseconds_since_1970(),
        }
    }
}

/// The ids of texts by [`text_id`]. One is worked out again only once its file was written.
#[derive(Default)]
pub(crate) struct Ids {
    on_disk: HashMap<PathBuf, (Stamp, String)>,
    in_git: HashMap<Oid, String>,
    /// Those of the look before. What this one asks for is taken over.
    before: Option<Box<Ids>>,
}

impl Ids {
    fn begin(&mut self) {
        let before = std::mem::take(self);
        self.before = Some(Box::new(Self {
            before: None,
            ..before
        }));
    }

    fn end(&mut self) {
        self.before = None;
    }

    /// Of the file at `path`, None if there is none.
    fn of_file(&mut self, path: &Path) -> io::Result<Option<String>> {
        let Some(stamp) = Stamp::read(path) else {
            return Ok(None);
        };
        let before = self.before.as_ref();
        let known = self
            .on_disk
            .get(path)
            .or_else(|| before?.on_disk.get(path))
            .filter(|(known, _)| *known == stamp);
        let id = match known {
            Some((_, id)) => id.clone(),
            None => stamp.id_of(path)?,
        };
        if !stamp.can_mislead() {
            self.on_disk.insert(path.to_path_buf(), (stamp, id.clone()));
        }
        Ok(Some(id))
    }

    /// Of a text that git has.
    fn of_blob(&mut self, repo: &Repository, blob: Oid) -> Result<String> {
        let before = self.before.as_ref();
        let known = self.in_git.get(&blob).or_else(|| before?.in_git.get(&blob));
        let id = match known {
            Some(id) => id.clone(),
            None => id_of_blob(repo, blob)?,
        };
        self.in_git.insert(blob, id.clone());
        Ok(id)
    }

    /// Those of both sides of `change`, or None if one has none, as a file that is gone. The new one is
    /// `in_git` where that is given, and else on disk.
    fn of(
        &mut self,
        files: &WorkspaceRepository,
        change: &Change,
        in_git: Option<Oid>,
    ) -> Result<Option<TextIds>> {
        let (old_mode, new_mode) = change.modes;
        let mut id_in_git = |id: Oid, mode: FileMode| match mode {
            // Of another repository this one has the commit alone.
            FileMode::Commit => Ok(id.to_string()),
            _ => self.of_blob(&files.repo, id),
        };
        let old = match &change.old {
            Some((_, id)) => Some(id_in_git(*id, old_mode)?),
            None => None,
        };
        let new = match (&change.new, in_git) {
            (None, _) => None,
            (_, Some(id)) => Some(id_in_git(id, new_mode)?),
            (Some(new), None) => {
                let path = files.path_of(new);
                let is_dir =
                    path.symlink_metadata().is_ok_and(|found| found.is_dir());
                let id = match is_dir {
                    true => commit_of(&path)?.map(|commit| commit.to_string()),
                    false => self.of_file(&path)?,
                };
                let Some(id) = id else {
                    return Ok(None);
                };
                Some(id)
            }
        };
        Ok(Some([old, new]))
    }
}

/// None without one, and for one that libgit2 never opens: another person's, or of a later kind.
fn repository_in(folder: &Path) -> Result<Option<Repository>, git2::Error> {
    match Repository::open(folder) {
        Err(err)
            if err.code() == ErrorCode::Owner
                || err.class() == ErrorClass::Repository =>
        {
            Ok(None)
        }
        found => if_there(found),
    }
}

/// That of the repository in `folder`. None without a repository or a commit.
fn commit_of(folder: &Path) -> Result<Option<Oid>, git2::Error> {
    let Some(repo) = repository_in(folder)? else {
        return Ok(None);
    };
    let head = if_there(repo.head())?;
    let commit = head.map(|head| head.peel_to_commit()).transpose()?;
    Ok(commit.map(|commit| commit.id()))
}

fn id_of_blob(repo: &Repository, blob: Oid) -> Result<String> {
    let (size, _) = repo.odb()?.read_header(blob)?;
    Ok(match size as u64 > LARGEST_READ {
        true => blob.to_string(),
        false => text_id(repo.find_blob(blob)?.content()),
    })
}

impl Stamp {
    /// The id of the text that the file at `path` has with this stamp.
    fn id_of(&self, path: &Path) -> io::Result<String> {
        if self.kind.is_symlink() {
            let to = fs::read_link(path)?;
            return Ok(text_id(to.as_os_str().as_encoded_bytes()));
        }
        if self.len > LARGEST_READ {
            // Another time is taken as another text.
            let modified = self.modified.unwrap_or(SystemTime::UNIX_EPOCH);
            let since = modified.duration_since(SystemTime::UNIX_EPOCH);
            let since = since.map_or(0, |since| since.as_nanos());
            return Ok(format!("{} bytes at {since}", self.len));
        }
        text_id_of(fs::File::open(path)?)
    }
}

/// The id of the text of each file.
fn texts_of(root: &Path, files: Vec<String>, ids: &mut Ids) -> Texts {
    let with_id = |file: String| {
        // Slashes stand for this machine's own.
        let mut path = root.to_path_buf();
        path.extend(file.split('/'));
        let id = ids.of_file(&path).ok().flatten();
        (file, id)
    };
    files.into_iter().map(with_id).collect()
}

/// Both texts of a file: the old one that `version` has at `old`, and the one at `new` on disk, or
/// in git's index where it `is_left_out` there.
pub fn review_texts(
    workspace: &Path,
    old: Option<(&Path, &str)>,
    new: Option<(&Path, bool)>,
) -> Result<[Option<ReviewText>; 2]> {
    let of_git = |path: &Path, version: &str| -> Result<Option<ReviewText>> {
        let (files, id) = match id_in_version(workspace, path, version) {
            Ok(found) => found,
            Err(err) if has_no_head(&err) => return Ok(None),
            Err(err) => return Err(err),
        };
        let (size, _) = files.repo.odb()?.read_header(id)?;
        Ok(Some(match size as i64 > LARGEST_COUNTED {
            true => ReviewText {
                id: id_of_blob(&files.repo, id)?,
                text: None,
            },
            false => {
                let blob = files.repo.find_blob(id)?;
                review_text_from_bytes(blob.content().to_vec())
            }
        }))
    };
    let of_disk = |path: &Path| -> Result<Option<ReviewText>> {
        let Some(stamp) = Stamp::read(path) else {
            return Ok(None);
        };
        Ok(Some(match stamp.kind.is_file() {
            true if stamp.len as i64 <= LARGEST_COUNTED => {
                review_text_from_bytes(fs::read(path)?)
            }
            _ => ReviewText {
                id: stamp.id_of(path)?,
                text: None,
            },
        }))
    };
    Ok([
        old.map_or(Ok(None), |(path, version)| of_git(path, version))?,
        match new {
            Some((path, true)) => of_git(path, INDEX)?,
            Some((path, false)) => of_disk(path)?,
            None => None,
        },
    ])
}

fn review_text_from_bytes(bytes: Vec<u8>) -> ReviewText {
    let id = text_id(&bytes);
    // With a NUL in it an editor shows it too.
    let text = String::from_utf8(bytes).ok();
    ReviewText { id, text }
}

fn review(
    workspace: &Path,
    base: &ReviewBase,
    work: &mut Work,
) -> Result<Review, ReviewError> {
    #[cfg(test)]
    {
        work.runs += 1;
    }
    // It can end before these are known.
    work.seen.has_failed = false;
    work.partings.is_guess = false;
    let told = |err: anyhow::Error| ReviewError::Git(git_message(&err));
    let files = WorkspaceRepository::open(workspace).map_err(|err| {
        if is_no_repository(&err) {
            ReviewError::NoRepository
        } else {
            told(err)
        }
    })?;
    let found = match base {
        ReviewBase::Named(name) => find_named(&files.repo, name, &mut work.partings),
        ReviewBase::Automatic => {
            let found = work.automatic(workspace, &files.repo);
            found.map(|on| {
                let on = on.ok_or_else(|| "HEAD".to_string())?;
                let commit = on.commit.map(|commit| Oid::from_str(&commit));
                Ok(Base {
                    name: on.short,
                    commit: commit.transpose().map_err(|err| err.to_string())?,
                    is_related: true,
                })
            })
        }
    };
    let found = found.map_err(told)?;
    let Base {
        name,
        commit,
        is_related,
    } = found.map_err(ReviewError::UnknownBase)?;
    let has_content = *base == ReviewBase::Automatic
        && is_on_a_branch_of_its_own(&files.repo)
        && work.is_on_the_newest(&files.repo, &name);
    let Changed {
        files: changed,
        content,
    } = compare(
        &files,
        commit,
        Now::Disk,
        &mut work.seen,
        Some(&mut work.ids),
        has_content,
    )
    .map_err(told)?;
    Ok(Review {
        base: name,
        commit: commit.map(|commit| commit.to_string()),
        is_related,
        files: changed,
        content,
    })
}

/// Whether it is on a branch, and on none that can be the default one.
fn is_on_a_branch_of_its_own(repo: &Repository) -> bool {
    let Ok(WorkName::Branch(name)) = name_of(repo) else {
        return false;
    };
    let short = name_of_default(&name);
    default_branches(repo).is_ok_and(|(all, away)| {
        let mut all = all.iter().map(|(full, ..)| full).chain(&away);
        !all.any(|full| name_of_default(full) == short)
    })
}

impl Work {
    fn know_bases(&mut self, times: u64, workspace: &Path) {
        if self.at_github.as_ref().is_some_and(|(of, _)| *of == times) {
            return;
        }
        let bases = self.last_bases.now_or_kept(workspace);
        let before = self.at_github.replace((times, bases.clone()));
        if before.unwrap_or_default().1 != bases {
            self.stands_on = None;
        }
    }

    /// Whether what GitHub has said since the review was opened leaves the base with the name `short` to
    /// the work, as the list of all work goes by the newest.
    fn is_on_the_newest(&self, repo: &Repository, short: &str) -> bool {
        let (Some((_, known)), Ok(WorkName::Branch(name))) =
            (&self.at_github, name_of(repo))
        else {
            return true;
        };
        let newest = self.last_bases.now_or(|| known.clone());
        match (known.get(&name), newest.get(&name)) {
            (Some(known), Some(newest)) if known == newest => true,
            (_, Some(newest)) => ["heads", "remotes"]
                .iter()
                .any(|kind| newest.is(&format!("refs/{kind}/{short}"))),
            (known, None) => known.is_none(),
        }
    }

    /// What the work stands on. While HEAD goes on from there this is as it was found last, and
    /// [`Self::settle`] tells of another: a look at all branches takes longer than all the rest where
    /// there are many.
    fn automatic(
        &mut self,
        workspace: &Path,
        repo: &Repository,
    ) -> Result<Option<StandsOn>> {
        let name = name_of(repo)?;
        let head = repo.head().ok().and_then(|head| head.target());
        if let Some(found) = &mut self.stands_on
            && found.name == name
            && head.is_some()
            && (found.head == head || goes_on_from(repo, &found.on, head))
        {
            found.head = head;
            return Ok(Some(found.on.clone()));
        }
        if let (Some(found), Some((_, bases))) =
            (&self.stands_on, &mut self.at_github)
            && found.name != name
        {
            *bases = self.last_bases.now_or_kept(workspace);
        }
        let looker = self.looker.get_or_insert_with(|| Looker::new(workspace));
        let bases = self.at_github.as_ref().map(|(_, bases)| bases.clone());
        looker.at_github = bases.unwrap_or_default();
        let on = looker.stands_on()?;
        self.stands_on = on.clone().map(|on| Found {
            on,
            name,
            head: None,
        });
        Ok(on)
    }

    /// Whether the work stands on something else than it was taken to. None if it stopped before that
    /// was found out.
    fn settle(&mut self, is_to_stop: &dyn Fn() -> bool) -> Result<Option<bool>> {
        let (Some(looker), Some(found)) = (&mut self.looker, &mut self.stands_on)
        else {
            return Ok(Some(false));
        };
        Ok(match looker.settle(is_to_stop)? {
            Settled::Stopped => None,
            Settled::On(Some(now)) if now != found.on => {
                found.on = now;
                found.head = None;
                Some(true)
            }
            Settled::On(_) => Some(false),
        })
    }
}

fn goes_on_from(repo: &Repository, on: &StandsOn, head: Option<Oid>) -> bool {
    let commit = on.commit.as_ref().and_then(|id| Oid::from_str(id).ok());
    commit.zip(head).is_some_and(|(commit, head)| {
        commit == head || repo.graph_descendant_of(head, commit) == Ok(true)
    })
}

/// Where the work of HEAD began, by HEAD and the other branch with its last commit. This holds for as
/// long as these are what they are.
#[derive(Default)]
struct Partings {
    known: HashMap<(Oid, String, Oid), Option<Oid>>,
    /// Whether the last answer can be another one the next time, though nothing is written.
    is_guess: bool,
    #[cfg(test)]
    found: usize,
}

struct Base {
    name: String,
    commit: Option<Oid>,
    is_related: bool,
}

/// What the branch `name` comes to, or that name if git does not know it.
fn find_named(
    repo: &Repository,
    name: &str,
    partings: &mut Partings,
) -> Result<Result<Base, String>> {
    let head = match repo.head() {
        Ok(head) => Some(head.peel_to_commit()?.id()),
        Err(err)
            if matches!(
                err.code(),
                ErrorCode::UnbornBranch | ErrorCode::NotFound
            ) =>
        {
            None
        }
        Err(err) => return Err(err.into()),
    };
    let found = |commit: Option<Oid>, is_related| Base {
        name: name.to_string(),
        commit,
        is_related,
    };
    if head.is_none() && name == "HEAD" {
        return Ok(Ok(found(None, true)));
    }
    let Some((full, tip)) = commit_named(repo, name)? else {
        // An id that no object has is as one whose object is away.
        partings.is_guess = Oid::from_str(name).is_ok();
        return Ok(Err(name.to_string()));
    };
    let Some(head) = head else {
        return Ok(Ok(found(Some(tip), false)));
    };
    let key = (head, full, tip);
    let parting = match partings.known.get(&key) {
        Some(parting) => *parting,
        None => {
            #[cfg(test)]
            {
                partings.found += 1;
            }
            let repo = Reads::new(repo);
            let parting = fork_point(&repo, head, &key.1, tip)?;
            partings.is_guess = repo.has_failed();
            parting
        }
    };
    partings.known = match partings.is_guess {
        true => HashMap::new(),
        false => HashMap::from([(key, parting)]),
    };
    Ok(Ok(found(Some(parting.unwrap_or(tip)), parting.is_some())))
}

/// The local branches, those of the remotes, and the tags. A remote's HEAD is but another name of
/// one of its branches.
pub(crate) fn references(workspace: &Path) -> Result<Vec<Reference>> {
    let files = match WorkspaceRepository::open(workspace) {
        Ok(files) => files,
        Err(err) if is_no_repository(&err) => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut all = Vec::new();
    for reference in files.repo.references()? {
        let reference = reference?;
        let kind = if reference.is_branch() {
            ReferenceKind::Branch
        } else if reference.is_remote() {
            ReferenceKind::RemoteBranch
        } else if reference.is_tag() {
            ReferenceKind::Tag
        } else {
            continue;
        };
        let (Ok(name), Ok(short)) = (reference.name(), reference.shorthand()) else {
            continue;
        };
        let is_symbolic = reference.kind() == Some(git2::ReferenceType::Symbolic);
        if kind == ReferenceKind::RemoteBranch && is_symbolic {
            continue;
        }
        all.push(Reference {
            kind,
            short: short.to_string(),
            name: name.to_string(),
        });
    }
    all.sort_by(|a, b| (a.kind as u8, &a.short).cmp(&(b.kind as u8, &b.short)));
    Ok(all)
}

pub(crate) fn is_no_repository(err: &anyhow::Error) -> bool {
    let git = err.downcast_ref::<git2::Error>();
    git.is_some_and(|err| err.code() == ErrorCode::NotFound)
}

/// Its full name, its short one and its last commit.
type DefaultBranch = (String, String, Oid);

/// The branches that can be the default one: those that the remotes say are theirs, and those with a
/// usual name. The one to take first where several are as near comes first.
pub(crate) fn all_default_branches(
    repo: &Repository,
) -> Result<Vec<DefaultBranch>, git2::Error> {
    Ok(default_branches(repo)?.0)
}

/// With the full names of those whose commit is away.
pub(crate) fn default_branches(
    repo: &Repository,
) -> Result<(Vec<DefaultBranch>, Vec<String>), git2::Error> {
    let remotes = repo.remotes()?;
    let mut remotes: Vec<_> = remotes.iter().flatten().flatten().collect();
    remotes.sort_by_key(|name| *name != "origin");
    let mut names = Vec::new();
    for remote in &remotes {
        let head = format!("refs/remotes/{remote}/HEAD");
        if let Ok(head) = repo.find_reference(&head)
            && let Ok(Some(target)) = head.symbolic_target()
        {
            names.push(target.to_string());
        }
    }
    for name in ["main", "master"] {
        let of = |remote| format!("refs/remotes/{remote}/{name}");
        names.extend(remotes.iter().map(of));
        names.push(format!("refs/heads/{name}"));
    }
    let mut found: Vec<DefaultBranch> = Vec::new();
    let mut away = Vec::new();
    for name in names {
        let Ok(branch) = repo.find_reference(&name) else {
            continue;
        };
        let short = branch.shorthand()?.to_string();
        if found.iter().all(|(_, known, _)| *known != short) {
            match last_commit(repo, &branch) {
                Ok(Some(tip)) => found.push((name, short, tip)),
                Ok(None) => {}
                Err(_) => away.push(name),
            }
        }
    }
    Ok((found, away))
}

/// None for a name of what is no commit, or of a branch that is gone. It is an error if the commit is away.
pub(crate) fn last_commit(
    repo: &Repository,
    branch: &git2::Reference,
) -> Result<Option<Oid>, git2::Error> {
    let branch = if_there(branch.resolve())?;
    let Some(target) = branch.and_then(|branch| branch.target()) else {
        return Ok(None);
    };
    // Where the object is away, `Reference::peel_to_commit` gives the error of a name that is not there.
    commit_behind(&repo.find_object(target, None)?)
}

/// That of a commit or of a tag. None for what is another thing. It is an error if the commit is away.
pub(crate) fn commit_behind(object: &Object) -> Result<Option<Oid>, git2::Error> {
    match object.peel_to_commit() {
        Ok(commit) => Ok(Some(commit.id())),
        Err(err)
            if [ErrorCode::Peel, ErrorCode::InvalidSpec].contains(&err.code()) =>
        {
            Ok(None)
        }
        Err(err) => Err(err),
    }
}

/// A branch of [`all_default_branches`] as its repository calls it.
pub(crate) fn name_of_default(full: &str) -> &str {
    let of_remote = full.strip_prefix("refs/remotes/");
    match of_remote.and_then(|name| name.split_once('/')) {
        Some((_, name)) => name,
        None => full.strip_prefix("refs/heads/").unwrap_or(full),
    }
}

/// The lines in the log of what fails. Each is there once, and not again while it fails in the same way.
#[derive(Default)]
pub(crate) struct Failing {
    before: HashSet<String>,
    now: HashSet<String>,
}

impl Failing {
    /// The next time begins. What does not fail in it is told again if it fails after that.
    pub(crate) fn begin(&mut self) {
        self.before = std::mem::take(&mut self.now);
    }

    pub(crate) fn says(&mut self, line: String) {
        if !self.before.contains(&line) && !self.now.contains(&line) {
            tracing::debug!("{line}");
        }
        self.now.insert(line);
    }
}

/// None for what is not there, as a branch or a path. An object that git does not find is an error: it
/// can be there the next time.
pub(crate) fn if_there<T>(
    found: Result<T, git2::Error>,
) -> Result<Option<T>, git2::Error> {
    match found {
        Ok(found) => Ok(Some(found)),
        Err(err)
            if [ErrorCode::NotFound, ErrorCode::UnbornBranch]
                .contains(&err.code())
                && err.class() != ErrorClass::Odb =>
        {
            Ok(None)
        }
        Err(err) => Err(err),
    }
}

/// What earlier looks found of files that are the same since.
#[derive(Default)]
pub(crate) struct Seen {
    /// The new and the deleted files that were compared for renames, and those that are one.
    unpaired: Vec<Side>,
    renamed: Vec<(PathBuf, PathBuf)>,
    /// The texts of the new files that can be deleted ones.
    texts: HashMap<PathBuf, (Stamp, Oid)>,
    /// By the path that a file has now, or had.
    counts: HashMap<PathBuf, (Sides, Count)>,
    on_disk: OnDisk,
    /// Whether the last look could not read something, so that the next can find more.
    pub(crate) has_failed: bool,
    pub(crate) failing: Failing,
    #[cfg(test)]
    counted: usize,
}

/// A file as the commit has it, or as it is on disk.
#[derive(Clone, PartialEq, Eq)]
enum Side {
    Old(PathBuf, Oid, FileMode),
    New(PathBuf, Option<Stamp>),
    /// New, and as the index has it.
    Kept(PathBuf, Oid, FileMode),
}

impl Side {
    fn path(&self) -> &PathBuf {
        match self {
            Self::Old(path, ..) | Self::New(path, _) | Self::Kept(path, ..) => path,
        }
    }
}

/// The old text, and the new one on disk or in the index.
type Sides = (Option<Oid>, Option<Stamp>, Option<Oid>);

/// A file that is written twice within this can keep its time.
const ROUNDED_TO: Duration = Duration::from_millis(20);

/// What tells of a file that it was written.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    kind: FileType,
    len: u64,
    modified: Option<SystemTime>,
    /// The time of its last change of any kind, and its mode.
    #[cfg(unix)]
    changed: (i64, i64, u32),
}

impl Stamp {
    fn read(path: &Path) -> Option<Self> {
        let file = path.symlink_metadata().ok()?;
        Some(Self {
            kind: file.file_type(),
            len: file.len(),
            modified: file.modified().ok(),
            #[cfg(unix)]
            changed: {
                use std::os::unix::fs::MetadataExt;
                (file.ctime(), file.ctime_nsec(), file.mode())
            },
        })
    }

    /// Whether its owner can run it. None where the disk does not tell.
    fn runs(&self) -> Option<bool> {
        #[cfg(unix)]
        return Some(self.changed.2 & 0o100 != 0);
        #[cfg(not(unix))]
        None
    }

    /// Whether the file can be another and have this stamp. The folder of a repository in this one
    /// says nothing of what is in it.
    fn can_mislead(&self) -> bool {
        let since = self.modified.and_then(|modified| modified.elapsed().ok());
        self.kind.is_dir() || since.is_none_or(|since| since < ROUNDED_TO)
    }
}

#[derive(Clone, Copy)]
struct Count {
    /// None where there are no lines to go by.
    id_of_lines: Option<Oid>,
    /// Whether it was within the bound on how many are counted.
    is_counted: bool,
    lines: Option<ChangedLines>,
    is_same_text: bool,
}

const NOT_COUNTED: Count = Count {
    id_of_lines: None,
    is_counted: true,
    lines: None,
    is_same_text: false,
};

/// What a commit is compared with.
#[derive(Clone, Copy)]
pub(crate) enum Now {
    /// What `git add -A` would make of the files on disk.
    Disk,
    Commit(Oid),
}

pub(crate) struct Changed {
    pub(crate) files: Vec<ReviewFile>,
    /// None for too many files, and if one cannot be read.
    pub(crate) content: Option<WorkContent>,
}

/// What `git add -A` would change of `commit`, or of nothing.
pub(crate) fn changed_files(
    files: &WorkspaceRepository,
    commit: Option<Oid>,
    seen: &mut Seen,
) -> Result<Vec<ReviewFile>> {
    Ok(compare(files, commit, Now::Disk, seen, None, false)?.files)
}

/// The files that are others in `now` than in `commit`, or than nothing. Without `ids` no text is read
/// for its id.
pub(crate) fn changed_work(
    files: &WorkspaceRepository,
    commit: Option<Oid>,
    now: Now,
    seen: &mut Seen,
    ids: Option<&mut Ids>,
) -> Result<Changed> {
    compare(files, commit, now, seen, ids, true)
}

fn compare(
    files: &WorkspaceRepository,
    commit: Option<Oid>,
    now: Now,
    seen: &mut Seen,
    mut ids: Option<&mut Ids>,
    has_content: bool,
) -> Result<Changed> {
    let repo = &files.repo;
    let tree_of = |commit: Oid| repo.find_commit(commit)?.tree();
    let tree = commit.map(tree_of).transpose()?;
    let (mut index, has_kept, to) = match now {
        Now::Disk => {
            let (index, has_kept) = index_of_the_disk(files, tree.as_ref())?;
            (index, has_kept, None)
        }
        Now::Commit(commit) => (Index::new()?, true, Some(tree_of(commit)?)),
    };
    let mut options = DiffOptions::new();
    options
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .show_untracked_content(true)
        .include_typechange(true)
        .context_lines(0)
        .max_size(LARGEST_COUNTED);
    let mut on_disk = None;
    let mut diff = None;
    if to.is_none() {
        let mut staged = repo.diff_tree_to_index(
            tree.as_ref(),
            Some(&index),
            Some(&mut options),
        )?;
        let of_disk =
            repo.diff_index_to_workdir(Some(&index), Some(&mut options))?;
        staged.merge(&of_disk)?;
        diff = Some(staged);
        on_disk = Some(of_disk);
    }
    // In another commit each file is as in an index that git takes for unchanged.
    let kept = has_kept
        .then(|| match &to {
            Some(to) => {
                repo.diff_tree_to_tree(tree.as_ref(), Some(to), Some(&mut options))
            }
            None => repo.diff_tree_to_index(
                tree.as_ref(),
                Some(&index),
                Some(&mut options),
            ),
        })
        .transpose()?;
    let is_kept = |path: &Path| to.is_some() || is_taken_as_unchanged(&index, path);

    let written: HashSet<PathBuf> = on_disk
        .iter()
        .flat_map(|diff| diff.deltas())
        .flat_map(|delta| {
            [delta.old_file().path(), delta.new_file().path()].map(own_path)
        })
        .flatten()
        .collect();
    // The id that git has for the text of a file that was not written since it was staged.
    let staged_id = |path: &Path| {
        let entry = index.get_path(path, 0)?;
        (!written.contains(path)).then_some(entry.id)
    };

    let counts = std::mem::take(&mut seen.counts);
    seen.has_failed = false;
    seen.failing.begin();
    let sides_of =
        |old: Option<Oid>, new: Option<&Path>, kept: Option<Oid>| -> Sides {
            let kept = kept.or_else(|| staged_id(new?));
            let new = new.filter(|_| kept.is_none());
            (
                old,
                new.and_then(|new| Stamp::read(&files.path_of(new))),
                kept,
            )
        };
    let count_of = |path: &Path, sides: Sides| {
        let (seen, count) = counts.get(path)?;
        (*seen == sides).then_some(*count)
    };

    let modes = Modes::from_index(files, &index)?;
    let of_diff = diff.iter().flat_map(|of| modes.changes_of(of, Place::Diff));
    let mut changes: Vec<_> = of_diff.collect();
    changes.retain(|change| !is_kept(change.path()));
    let of_kept = kept
        .iter()
        .flat_map(|diff| modes.changes_of(diff, Place::Kept));
    changes.extend(of_kept.filter(|change| is_kept(change.path())));
    // A worktree of this repository that is in it is no change of this one.
    changes.retain(|change| {
        !(change.is_repository
            && change.old.is_none()
            && to.is_none()
            && index.get_path(change.path(), 0).is_none()
            && is_worktree_of_it(files, change.path()))
    });
    changes.sort_by(|a, b| a.path().cmp(b.path()));
    join_those_of_one_path(&mut changes);
    let unpaired = unpaired(files, &changes);
    let is_seen = unpaired == seen.unpaired && {
        let old_files = unpaired.iter().filter_map(|side| match side {
            Side::Old(path, id, _) => Some((path, *id)),
            _ => None,
        });
        let ids: HashMap<_, _> = old_files.collect();
        seen.renamed.iter().all(|(old, new)| {
            let sides = sides_of(ids.get(old).copied(), Some(new), None);
            count_of(new, sides).is_some()
        })
    };
    let mut alike = [None, None];
    if is_seen {
        let renamed = seen.renamed.iter().cloned();
        pair(&mut changes, renamed.map(|pair| (pair, None)).collect());
    } else {
        let texts = std::mem::take(&mut seen.texts);
        let odb = repo.odb()?;
        let mut sizes = BTreeSet::new();
        for side in &unpaired {
            let (Side::Old(path, id, mode) | Side::Kept(path, id, mode)) = side
            else {
                continue;
            };
            if *mode == FileMode::Commit {
                continue;
            }
            // Too many are paired by their texts alone.
            match odb.read_header(*id) {
                Ok((size, _)) if matches!(side, Side::Old(..)) => {
                    sizes.insert(size as u64);
                }
                Ok(_) => {}
                Err(err) => {
                    seen.failing.says(format!("{}: {err}", path.display()));
                    seen.has_failed = true;
                }
            }
        }
        let has_all;
        (seen.texts, has_all) = texts_of_the_new(files, &unpaired, &sizes, texts);
        seen.has_failed |= !has_all;
        let same = same_texts(&unpaired, &seen.texts);
        let mut renamed: Vec<_> = same
            .into_iter()
            .map(|pair| (pair, Some(Place::SameText)))
            .collect();
        for is_kept in [true, false] {
            let paired: HashSet<_> = renamed
                .iter()
                .flat_map(|((old, new), _)| [old.clone(), new.clone()])
                .collect();
            let left: Vec<_> = unpaired
                .iter()
                .filter(|side| !paired.contains(side.path()))
                .collect();
            // One file that cannot be read is no reason to have no review.
            let news = match (&to, is_kept) {
                (Some(to), _) => News::Commit(to),
                (None, true) => News::Index(&index),
                (None, false) => News::Disk(&index),
            };
            let diff = diff_of_those_alike(repo, tree.as_ref(), news, &left)
                .unwrap_or_else(|err| {
                    seen.failing.says(format!("no renames: {err}"));
                    seen.has_failed = true;
                    None
                });
            let place = |at| Place::Alike { is_kept, at };
            let found = diff.iter().flat_map(|diff| modes.changes_of(diff, place));
            renamed.extend(found.filter_map(|change| {
                let old = change.old.filter(|_| change.kind == Kind::Renamed)?.0;
                let new = change.new?;
                // The diff has all that is in a folder with the name of a deleted file.
                let is_free = !paired.contains(&old) && !paired.contains(&new);
                is_free.then_some(((old, new), change.at))
            }));
            alike[usize::from(is_kept)] = diff;
        }
        seen.renamed = renamed.iter().map(|(pair, _)| pair.clone()).collect();
        seen.unpaired = unpaired;
        pair(&mut changes, renamed);
    }
    changes.sort_by(|a, b| a.path().cmp(b.path()));
    for change in &mut changes {
        change.staged = change.kept.or_else(|| staged_id(change.new.as_ref()?));
    }

    let mut on_disk_ids = std::mem::take(&mut seen.on_disk);
    let is_whole = has_content && changes.len() <= COUNTED_AT_MOST;
    let mut content = is_whole.then(|| Content::new(files, &mut on_disk_ids));
    let mut changed = Vec::new();
    for (n, change) in changes.iter().enumerate() {
        let old = change.old.as_ref().map(|(_, id)| *id);
        let sides = sides_of(old, change.new.as_deref(), change.kept);
        let is_counted = n < COUNTED_AT_MOST;
        let known = count_of(change.path(), sides)
            .filter(|count| count.is_counted || !is_counted);
        let mut has_failed = false;
        let count = match known {
            Some(count) => count,
            None => {
                #[cfg(test)]
                {
                    seen.counted += 1;
                }
                match change.at {
                    _ if !is_counted => Ok(Count {
                        id_of_lines: None,
                        is_counted,
                        lines: None,
                        is_same_text: matches!(change.at, Some(Place::SameText))
                            || is_on_disk(files, change),
                    }),
                    Some(Place::Diff(at)) => {
                        let diff = diff.as_ref().expect("it was found in it");
                        count_lines(files, diff, at, change)
                    }
                    Some(Place::Alike { is_kept, at }) => {
                        let alike = alike[usize::from(is_kept)]
                            .as_ref()
                            .expect("it was found in it");
                        count_lines(files, alike, at, change)
                    }
                    Some(Place::Kept(at)) => {
                        let kept = kept.as_ref().expect("it was found in it");
                        count_lines(files, kept, at, change)
                    }
                    Some(Place::SameText) => count_same_text(files, change),
                    None => count_texts(files, change),
                }
                .unwrap_or_else(|err| {
                    let path = change.path().display();
                    seen.failing.says(format!("{path}: {err}"));
                    has_failed = true;
                    NOT_COUNTED
                })
            }
        };
        seen.has_failed |= has_failed;
        // git moves its objects now and then, and the next look can find the same one.
        if !has_failed && !sides.1.is_some_and(|stamp| stamp.can_mislead()) {
            seen.counts
                .insert(change.path().to_path_buf(), (sides, count));
        }
        if let Some(diff) = change.file_diff(files, count) {
            if let Some(of) = &mut content
                && let Err(err) = of.add(change, &count)
            {
                let path = change.path().display();
                seen.failing.says(format!("{path}: {err}"));
                seen.has_failed = true;
                content = None;
            }
            // What is on disk is no part of another commit.
            let in_git = change
                .kept
                .filter(|_| to.is_some() || diff.path().symlink_metadata().is_err());
            let left_out = in_git.filter(|_| to.is_none());
            let lines = count.lines.filter(|_| is_counted);
            let texts = match &mut ids {
                Some(ids) if is_counted => ids.of(files, change, in_git),
                _ => Ok(None),
            };
            let texts = texts.unwrap_or_else(|err| {
                let path = change.path().display();
                seen.failing.says(format!("{path}: {err}"));
                seen.has_failed = true;
                None
            });
            changed.push(ReviewFile {
                diff,
                lines,
                is_repository: change.is_repository,
                left_out: left_out.map(|id| id.to_string()),
                texts,
            });
        }
    }
    changed.sort_by(|a, b| a.diff.path().cmp(b.diff.path()));
    let content = content.and_then(|mut content| {
        let head = match now {
            Now::Disk => if_there(repo.head()).map(|head| head?.target()),
            Now::Commit(commit) => Ok(Some(commit)),
        };
        let on_disk = on_disk.as_ref().map(|on_disk| (&index, on_disk));
        let state = head.map_err(anyhow::Error::from);
        let state = state.and_then(|head| content.state(head, on_disk));
        let state = state.unwrap_or_else(|err| {
            seen.failing.says(err.to_string());
            seen.has_failed = true;
            None
        });
        Some(content.done(state?))
    });
    seen.on_disk = on_disk_ids;
    if seen.has_failed {
        seen.unpaired.clear();
        seen.renamed.clear();
    }
    if to.is_none() {
        // The next one with the same `files` finds it as git has it.
        index.read(true)?;
    }
    Ok(Changed {
        files: changed,
        content,
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Added,
    Deleted,
    Modified,
    Renamed,
}

/// That of a repository in this one ends in a slash for git.
fn own_path(path: Option<&Path>) -> Option<PathBuf> {
    Some(path?.components().collect())
}

/// The modes of the files that a diff has.
struct Modes<'a> {
    files: &'a WorkspaceRepository,
    index: &'a Index,
    /// Whether the disk has modes, and links.
    are_on_disk: bool,
    has_links: bool,
}

impl<'a> Modes<'a> {
    fn from_index(files: &'a WorkspaceRepository, index: &'a Index) -> Result<Self> {
        let config = files.repo.config()?;
        let is_set = |name| config.get_bool(name).unwrap_or(true);
        Ok(Self {
            files,
            index,
            are_on_disk: is_set("core.fileMode"),
            has_links: is_set("core.symlinks"),
        })
    }

    fn changes_of(
        &self,
        diff: &Diff,
        place: impl Fn(usize) -> Place,
    ) -> Vec<Change> {
        diff.deltas()
            .enumerate()
            .filter_map(|(at, delta)| Change::from_delta(place(at), &delta, self))
            .collect()
    }

    /// That of the new side. Where the disk has no modes, libgit2 takes the kind of file from the
    /// disk and the rest from the index, which gives a mode that is none of git's where the two are
    /// of another kind. `DiffFile::mode` panics at that.
    fn of_new(&self, file: &DiffFile, is_of_index: bool) -> FileMode {
        if self.are_on_disk || is_of_index {
            return file.mode();
        }
        let Some(path) = file.path() else {
            return FileMode::Unreadable;
        };
        let Ok(on_disk) = self.files.path_of(path).symlink_metadata() else {
            return FileMode::Unreadable;
        };
        if on_disk.is_dir() {
            return FileMode::Commit;
        }
        if on_disk.is_symlink() {
            return FileMode::Link;
        }
        let staged = self.index.get_path(path, 0).map(|entry| entry.mode);
        let is_staged_as = |mode| staged == Some(u32::from(mode));
        if is_staged_as(FileMode::BlobExecutable) {
            FileMode::BlobExecutable
        } else if !self.has_links && is_staged_as(FileMode::Link) {
            FileMode::Link
        } else {
            FileMode::Blob
        }
    }
}

/// Where the lines of a change are found.
#[derive(Clone, Copy)]
enum Place {
    /// In the diff of all files, by its place there.
    Diff(usize),
    /// In one of those of the new and the deleted files with texts alike.
    Alike { is_kept: bool, at: usize },
    /// In that of the index, for what git takes for unchanged since.
    Kept(usize),
    /// Nowhere, as the new file has the text of the old one.
    SameText,
}

/// A file that is another, by the paths that git has for it.
struct Change {
    /// None if the two files have to be read.
    at: Option<Place>,
    kind: Kind,
    old: Option<(PathBuf, Oid)>,
    new: Option<PathBuf>,
    /// Whether it is a repository in this one, or was if it is gone.
    is_repository: bool,
    /// The new text where that is the index's and not the one on disk.
    kept: Option<Oid>,
    /// The new text as git has it, if the file on disk was not written since. What is on disk can be
    /// another text, by a filter or by other line ends.
    staged: Option<Oid>,
    modes: (FileMode, FileMode),
}

impl Change {
    fn from_delta(at: Place, delta: &DiffDelta, modes: &Modes) -> Option<Self> {
        let kind = match delta.status() {
            Delta::Added | Delta::Untracked => Kind::Added,
            Delta::Deleted => Kind::Deleted,
            Delta::Modified | Delta::Typechange => Kind::Modified,
            Delta::Renamed => Kind::Renamed,
            _ => return None,
        };
        let (old, new) = (delta.old_file(), delta.new_file());
        let path = |file: &DiffFile| own_path(file.path());
        let is_of_index =
            matches!(at, Place::Kept(_) | Place::Alike { is_kept: true, .. });
        let new_mode = match kind {
            Kind::Deleted => FileMode::Unreadable,
            _ => modes.of_new(&new, is_of_index),
        };
        let (last, last_mode) = match kind {
            Kind::Deleted => (&old, old.mode()),
            _ => (&new, new_mode),
        };
        let is_repository = last_mode == FileMode::Commit
            || last.path_bytes().is_some_and(|path| path.ends_with(b"/"));
        Some(Self {
            at: Some(at),
            kind,
            old: match kind {
                Kind::Added => None,
                _ => Some((path(&old)?, old.id())),
            },
            new: match kind {
                Kind::Deleted => None,
                _ => Some(path(&new)?),
            },
            is_repository,
            kept: (matches!(at, Place::Kept(_)) && kind != Kind::Deleted)
                .then(|| new.id()),
            staged: None,
            modes: (old.mode(), new_mode),
        })
    }

    /// The path that the file has now, or had.
    fn path(&self) -> &Path {
        let old = self.old.as_ref().map(|(path, _)| path);
        self.new.as_ref().or(old).expect("it has one of the two")
    }

    fn file_diff(
        &self,
        files: &WorkspaceRepository,
        count: Count,
    ) -> Option<FileDiff> {
        let path = files.path_of(self.path());
        match self.kind {
            Kind::Added => Some(FileDiff::Added(path)),
            Kind::Deleted => Some(FileDiff::Deleted(path)),
            // It can be staged and then taken back on disk.
            Kind::Modified if self.modes.0 == self.modes.1 && count.is_same_text => {
                None
            }
            Kind::Modified => Some(FileDiff::Modified(path)),
            Kind::Renamed => Some(FileDiff::Renamed {
                old: files.path_of(&self.old.as_ref()?.0),
                new: path,
                edited: !count.is_same_text,
            }),
        }
    }
}

fn count_lines(
    files: &WorkspaceRepository,
    diff: &Diff,
    at: usize,
    change: &Change,
) -> Result<Count> {
    if diff.get_delta(at).map(|delta| delta.status()) == Some(Delta::Typechange) {
        return count_texts(files, change);
    }
    let (old, new) = change.modes;
    let was_repository = change.old.is_some() && old == FileMode::Commit;
    let is_repository = change.kind == Kind::Renamed || new == FileMode::Commit;
    if change.kept.is_none() && was_repository && is_repository {
        // git has the commit alone, whatever else is changed in there.
        let commit = commit_of(&files.path_of(change.path()))?;
        let old = change.old.as_ref().map(|(_, id)| *id);
        let is_same = commit == old;
        let changed = usize::from(!is_same);
        return Ok(Count {
            id_of_lines: None,
            is_counted: true,
            lines: Some(ChangedLines {
                added: changed,
                removed: changed,
            }),
            is_same_text: is_same,
        });
    }
    let lines = match lines_on_disk(files, change)? {
        Some(lines) => lines,
        None => {
            #[cfg(test)]
            tests::assert_none_is_mapped(files, change);
            let patch = Patch::from_diff(diff, at)?;
            // Known once the patch is made.
            let is_binary = diff
                .get_delta(at)
                .is_some_and(|delta| delta.flags().is_binary());
            match patch {
                Some(patch) if !is_binary => Some(lines_from_patch(&patch)?),
                None if !is_binary => Some((0, 0, None)),
                _ => None,
            }
        }
    };
    let Some((added, removed, id_of_lines)) = lines else {
        return Ok(Count {
            id_of_lines: None,
            is_counted: true,
            lines: None,
            is_same_text: is_on_disk(files, change),
        });
    };
    // A repository in this one is a folder.
    let is_folder = change.kind == Kind::Added
        && change.kept.is_none()
        && files.path_of(change.path()).symlink_metadata()?.is_dir();
    Ok(Count {
        id_of_lines,
        is_counted: true,
        lines: (!is_folder).then_some(ChangedLines { added, removed }),
        is_same_text: added + removed == 0,
    })
}

/// How many lines `patch` adds and takes, and what they are known by.
type Lines = (usize, usize, Option<Oid>);

fn lines_from_patch(patch: &Patch) -> Result<Lines, git2::Error> {
    let (_, added, removed) = patch.line_stats()?;
    Ok((added, removed, Some(id_from_patch(patch)?)))
}

/// Compares a file on disk, which libgit2 would map into memory, and where another program cuts such
/// a file short the process ends by a signal. If it was not written since it was staged, git's own text
/// is taken. None if libgit2 has none to map: one that is no file, or that it converts. As in a patch
/// there are no lines in a binary file.
fn lines_on_disk(
    files: &WorkspaceRepository,
    change: &Change,
) -> Result<Option<Option<Lines>>> {
    let (Some(new), None) = (&change.new, change.kept) else {
        return Ok(None);
    };
    let on_disk = files.path_of(new);
    let kind = on_disk.symlink_metadata()?;
    let is_repository = change.modes.1 == FileMode::Commit;
    let is_as_on_disk = change.staged.is_none();
    // git has no lines of one that is not staged.
    if is_as_on_disk && kind.is_dir() && change.is_repository && !is_repository {
        return Ok(Some(None));
    }
    if is_repository
        || is_as_on_disk && kind.is_file() && is_converted(&files.repo, new)?
    {
        return Ok(None);
    }
    let old = change.old.as_ref().map(|(_, id)| *id);
    let size = match old {
        Some(old) => files.repo.odb()?.read_header(old)?.0,
        None => 0,
    };
    let old_path = change.old.as_ref().map(|(path, _)| path.as_path());
    let [of_old, of_new] = [old_path, Some(new.as_path())].map(|path| match path {
        Some(path) => kind_of_text(&files.repo, path),
        None => Ok(TextKind::ByContent),
    });
    let kinds = [of_old?, of_new?];
    if size as i64 > LARGEST_COUNTED || kinds.contains(&TextKind::Binary) {
        return Ok(Some(None));
    }
    let new = if let Some(id) = change.staged {
        if files.repo.odb()?.read_header(id)?.0 as i64 > LARGEST_COUNTED {
            return Ok(Some(None));
        }
        files.repo.find_blob(id)?.content().to_vec()
    } else if kind.is_symlink() {
        fs::read_link(&on_disk)?
            .into_os_string()
            .into_encoded_bytes()
    } else {
        anyhow::ensure!(kind.is_file(), "{} is no file", on_disk.display());
        match read_to_count(&on_disk)? {
            Some(new) => new,
            None => return Ok(Some(None)),
        }
    };
    let blob = old.map(|old| files.repo.find_blob(old)).transpose()?;
    let old = blob.as_ref().map_or(&[][..], |blob| blob.content());
    let is_binary = [(kinds[0], old), (kinds[1], &new[..])]
        .iter()
        .any(|(kind, text)| *kind == TextKind::ByContent && is_binary(text));
    if is_binary {
        return Ok(Some(None));
    }
    let mut options = DiffOptions::new();
    options.context_lines(0).force_text(true);
    let patch = Patch::from_buffers(old, None, &new, None, Some(&mut options))?;
    Ok(Some(Some(lines_from_patch(&patch)?)))
}

/// None if there is more than is counted, whatever the size was before.
fn read_to_count(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let mut text = Vec::new();
    let at_most = LARGEST_COUNTED as u64;
    fs::File::open(path)?
        .take(at_most + 1)
        .read_to_end(&mut text)?;
    Ok((text.len() as u64 <= at_most).then_some(text))
}

/// Whether libgit2 converts the text of the file at `path`, which it reads into memory for that.
fn is_converted(repo: &Repository, path: &Path) -> Result<bool> {
    let of = |name| repo.get_attr_bytes(path, name, AttrCheckFlags::empty());
    if AttrValue::from_bytes(of("ident")?) == AttrValue::True {
        return Ok(true);
    }
    // None where it says nothing.
    let line_ends = |value| match AttrValue::from_bytes(value) {
        AttrValue::True => Some(true),
        AttrValue::False => Some(false),
        AttrValue::String("input" | "auto") => Some(true),
        _ => None,
    };
    let has_line_ends = line_ends(of("text")?).or(line_ends(of("crlf")?));
    if let Some(has_line_ends) = has_line_ends {
        return Ok(has_line_ends);
    }
    if let AttrValue::String("lf" | "crlf") = AttrValue::from_bytes(of("eol")?) {
        return Ok(true);
    }
    let config = repo.config()?;
    let value = config.get_string("core.autocrlf").unwrap_or_default();
    Ok(value.eq_ignore_ascii_case("input")
        || config.get_bool("core.autocrlf").unwrap_or(false))
}

#[derive(Clone, Copy, PartialEq)]
enum TextKind {
    Text,
    Binary,
    ByContent,
}

/// What the attributes make of the file at `path` in a diff.
fn kind_of_text(repo: &Repository, path: &Path) -> Result<TextKind> {
    let value = repo.get_attr_bytes(path, "diff", AttrCheckFlags::empty())?;
    Ok(match AttrValue::from_bytes(value) {
        AttrValue::True => TextKind::Text,
        AttrValue::False => TextKind::Binary,
        AttrValue::String(driver) => {
            let name = format!("diff.{driver}.binary");
            match repo.config()?.get_bool(&name) {
                Ok(true) => TextKind::Binary,
                Ok(false) => TextKind::Text,
                Err(_) => TextKind::ByContent,
            }
        }
        _ => TextKind::ByContent,
    })
}

/// None are changed, but it tells of a file that has no lines to count.
fn count_same_text(files: &WorkspaceRepository, change: &Change) -> Result<Count> {
    let old = change.old.as_ref().context("It is renamed")?.1;
    let (size, _) = files.repo.odb()?.read_header(old)?;
    let has_lines = size as i64 <= LARGEST_COUNTED
        && !is_binary(files.repo.find_blob(old)?.content());
    let no_lines = Oid::hash_object(ObjectType::Blob, &[])?;
    Ok(Count {
        id_of_lines: has_lines.then_some(no_lines),
        is_counted: true,
        lines: has_lines.then_some(ChangedLines {
            added: 0,
            removed: 0,
        }),
        is_same_text: true,
    })
}

/// As git has it.
fn is_binary(text: &[u8]) -> bool {
    text.iter().take(8000).any(|byte| *byte == 0)
}

/// Makes one change of a deleted file and a repository in its place, or of the other way round. They
/// have two names for libgit2, as that of a repository ends in a slash.
fn join_those_of_one_path(changes: &mut Vec<Change>) {
    changes.dedup_by(|second, first| {
        let kinds = (first.kind, second.kind);
        let is_joined = first.path() == second.path()
            && matches!(
                kinds,
                (Kind::Deleted, Kind::Added) | (Kind::Added, Kind::Deleted)
            );
        if is_joined {
            if second.kind == Kind::Deleted {
                std::mem::swap(first, second);
            }
            *first = Change {
                at: None,
                kind: Kind::Modified,
                old: first.old.take(),
                new: second.new.take(),
                is_repository: second.is_repository,
                kept: second.kept,
                staged: None,
                modes: (first.modes.0, second.modes.1),
            };
        }
        is_joined
    });
}

/// Counts the lines of a file that libgit2 has no patch of: one that has become a link, or was one.
fn count_texts(files: &WorkspaceRepository, change: &Change) -> Result<Count> {
    let is_large = |size: u64| size > LARGEST_COUNTED as u64;
    let old = match &change.old {
        None => Vec::new(),
        Some((_, id)) => match files.repo.odb()?.read_header(*id)? {
            (size, ObjectType::Blob) if !is_large(size as u64) => {
                files.repo.find_blob(*id)?.content().to_vec()
            }
            _ => return Ok(NOT_COUNTED),
        },
    };
    let new = match &change.new {
        None => Vec::new(),
        Some(_) if let Some(id) = change.staged => {
            files.repo.find_blob(id)?.content().to_vec()
        }
        Some(new) => {
            let new = files.path_of(new);
            let on_disk = new.symlink_metadata()?;
            if on_disk.is_symlink() {
                fs::read_link(&new)?.into_os_string().into_encoded_bytes()
            } else if on_disk.is_file()
                && let Some(new) = read_to_count(&new)?
            {
                new
            } else {
                return Ok(NOT_COUNTED);
            }
        }
    };
    if is_binary(&old) || is_binary(&new) {
        return Ok(NOT_COUNTED);
    }
    let patch = Patch::from_buffers(&old, None, &new, None, None)?;
    let (added, removed, id_of_lines) = lines_from_patch(&patch)?;
    Ok(Count {
        id_of_lines,
        is_counted: true,
        lines: Some(ChangedLines { added, removed }),
        is_same_text: old == new,
    })
}

/// Whether the file on disk has the bytes that the old one had.
fn is_on_disk(files: &WorkspaceRepository, change: &Change) -> bool {
    let (Some((_, id)), Some(path), None) = (&change.old, &change.new, change.kept)
    else {
        return false;
    };
    let (id, path) = (*id, files.path_of(path));
    let size = files.repo.odb().and_then(|odb| odb.read_header(id));
    let (Ok((size, _)), Ok(file)) = (size, fs::metadata(&path)) else {
        return false;
    };
    file.len() == size as u64
        && files.repo.find_blob(id).is_ok_and(|blob| {
            fs::read(&path).is_ok_and(|text| text == blob.content())
        })
}

/// A file that was renamed, by the paths it had and has, and where its lines are found.
type Renamed = ((PathBuf, PathBuf), Option<Place>);

/// Makes one entry of the deleted and the new file of each pair in `renamed`.
fn pair(changes: &mut Vec<Change>, renamed: Vec<Renamed>) {
    let news: HashSet<PathBuf> =
        renamed.iter().map(|((_, new), _)| new.clone()).collect();
    let mut added: HashMap<PathBuf, _> = changes
        .iter()
        .filter(|change| change.kind == Kind::Added)
        .filter_map(|of| Some((of.new.clone()?, (of.kept, of.modes.1))))
        .collect();
    let mut new_of: HashMap<PathBuf, _> = renamed
        .into_iter()
        .map(|((old, new), at)| (old, (new, at)))
        .collect();
    changes.retain(|change| {
        change.kind != Kind::Added || !news.contains(change.path())
    });
    for change in changes {
        if change.kind == Kind::Deleted
            && let Some((new, at)) = new_of.remove(change.path())
        {
            change.kind = Kind::Renamed;
            if let Some((kept, mode)) = added.remove(&new) {
                change.kept = kept;
                change.modes.1 = mode;
            }
            change.new = Some(new);
            change.at = at;
        }
    }
}

/// The new and the deleted files, or none if there are not both.
fn unpaired(files: &WorkspaceRepository, changes: &[Change]) -> Vec<Side> {
    let has = |kind| changes.iter().any(|change| change.kind == kind);
    if !has(Kind::Added) || !has(Kind::Deleted) {
        return Vec::new();
    }
    changes
        .iter()
        .filter_map(|change| {
            let path = change.path().to_path_buf();
            match (change.kind, &change.old, change.kept) {
                (Kind::Deleted, Some((_, id)), _) => {
                    Some(Side::Old(path, *id, change.modes.0))
                }
                (Kind::Added, _, Some(id)) => {
                    Some(Side::Kept(path, id, change.modes.1))
                }
                (Kind::Added, ..) => {
                    let stamp = Stamp::read(&files.path_of(&path));
                    Some(Side::New(path, stamp))
                }
                _ => None,
            }
        })
        .collect()
}

/// The text of each new file that can be one of the deleted ones by its size. Those that nobody
/// ignored can be many, and are not to be read. Gives too whether all could be read.
fn texts_of_the_new(
    files: &WorkspaceRepository,
    unpaired: &[Side],
    sizes: &BTreeSet<u64>,
    mut seen: HashMap<PathBuf, (Stamp, Oid)>,
) -> (HashMap<PathBuf, (Stamp, Oid)>, bool) {
    let config = files.repo.config();
    // On Windows by default. The text in git is shorter by a byte for each line.
    let has_crlf = config
        .and_then(|config| config.get_string("core.autocrlf"))
        .is_ok_and(|value| value == "input" || value == "true");
    let read = |path: &Path, stamp: Stamp| -> Result<Option<Oid>> {
        let on_disk = files.path_of(path);
        let id_from = |text: &[u8]| Oid::hash_object(ObjectType::Blob, text);
        if stamp.kind.is_symlink() {
            let to = fs::read_link(on_disk)?.into_os_string();
            return Ok(Some(id_from(to.as_encoded_bytes())?));
        }
        if !stamp.kind.is_file() {
            return Ok(None);
        }
        let can_be_shorter = has_crlf
            && stamp.len <= LARGEST_COUNTED as u64
            && sizes.range(stamp.len / 2..stamp.len).next().is_some();
        if can_be_shorter {
            let text = fs::read(&on_disk)?;
            if !is_binary(&text) {
                return Ok(Some(id_from(&without_cr(&text))?));
            }
        }
        if !sizes.contains(&stamp.len) {
            return Ok(None);
        }
        Ok(Some(Oid::hash_file(ObjectType::Blob, on_disk)?))
    };
    let mut has_all = true;
    let texts = unpaired
        .iter()
        .filter_map(|side| {
            let Side::New(path, Some(stamp)) = side else {
                return None;
            };
            let known = seen.remove(path).filter(|(seen, _)| seen == stamp);
            let id = match known {
                Some((_, id)) if !stamp.can_mislead() => id,
                _ => read(path, *stamp).unwrap_or_else(|_| {
                    has_all = false;
                    None
                })?,
            };
            Some((path.clone(), (*stamp, id)))
        })
        .collect();
    (texts, has_all)
}

/// `text` with the line ends that git keeps.
fn without_cr(text: &[u8]) -> Vec<u8> {
    let next = text.iter().skip(1).map(Some).chain([None]);
    text.iter()
        .zip(next)
        .filter(|both| *both != (&b'\r', Some(&b'\n')))
        .map(|(byte, _)| *byte)
        .collect()
}

/// Pairs each new file with a deleted one that has its text, and its name if there is one. There can
/// be thousands.
fn same_texts(
    unpaired: &[Side],
    texts: &HashMap<PathBuf, (Stamp, Oid)>,
) -> Vec<(PathBuf, PathBuf)> {
    // The last to be taken first.
    let mut by_text: HashMap<(bool, Oid), Vec<&Path>> = HashMap::new();
    let mut by_name: HashMap<_, Vec<&Path>> = HashMap::new();
    for side in unpaired.iter().rev() {
        let Side::Old(path, id, mode) = side else {
            continue;
        };
        if *mode == FileMode::Commit {
            continue;
        }
        let text = (*mode == FileMode::Link, *id);
        by_text.entry(text).or_default().push(path);
        by_name
            .entry((text, path.file_name()))
            .or_default()
            .push(path);
    }
    let mut taken: HashSet<&Path> = HashSet::new();
    let mut pairs = Vec::new();
    for side in unpaired {
        let text = match side {
            Side::Old(..) => None,
            Side::New(new, _) => texts
                .get(new)
                .map(|(stamp, id)| (new, (stamp.kind.is_symlink(), *id))),
            Side::Kept(new, id, mode) => Some((new, (*mode == FileMode::Link, *id))),
        };
        if let Some((new, text)) = text {
            let old = by_name
                .get_mut(&(text, new.file_name()))
                .and_then(|olds| first_free(olds, &mut taken))
                .or_else(|| first_free(by_text.get_mut(&text)?, &mut taken));
            pairs.extend(old.map(|old| (old.to_path_buf(), new.clone())));
        }
    }
    pairs
}

/// The last of `olds` that is not in `taken`, where it is from now on.
fn first_free<'a>(
    olds: &mut Vec<&'a Path>,
    taken: &mut HashSet<&'a Path>,
) -> Option<&'a Path> {
    std::iter::from_fn(|| olds.pop()).find(|old| taken.insert(old))
}

/// Where the new files are.
enum News<'a> {
    Commit(&'a Tree<'a>),
    /// Those that git takes for unchanged since.
    Index(&'a Index),
    Disk(&'a Index),
}

/// The diff of the deleted files and the new ones of a kind, with those that are alike as renamed.
/// None if there are too many to compare each with each.
fn diff_of_those_alike<'a>(
    repo: &'a Repository,
    tree: Option<&Tree>,
    news: News,
    sides: &[&Side],
) -> Result<Option<Diff<'a>>, git2::Error> {
    let is_kept = !matches!(news, News::Disk(_));
    let mut options = DiffOptions::new();
    options
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .show_untracked_content(true)
        .context_lines(0)
        .max_size(LARGEST_COUNTED)
        .disable_pathspec_match(true);
    let (mut old, mut new) = (0, 0);
    for side in sides {
        match side {
            Side::Old(..) => old += 1,
            Side::New(..) if !is_kept => new += 1,
            Side::Kept(..) if is_kept => new += 1,
            _ => continue,
        }
        options.pathspec(side.path());
    }
    if old * new == 0 || old * new > COMPARED_AT_MOST {
        return Ok(None);
    }
    let mut diff = match news {
        News::Commit(to) => {
            repo.diff_tree_to_tree(tree, Some(to), Some(&mut options))?
        }
        News::Index(index) | News::Disk(index) => {
            repo.diff_tree_to_index(tree, Some(index), Some(&mut options))?
        }
    };
    if let News::Disk(index) = news {
        let on_disk = repo.diff_index_to_workdir(Some(index), Some(&mut options))?;
        diff.merge(&on_disk)?;
    }
    let mut options = DiffFindOptions::new();
    options
        .renames(true)
        .for_untracked(true)
        .rename_limit(i32::MAX as usize);
    diff.find_similar(Some(&mut options))?;
    Ok(Some(diff))
}

/// The index with the files that `git add` would put back, in memory alone: those of `tree` that are
/// staged as deleted and not ignored, and those in a conflict, if they are on disk. And whether it
/// has other files than `tree` that git takes for unchanged since.
fn index_of_the_disk(
    files: &WorkspaceRepository,
    tree: Option<&Tree>,
) -> Result<(Index, bool)> {
    let repo = &files.repo;
    let mut index = files.index()?;
    // libgit2 has no new file of this mark in any diff. The other one says the same.
    let assumed: Vec<_> = index
        .iter()
        .filter(|entry| entry.flags & IndexEntryFlag::VALID.bits() != 0)
        .collect();
    for mut entry in assumed {
        entry.flags &= !IndexEntryFlag::VALID.bits();
        entry.flags_extended |= IndexEntryExtendedFlag::SKIP_WORKTREE.bits();
        index.add(&entry)?;
    }
    let is_on_disk = |path: &Path| {
        let path = repo.workdir().map(|folder| folder.join(path));
        path.and_then(|path| path.symlink_metadata().ok())
            .is_some_and(|file| !file.is_dir())
    };
    if index.has_conflicts() {
        let conflicts: Vec<_> = index.conflicts()?.collect::<Result<_, _>>()?;
        for conflict in conflicts {
            let of = [conflict.our, conflict.their, conflict.ancestor];
            if let Some(entry) = of.into_iter().flatten().next()
                && let Ok(path) = String::from_utf8(entry.path)
            {
                let path = PathBuf::from(path);
                index.conflict_remove(&path)?;
                if is_on_disk(&path) {
                    let (id, mode) = tree
                        .and_then(|tree| tree.get_path(&path).ok())
                        .map_or((entry.id, entry.mode as i32), |entry| {
                            (entry.id(), entry.filemode())
                        });
                    index.add(&index_entry(&path, id, mode))?;
                }
            }
        }
    }
    let staged = repo.diff_tree_to_index(tree, Some(&index), None)?;
    let has_kept = staged.deltas().any(|delta| {
        let path = delta.new_file().path();
        path.is_some_and(|path| is_taken_as_unchanged(&index, path))
    });
    for delta in staged.deltas() {
        let file = delta.old_file();
        if delta.status() == Delta::Deleted
            && let Some(path) = file.path()
            && is_on_disk(path)
            && !repo.is_path_ignored(path).unwrap_or(false)
        {
            let mode = u32::from(file.mode()) as i32;
            index.add(&index_entry(path, file.id(), mode))?;
        }
    }
    Ok((index, has_kept))
}

/// The review of a workspace by what it stands on, once all of that is found out.
#[cfg(test)]
pub(crate) fn settled(workspace: &Path) -> Review {
    let mut work = Work::default();
    let automatic = ReviewBase::Automatic;
    let first = review(workspace, &automatic, &mut work).unwrap();
    let has_changed = work.settle(&|| false).unwrap().unwrap();
    let last = review(workspace, &automatic, &mut work).unwrap();
    assert!(has_changed || first == last, "{first:?} {last:?}");
    last
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{BTreeMap, BTreeSet, HashMap},
        fs,
        path::{Path, PathBuf},
        process::{Command, Output, Stdio},
        sync::{
            Arc,
            atomic::Ordering,
            mpsc::{self, TryRecvError},
        },
        thread,
        time::{Duration, Instant},
    };

    use git2::Oid;
    use lapce_core::process::Start as _;
    use lapce_rpc::{
        core::{CoreNotification, CoreRpc, CoreRpcHandler},
        source_control::{
            FileDiff, FileDiffKind, HEAD, Review, ReviewBase, ReviewError,
            ReviewFile, ReviewText, WorkContent, WorkName, text_id,
        },
    };

    use super::{
        COMPARED_AT_MOST, COUNTED_AT_MOST, Change, LARGEST_COUNTED, Now, Reviews,
        Seen, Work, WorkspaceRepository, changed_work, content::LARGEST_HASHED,
        if_there, is_converted, references, review, review_texts,
    };
    use crate::{
        all_work::{Looker, Settled, tests::lines_in_the_log},
        dispatch::{git_without_upkeep, leave_out_settings_of_the_user},
        piece_of_work::tests::{assert_is_as_before, contents},
    };

    struct Repo {
        folder: tempfile::TempDir,
        /// What the looks before have found, as in a proxy that runs.
        work: Work,
    }

    /// A changed file as git tells of it: its letter, the path it had if that is another, and its
    /// lines if they can be counted.
    type Told = (char, Option<String>, Option<(usize, usize)>);

    impl Repo {
        fn new() -> Self {
            leave_out_settings_of_the_user();
            let repo = Self {
                folder: tempfile::tempdir().unwrap(),
                work: Work::default(),
            };
            repo.git(&["init", "-q", "-b", "main"]);
            repo.git(&["config", "core.autocrlf", "false"]);
            repo
        }

        /// One with a commit that has these files, each with 40 lines of its own.
        fn with(files: &[&str]) -> Self {
            let repo = Self::new();
            for name in files {
                repo.write(name, lines(name));
            }
            repo.commit("first");
            repo
        }

        fn run(&self, args: &[&str], index: Option<&Path>) -> Output {
            self.command(args, index).start_for_output().unwrap()
        }

        fn command(&self, args: &[&str], index: Option<&Path>) -> Command {
            let mut command = git_without_upkeep();
            command
                .args(args)
                .current_dir(self.folder.path())
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", self.folder.path().join(".git/none"));
            for who in ["AUTHOR", "COMMITTER"] {
                command
                    .env(format!("GIT_{who}_NAME"), "Fixture")
                    .env(format!("GIT_{who}_EMAIL"), "fixture@example.invalid");
            }
            if let Some(index) = index {
                command.env("GIT_INDEX_FILE", index);
            }
            command
        }

        #[track_caller]
        fn git(&self, args: &[&str]) -> String {
            let output = self.run(args, None);
            assert!(output.status.success(), "git {args:?}: {output:?}");
            String::from_utf8(output.stdout).unwrap().trim().to_string()
        }

        fn write(&self, name: &str, text: impl AsRef<[u8]>) {
            let path = self.folder.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn remove(&self, name: &str) {
            fs::remove_file(self.folder.path().join(name)).unwrap();
        }

        fn rename(&self, old: &str, new: &str) {
            let folder = self.folder.path();
            fs::rename(folder.join(old), folder.join(new)).unwrap();
        }

        /// By what the work against `commit` is known, which is the same before and after a commit.
        #[track_caller]
        fn known_by(&mut self, commit: &str, what: &str) -> String {
            let (_, all) = self.second_opinion(commit);
            let before = self.content(commit, &all);
            let head = self.commit("all");
            let after = self.content(commit, &head);
            let all = [before, after].concat();
            assert!(
                all.iter().all(|of| of.lines == all[0].lines),
                "{what}: {all:?}"
            );
            assert_eq!(all[2].state, all[3].state, "{what}");
            all[0].lines.clone()
        }

        fn commit(&self, message: &str) -> String {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "--allow-empty", "-m", message]);
            self.git(&["rev-parse", "HEAD"])
        }

        fn review(&mut self, base: &ReviewBase) -> Result<Review, ReviewError> {
            let first = review(self.folder.path(), base, &mut self.work);
            match *base == ReviewBase::Automatic
                && self.work.settle(&|| false).unwrap().unwrap()
            {
                true => review(self.folder.path(), base, &mut self.work),
                false => first,
            }
        }

        #[track_caller]
        fn against(&mut self, base: &str) -> Review {
            self.review(&ReviewBase::Named(base.into())).unwrap()
        }

        /// A copy of the index after `git add -A`.
        fn index_of_all(&self) -> PathBuf {
            let git = self.folder.path().join(".git");
            let index = git.join("index-of-the-test");
            if let Ok(of_git) = fs::metadata(git.join("index")) {
                fs::copy(git.join("index"), &index).unwrap();
                // git looks again at a file that was written in the second of its index, and a copy
                // has a later one.
                let copy = fs::File::options().write(true).open(&index).unwrap();
                copy.set_modified(of_git.modified().unwrap()).unwrap();
            }
            let git = |args: &[&str]| {
                let output = self.run(args, Some(&index));
                assert!(output.status.success(), "git {args:?}: {output:?}");
                String::from_utf8(output.stdout).unwrap()
            };
            git(&[
                "-c",
                "advice.addEmbeddedRepo=false",
                "add",
                "-A",
                "--sparse",
            ]);
            index
        }

        /// What the lines against `commit` are for git, and a commit that has all of it.
        fn second_opinion(&self, commit: &str) -> (String, String) {
            let index = self.index_of_all();
            let git = |args: &[&str]| {
                let output = self.run(args, Some(&index));
                assert!(output.status.success(), "git {args:?}: {output:?}");
                output.stdout
            };
            let diff = |what: &str| {
                git(&[
                    "-c",
                    "diff.indentHeuristic=false",
                    "diff",
                    "--cached",
                    "-M",
                    "-l0",
                    "--no-abbrev",
                    what,
                    commit,
                ])
            };
            // How much is alike says something of the lines that are not changed, and the ids of all.
            // For a binary file git takes the ids of the line that is left out here.
            let mut patch = Vec::new();
            for line in diff("-U0").split_inclusive(|byte| *byte == b'\n') {
                let left_out: [&[u8]; 3] =
                    [b"similarity ", b"index ", b"Binary files "];
                if !left_out.iter().any(|of| line.starts_with(of)) {
                    patch.extend(line);
                }
            }
            let file = self.folder.path().join(".git/patch-of-the-test");
            fs::write(&file, patch).unwrap();
            let mut ids = self.command(&["patch-id", "--verbatim"], None);
            ids.stdin(fs::File::open(&file).unwrap())
                .stdout(Stdio::piped());
            let id = ids.start().unwrap().wait_with_output().unwrap();
            assert!(id.status.success(), "{id:?}");
            let id = String::from_utf8(id.stdout).unwrap();
            let mut id = id.split(' ').next().unwrap().to_string();
            fs::remove_file(file).unwrap();
            // A patch id says nothing of a file without lines: a mode, a name, a binary file.
            let counts = String::from_utf8(diff("--numstat")).unwrap();
            let binary = counts.lines().filter_map(|l| l.strip_prefix("-\t-\t"));
            let binary: Vec<_> = binary.collect();
            for line in String::from_utf8(diff("--raw")).unwrap().lines() {
                let (of, names) = line.split_once('\t').unwrap();
                let of: Vec<_> = of.split(' ').collect();
                let [old_mode, new_mode, old, new, kind] = of[..] else {
                    panic!("{line}");
                };
                let name = names.split('\t').next_back().unwrap();
                let is_binary = binary.iter().any(|of| of.ends_with(name));
                let content = match kind {
                    _ if !is_binary => "",
                    "D" => old,
                    _ => new,
                };
                let kind = &kind[..1];
                id += &format!("\n{old_mode} {new_mode} {kind} {names} {content}");
            }
            let tree = String::from_utf8(git(&["write-tree"])).unwrap();
            fs::remove_file(index).unwrap();
            let of_all = ["commit-tree", "-p", "HEAD", "-m", "all", tree.trim()];
            (id, self.git(&of_all))
        }

        /// By what the work is known on disk, and as a commit has it.
        fn content(&mut self, commit: &str, all: &str) -> [WorkContent; 2] {
            let [commit, all] = [commit, all].map(|id| Oid::from_str(id).unwrap());
            let files = WorkspaceRepository::open(self.folder.path()).unwrap();
            let of = |now, seen: &mut Seen| {
                let changed = changed_work(&files, Some(commit), now, seen, None);
                changed.unwrap().content.unwrap()
            };
            let on_disk = of(Now::Disk, &mut self.work.seen);
            let again = of(Now::Disk, &mut self.work.seen);
            assert_eq!(on_disk, again);
            assert_eq!(on_disk, of(Now::Disk, &mut Seen::default()));
            [on_disk, of(Now::Commit(all), &mut Seen::default())]
        }

        /// What `git add -A` in a copy of the index would change of `commit`.
        fn as_git_has_it(&self, commit: &str) -> BTreeMap<String, Told> {
            let index = self.index_of_all();
            let git = |args: &[&str]| {
                let output = self.run(args, Some(&index));
                assert!(output.status.success(), "git {args:?}: {output:?}");
                String::from_utf8(output.stdout).unwrap()
            };
            let diff = |what: &str| {
                git(&["diff", "--cached", "-M", "-l0", "-z", what, commit])
            };
            let mut files = BTreeMap::new();
            let kinds = diff("--name-status");
            let mut words = kinds.split_terminator('\0');
            while let Some(kind) = words.next() {
                let mut path = || words.next().unwrap().to_string();
                let first = path();
                let (letter, old, path) = match kind.chars().next().unwrap() {
                    'R' if kind == "R100" => ('r', Some(first), path()),
                    'R' => ('R', Some(first), path()),
                    'T' => ('M', None, first),
                    letter => (letter, None, first),
                };
                files.insert(path, (letter, old, None));
            }
            let counts = diff("--numstat");
            let mut words = counts.split_terminator('\0');
            while let Some(line) = words.next() {
                let mut parts = line.splitn(3, '\t');
                let mut part = || parts.next().unwrap();
                let (added, removed) = (part().parse(), part().parse());
                let path = match part() {
                    "" => words.nth(1).unwrap(),
                    path => path,
                };
                let lines = added.ok().zip(removed.ok());
                files.get_mut(path).unwrap().2 = lines;
            }
            fs::remove_file(index).unwrap();
            files
        }

        fn told(&self, review: &Review) -> BTreeMap<String, Told> {
            let name = |path: &Path| {
                let path = path.strip_prefix(self.folder.path()).unwrap();
                path.to_str().unwrap().replace('\\', "/")
            };
            let mut files = BTreeMap::new();
            for file in &review.files {
                let (letter, old) = match &file.diff {
                    FileDiff::Added(_) => ('A', None),
                    FileDiff::Deleted(_) => ('D', None),
                    FileDiff::Modified(_) => ('M', None),
                    FileDiff::Renamed { old, edited, .. } => {
                        (if *edited { 'R' } else { 'r' }, Some(name(old)))
                    }
                };
                let lines = file.lines.map(|lines| (lines.added, lines.removed));
                let path = name(file.diff.path());
                let before = files.insert(path, (letter, old, lines));
                assert!(before.is_none(), "one entry for a path: {review:?}");
            }
            files
        }

        /// Claims that the list against `base` is git's own, twice, of which the second time has
        /// what the first has found.
        #[track_caller]
        fn assert_is_gits(&mut self, base: &str, when: &str) -> Review {
            let git = self.folder.path().join(".git");
            let status = self.git(&["status", "--porcelain"]);
            let mut last = None;
            for time in ["first", "again"] {
                let before = contents(&git);
                let review = self.against(base);
                assert_is_as_before(&before, &git);
                let commit = review.commit.clone().unwrap();
                let bases = self.run(&["merge-base", "--all", "HEAD", base], None);
                let bases = String::from_utf8(bases.stdout).unwrap();
                match review.is_related {
                    true => assert!(bases.contains(&commit), "{when}, {time}"),
                    false => assert_eq!(bases, "", "{when}, {time}"),
                }
                assert_eq!(
                    self.told(&review),
                    self.as_git_has_it(&commit),
                    "{when}, {time}: here, then git's own. git status:\n{status}"
                );
                for file in &review.files {
                    let is_there = file.diff.path().symlink_metadata().is_ok();
                    let is_gone = file.diff.kind() == FileDiffKind::Deleted;
                    assert_eq!(
                        file.left_out.is_some(),
                        !is_there && !is_gone,
                        "{when}, {time}: {file:?}"
                    );
                }
                last = Some(review);
            }
            last.unwrap()
        }
    }

    /// Claims that libgit2 has no file to map for `change`, or one that it converts.
    pub(super) fn assert_none_is_mapped(
        files: &WorkspaceRepository,
        change: &Change,
    ) {
        if let (Some(new), None) = (&change.new, change.kept)
            && files.path_of(new).is_file()
        {
            let is_converted = is_converted(&files.repo, new).unwrap();
            assert!(is_converted, "{} is mapped", new.display());
        }
    }

    /// 40 lines that no other `name` has.
    fn lines(name: &str) -> String {
        (0..40).map(|n| format!("{name} has line {n}\n")).collect()
    }

    struct Random(u64);

    impl Random {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }

        fn of<T: Clone>(&mut self, all: &[T]) -> Option<T> {
            (!all.is_empty()).then(|| all[self.below(all.len())].clone())
        }
    }

    /// Does one thing to the files or in git, and says which.
    fn step(repo: &Repo, random: &mut Random, n: usize) -> String {
        let folder = repo.folder.path();
        let files: Vec<String> = walk(folder);
        let texts: Vec<String> = files
            .iter()
            .filter(|name| {
                let path = folder.join(name);
                !path.is_symlink()
                    && fs::read(path).is_ok_and(|text| text.contains(&b'\n'))
            })
            .cloned()
            .collect();
        let new_name = |random: &mut Random| {
            let of = ["", "sub/", "deep/er/", "out/"][random.below(4)];
            format!(
                "{of}{}.{}",
                random.below(12),
                ["txt", "log"][random.below(2)]
            )
        };
        let is_free = |name: &str| folder.join(name).symlink_metadata().is_err();
        match random.below(20) {
            0..=2 => {
                let name = new_name(random);
                repo.write(&name, lines(&format!("text {n}")));
                format!("write {name}")
            }
            // Always in the first lines, so that much stays as it was.
            3..=5 => {
                let Some(name) = random.of(&texts) else {
                    return String::new();
                };
                let text = fs::read_to_string(folder.join(&name)).unwrap();
                let mut lines: Vec<_> = text.lines().map(String::from).collect();
                let at = random.below(if lines.len() < 36 { 1 } else { 6 });
                match random.below(3) {
                    0 if lines.len() > 36 => drop(lines.remove(at)),
                    1 if (36..44).contains(&lines.len()) => {
                        lines.insert(at, format!("new {n}"))
                    }
                    _ => lines[at] = format!("edited {n}"),
                }
                repo.write(&name, lines.join("\n") + "\n");
                format!("edit {name}")
            }
            6 => {
                let Some(name) = random.of(&files) else {
                    return String::new();
                };
                repo.remove(&name);
                format!("remove {name}")
            }
            7 | 8 => {
                let (Some(old), new) = (random.of(&files), new_name(random)) else {
                    return String::new();
                };
                if is_free(&new) {
                    let to = folder.join(&new);
                    fs::create_dir_all(to.parent().unwrap()).unwrap();
                    fs::rename(folder.join(&old), to).unwrap();
                }
                format!("rename {old} {new}")
            }
            9 | 10 => {
                let Some(name) = random.of(&files) else {
                    return String::new();
                };
                repo.run(&["add", &name], None);
                format!("add {name}")
            }
            11 => {
                let Some(name) = random.of(&files) else {
                    return String::new();
                };
                repo.run(&["rm", "-q", "--cached", "-f", &name], None);
                format!("take {name} out of git")
            }
            12 => {
                repo.write(&format!("{}.bin", random.below(3)), [0, n as u8]);
                "a binary file".into()
            }
            13 => {
                #[cfg(unix)]
                if let Some(name) = random.of(&files) {
                    use std::os::unix::fs::PermissionsExt;
                    let path = folder.join(&name);
                    if random.below(2) == 0 {
                        fs::remove_file(&path).unwrap();
                        let to = format!("nowhere {n}");
                        std::os::unix::fs::symlink(to, &path).unwrap();
                        return format!("link {name}");
                    }
                    if !path.is_symlink() {
                        let mode = [0o644, 0o755][random.below(2)];
                        let mode = fs::Permissions::from_mode(mode);
                        fs::set_permissions(path, mode).unwrap();
                        return format!("mode {name}");
                    }
                }
                String::new()
            }
            14 => {
                let is_all = random.below(2) == 0;
                if is_all {
                    repo.git(&["add", "-A", "--sparse"]);
                }
                let staged = ["commit", "-q", "--allow-empty", "-m", "staged"];
                repo.run(&staged, None);
                let also = random.below(3);
                match also {
                    0 => {
                        let amend = ["--amend", "--allow-empty", "-m", "amended"];
                        repo.run(&[&["commit", "-q"], &amend[..]].concat(), None);
                    }
                    1 if !repo
                        .run(&["rebase", "-q", "main"], None)
                        .status
                        .success() =>
                    {
                        repo.run(&["rebase", "--abort"], None);
                    }
                    _ => {}
                }
                format!("commit, all: {is_all}, amended or rebased: {also}")
            }
            // One of several with the same text.
            15 | 16 => {
                let new = new_name(random);
                let text = random.of(&texts).filter(|_| random.below(3) > 0);
                let text = text.map(|name| fs::read(folder.join(name)).unwrap());
                if is_free(&new) {
                    repo.write(&new, text.unwrap_or_default());
                }
                format!("copy to {new}")
            }
            17 => {
                let Some(name) = random.of(&files) else {
                    return String::new();
                };
                let of = ["assume-unchanged", "skip-worktree"][random.below(2)];
                let mark = format!("--{}{of}", ["", "", "no-"][random.below(3)]);
                repo.run(&["update-index", &mark, &name], None);
                format!("{mark} {name}")
            }
            18 => {
                let folder = ["sub", "deep", "out"][random.below(3)];
                let args = ["set", folder];
                let args = if random.below(3) > 0 {
                    &args[..]
                } else {
                    &["disable"]
                };
                repo.run(&[&["sparse-checkout"], args].concat(), None);
                format!("sparse checkout: {args:?}")
            }
            _ => {
                repo.run(&["merge", "-q", "-m", "merged", "main"], None);
                "merge main".into()
            }
        }
    }

    /// The files in `folder` that are not git's.
    fn walk(folder: &Path) -> Vec<String> {
        let mut names = Vec::new();
        let mut folders = vec![folder.to_path_buf()];
        while let Some(next) = folders.pop() {
            for entry in fs::read_dir(next).unwrap() {
                let path = entry.unwrap().path();
                if path.ends_with(".git") || path.ends_with(".gitignore") {
                    continue;
                }
                match path.is_dir() && !path.is_symlink() {
                    true => folders.push(path),
                    false => {
                        let name = path.strip_prefix(folder).unwrap();
                        names.push(name.to_str().unwrap().replace('\\', "/"));
                    }
                }
            }
        }
        names.sort();
        names
    }

    fn walk_through(seed: u64) {
        let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let mut repo = Repo::with(&["0.txt", "1.txt", "sub/2.txt", "3.log"]);
        repo.write(".gitignore", "*.log\nout/\n");
        repo.git(&["add", "-f", "3.log"]);
        repo.commit("ignores");
        for name in ["main", "work"] {
            if name == "work" {
                repo.git(&["checkout", "-q", "-b", "work", "HEAD~1"]);
            }
            for n in 0..3 {
                // Short, so that a file in conflict is still much like the one of main.
                let text = lines(&format!("{name} {n}"));
                let kept = if name == "work" { 10 } else { 40 };
                let text: String = text.split_inclusive('\n').take(kept).collect();
                repo.write(&format!("{n}.txt"), text);
            }
            repo.commit(name);
        }
        if seed % 3 == 2 {
            repo.git(&["config", "core.fileMode", "false"]);
        }
        let mut done = Vec::new();
        let mut opinions: HashMap<String, String> = HashMap::new();
        let mut values: HashMap<String, String> = HashMap::new();
        for n in 0..25 {
            done.push(step(&repo, &mut random, n));
            let about = format!("seed {seed}: {done:#?}");
            let review = repo.assert_is_gits("main", &about);
            let commit = review.commit.unwrap();
            let (opinion, all) = repo.second_opinion(&commit);
            let [on_disk, committed] = repo.content(&commit, &all);
            assert_eq!(on_disk.lines, committed.lines, "{about}");
            assert_ne!(on_disk.state, committed.state, "{about}");
            let value = on_disk.lines;
            let of_value = opinions.entry(value.clone()).or_insert(opinion.clone());
            assert_eq!(*of_value, opinion, "one value for two: {about}");
            let of_git = values.entry(opinion).or_insert(value.clone());
            assert_eq!(*of_git, value, "two values for one: {about}");
        }
    }

    #[test]
    fn the_list_is_that_of_git_whatever_was_done() {
        let seeds = std::env::var("REVIEW_SEEDS").ok();
        let seeds = seeds.map_or(12, |seeds| seeds.parse().unwrap());
        thread::scope(|scope| {
            for part in 0..4 {
                scope.spawn(move || {
                    (part..seeds).step_by(4).for_each(walk_through);
                });
            }
        });
    }

    /// Nothing that is asked of the disk or the index can be the same in both folders.
    #[test]
    fn a_commit_is_told_of_the_same_whatever_the_folder_has() {
        for seed in 1..5 {
            let mut random = Random(seed);
            let repo = Repo::with(&["0.txt", "1.txt", "sub/2.txt", "3.log"]);
            let first = repo.git(&["rev-parse", "HEAD"]);
            repo.git(&["checkout", "-q", "-b", "work"]);
            let beside = tempfile::tempdir().unwrap();
            let empty = beside.path().join("empty");
            let add = ["worktree", "add", "-q", "--no-checkout", "--detach"];
            repo.git(&[&add[..], &[empty.to_str().unwrap()]].concat());
            let (mut done, mut commits) = (Vec::new(), Vec::new());
            for n in 0..25 {
                done.push(step(&repo, &mut random, n));
                commits.push(repo.second_opinion(&first).1);
                let commit = random.of(&commits).unwrap();
                let [base, head] =
                    [&first, &commit].map(|id| Oid::from_str(id).unwrap());
                let told = [repo.folder.path(), &empty].map(|folder| {
                    let files = WorkspaceRepository::open(folder).unwrap();
                    let now = Now::Commit(head);
                    let told =
                        super::work_files(&files, Some(base), Some(head), now);
                    let told = told.unwrap().unwrap();
                    let files = told.files.into_iter().map(|file| {
                        let path = file.diff.path().strip_prefix(&told.root);
                        let path = path.unwrap().to_path_buf();
                        (path, file.diff.kind(), file.texts, file.not_committed)
                    });
                    (files.collect::<Vec<_>>(), told.content)
                });
                assert_eq!(told[0], told[1], "seed {seed}: {done:#?}");
            }
        }
    }

    /// A file that was taken out of git and one that is ignored too, a mode, a link, a conflict.
    #[test]
    fn each_path_has_one_entry_whatever_became_of_it() {
        let files = ["both.txt", "out.txt", "ignored.txt", "mode.sh", "link.txt"];
        let mut repo = Repo::with(&files);
        let first = repo.git(&["rev-parse", "HEAD"]);
        for name in ["other", "main"] {
            repo.git(&["checkout", "-q", "-B", name, &first]);
            repo.write("both.txt", lines("both.txt") + name + "\n");
            repo.commit(name);
        }
        repo.run(&["merge", "-q", "other"], None);
        assert!(repo.git(&["status", "--porcelain"]).contains("UU both.txt"));
        repo.write(".gitignore", "ignored.txt\n");
        repo.git(&["rm", "-q", "--cached", "out.txt", "ignored.txt"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let folder = repo.folder.path();
            let mode = fs::Permissions::from_mode(0o755);
            fs::set_permissions(folder.join("mode.sh"), mode).unwrap();
            repo.remove("link.txt");
            std::os::unix::fs::symlink("mode.sh", folder.join("link.txt")).unwrap();
        }
        let review = repo.assert_is_gits(&first, "in a conflict");
        let told = repo.told(&review);
        // The two lines and git's three marks.
        assert_eq!(told["both.txt"], ('M', None, Some((5, 0))));
        assert_eq!(told["ignored.txt"], ('D', None, Some((0, 40))));
        assert!(!told.contains_key("out.txt"), "it is on disk as it was");
        #[cfg(unix)]
        {
            assert_eq!(told["mode.sh"], ('M', None, Some((0, 0))));
            assert_eq!(told["link.txt"], ('M', None, Some((1, 40))));
        }
    }

    #[test]
    fn a_file_in_a_conflict_is_gits_though_it_is_ignored() {
        let mut repo = Repo::with(&["a.log", "keep.txt"]);
        let first = repo.git(&["rev-parse", "HEAD"]);
        for name in ["other", "main"] {
            repo.git(&["checkout", "-q", "-B", name, &first]);
            repo.write("a.log", lines("a.log") + name + "\n");
            // The commit to compare with has no file of this name.
            repo.write("new.log", lines(name));
            repo.commit(name);
        }
        repo.run(&["merge", "-q", "other"], None);
        repo.write(".gitignore", "*.log\n");
        let status = repo.git(&["status", "--porcelain"]);
        assert!(status.contains("UU a.log\nAA new.log"), "{status}");
        let review = repo.assert_is_gits(&first, "ignored and in a conflict");
        let told = repo.told(&review);
        assert_eq!((told["a.log"].0, told["new.log"].0), ('M', 'A'));
        repo.remove("a.log");
        repo.remove("new.log");
        repo.assert_is_gits(&first, "and gone from the disk");
    }

    /// Files that git takes for unchanged are as the index has them, whatever is on disk.
    #[test]
    fn what_a_sparse_checkout_leaves_out_is_as_committed() {
        type Change = fn(&Repo);
        let changes: [(&str, Change); 7] = [
            ("nothing", |repo| {
                repo.git(&["sparse-checkout", "set", "e"]);
            }),
            ("edits", |repo| {
                repo.git(&["sparse-checkout", "set", "e"]);
                repo.write("e/1.txt", lines("e/1.txt") + "more\n");
                repo.write("e/new.txt", lines("d/same.txt"));
                repo.remove("e/2.txt");
            }),
            ("one left out is there", |repo| {
                repo.git(&["sparse-checkout", "set", "e"]);
                repo.write("d/same.txt", "there\n");
                repo.write("d/edited.txt", lines("d/edited.txt"));
            }),
            ("a gone one in what is checked out", |repo| {
                repo.git(&["sparse-checkout", "set", "e"]);
                repo.write("e/moved.txt", lines("d/gone.txt"));
            }),
            ("a staged one is left out", |repo| {
                repo.write("d/same.txt", "staged\n");
                repo.git(&["add", "-A", "--sparse"]);
                repo.git(&["sparse-checkout", "set", "e"]);
                repo.git(&["commit", "-q", "-m", "staged"]);
            }),
            ("assumed to be unchanged", |repo| {
                mark(repo, "--assume-unchanged")
            }),
            ("to be skipped", |repo| mark(repo, "--skip-worktree")),
        ];
        for (what, change) in changes {
            let mut repo = Repo::with(&[
                "d/same.txt",
                "d/edited.txt",
                "d/gone.txt",
                "d/old.txt",
                "e/1.txt",
                "e/2.txt",
            ]);
            repo.git(&["checkout", "-q", "-b", "work"]);
            repo.write("d/edited.txt", lines("d/edited.txt") + "more\n");
            repo.write("d/new.txt", lines("new"));
            repo.write("d/new.bin", [0, 1]);
            repo.remove("d/gone.txt");
            let folder = repo.folder.path().join("d");
            fs::rename(folder.join("old.txt"), folder.join("moved.txt")).unwrap();
            repo.commit("work");
            change(&repo);
            for base in ["main", "HEAD"] {
                repo.assert_is_gits(base, &format!("{what}, against {base}"));
            }
        }
    }

    fn mark(repo: &Repo, mark: &str) {
        repo.git(&["update-index", mark, "e/1.txt", "d/edited.txt", "d/new.txt"]);
        repo.remove("e/1.txt");
        repo.remove("d/new.txt");
        repo.write("d/edited.txt", lines("d/edited.txt"));
    }

    #[test]
    fn a_rename_is_found_after_another() {
        let mut repo = Repo::with(&["a.txt", "b.txt", "c.txt"]);
        let folder = repo.folder.path().to_path_buf();
        for name in ["a", "b", "c"] {
            let name = |of| folder.join(format!("{name}.{of}"));
            fs::rename(name("txt"), name("md")).unwrap();
            repo.assert_is_gits("HEAD", "one more is renamed");
        }
        // By now it is known what text each has.
        thread::sleep(super::ROUNDED_TO * 2);
        repo.against("HEAD");
        // One of them is no more like the old one, and nothing is new or gone.
        repo.write("b.md", lines("another"));
        thread::sleep(super::ROUNDED_TO * 2);
        let review = repo.assert_is_gits("HEAD", "b.md has another text");
        assert_eq!(review.files.len(), 4);
    }

    /// The folder has the name of a deleted file, which another in it is like.
    #[test]
    fn a_file_is_the_new_name_of_one_alone() {
        let mut repo = Repo::new();
        for name in ["a", "b"] {
            repo.write(name, lines("same") + name + "\n");
        }
        repo.commit("two alike");
        let folder = repo.folder.path().to_path_buf();
        repo.remove("a");
        fs::create_dir(folder.join("a")).unwrap();
        fs::rename(folder.join("b"), folder.join("a/in")).unwrap();
        repo.write("a/in2", lines("another"));
        let review = repo.assert_is_gits("HEAD", "a folder in the place of a");
        assert_eq!(review.files.len(), 3);
    }

    #[test]
    fn a_name_that_is_a_pattern_too_is_renamed() {
        let mut repo = Repo::new();
        for name in ["[id].tsx", "b.tsx"] {
            repo.write(name, lines("same") + name + "\n");
        }
        repo.commit("two alike");
        // This one is taken, though the other is more like it, and has a name for the pattern.
        let folder = repo.folder.path().to_path_buf();
        fs::create_dir(folder.join("app")).unwrap();
        fs::rename(folder.join("b.tsx"), folder.join("app/i.tsx")).unwrap();
        repo.remove("[id].tsx");
        repo.write("app/[id].tsx", lines("same") + "many\nmore\n");
        let review = repo.assert_is_gits("HEAD", "moved and edited");
        assert_eq!(review.files.len(), 2);
    }

    /// More than are compared with each other.
    #[test]
    fn many_files_that_moved_at_once_are_renamed() {
        const MOVED: usize = 300;
        const { assert!(MOVED * MOVED > COMPARED_AT_MOST) };
        let mut repo = Repo::new();
        for n in 0..MOVED {
            // Some have one text, of which each goes to the one with its name.
            let text = if n % 10 == 0 {
                "one".into()
            } else {
                format!("{n}")
            };
            repo.write(&format!("old/{n}"), lines(&text));
        }
        repo.write("old/empty", "");
        repo.commit("many");
        let folder = repo.folder.path().to_path_buf();
        // The one with another name is to have the one that is left, behind many that are taken.
        fs::rename(folder.join("old"), folder.join("new")).unwrap();
        fs::rename(folder.join("new/290"), folder.join("new/a")).unwrap();
        let review = repo.assert_is_gits("HEAD", "a folder has moved");
        assert_eq!(review.files.len(), MOVED + 1);
        repo.write("another", "another\n");
        repo.write("new/1", lines("1") + "more\n");
        let told = repo.against("HEAD");
        // Of the few that are left each is compared.
        assert_eq!(repo.told(&told)["new/1"].0, 'R');
        repo.assert_is_gits("HEAD", "one is edited");
        for n in 0..MOVED {
            repo.write(&format!("new/{n}"), lines(&n.to_string()) + "more\n");
        }
        let told = repo.against("HEAD");
        let has_edited = repo.told(&told).values().any(|file| file.0 == 'R');
        assert!(!has_edited, "too many are left to compare them all");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_that_moved_is_renamed() {
        let mut repo = Repo::with(&["a.txt"]);
        let link = |repo: &Repo, to: &str, name: &str| {
            std::os::unix::fs::symlink(to, repo.folder.path().join(name)).unwrap();
        };
        link(&repo, "a.txt", "link");
        repo.write("text", "nowhere");
        repo.commit("a link");
        repo.remove("link");
        repo.remove("text");
        link(&repo, "a.txt", "moved");
        // The words are those of the file, and it is none.
        link(&repo, "nowhere", "no-text");
        let review = repo.assert_is_gits("HEAD", "a link");
        assert_eq!(repo.told(&review)["moved"].0, 'r');
    }

    /// Its path is not free, so the file with its text is a new one to git.
    #[cfg(unix)]
    #[test]
    fn a_file_that_left_a_link_in_its_place_was_not_renamed() {
        let mut repo = Repo::with(&["a.txt", "c.txt"]);
        let folder = repo.folder.path().to_path_buf();
        // Renames are looked for where a file is gone.
        repo.remove("c.txt");
        fs::rename(folder.join("a.txt"), folder.join("b.txt")).unwrap();
        std::os::unix::fs::symlink("b.txt", folder.join("a.txt")).unwrap();
        let review = repo.assert_is_gits("HEAD", "a link to the new name");
        assert_eq!(review.files.len(), 3);
    }

    /// git gives up at such a file, and the others are to be reviewed all the same.
    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_read_is_told_without_counts() {
        let mut repo = Repo::with(&["a.txt", "gone.txt"]);
        repo.write("a.txt", "");
        repo.remove("gone.txt");
        // Nobody can read it, root neither.
        let socket = repo.folder.path().join("a-socket");
        let _held = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        repo.write("locked.txt", lines("gone.txt"));
        use std::os::unix::fs::PermissionsExt;
        let none = fs::Permissions::from_mode(0o0);
        let locked = repo.folder.path().join("locked.txt");
        fs::set_permissions(&locked, none).unwrap();
        let told = repo.against("HEAD");
        let told = repo.told(&told);
        assert_eq!(told["a.txt"], ('M', None, Some((0, 40))));
        if fs::read(&locked).is_err() {
            assert_eq!(told["locked.txt"], ('A', None, None));
        }
    }

    #[test]
    fn a_change_that_was_staged_and_taken_back_is_none() {
        let mut repo = Repo::with(&["a.txt"]);
        repo.write("a.txt", "staged\n");
        repo.git(&["add", "a.txt"]);
        repo.write("a.txt", lines("a.txt"));
        assert_eq!(repo.assert_is_gits("HEAD", "taken back").files, []);
    }

    #[test]
    fn the_ends_of_lines_are_as_git_has_them() {
        let mut repo = Repo::with(&["a.txt", "b.txt", "old.txt"]);
        repo.git(&["config", "core.autocrlf", "true"]);
        let crlf = |name: &str| lines(name).replace('\n', "\r\n");
        repo.write("a.txt", crlf("a.txt"));
        repo.write("b.txt", crlf("b.txt") + "more\r\n");
        repo.remove("old.txt");
        repo.write("new.txt", crlf("old.txt"));
        let review = repo.assert_is_gits("HEAD", "with autocrlf");
        assert_eq!(review.files.len(), 2);
        // Too many to compare each with each.
        for n in 0..300 {
            repo.write(&format!("old/{n}"), crlf(&n.to_string()));
        }
        repo.commit("many");
        let folder = repo.folder.path().to_path_buf();
        fs::rename(folder.join("old"), folder.join("new")).unwrap();
        let review = repo.assert_is_gits("HEAD", "with autocrlf, and many");
        assert_eq!(review.files.len(), 300);
    }

    #[test]
    fn a_file_is_text_where_its_attributes_say_so() {
        let kinds = [
            "none",
            "-text",
            "text",
            "text=auto",
            "text=input",
            "-crlf",
            "crlf",
            "eol=lf",
            "eol=crlf",
            "ident",
            "-ident",
            "diff",
            "-diff",
            "binary",
            "diff=packed",
            "diff=plain",
            "diff=rust",
            "diff=unknown",
        ];
        let mut attributes = String::new();
        for (n, kind) in kinds.iter().enumerate().skip(1) {
            attributes += &format!("{n}.* {kind}\n");
        }
        let texts = |word: &str| {
            let text = lines(word) + "$Id: of another commit $\n";
            let zero = format!("\0{text}");
            [
                ("lf", text.clone()),
                ("crlf", text.replace('\n', "\r\n")),
                ("zero", zero),
            ]
        };
        for autocrlf in ["false", "input", "true", "Input"] {
            // One of its own: a file that is written again as it was differs for libgit2 alone, if
            // it is binary and has `ident`.
            let mut repo = Repo::new();
            repo.write(".gitattributes", &attributes);
            repo.git(&["config", "diff.packed.binary", "true"]);
            repo.git(&["config", "diff.plain.binary", "false"]);
            repo.git(&["config", "core.autocrlf", autocrlf]);
            for n in 0..kinds.len() {
                for (end, text) in texts(&format!("{n}")) {
                    repo.write(&format!("{n}.{end}"), text);
                }
            }
            repo.commit("first");
            for n in 0..kinds.len() {
                for (end, text) in texts(&format!("{n}")) {
                    repo.write(
                        &format!("{n}.{end}"),
                        text.replace("line 7", "7\n7"),
                    );
                    repo.write(&format!("{n}.{end}-new"), lines("new") + &text);
                }
            }
            repo.assert_is_gits("HEAD", &format!("autocrlf={autocrlf}"));
        }
    }

    /// An edited file and one of each other kind: renamed, moved in the index, new, staged, with
    /// another mode, and once a link and a repository.
    #[test]
    fn a_file_that_is_cut_short_as_it_is_counted_does_not_end_the_process() {
        // Of many pages of memory.
        let long = |name: &str| lines(name).repeat(200);
        let mut repo = Repo::new();
        for name in [
            "edited",
            "moved",
            "old",
            "staged-edit",
            "mode",
            "was-link",
            "type",
        ] {
            repo.write(name, long(name));
        }
        repo.commit("first");
        let folder = repo.folder.path().to_path_buf();
        repo.git(&["mv", "old", "renamed-in-index"]);
        repo.write("staged", long("staged"));
        repo.git(&["add", "staged"]);
        repo.write("intended", long("intended"));
        repo.git(&["add", "-N", "intended"]);
        repo.write("staged-edit", long("staged-edit") + "more\n");
        repo.git(&["add", "staged-edit"]);
        fs::rename(folder.join("moved"), folder.join("renamed")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            let executable = fs::Permissions::from_mode(0o755);
            fs::set_permissions(folder.join("mode"), executable).unwrap();
            // git has a link there, and the disk a file.
            fs::remove_file(folder.join("was-link")).unwrap();
            symlink("edited", folder.join("was-link")).unwrap();
            repo.git(&["add", "was-link"]);
            fs::remove_file(folder.join("was-link")).unwrap();
        }
        let of = |name: &str| match name {
            "renamed" => long("moved"),
            "renamed-in-index" => long("old"),
            _ => long(name),
        };
        let names = [
            "edited",
            "renamed",
            "renamed-in-index",
            "staged",
            "intended",
            "staged-edit",
            "mode",
            "was-link",
            "type",
            "untracked",
        ];
        let text = |name: &str, n: usize| of(name) + &format!("another line {n}\n");
        names
            .iter()
            .for_each(|name| repo.write(name, text(name, 0)));
        let kinds: BTreeSet<_> = {
            let review = repo.against("HEAD");
            review
                .files
                .iter()
                .map(|file| file.diff.kind() as u8)
                .collect()
        };
        assert_eq!(kinds.len(), 3, "modified, added and renamed");
        let (at_work, is_over) = mpsc::channel::<()>();
        thread::scope(|scope| {
            // Goes also where a claim fails, or the scope would wait for the writer for ever.
            let _at_work = at_work;
            scope.spawn(|| {
                let is_over = is_over;
                for n in 0.. {
                    if is_over.try_recv() == Err(TryRecvError::Disconnected) {
                        break;
                    }
                    for name in names {
                        fs::write(folder.join(name), text(name, n)).unwrap();
                    }
                }
            });
            let until = Instant::now() + Duration::from_secs(4);
            let mut told = 0;
            while Instant::now() < until || told == 0 {
                match repo.review(&ReviewBase::Named("HEAD".into())) {
                    Ok(_) => told += 1,
                    // libgit2 reads a file for its id, and fails where it became shorter.
                    Err(ReviewError::Git(_)) => {}
                    Err(why) => panic!("{why:?}"),
                }
            }
        });
        let review = repo.assert_is_gits("HEAD", "once they are written");
        assert!(review.files.iter().all(|file| file.lines.is_some()));
    }

    #[test]
    fn a_repository_in_the_repository_is_one_new_entry() {
        let mut repo = Repo::with(&["a.txt"]);
        repo.git(&["init", "-q", "tools/inner"]);
        repo.write("tools/inner/b.txt", "b\n");
        let commit = ["-C", "tools/inner", "commit", "-q", "-m", "b"];
        repo.git(&["-C", "tools/inner", "add", "b.txt"]);
        repo.git(&commit);
        let commit = repo.git(&["-C", "tools/inner", "rev-parse", "HEAD"]);
        let review = repo.against("HEAD");
        assert_eq!(
            review.files,
            [ReviewFile {
                diff: FileDiff::Added(repo.folder.path().join("tools/inner")),
                lines: None,
                is_repository: true,
                left_out: None,
                texts: Some([None, Some(commit)]),
            }]
        );
        assert!(!format!("{review:?}").contains("inner/"), "{review:?}");

        repo.commit("it is git's now");
        repo.write("tools/inner/b.txt", "changed\n");
        repo.assert_is_gits("HEAD", "a change in it that is not committed");
        repo.git(&["-C", "tools/inner", "commit", "-q", "-a", "-m", "b2"]);
        let review = repo.assert_is_gits("HEAD", "a commit in it");
        assert_eq!(review.files.len(), 1);
        assert!(review.files[0].is_repository, "{review:?}");
        let inner = repo.folder.path().join("tools/inner");
        fs::remove_dir_all(&inner).unwrap();
        fs::create_dir(&inner).unwrap();
        repo.assert_is_gits("HEAD", "not there, as after a clone");
        fs::remove_dir(&inner).unwrap();
        let review = repo.assert_is_gits("HEAD", "gone");
        let is = |file: &ReviewFile| (file.diff.kind(), file.is_repository);
        let gone = (FileDiffKind::Deleted, true);
        assert_eq!(review.files.iter().map(is).collect::<Vec<_>>(), [gone]);
        repo.write("tools/inner", "a file now\n");
        let review = repo.against("HEAD");
        assert!(
            review.files.iter().all(|file| {
                file.is_repository == (file.diff.kind() == FileDiffKind::Deleted)
            }),
            "{review:?}"
        );
    }

    #[test]
    fn a_repository_in_the_place_of_a_file_is_one_entry() {
        for has_modes in [true, false] {
            let mut repo = match has_modes {
                true => Repo::with(&["a.txt", "b"]),
                false => without_modes(&["a.txt", "b"]),
            };
            repo.remove("b");
            repo.git(&["init", "-q", "b"]);
            repo.write("b/in.txt", "in\n");
            repo.git(&["-C", "b", "add", "in.txt"]);
            repo.git(&["-C", "b", "commit", "-q", "-m", "in"]);
            let commit = repo.git(&["-C", "b", "rev-parse", "HEAD"]);
            for is_staged in [false, true] {
                if is_staged {
                    repo.git(&["add", "b"]);
                }
                let review = repo.against("HEAD");
                let [file] = &review.files[..] else {
                    panic!("staged {is_staged}, modes {has_modes}: {review:?}");
                };
                assert_eq!(file.diff.kind(), FileDiffKind::Modified);
                assert!(file.is_repository);
                assert_eq!(file.texts.as_ref().unwrap()[1], Some(commit.clone()));
            }
        }
    }

    /// As it is on Windows, where the disk has no modes.
    fn without_modes(files: &[&str]) -> Repo {
        let repo = Repo::with(files);
        repo.git(&["config", "core.fileMode", "false"]);
        repo
    }

    #[test]
    fn a_file_in_the_place_of_a_repository_without_modes() {
        let mut repo = without_modes(&["a.txt"]);
        let inner = |repo: &Repo, name: &str| {
            repo.git(&["init", "-q", name]);
            repo.write(&format!("{name}/in.txt"), "in\n");
            repo.git(&["-C", name, "add", "in.txt"]);
            repo.git(&["-C", name, "commit", "-q", "-m", "in"]);
        };
        let make_file = |repo: &Repo, name: &str| {
            fs::remove_dir_all(repo.folder.path().join(name)).unwrap();
            repo.write(name, "a file now\n");
        };
        // git counts a line of its own for the repository, and here it has none.
        let as_gits = |repo: &mut Repo, when: &str| {
            let review = repo.against("HEAD");
            let head = repo.git(&["rev-parse", "HEAD"]);
            let kinds = |files: BTreeMap<String, Told>| -> Vec<_> {
                let files = files.into_iter();
                files
                    .map(|(name, (kind, old, _))| (name, kind, old))
                    .collect()
            };
            let of_git = kinds(repo.as_git_has_it(&head));
            assert_eq!(kinds(repo.told(&review)), of_git, "{when}");
            review
        };
        inner(&repo, "inner");
        repo.commit("a repository in it");
        make_file(&repo, "inner");
        let review = as_gits(&mut repo, "it is a file");
        assert_eq!(review.files.len(), 1);
        assert!(!review.files[0].is_repository, "{review:?}");
        repo.git(&["add", "inner"]);
        as_gits(&mut repo, "the file is staged");

        inner(&repo, "new");
        repo.git(&["-c", "advice.addEmbeddedRepo=false", "add", "new"]);
        make_file(&repo, "new");
        let review = as_gits(&mut repo, "one that was staged and is a file");
        let is_repository = |file: &ReviewFile| file.is_repository;
        assert!(!review.files.iter().any(is_repository), "{review:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_file_and_a_link_in_each_others_place_without_modes() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let mut repo = without_modes(&["a.txt", "b.txt", "mode.sh", "staged.sh"]);
        let folder = repo.folder.path().to_path_buf();
        symlink("b.txt", folder.join("link")).unwrap();
        repo.commit("a link");
        repo.remove("link");
        repo.write("link", "a file now\n");
        repo.remove("a.txt");
        symlink("b.txt", folder.join("a.txt")).unwrap();
        symlink("b.txt", folder.join("new")).unwrap();
        repo.git(&["add", "new"]);
        repo.remove("new");
        repo.write("new", "a file too\n");
        let mode = fs::Permissions::from_mode(0o755);
        fs::set_permissions(folder.join("mode.sh"), mode).unwrap();
        repo.git(&["update-index", "--chmod=+x", "staged.sh"]);
        let review = repo.assert_is_gits("HEAD", "a link, files and modes");
        let told = repo.told(&review);
        let names: Vec<_> = told.keys().map(String::as_str).collect();
        assert_eq!(names, ["a.txt", "link", "new", "staged.sh"]);
    }

    #[test]
    fn a_large_or_binary_file_has_no_counts() {
        let mut repo = Repo::with(&["a.txt"]);
        let line = "a line that is there many times\n";
        let large = line.repeat(LARGEST_COUNTED as usize / line.len() + 1);
        repo.write("large.txt", &large);
        repo.write("less.txt", &large[line.len()..]);
        repo.write("a.bin", [0, 1, 2]);
        let review = repo.against("HEAD");
        let told = repo.told(&review);
        assert_eq!(told["large.txt"], ('A', None, None));
        assert_eq!(told["a.bin"], ('A', None, None));
        let lines = LARGEST_COUNTED as usize / line.len();
        assert_eq!(told["less.txt"], ('A', None, Some((lines, 0))));
        repo.commit("they are git's now");
        let review = repo.against("HEAD~1");
        assert_eq!(repo.told(&review)["large.txt"], ('A', None, None));
        repo.write("large.txt", large.replacen("many", "some", 1));
        let review = repo.against("HEAD");
        assert_eq!(repo.told(&review)["large.txt"], ('M', None, None));
        repo.write("large.txt", line);
        let review = repo.against("HEAD");
        assert_eq!(repo.told(&review)["large.txt"], ('M', None, None), "it was");
        repo.write("large.txt", &large);
        assert_eq!(repo.against("HEAD").files, []);
    }

    /// Those with no counts are told right too.
    #[test]
    fn no_more_than_so_many_files_are_counted() {
        let mut repo = Repo::with(&["z/moved.txt", "z/edited.txt", "z/back.txt"]);
        repo.write("z/back.txt", "staged\n");
        repo.git(&["add", "-A", "--sparse"]);
        repo.write("z/back.txt", lines("z/back.txt"));
        for n in 0..COUNTED_AT_MOST {
            repo.write(&format!("many/{n}"), format!("{n}\n"));
        }
        let folder = repo.folder.path().join("z");
        fs::rename(folder.join("moved.txt"), folder.join("new.txt")).unwrap();
        repo.write("z/edited.txt", lines("z/edited.txt") + "more\n");
        for time in ["first", "again"] {
            let review = repo.against("HEAD");
            let told = repo.told(&review);
            assert_eq!(told.len(), COUNTED_AT_MOST + 2, "{time}");
            let (many, z) = review.files.split_at(COUNTED_AT_MOST);
            assert!(many.iter().all(|file| file.lines.is_some()), "{time}");
            assert!(z.iter().all(|file| file.lines.is_none()), "{time}");
            assert_eq!(told["z/edited.txt"], ('M', None, None), "{time}");
            let old = Some("z/moved.txt".to_string());
            assert_eq!(told["z/new.txt"], ('r', old, None), "{time}");
        }
        let files = WorkspaceRepository::open(repo.folder.path()).unwrap();
        let head = files.repo.head().unwrap().target();
        let seen = &mut Seen::default();
        let all = changed_work(&files, head, Now::Disk, seen, None).unwrap();
        assert_eq!(all.content, None);
        let commit = Oid::from_str(&repo.second_opinion("HEAD").1).unwrap();
        let of = Now::Commit(commit);
        let all = changed_work(&files, head, of, &mut Seen::default(), None);
        assert_eq!(all.unwrap().content, None);
        for n in 0..3 {
            repo.remove(&format!("many/{n}"));
        }
        thread::sleep(super::ROUNDED_TO * 2);
        repo.against("HEAD");
        let review = repo.assert_is_gits("HEAD", "within the bound now");
        assert_eq!(review.files.len(), COUNTED_AT_MOST - 1);

        // Few are others than in the base, and many than in the last commit.
        let base = files.repo.head().unwrap().target();
        repo.write("many/more", "more\n");
        repo.write("many/most", "most\n");
        repo.write("many/last", "last\n");
        repo.commit("many");
        let of = |now| {
            let seen = &mut Seen::default();
            changed_work(&files, base, now, seen, None).unwrap()
        };
        fs::remove_dir_all(repo.folder.path().join("many")).unwrap();
        let all = of(Now::Disk);
        assert!(all.files.len() < 5, "{}", all.files.len());
        assert_eq!(all.content, None);
    }

    #[test]
    fn the_references_are_told_apart_and_have_their_kinds() {
        use lapce_rpc::source_control::ReferenceKind::*;
        let mut repo = Repo::with(&["a.txt"]);
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(references(folder.path()).unwrap(), []);
        repo.git(&["branch", "same"]);
        repo.git(&["tag", "same"]);
        // git has the packed ones after the others.
        repo.git(&["pack-refs", "--all"]);
        repo.git(&["tag", "-a", "-m", "told", "a-tag"]);
        repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        let head = ["refs/remotes/origin/HEAD", "refs/remotes/origin/main"];
        repo.git(&["symbolic-ref", head[0], head[1]]);
        repo.git(&["update-ref", "refs/other/one", "HEAD"]);
        repo.git(&["checkout", "-q", "-b", "work"]);
        repo.write("a.txt", "changed\n");
        repo.commit("work");
        let all = references(repo.folder.path()).unwrap();
        let told = all.iter().map(|r| (r.kind, &*r.short, &*r.name));
        let expected = [
            (Branch, "main", "refs/heads/main"),
            (Branch, "same", "refs/heads/same"),
            (Branch, "work", "refs/heads/work"),
            (RemoteBranch, "origin/main", "refs/remotes/origin/main"),
            (Tag, "a-tag", "refs/tags/a-tag"),
            (Tag, "same", "refs/tags/same"),
        ];
        assert_eq!(told.collect::<Vec<_>>(), expected);
        repo.git(&["tag", "-f", "same", "work"]);
        for (name, files) in [("refs/heads/same", 1), ("refs/tags/same", 0)] {
            assert_eq!(repo.against(name).files.len(), files, "{name}");
        }
        assert_eq!(repo.against("refs/tags/a-tag").files.len(), 1);
    }

    /// What a branch has done is looked for in many commits of the default one.
    #[test]
    fn what_is_asked_for_meanwhile_does_not_wait_until_all_is_found() {
        let repo = Repo::with(&["a.txt"]);
        repo.git(&["checkout", "-q", "-b", "work"]);
        repo.commit("work");
        repo.git(&["checkout", "-q", "main"]);
        for n in 0..5 {
            repo.commit(&format!("main {n}"));
        }
        repo.git(&["checkout", "-q", "work"]);
        let folder = repo.folder.path();
        let (reading, reads) = mpsc::channel();
        let (go_on, waits) = mpsc::channel::<()>();
        let mut looker = Looker::new(folder);
        // Each commit waits for a word, till there is nobody to say it.
        looker.reads = Some(Box::new(move || {
            reading.send(()).ok();
            waits.recv().ok();
        }));
        let reviews = Arc::new(Reviews::default());
        reviews.work.lock().looker = Some(looker);
        reviews.want(Some(ReviewBase::Automatic));
        let core_rpc = CoreRpcHandler::new();
        let next = || {
            let left = Duration::from_secs(20);
            loop {
                let heard = core_rpc.rx().recv_timeout(left).expect("a review");
                if let CoreRpc::Notification(heard) = heard
                    && let CoreNotification::Review { review, .. } = *heard
                {
                    return review.unwrap();
                }
            }
        };
        let is_waited_for = || {
            let end = Instant::now() + Duration::from_secs(20);
            while reviews.waiting.load(Ordering::SeqCst) == 0 {
                assert!(Instant::now() < end, "nobody waits");
                thread::yield_now();
            }
        };
        thread::scope(|scope| {
            // It goes with the closure, also where that fails, and all end then.
            let go_on = go_on;
            let look = || reviews.look(folder, &core_rpc);
            scope.spawn(look);
            let first = next();
            reads.recv_timeout(Duration::from_secs(20)).unwrap();
            fs::write(folder.join("new.txt"), "new\n").unwrap();
            scope.spawn(look);
            is_waited_for();
            go_on.send(()).unwrap();
            let now = next();
            assert_eq!(now.files.len(), first.files.len() + 1);

            reads.recv_timeout(Duration::from_secs(20)).unwrap();
            let base = scope.spawn(|| reviews.automatic(folder).unwrap());
            is_waited_for();
            go_on.send(()).unwrap();
            assert_eq!(base.join().unwrap(), "main");
            reads.recv_timeout(Duration::from_secs(20)).unwrap();
        });
        // It went on after each of them, and read none twice.
        assert_eq!(reads.try_iter().count(), 4);
        let mut work = reviews.work.lock();
        let looker = work.looker.as_mut().unwrap();
        assert!(matches!(looker.settle(&|| true), Ok(Settled::On(Some(_)))));
    }

    /// A file is written while git reads it, before it is found out that `main` has the work of `low`.
    #[test]
    fn a_look_that_fails_meanwhile_is_made_again_and_all_is_found() {
        let repo = Repo::with(&["a.txt"]);
        repo.git(&["checkout", "-q", "-b", "low"]);
        repo.write("low.txt", "low\n");
        repo.commit("low");
        repo.git(&["checkout", "-q", "-b", "high"]);
        repo.write("high.txt", "high\n");
        repo.commit("high");
        repo.git(&["checkout", "-q", "main"]);
        repo.git(&["merge", "-q", "--squash", "low"]);
        for n in 0..5 {
            repo.commit(&format!("main {n}"));
        }
        repo.git(&["checkout", "-q", "high"]);
        let folder = repo.folder.path();
        let (reading, reads) = mpsc::channel();
        let (go_on, waits) = mpsc::channel::<()>();
        let mut looker = Looker::new(folder);
        looker.reads = Some(Box::new(move || {
            reading.send(()).ok();
            waits.recv().ok();
        }));
        let reviews = Arc::new(Reviews::default());
        reviews.work.lock().looker = Some(looker);
        reviews.want(Some(ReviewBase::Automatic));
        let core_rpc = CoreRpcHandler::new();
        let left = Duration::from_secs(20);
        let next = || loop {
            let heard = core_rpc.rx().recv_timeout(left).expect("a review");
            if let CoreRpc::Notification(heard) = heard
                && let CoreNotification::Review { review, .. } = *heard
            {
                let review = review.unwrap();
                let names = review
                    .files
                    .iter()
                    .map(|file| file_name(file.diff.path()).to_string());
                break (review.base, names.collect::<Vec<_>>());
            }
        };
        let wait_until = |is_so: &dyn Fn() -> bool| {
            let end = Instant::now() + left;
            while !is_so() {
                assert!(Instant::now() < end, "it does not come");
                thread::yield_now();
            }
        };
        let told = |base: &str, names: &[&str]| {
            let names = names.iter().map(|name| name.to_string());
            (base.to_string(), names.collect::<Vec<_>>())
        };
        thread::scope(|scope| {
            // It goes with the closure, also where that fails, and all end then.
            let go_on = go_on;
            let look = || reviews.look(folder, &core_rpc);
            scope.spawn(look);
            assert_eq!(next(), told("low", &["high.txt"]));
            reads.recv_timeout(left).unwrap();
            let index = folder.join(".git/index");
            let as_it_was = fs::read(&index).unwrap();
            fs::write(&index, "no index").unwrap();
            fs::write(folder.join("new.txt"), "new\n").unwrap();
            let failing = scope.spawn(look);
            wait_until(&|| reviews.waiting.load(Ordering::SeqCst) > 0);
            go_on.send(()).unwrap();
            failing.join().unwrap();
            assert_eq!(reviews.work.lock().failed, 1, "a look failed");
            // Nothing asks for another look.
            fs::write(&index, as_it_was).unwrap();
        });
        assert_eq!(next(), told("low", &["high.txt", "new.txt"]));
        let all = ["high.txt", "low.txt", "new.txt"];
        assert_eq!(next(), told("main", &all));
    }

    /// The name and the commit that automatic comes to.
    #[track_caller]
    fn assert_automatic(repo: &mut Repo, name: &str, commit: &str, when: &str) {
        let review = repo.review(&ReviewBase::Automatic).unwrap();
        let commit = repo.git(&["rev-parse", commit]);
        assert!(review.is_related, "{when}");
        assert_eq!(
            (&review.base[..], review.commit),
            (name, Some(commit)),
            "{when}"
        );
    }

    /// One with a commit on `main`, and a remote that has it as its `HEAD`.
    fn with_a_remote() -> Repo {
        let repo = Repo::with(&["a.txt"]);
        repo.git(&["remote", "add", "origin", "https://example.invalid/a.git"]);
        repo.git(&["update-ref", "refs/remotes/origin/main", "main"]);
        let head = "refs/remotes/origin/HEAD";
        repo.git(&["symbolic-ref", head, "refs/remotes/origin/main"]);
        repo
    }

    #[test]
    fn automatic_takes_the_default_branch_that_is_nearest() {
        let mut repo = with_a_remote();
        assert_automatic(&mut repo, "origin/main", "main", "all are the same");
        repo.commit("not pushed");
        assert_automatic(&mut repo, "origin/main", "main~1", "main is ahead");

        repo.git(&["checkout", "-q", "-b", "work", "origin/main"]);
        repo.commit("of main, in another clone");
        repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        repo.commit("work");
        assert_automatic(&mut repo, "origin/main", "work~1", "main is stale");
        repo.git(&["checkout", "-q", "--detach"]);
        let detached = "detached at a branch";
        assert_automatic(&mut repo, "origin/main", "work~1", detached);
        repo.git(&["checkout", "-q", "work"]);
        repo.git(&["branch", "-f", "main", "HEAD~1"]);
        assert_automatic(&mut repo, "origin/main", "work~1", "a tie");
        repo.commit("more");
        repo.git(&["branch", "-f", "main", "HEAD~1"]);
        assert_automatic(&mut repo, "main", "HEAD~1", "main is nearer");
    }

    #[test]
    fn automatic_goes_by_what_the_remote_says() {
        let mut repo = with_a_remote();
        repo.git(&["branch", "-m", "main", "trunk"]);
        repo.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
        repo.git(&["update-ref", "refs/remotes/origin/trunk", "HEAD"]);
        let head = "refs/remotes/origin/HEAD";
        repo.git(&["symbolic-ref", head, "refs/remotes/origin/trunk"]);
        repo.commit("work");
        assert_automatic(&mut repo, "origin/trunk", "HEAD~1", "another name");
        repo.git(&["update-ref", "refs/remotes/origin/master", "HEAD~1"]);
        repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD~1"]);
        assert_automatic(&mut repo, "origin/trunk", "HEAD~1", "a tie");
        repo.git(&["symbolic-ref", "-d", head]);
        assert_automatic(&mut repo, "origin/main", "HEAD~1", "main, then master");

        repo.git(&["remote", "add", "alice", "https://example.invalid/b.git"]);
        repo.git(&["update-ref", "refs/remotes/alice/main", "HEAD~1"]);
        assert_automatic(&mut repo, "origin/main", "HEAD~1", "origin goes first");
    }

    #[test]
    fn automatic_does_without_a_remote_and_without_a_branch() {
        let mut repo = Repo::with(&["a.txt"]);
        assert_automatic(&mut repo, "HEAD", "HEAD", "main alone");
        repo.git(&["checkout", "-q", "-b", "work"]);
        repo.commit("work");
        assert_automatic(&mut repo, "main", "main", "no remote");
        repo.git(&["checkout", "-q", "--orphan", "alone"]);
        repo.commit("alone");
        assert_automatic(&mut repo, "HEAD", "HEAD", "nothing in common with main");
        let review = repo.assert_is_gits("main", "by its name");
        assert!(!review.is_related);
        assert_eq!(review.commit.unwrap(), repo.git(&["rev-parse", "main"]));
    }

    #[test]
    fn without_a_commit_every_file_is_new() {
        let mut repo = Repo::new();
        repo.write("a.txt", "one\ntwo\n");
        repo.write("b.txt", "one\n");
        repo.git(&["add", "a.txt"]);
        for base in [ReviewBase::Automatic, ReviewBase::Named("HEAD".into())] {
            let review = repo.review(&base).unwrap();
            assert_eq!((&review.base[..], &review.commit), ("HEAD", &None));
            let told = repo.told(&review);
            let new = |lines| ('A', None, Some((lines, 0)));
            let names = [("a.txt".to_string(), new(2)), ("b.txt".into(), new(1))];
            assert_eq!(told, BTreeMap::from(names));
        }
    }

    #[test]
    fn a_base_is_any_name_that_git_knows() {
        let mut repo = Repo::with(&["a.txt"]);
        repo.git(&["tag", "-a", "v1", "-m", "v1"]);
        repo.git(&["branch", "side"]);
        let first = repo.commit("second");
        let parted = repo.git(&["rev-parse", "side"]);
        repo.commit("third");
        for (base, commit) in [
            ("v1", &parted),
            ("side", &parted),
            ("HEAD~1", &first),
            (&first[..9], &first),
        ] {
            let review = repo.against(base);
            assert_eq!(review.base, base);
            assert_eq!(review.commit.as_ref(), Some(commit), "{base}");
        }
        repo.git(&["branch", "-D", "side"]);
        repo.git(&["tag", "-a", "of-tree", "-m", "of-tree", "HEAD^{tree}"]);
        for gone in ["side", "", "no such name", "HEAD:a.txt", "of-tree"] {
            let gone = gone.to_string();
            let told = repo.review(&ReviewBase::Named(gone.clone()));
            assert_eq!(told, Err(ReviewError::UnknownBase(gone)));
        }
    }

    #[test]
    fn a_workspace_can_be_a_folder_of_the_repository() {
        let repo = Repo::with(&["in/a.txt", "b.txt"]);
        repo.write("in/a.txt", "");
        repo.write("b.txt", "");
        let workspace = repo.folder.path().join("in");
        let base = ReviewBase::Automatic;
        let review = review(&workspace, &base, &mut Work::default()).unwrap();
        let paths: Vec<_> = review.files.iter().map(|f| f.diff.path()).collect();
        let is_there = |path: &&std::path::PathBuf| path.exists();
        assert!(paths.len() == 2 && paths.iter().all(is_there), "{paths:?}");
        assert!(paths.contains(&&workspace.join("a.txt")), "{paths:?}");
    }

    /// The reviews that `core_rpc` was told of since.
    fn heard(core_rpc: &CoreRpcHandler) -> Vec<(ReviewBase, usize)> {
        let of = |rpc| match rpc {
            CoreRpc::Notification(rpc) => match *rpc {
                CoreNotification::Review { base, review, .. } => {
                    Some((base, review.unwrap().files.len()))
                }
                _ => None,
            },
            _ => None,
        };
        core_rpc.rx().try_iter().filter_map(of).collect()
    }

    #[test]
    fn the_app_is_told_at_first_and_when_the_answer_is_another() {
        let repo = Repo::with(&["a.txt"]);
        let core_rpc = CoreRpcHandler::new();
        let reviews = Arc::new(Reviews::default());
        let look = || {
            reviews.look(repo.folder.path(), &core_rpc);
            heard(&core_rpc)
        };
        let automatic = ReviewBase::Automatic;
        assert_eq!(look(), []);
        assert_eq!(reviews.work.lock().runs, 0, "no base, no work");
        reviews.want(Some(automatic.clone()));
        assert_eq!(look(), [(automatic.clone(), 0)]);
        assert_eq!(look(), []);
        repo.write("a.txt", "");
        assert_eq!(look(), [(automatic.clone(), 1)]);
        reviews.want(Some(automatic.clone()));
        assert_eq!(look(), [(automatic, 1)], "asked for anew");
        reviews.want(None);
        repo.write("b.txt", "");
        let runs = reviews.work.lock().runs;
        assert_eq!(look(), []);
        assert_eq!(reviews.work.lock().runs, runs, "it has ended");
    }

    #[test]
    fn the_piece_of_work_is_told_before_there_was_any_review() {
        let repo = Repo::with(&["a.txt"]);
        let core_rpc = CoreRpcHandler::new();
        let reviews = Arc::new(Reviews::default());
        reviews.look(repo.folder.path(), &core_rpc);
        let told = core_rpc.rx().try_iter().filter(|rpc| match rpc {
            CoreRpc::Notification(rpc) => {
                matches!(**rpc, CoreNotification::PieceOfWork { work: Some(_), .. })
            }
            _ => false,
        });
        assert_eq!(told.count(), 1);
        assert_eq!(reviews.work.lock().runs, 0, "nothing is compared");
    }

    /// It is told before the comparison, which can fail.
    #[test]
    fn the_piece_of_work_is_told_before_any_answer() {
        let repo = Repo::with(&["a.txt"]);
        let core_rpc = CoreRpcHandler::new();
        let reviews = Arc::new(Reviews::default());
        let look = || {
            reviews.look(repo.folder.path(), &core_rpc);
            let of = |rpc| match rpc {
                CoreRpc::Notification(rpc) => match *rpc {
                    CoreNotification::PieceOfWork { work, .. } => {
                        Some(match work?.name {
                            WorkName::Branch(name) => name,
                            WorkName::Commit(id) => id,
                        })
                    }
                    CoreNotification::Review { review, .. } => {
                        Some(format!("answer, {}", review.is_ok()))
                    }
                    _ => None,
                },
                _ => None,
            };
            core_rpc.rx().try_iter().filter_map(of).collect::<Vec<_>>()
        };
        reviews.want(Some(ReviewBase::Named("gone".into())));
        assert_eq!(look(), ["refs/heads/main", "answer, false"]);
        assert!(look().is_empty());
        repo.write("a.txt", "");
        assert!(look().is_empty(), "it is the same work");
        repo.git(&["switch", "-q", "-c", "other"]);
        assert_eq!(look(), ["refs/heads/other"]);
        reviews.want(Some(ReviewBase::Automatic));
        assert_eq!(look(), ["refs/heads/other", "answer, true"]);
        // Without a review the comments of the work are there to read.
        reviews.want(None);
        look();
        repo.git(&["switch", "-q", "main"]);
        assert_eq!(look(), ["refs/heads/main"]);
        assert!(look().is_empty());
        repo.git(&["switch", "-q", "other"]);
        reviews.want(Some(ReviewBase::Automatic));
        assert_eq!(look(), ["refs/heads/other", "answer, true"]);
        // Nothing is said of a work that cannot be read, and it is the same afterwards.
        let head = repo.folder.path().join(".git/HEAD");
        let text = fs::read(&head).unwrap();
        fs::write(&head, "nothing git knows\n").unwrap();
        assert!(look().iter().all(|told| told.starts_with("answer")));
        fs::write(&head, text).unwrap();
        assert!(look().iter().all(|told| told.starts_with("answer")));
    }

    #[test]
    fn the_texts_of_files_with_comments_are_told_of() {
        let repo = Repo::with(&["a.txt", "b.txt"]);
        let core_rpc = CoreRpcHandler::new();
        let reviews = Arc::new(Reviews::default());
        let look = || {
            reviews.look(repo.folder.path(), &core_rpc);
            let of = |rpc| match rpc {
                CoreRpc::Notification(rpc) => match *rpc {
                    CoreNotification::Review { texts, .. } => Some(texts),
                    _ => None,
                },
                _ => None,
            };
            core_rpc.rx().try_iter().filter_map(of).last()
        };
        let id = |name: &str| {
            fs::read(repo.folder.path().join(name))
                .ok()
                .map(|text| text_id(&text))
        };
        reviews.want(Some(ReviewBase::Automatic));
        assert_eq!(look(), Some(vec![]));
        let [a, b, gone] = ["a.txt", "b.txt", "gone.txt"].map(str::to_string);
        repo.write("a.txt", "one\n");
        assert_eq!(look(), Some(vec![]));
        reviews.tell_texts_of(vec![a.clone(), b.clone(), gone.clone()]);
        let told = look().unwrap();
        assert_eq!(
            told,
            [
                (a.clone(), id("a.txt")),
                (b.clone(), id("b.txt")),
                (gone.clone(), None)
            ]
        );
        assert_eq!(look(), None);
        // As many lines as before.
        repo.write("a.txt", "two\n");
        assert_eq!(look().unwrap()[0], (a, id("a.txt")));
        // Back to what is committed, which is in no list.
        repo.git(&["checkout", "-q", "a.txt"]);
        assert_eq!(look().unwrap()[0].1, id("a.txt"));
        repo.remove("b.txt");
        assert_eq!(look().unwrap()[1], (b, None));
    }

    #[test]
    fn the_files_with_comments_are_from_the_root_in_a_folder_of_the_repository_too()
    {
        let repo = Repo::with(&["a.txt", "in/b.txt"]);
        let core_rpc = CoreRpcHandler::new();
        let reviews = Arc::new(Reviews::default());
        reviews.want(Some(ReviewBase::Automatic));
        let files = ["a.txt", "in/b.txt"].map(str::to_string);
        reviews.tell_texts_of(files.to_vec());
        reviews.look(&repo.folder.path().join("in"), &core_rpc);
        let told = core_rpc.rx().try_iter().find_map(|rpc| match rpc {
            CoreRpc::Notification(rpc) => match *rpc {
                CoreNotification::Review { texts, .. } => Some(texts),
                _ => None,
            },
            _ => None,
        });
        let id = |name: &str| {
            fs::read(repo.folder.path().join(name))
                .ok()
                .map(|text| text_id(&text))
        };
        let wanted = files.map(|name| (name.clone(), id(&name)));
        assert_eq!(told.unwrap(), wanted);
    }

    #[test]
    fn a_file_of_the_list_has_the_ids_of_its_texts() {
        let mut repo = Repo::new();
        let picture = |n: u8| [b"\x89PNG\0", &[n; 40][..]].concat();
        let large = |word: &str| word.repeat(LARGEST_COUNTED as usize / 4 + 9);
        repo.write("text", "one\r\ntwo\r\n");
        repo.write("bom", "\u{feff}one\n");
        repo.write("other", b"one \xe9\n");
        repo.write("picture", picture(1));
        repo.write("zero", "one\n\0\n");
        repo.write("large", large("one\n"));
        repo.write("was", lines("was"));
        repo.write("gone", "gone\n");
        repo.commit("first");
        repo.write("text", "one\r\nthree\r\n");
        repo.write("bom", "\u{feff}two\n");
        repo.write("other", b"two \xe9\n");
        repo.write("picture", picture(2));
        repo.write("zero", "two\n\0\n");
        repo.write("large", large("two\n"));
        repo.git(&["mv", "was", "is"]);
        repo.remove("gone");
        repo.write("empty", "");
        let review = repo.against("HEAD");
        let root = repo.folder.path().to_path_buf();
        assert_eq!(review.files.len(), 9);
        for file in &review.files {
            let new = file.diff.path();
            let old = match &file.diff {
                FileDiff::Renamed { old, .. } => old,
                _ => new,
            };
            let name = new.file_name().unwrap().to_str().unwrap();
            let name_in_git = format!("HEAD:./{}", file_name(old));
            let was = repo.run(&["show", &name_in_git], None);
            let was = was.status.success().then_some(was.stdout);
            let bytes = [was, fs::read(new).ok()];
            let ids = bytes.each_ref().map(|of| of.as_deref().map(text_id));
            assert_eq!(file.texts, Some(ids.clone()), "{name}");

            let texts =
                review_texts(&root, Some((old, HEAD)), Some((new, false))).unwrap();
            let has_text = !["other", "picture", "large"].contains(&name);
            for ((text, id), bytes) in texts.into_iter().zip(ids).zip(bytes) {
                let wanted = id.zip(bytes).map(|(id, bytes)| ReviewText {
                    id,
                    text: has_text.then(|| String::from_utf8(bytes).unwrap()),
                });
                assert!(text == wanted, "{name}");
            }
        }
    }

    fn file_name(path: &Path) -> &str {
        path.file_name().unwrap().to_str().unwrap()
    }

    /// Git is told to take it as unchanged, and a person sees what the disk has.
    #[test]
    fn a_file_that_git_leaves_alone_has_the_id_of_its_text_on_disk() {
        for flag in ["--skip-worktree", "--assume-unchanged"] {
            let mut repo = Repo::with(&["a.txt", "b.txt"]);
            repo.write("a.txt", "staged\n");
            repo.git(&["add", "a.txt"]);
            repo.git(&["update-index", flag, "a.txt"]);
            repo.write("a.txt", "on the disk\n");
            let review = repo.against("HEAD");
            let [file] = &review.files[..] else {
                panic!("{flag}: {review:?}");
            };
            let ids = file.texts.as_ref().unwrap();
            assert_eq!(ids[1], Some(text_id(b"on the disk\n")), "{flag}");
            let path = file.diff.path();
            let new = Some((path.as_path(), file.left_out.is_some()));
            let texts =
                review_texts(repo.folder.path(), Some((path, HEAD)), new).unwrap();
            assert_eq!(&texts.map(|of| of.map(|of| of.id)), ids, "{flag}");
        }
    }

    #[test]
    fn what_is_no_file_on_disk_has_an_id_too() {
        let mut repo = Repo::with(&["a.txt", "b.txt"]);
        // One that a sparse checkout leaves out, a repository in this one, and one that is too
        // large to be read.
        repo.write("a.txt", "staged\n");
        repo.git(&["add", "a.txt"]);
        repo.git(&["update-index", "--skip-worktree", "a.txt"]);
        repo.remove("a.txt");
        repo.write("in/c.txt", "c\n");
        let inner = repo.folder.path().join("in");
        let git = |args: &[&str]| {
            let mut all = vec!["-C", inner.to_str().unwrap()];
            all.extend(args);
            repo.git(&all)
        };
        git(&["init", "-q"]);
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "inner"]);
        let commit = git(&["rev-parse", "HEAD"]);
        let huge = repo.folder.path().join("huge");
        let make_huge = |bytes: u64| {
            fs::File::create(&huge).unwrap().set_len(bytes).unwrap();
        };
        make_huge(super::LARGEST_READ + 1);
        let new_of = |review: &Review, name: &str| {
            let is_it = |file: &&ReviewFile| file_name(file.diff.path()) == name;
            let file = review.files.iter().find(is_it).unwrap();
            file.texts.clone().unwrap()[1].clone().unwrap()
        };
        let review = repo.against("HEAD");
        assert_eq!(new_of(&review, "a.txt"), text_id(b"staged\n"));
        assert_eq!(new_of(&review, "in"), commit);
        let before = new_of(&review, "huge");
        let texts =
            review_texts(repo.folder.path(), None, Some((&huge, false))).unwrap();
        let [None, Some(text)] = texts else {
            panic!("{texts:?}");
        };
        assert_eq!(text.id, before);
        let a = repo.folder.path().join("a.txt");
        let texts = review_texts(repo.folder.path(), None, Some((&a, true)));
        assert_eq!(
            texts.unwrap()[1].clone().unwrap().text.as_deref(),
            Some("staged\n")
        );
        make_huge(super::LARGEST_READ + 2);
        let review = repo.against("HEAD");
        assert_ne!(new_of(&review, "huge"), before);
    }

    /// Prints the times of a list with many files, for a person who asks for it.
    #[test]
    #[ignore = "it is slow and measures alone"]
    fn times_of_the_ids_of_many_files() {
        let mut repo = Repo::new();
        let text = |n: usize, word: &str| -> String {
            (0..500)
                .map(|line| format!("{word} {n} {line} of these\n"))
                .collect()
        };
        let name = |n: usize| format!("{}/{n}.txt", n % 50);
        for n in 0..COUNTED_AT_MOST {
            repo.write(&name(n), text(n, "was"));
        }
        repo.commit("first");
        for n in 0..COUNTED_AT_MOST {
            repo.write(&name(n), text(n, "is"));
        }
        thread::sleep(super::ROUNDED_TO * 2);
        for round in ["the first look", "a look after"] {
            let begun = std::time::Instant::now();
            repo.work.ids.begin();
            repo.against("HEAD");
            println!("{round}: {:?}", begun.elapsed());
        }
        repo.work.ids = Default::default();
        let begun = std::time::Instant::now();
        repo.against("HEAD");
        println!("the ids of {COUNTED_AT_MOST} alone: {:?}", begun.elapsed());
    }

    #[test]
    fn a_burst_of_news_makes_two_runs_at_most() {
        let repo = Repo::with(&["a.txt"]);
        let core_rpc = CoreRpcHandler::new();
        let reviews = Arc::new(Reviews::default());
        reviews.want(Some(ReviewBase::Automatic));
        thread::scope(|scope| {
            // As one that runs.
            let runs = reviews.work.lock();
            let look = || reviews.look(repo.folder.path(), &core_rpc);
            let looks: Vec<_> = (0..20).map(|_| scope.spawn(look)).collect();
            while reviews.looks.load(Ordering::SeqCst) < 20 {
                thread::yield_now();
            }
            repo.write("a.txt", "");
            drop(runs);
            looks.into_iter().for_each(|look| look.join().unwrap());
        });
        assert_eq!(reviews.work.lock().runs, 1);
        assert_eq!(heard(&core_rpc), [(ReviewBase::Automatic, 1)]);
    }

    /// As one that is half written each time it is looked at.
    #[test]
    fn a_file_that_changes_as_it_is_read_leaves_the_list_as_it_is() {
        let repo = Repo::with(&["a.txt", "b.txt"]);
        repo.write("a.txt", "one\n");
        repo.write("b.txt", "one\n");
        // One that git has to read to know whether it is another.
        repo.write("c.txt", "one\n");
        repo.git(&["add", "-N", "c.txt"]);
        let folder = repo.folder.path();
        let core_rpc = CoreRpcHandler::new();
        let reviews = Arc::new(Reviews::default());
        reviews.want(Some(ReviewBase::Automatic));
        reviews.look(folder, &core_rpc);
        let told = || {
            let told = core_rpc.rx().try_iter().filter_map(|rpc| match rpc {
                CoreRpc::Notification(rpc) => match *rpc {
                    CoreNotification::Review { review, .. } => {
                        Some(review.map(|review| review.files.len()))
                    }
                    _ => None,
                },
                _ => None,
            });
            told.collect::<Vec<_>>()
        };
        assert_eq!(told(), [Ok(3)]);

        let path = folder.join("c.txt");
        let file = fs::File::options().write(true).open(&path).unwrap();
        let (at_work, is_over) = mpsc::channel::<()>();
        thread::scope(|scope| {
            let _at_work = at_work;
            scope.spawn(|| {
                let is_over = is_over;
                // It takes longer to read than to cut short.
                while is_over.try_recv() != Err(TryRecvError::Disconnected) {
                    file.set_len(8_000_000).unwrap();
                    thread::sleep(Duration::from_millis(1));
                    file.set_len(6).unwrap();
                }
            });
            let until = Instant::now() + Duration::from_secs(20);
            while reviews.work.lock().failed == 0 && Instant::now() < until {
                reviews.look(folder, &core_rpc);
            }
        });
        assert!(reviews.work.lock().failed > 0, "no look failed");
        // Nothing asks for the last look, as nothing is written.
        let until = Instant::now() + Duration::from_secs(20);
        let mut all = told();
        while reviews.work.lock().failing.is_some() && Instant::now() < until {
            thread::sleep(Duration::from_millis(10));
        }
        all.extend(told());
        assert!(all.iter().all(|told| *told == Ok(3)), "{all:?}");
        assert!(reviews.work.lock().failing.is_none(), "it looked again");
    }

    #[test]
    fn where_work_parted_is_not_kept_if_git_could_not_read_all() {
        let mut repo = Repo::with(&["a.txt"]);
        repo.git(&["checkout", "-q", "-b", "base"]);
        repo.commit("of the base");
        repo.git(&["branch", "work"]);
        // The log of `base` has a commit that no branch has.
        let gone = repo.commit("gone");
        repo.git(&["reset", "-q", "--hard", "HEAD~1"]);
        repo.git(&["reset", "-q", "--hard", "main"]);
        repo.commit("another");
        repo.git(&["checkout", "-q", "work"]);
        repo.commit("work");
        let (two, rest) = gone.split_at(2);
        let object = repo.folder.path().join(".git/objects").join(two).join(rest);
        let away = repo.folder.path().join(".git/away");
        fs::rename(&object, &away).unwrap();
        repo.against("base");
        assert_eq!(repo.work.partings.found, 1);
        fs::rename(&away, &object).unwrap();
        for _ in 0..2 {
            repo.against("base");
            assert_eq!(repo.work.partings.found, 2);
        }
    }

    #[test]
    fn a_name_can_be_none_but_an_object_is_away() {
        let repo = Repo::new();
        let git = git2::Repository::open(repo.folder.path()).unwrap();
        assert!(matches!(if_there(git.head()), Ok(None)));
        assert!(matches!(
            if_there(git.find_reference("refs/heads/a")),
            Ok(None)
        ));
        let id = Oid::from_str(&"1".repeat(40)).unwrap();
        assert!(if_there(git.find_commit(id)).is_err());
        assert!(if_there(git.find_blob(id)).is_err());
    }

    #[test]
    fn a_base_whose_commit_is_away_is_not_unknown() {
        let mut repo = Repo::with(&["a.txt"]);
        repo.git(&["checkout", "-q", "-b", "side"]);
        let id = repo.commit("side");
        repo.git(&["tag", "-a", "v1", "-m", "v1"]);
        repo.git(&["tag", "-a", "of-v1", "-m", "of-v1", "v1"]);
        repo.git(&["tag", "plain"]);
        repo.git(&["checkout", "-q", "main"]);
        let (two, rest) = id.split_at(2);
        let object = repo.folder.path().join(".git/objects").join(two).join(rest);
        let away = repo.folder.path().join(".git/away");
        for base in ["side", "plain", "v1", "of-v1"] {
            fs::rename(&object, &away).unwrap();
            let told = repo.review(&ReviewBase::Named(base.to_string()));
            assert!(matches!(told, Err(ReviewError::Git(_))), "{base}: {told:?}");
            fs::rename(&away, &object).unwrap();
            assert!(repo.against(base).commit.is_some(), "{base}");
        }
    }

    fn last_review(
        core_rpc: &CoreRpcHandler,
    ) -> Option<Result<Review, ReviewError>> {
        let reviews = core_rpc.rx().try_iter().filter_map(|rpc| match rpc {
            CoreRpc::Notification(rpc) => match *rpc {
                CoreNotification::Review { review, .. } => Some(review),
                _ => None,
            },
            _ => None,
        });
        reviews.last()
    }

    fn away(repo: &Repo, what: &str) -> [PathBuf; 2] {
        let id = repo.git(&["rev-parse", what]);
        let (two, rest) = id.split_at(2);
        let git = repo.folder.path().join(".git");
        [git.join("objects").join(two).join(rest), git.join("away")]
    }

    #[test]
    fn a_repository_that_git_does_not_have_is_no_failure() {
        let repo = Repo::with(&["a.txt", "b.txt"]);
        repo.git(&["init", "-q", "new"]);
        repo.write("new/c.txt", "no commit has it\n");
        repo.git(&["init", "-q", "inner"]);
        repo.write("inner/b.txt", "b\n");
        repo.git(&["-C", "inner", "add", "b.txt"]);
        repo.git(&["-C", "inner", "commit", "-q", "-m", "b"]);
        repo.git(&["worktree", "add", "-q", ".agents/one"]);
        // In the place of a file too.
        repo.remove("b.txt");
        repo.git(&["worktree", "add", "-q", "b.txt"]);
        for base in [ReviewBase::Automatic, ReviewBase::Named("HEAD".into())] {
            let core_rpc = CoreRpcHandler::new();
            let reviews = Arc::new(Reviews::default());
            reviews.want(Some(base.clone()));
            reviews.look(repo.folder.path(), &core_rpc);
            let review = last_review(&core_rpc).unwrap().unwrap();
            let of_repositories = review.files.iter().filter(|of| of.is_repository);
            assert_eq!(of_repositories.count(), 4, "{review:?}");
            assert!(!reviews.work.lock().seen.has_failed, "{base:?}");
            assert!(!reviews.is_to_look_again.load(Ordering::SeqCst), "{base:?}");
        }
    }

    #[test]
    fn a_text_without_its_id_is_a_failure() {
        let mut repo = Repo::with(&["a.txt", "b.txt"]);
        let [object, away] = away(&repo, "HEAD:b.txt");
        repo.remove("b.txt");
        let expected = repo.against("HEAD");
        assert!(expected.files[0].texts.is_some());
        // Its lines are known by then.
        repo.work.ids = super::Ids::default();
        fs::rename(&object, &away).unwrap();
        assert_eq!(repo.against("HEAD").files[0].texts, None);
        assert!(repo.work.seen.has_failed);
        fs::rename(&away, &object).unwrap();
        assert_eq!(repo.against("HEAD"), expected);
        assert!(!repo.work.seen.has_failed);
    }

    #[test]
    fn what_failed_before_is_no_failure_of_a_review_that_ends_early() {
        let mut repo = Repo::with(&["a.txt"]);
        let [object, _] = away(&repo, "HEAD:a.txt");
        repo.write("a.txt", "one\n");
        fs::remove_file(object).unwrap();
        let git = repo.folder.path().join(".git");
        let id = "1".repeat(40);
        for (base, is_there) in [("none", true), ("HEAD", false)] {
            repo.against("HEAD");
            assert!(repo.work.seen.has_failed);
            assert!(repo.review(&ReviewBase::Named(id.clone())).is_err());
            assert!(repo.work.partings.is_guess);
            repo.against("HEAD");
            assert!(!repo.work.partings.is_guess);
            assert!(repo.work.seen.has_failed);
            if !is_there {
                assert!(repo.review(&ReviewBase::Named(id.clone())).is_err());
                repo.work.seen.has_failed = true;
                fs::rename(&git, repo.folder.path().join("git")).unwrap();
            }
            let told = repo.review(&ReviewBase::Named(base.into()));
            let expected = match is_there {
                true => ReviewError::UnknownBase(base.into()),
                false => ReviewError::NoRepository,
            };
            assert_eq!(told, Err(expected));
            assert!(!repo.work.seen.has_failed, "{base}");
            assert!(!repo.work.partings.is_guess, "{base}");
        }
    }

    #[test]
    fn a_default_branch_is_one_though_its_commit_is_away() {
        let repo = Repo::with(&["a.txt"]);
        let git = git2::Repository::open(repo.folder.path()).unwrap();
        let [object, away] = away(&repo, "main");
        assert!(!super::is_on_a_branch_of_its_own(&git));
        fs::rename(&object, &away).unwrap();
        let git = git2::Repository::open(repo.folder.path()).unwrap();
        assert!(!super::is_on_a_branch_of_its_own(&git));
        fs::rename(&away, &object).unwrap();
        repo.git(&["checkout", "-q", "-b", "own"]);
        fs::rename(&object, &away).unwrap();
        let git = git2::Repository::open(repo.folder.path()).unwrap();
        assert!(super::is_on_a_branch_of_its_own(&git));
    }

    /// The review itself does not read it again.
    #[test]
    fn a_branch_that_cannot_be_read_is_looked_at_again_and_logged_once() {
        let repo = Repo::with(&["a.txt"]);
        let core_rpc = CoreRpcHandler::new();
        let reviews = Arc::new(Reviews::default());
        reviews.want(Some(ReviewBase::Automatic));
        let look = || reviews.look(repo.folder.path(), &core_rpc);
        look();
        let (_log, lines) = lines_in_the_log();
        repo.write(".git/packed-refs", "no refs\n");
        assert!(!reviews.is_to_look_again.load(Ordering::SeqCst));
        look();
        assert!(last_review(&core_rpc).unwrap().is_ok());
        assert_eq!(lines(), 1);
        assert!(reviews.is_to_look_again.load(Ordering::SeqCst));
        (0..3).for_each(|_| look());
        assert_eq!(lines(), 1);
    }

    #[test]
    fn the_piece_of_work_is_told_once_it_can_be_read() {
        let repo = Repo::with(&["a.txt"]);
        repo.git(&["checkout", "-q", "--detach"]);
        let [object, away] = away(&repo, "HEAD");
        let core_rpc = CoreRpcHandler::new();
        let reviews = Arc::new(Reviews::default());
        fs::rename(&object, &away).unwrap();
        reviews.look(repo.folder.path(), &core_rpc);
        assert_eq!(core_rpc.rx().try_iter().count(), 0);
        fs::rename(&away, &object).unwrap();
        let rpc = core_rpc.rx().recv_timeout(Duration::from_secs(20));
        let Ok(CoreRpc::Notification(rpc)) = rpc else {
            panic!("nothing is told");
        };
        assert!(matches!(
            *rpc,
            CoreNotification::PieceOfWork { work: Some(_), .. }
        ));
        thread::sleep(Duration::from_millis(100));
        assert!(!reviews.is_to_look_again.load(Ordering::SeqCst));
    }

    /// What is told of a base that was chosen can be a guess without any error.
    #[test]
    fn a_guess_about_a_chosen_base_is_looked_at_again_by_time() {
        let repo = Repo::with(&["a.txt"]);
        // In the same second git walks them in any order.
        let began = super::seconds_since_1970() - 3600;
        let middle = (0..30).map(|n| {
            let args = ["commit", "-q", "--allow-empty", "-m", "main"];
            let mut commit = repo.command(&args, None);
            commit.env("GIT_COMMITTER_DATE", format!("{} +0000", began + n * 60));
            assert!(commit.start_for_output().unwrap().status.success());
            repo.git(&["rev-parse", "HEAD"])
        });
        let middle: Vec<_> = middle.collect();
        repo.git(&["checkout", "-q", "-b", "base"]);
        repo.write("x.txt", lines("x.txt"));
        let x = repo.commit("x");
        repo.git(&["checkout", "-q", "-b", "work"]);
        repo.write("w.txt", lines("w.txt"));
        repo.commit("w");
        repo.git(&["checkout", "-q", "base"]);
        repo.git(&["reset", "-q", "--hard", "main~20"]);
        repo.git(&["merge", "-q", "--ff-only", "main"]);
        repo.commit("z");
        repo.git(&["checkout", "-q", "work"]);
        let folder = repo.folder.path();
        let away = folder.join(".git/away");
        for (base, id) in [("refs/heads/base", &middle[14]), (x.as_str(), &x)] {
            let base = ReviewBase::Named(base.to_string());
            let begin = || {
                let core_rpc = CoreRpcHandler::new();
                let reviews = Arc::new(Reviews::default());
                reviews.want(Some(base.clone()));
                reviews.look(folder, &core_rpc);
                (reviews, core_rpc)
            };
            let expected = last_review(&begin().1);
            assert!(matches!(expected, Some(Ok(_))));
            let (two, rest) = id.split_at(2);
            let object = folder.join(".git/objects").join(two).join(rest);
            fs::rename(&object, &away).unwrap();
            let (reviews, core_rpc) = begin();
            let mut told = last_review(&core_rpc);
            assert!(told.is_some() && told != expected, "{base:?} {told:#?}");
            assert!(!matches!(told, Some(Err(ReviewError::Git(_)))), "{told:?}");
            fs::rename(&away, &object).unwrap();
            let end = Instant::now() + Duration::from_secs(20);
            while told != expected {
                assert!(Instant::now() < end, "{base:?}: {told:#?}");
                thread::sleep(Duration::from_millis(10));
                told = last_review(&core_rpc).or(told);
            }
            let runs = reviews.work.lock().runs;
            thread::sleep(Duration::from_millis(2500));
            assert_eq!(reviews.work.lock().runs, runs, "{base:?}: it has ended");
        }
    }

    /// Nothing is written and nobody asks for a look.
    #[test]
    fn what_could_not_be_read_is_looked_at_again_by_time() {
        // On a branch that `main` has picked, with a file that is written, and one that is renamed.
        let repo = Repo::with(&["a.txt", "b.txt"]);
        repo.git(&["checkout", "-q", "-b", "picked"]);
        repo.write("c.txt", lines("c.txt"));
        repo.commit("picked");
        repo.git(&["checkout", "-q", "main"]);
        repo.write("d.txt", lines("d.txt"));
        repo.commit("more");
        repo.git(&["cherry-pick", "picked"]);
        repo.git(&["checkout", "-q", "-b", "own"]);
        repo.write("f.txt", lines("f.txt"));
        repo.commit("own");
        repo.git(&["checkout", "-q", "picked"]);
        repo.write("a.txt", lines("a.txt") + "more\n");
        repo.rename("b.txt", "e.txt");
        repo.write("e.txt", lines("b.txt") + "more\n");
        let folder = repo.folder.path();
        let last = last_review;
        let begin = |base: &ReviewBase| {
            let core_rpc = CoreRpcHandler::new();
            let reviews = Arc::new(Reviews::default());
            reviews.want(Some(base.clone()));
            reviews.look(folder, &core_rpc);
            (reviews, core_rpc)
        };
        let automatic = ReviewBase::Automatic;
        let named = ReviewBase::Named("main".into());
        // The last two are away for longer than an error takes to be told.
        for (branch, base, what) in [
            ("picked", &automatic, "HEAD:a.txt"),
            ("picked", &automatic, "HEAD:b.txt"),
            ("picked", &automatic, "main^:d.txt"),
            ("own", &automatic, "main"),
            ("picked", &automatic, "HEAD^{tree}"),
            ("picked", &named, "main"),
        ] {
            repo.git(&["checkout", "-q", branch]);
            let (_, core_rpc) = begin(base);
            let expected = last(&core_rpc).unwrap();
            assert!(expected.is_ok());
            let id = repo.git(&["rev-parse", what]);
            let (two, rest) = id.split_at(2);
            let object = folder.join(".git/objects").join(two).join(rest);
            let away = folder.join(".git/away");
            fs::rename(&object, &away).unwrap();
            let (reviews, core_rpc) = begin(base);
            let mut told = last(&core_rpc);
            let end = Instant::now() + Duration::from_secs(30);
            while !told.as_ref().is_some_and(|told| *told != expected) {
                assert!(Instant::now() < end, "{what}: no fault is told");
                thread::sleep(Duration::from_millis(10));
                told = last(&core_rpc).or(told);
            }
            fs::rename(&away, &object).unwrap();
            while told.as_ref() != Some(&expected) {
                assert!(Instant::now() < end, "{what}: {told:#?}");
                thread::sleep(Duration::from_millis(10));
                told = last(&core_rpc).or(told);
            }
            let runs = reviews.work.lock().runs;
            thread::sleep(Duration::from_millis(2500));
            assert_eq!(reviews.work.lock().runs, runs, "{what}: it has ended");
        }
    }

    #[test]
    fn a_file_that_is_never_read_is_looked_at_seldom_and_logged_once() {
        let repo = Repo::with(&["a.txt"]);
        let id = repo.git(&["rev-parse", "HEAD:a.txt"]);
        let (two, rest) = id.split_at(2);
        repo.remove(&format!(".git/objects/{two}/{rest}"));
        let core_rpc = CoreRpcHandler::new();
        let reviews = Arc::new(Reviews::default());
        reviews.want(Some(ReviewBase::Automatic));
        let look = || reviews.look(repo.folder.path(), &core_rpc);
        let (_log, lines) = lines_in_the_log();
        repo.write("a.txt", "one\n");
        look();
        let first = lines();
        assert!(first > 0);
        // Of many looks with news one alone asks for the next.
        (0..20).for_each(|_| look());
        assert_eq!(lines(), first);
        let runs = || reviews.work.lock().runs;
        let before = runs();
        thread::sleep(Duration::from_secs(5));
        assert!(runs() - before <= 3, "{}", runs() - before);
        let end = Instant::now() + Duration::from_secs(30);
        while runs() - before < 2 {
            assert!(Instant::now() < end, "it goes on");
            thread::sleep(Duration::from_millis(10));
        }

        reviews.want(None);
        thread::sleep(Duration::from_millis(2500));
        let before = runs();
        thread::sleep(Duration::from_millis(2500));
        assert_eq!(runs(), before, "no review is wanted");

        // Nor does that which has no name for the work fill the log.
        repo.write(".git/HEAD", "no head\n");
        look();
        let first = lines();
        (0..5).for_each(|_| look());
        assert_eq!(lines(), first);
        // One that was right between is another one.
        repo.write(".git/HEAD", "ref: refs/heads/main\n");
        look();
        let first = lines();
        repo.write(".git/HEAD", "no head\n");
        look();
        let again = lines();
        assert!(again > first);
    }

    #[test]
    fn an_error_that_stays_is_told_after_a_while() {
        let repo = Repo::with(&["a.txt"]);
        let core_rpc = CoreRpcHandler::new();
        let reviews = Arc::new(Reviews::default());
        reviews.want(Some(ReviewBase::Automatic));
        reviews.look(repo.folder.path(), &core_rpc);
        assert_eq!(heard(&core_rpc), [(ReviewBase::Automatic, 0)]);
        repo.write(".git/index", "no index");
        let begun = Instant::now();
        reviews.look(repo.folder.path(), &core_rpc);
        let rpc = loop {
            let end = begun + Duration::from_secs(20);
            match core_rpc.rx().recv_deadline(end).expect("it is told") {
                CoreRpc::Notification(rpc) => match *rpc {
                    CoreNotification::Review { review, .. } => break review,
                    _ => continue,
                },
                _ => continue,
            }
        };
        assert!(matches!(rpc, Err(ReviewError::Git(_))), "{rpc:?}");
        assert!(begun.elapsed() >= super::STAYS, "{:?}", begun.elapsed());
    }

    /// There is no difference beside that of the lines, and no file is read again for its id.
    #[test]
    fn what_work_is_known_by_costs_what_was_written() {
        let mut repo = Repo::with(&["a.txt", "b.txt"]);
        repo.git(&["checkout", "-q", "-b", "work"]);
        repo.write("a.txt", "one\n");
        repo.write("picture", "\0one");
        repo.commit("work");
        repo.write("b.txt", "one\n");
        repo.write("late", "\0one");
        let read = |repo: &mut Repo| {
            thread::sleep(super::ROUNDED_TO * 2);
            let automatic = ReviewBase::Automatic;
            let review = repo.review(&automatic).unwrap();
            assert!(review.content.is_some());
            let seen = &repo.work.seen;
            (seen.counted, seen.on_disk.hashed)
        };
        let first = read(&mut repo);
        assert_eq!(first, (4, 2));
        assert_eq!(read(&mut repo), first);
        repo.write("b.txt", "two\n");
        assert_eq!(read(&mut repo), (5, 3));
        repo.write("late", "\0two");
        assert_eq!(read(&mut repo), (6, 4));
    }

    /// Each change of a file gives another value than all before it, on disk, committed, and from a
    /// branch that is not checked out. Not so on macOS and Windows for a file that has another name by
    /// the case of its letters alone: libgit2 has no rename there as long as it is checked out.
    #[test]
    fn work_is_known_by_each_kind_of_change() {
        type Change = fn(&Repo);
        let changes: [(&str, Change); 10] = [
            ("a renamed file", |repo| repo.rename("a.txt", "c.txt")),
            ("the other one, to that name", |repo| {
                repo.write("a.txt", lines("same"));
                repo.rename("b.txt", "c.txt");
            }),
            ("renamed, and with a line more", |repo| {
                repo.write("c.txt", lines("same") + "more\n");
            }),
            ("without the end of that line", |repo| {
                repo.write("c.txt", lines("same") + "more");
            }),
            ("a picture", |repo| repo.write("picture", "\0one")),
            ("another", |repo| repo.write("picture", "\0two")),
            ("a large one", |repo| {
                let large = vec![0; LARGEST_HASHED as usize + 1];
                repo.write("large", large);
            }),
            ("a larger one", |repo| {
                let large = vec![0; LARGEST_HASHED as usize + 2];
                repo.write("large", large);
            }),
            ("an empty one", |repo| repo.write("empty", "")),
            ("one that git is to be told of", |repo| {
                repo.write("late", "late\n");
                repo.git(&["add", "-N", "late"]);
            }),
        ];
        let mut repo = Repo::new();
        repo.write("a.txt", lines("same"));
        repo.write("b.txt", lines("same"));
        let first = repo.commit("first");
        let mut known: Vec<(&str, String)> = Vec::new();
        for (what, change) in changes {
            change(&repo);
            let value = repo.known_by(&first, what);
            let same = known.iter().find(|(_, of)| *of == value);
            assert!(same.is_none(), "{what}: as {same:?}");
            known.push((what, value));
        }
    }

    #[cfg(unix)]
    #[test]
    fn work_is_known_by_the_modes_of_its_files() {
        use std::os::unix::fs::PermissionsExt;
        let mut repo = Repo::with(&["a.txt", "b.txt"]);
        let first = repo.git(&["rev-parse", "HEAD"]);
        repo.rename("a.txt", "c.txt");
        repo.write("b.txt", "\0one");
        let mut known = vec![repo.known_by(&first, "renamed")];
        for name in ["c.txt", "b.txt"] {
            let path = repo.folder.path().join(name);
            for mode in [0o755, 0o644] {
                let mode = fs::Permissions::from_mode(mode);
                fs::set_permissions(&path, mode).unwrap();
                known.push(repo.known_by(&first, name));
            }
        }
        assert!(known[0] != known[1] && known[2] != known[3]);
        assert!(known[0] == known[2] && known[2] == known[4]);

        let head = repo.git(&["rev-parse", "HEAD"]);
        let before = repo.content(&first, &head)[0].state.clone();
        let mode = fs::Permissions::from_mode(0o755);
        fs::set_permissions(repo.folder.path().join("b.txt"), mode).unwrap();
        assert_ne!(repo.content(&first, &head)[0].state, before);
    }

    /// As that of Git LFS, whose content is not what a commit has: this one keeps an id alone.
    #[test]
    fn a_file_of_a_filter_is_known_by_what_the_commit_has() {
        let mut repo = Repo::with(&["a.txt"]);
        repo.git(&["config", "filter.ids.clean", "git hash-object --stdin"]);
        repo.write(".gitattributes", "*.big filter=ids\n");
        repo.write("first.big", "\0the first");
        let first = repo.commit("first");
        repo.write("first.big", "\0another than the first");
        repo.write("new.big", "\0new");
        repo.write("text.big", lines("text"));
        repo.commit("work");
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
        let review = repo.assert_is_gits(&first, "of a filter");
        assert_eq!(repo.told(&review)["new.big"], ('A', None, Some((1, 0))));
        repo.known_by(&first, "of a filter");
        repo.write("a.txt", "beside it\n");
        repo.known_by(&first, "beside it");
    }

    #[test]
    fn line_ends_that_git_converts_are_none_of_what_work_is_known_by() {
        let mut repo = Repo::new();
        repo.write(".gitattributes", "*.txt text eol=crlf\n*.bin text=auto\n");
        repo.write("a.txt", "one\r\ntwo\r\n");
        let first = repo.commit("first");
        repo.write("a.txt", "one\r\nthree\r\n");
        repo.write("new.txt", "new\r\n");
        repo.write("new.bin", "\0one\r\n");
        let state = |repo: &mut Repo| {
            let (_, all) = repo.second_opinion(&first);
            repo.content(&first, &all)[0].state.clone()
        };
        let with = state(&mut repo);
        repo.write("a.txt", "one\nthree\n");
        assert_eq!(state(&mut repo), with);
        repo.write("a.txt", "one\r\nthree\r\n");
        let known = repo.known_by(&first, "with \\r");
        repo.write("a.txt", "one\nthree\n");
        repo.write("new.txt", "new\n");
        assert_eq!(repo.known_by(&first, "without"), known);
    }

    #[test]
    fn a_repository_in_it_is_known_by_its_commit_and_a_worktree_of_it_not() {
        let mut repo = Repo::with(&["a.txt"]);
        let first = repo.git(&["rev-parse", "HEAD"]);
        repo.write("b.txt", "b\n");
        repo.commit("work");
        let known = repo.known_by(&first, "alone");
        repo.git(&["worktree", "add", "-q", "tree", "-b", "of-the-tree"]);
        let commit = Some(Oid::from_str(&first).unwrap());
        let content = |repo: &mut Repo| {
            let files = WorkspaceRepository::open(repo.folder.path()).unwrap();
            let seen = &mut repo.work.seen;
            let changed = changed_work(&files, commit, Now::Disk, seen, None);
            changed.unwrap().content.unwrap()
        };
        let head = repo.git(&["rev-parse", "HEAD"]);
        let with_tree = content(&mut repo);
        assert_eq!(with_tree.lines, known);
        let state = repo.content(&first, &head)[1].state.clone();
        assert_eq!(with_tree.state, state, "nothing is written");

        repo.git(&["worktree", "remove", "--force", "tree"]);
        repo.git(&["init", "-q", "other"]);
        let commit = |repo: &Repo| {
            let of_it = |args: &[&str]| repo.git(&[&["-C", "other"], args].concat());
            of_it(&["add", "-A"]);
            of_it(&["commit", "-q", "--allow-empty", "-m", "other"]);
        };
        repo.write("other/c.txt", "c\n");
        commit(&repo);
        let one = content(&mut repo);
        commit(&repo);
        let two = content(&mut repo);
        assert!(one.lines != known && one.lines != two.lines);
        assert!(one.state != state && one.state != two.state);
        let head = repo.commit("with it");
        let committed = repo.content(&first, &head);
        assert!(
            committed.iter().all(|of| of.lines == two.lines),
            "{committed:?}"
        );
    }

    #[test]
    fn a_worktree_of_the_repository_inside_it_is_no_new_repository() {
        let mut repo = Repo::with(&["a.txt"]);
        let first = repo.git(&["rev-parse", "HEAD"]);
        repo.git(&[
            "worktree",
            "add",
            "-q",
            ".claude/worktrees/inner",
            "-b",
            "inner",
        ]);
        let review = repo.against(&first);
        assert_eq!(review.files, [], "it is no file of this one");
        assert_eq!(repo.told(&review), BTreeMap::new());

        // A repository of its own in it is still one.
        repo.git(&["worktree", "remove", "--force", ".claude/worktrees/inner"]);
        repo.git(&["init", "-q", "tools/inner"]);
        repo.write("tools/inner/b.txt", "b\n");
        repo.git(&["-C", "tools/inner", "add", "b.txt"]);
        repo.git(&["-C", "tools/inner", "commit", "-q", "-m", "b"]);
        let review = repo.against(&first);
        assert_eq!(review.files.len(), 1);
        assert!(review.files[0].is_repository, "{review:?}");
    }

    #[test]
    fn a_file_that_git_takes_for_unchanged_is_known_as_that() {
        let mut repo = Repo::with(&["a.txt", "b.txt"]);
        let first = repo.git(&["rev-parse", "HEAD"]);
        repo.write("a.txt", "work\n");
        let head = repo.commit("work");
        let before = repo.content(&first, &head);
        assert_eq!(before[0], before[1]);
        repo.git(&["update-index", "--skip-worktree", "a.txt", "b.txt"]);
        repo.write("a.txt", "on disk\n");
        repo.remove("b.txt");
        assert_eq!(repo.content(&first, &head), before);
        repo.git(&["update-index", "--no-skip-worktree", "a.txt", "b.txt"]);
        let then = repo.content(&first, &head);
        assert!(
            then[0].lines != before[0].lines && then[0].state != before[0].state
        );

        repo.write("b.txt", lines("b.txt"));
        let there = repo.content(&first, &head)[0].state.clone();
        assert_ne!(there, then[0].state, "it was not on disk");

        // Staged, and then not there as in a sparse checkout.
        repo.git(&["add", "-A"]);
        let staged = repo.content(&first, &head)[0].clone();
        repo.git(&["update-index", "--skip-worktree", "a.txt"]);
        repo.remove("a.txt");
        assert_eq!(repo.content(&first, &head)[0], staged);
    }

    /// The parting commit is worked out again only when one of the two is another.
    #[test]
    fn what_was_found_is_kept_for_as_long_as_it_holds() {
        let mut repo = Repo::with(&["a.txt", "b.txt"]);
        repo.git(&["checkout", "-q", "-b", "work"]);
        repo.write("a.txt", "one\n");
        repo.write("b.txt", "one\n");
        let commit = repo.commit("work");
        thread::sleep(super::ROUNDED_TO * 2);
        repo.against("main");
        let of = |repo: &Repo| (repo.work.partings.found, repo.work.seen.counted);
        let first = of(&repo);
        assert_eq!(first, (1, 2));
        repo.against("main");
        assert_eq!(of(&repo), first);
        repo.write("a.txt", "two\n");
        repo.against("main");
        assert_eq!(of(&repo), (1, 3), "one file was written");
        repo.git(&["commit", "-q", "--allow-empty", "-m", "more"]);
        repo.against("main");
        assert_eq!(of(&repo).0, 2, "HEAD has moved");
        repo.git(&["branch", "-f", "main", &commit]);
        repo.against("main");
        assert_eq!(of(&repo).0, 3, "main has moved");
    }
}
