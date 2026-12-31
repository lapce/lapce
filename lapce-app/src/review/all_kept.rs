//! What all windows of a Lapce keep of reviews, the comments or the marks, one state for each piece
//! of work, and their way to the disk.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque, hash_map::Entry},
    path::{Path, PathBuf},
    rc::Rc,
    thread,
    time::{Duration, Instant},
};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};
use floem::reactive::{Scope, SignalGet, SignalWith};
use floem_store::Store;
use lapce_rpc::source_control::{PieceOfWork, WorkBefore, WorkName};

use super::{
    comment::now,
    kept_folder::{Kept, KeptFolder, Texts},
};

/// How long a change waits for others that come right after it.
const WRITE_AFTER: Duration = Duration::from_millis(500);

/// How long what could not be written waits.
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(5);

/// The machine, the repository's common folder on it, and the name of the work.
type Key = (String, PathBuf, WorkName);

type Ask = Box<dyn FnOnce() + Send>;

type Answer<T> = Box<dyn FnOnce((Vec<T>, Texts)) + Send>;

enum ToDisk<T: Kept> {
    Open {
        key: Key,
        before: Vec<WorkBefore>,
        answer: Answer<T>,
    },
    /// Something was changed. What is to be written is asked for a little later.
    Changed(Ask),
    Write(Key, Box<Write<T>>),
    Flush(Sender<()>),
}

struct Write<T: Kept> {
    change: T::Change,
    answer: Answer<T>,
}

pub struct AllKept<T: Kept> {
    folder: Rc<Path>,
    scope: Scope,
    works: Rc<RefCell<HashMap<Key, WorkKept<T>>>>,
    to_disk: Sender<ToDisk<T>>,
}

/// What is kept of one piece of work, which all windows on it share.
pub struct WorkKept<T: Kept> {
    key: Key,
    folder: KeptFolder<T>,
    scope: Scope,
    all: Store<Option<Vec<T>>>,
    /// Whether what was changed is still to be sent to the disk.
    is_due: Rc<Cell<bool>>,
    /// How many times something was changed.
    changes: Rc<Cell<u64>>,
    pub(super) beside: Rc<RefCell<T::Beside>>,
    /// What the work came from, as it was told last.
    before: Rc<RefCell<Vec<WorkBefore>>>,
    to_disk: Sender<ToDisk<T>>,
}

impl<T: Kept> Clone for AllKept<T> {
    fn clone(&self) -> Self {
        Self {
            folder: self.folder.clone(),
            scope: self.scope,
            works: self.works.clone(),
            to_disk: self.to_disk.clone(),
        }
    }
}

impl<T: Kept> Clone for WorkKept<T> {
    fn clone(&self) -> Self {
        Self {
            key: self.key.clone(),
            folder: self.folder.clone(),
            scope: self.scope,
            all: self.all,
            is_due: self.is_due.clone(),
            changes: self.changes.clone(),
            beside: self.beside.clone(),
            before: self.before.clone(),
            to_disk: self.to_disk.clone(),
        }
    }
}

impl<T: Kept> AllKept<T> {
    /// One that keeps them in `folder`.
    pub fn new(folder: PathBuf) -> Self {
        let (to_disk, jobs) = unbounded();
        let thread = thread::Builder::new().name(format!("Review {}", T::NAME));
        let its_folder = folder.clone();
        let run = move || run::<T>(&its_folder, &jobs, TRY_AGAIN_AFTER);
        if let Err(err) = thread.spawn(run) {
            tracing::error!("{err:?}");
        }
        Self {
            folder: folder.into(),
            scope: Scope::new(),
            works: Rc::default(),
            to_disk,
        }
    }

    /// Those of `work` on `machine`, whose clock had `clock` as this was told.
    pub fn open(
        &self,
        machine: String,
        work: &PieceOfWork,
        clock: i64,
    ) -> WorkKept<T> {
        let key = (machine, work.repository.clone(), work.name.clone());
        // What is opened can take those of other work.
        self.write();
        let kept = match self.works.borrow_mut().entry(key.clone()) {
            Entry::Occupied(known) => {
                let known = known.get().clone();
                let has_any = known.all.with_untracked(|all| {
                    all.as_ref().is_some_and(|all| !all.is_empty())
                });
                if has_any || *known.before.borrow() == work.before {
                    return known;
                }
                known
            }
            Entry::Vacant(entry) => entry
                .insert(WorkKept {
                    key: key.clone(),
                    folder: folder_of(&self.folder, &key),
                    scope: self.scope,
                    all: self.scope.enter(|| Store::new(None)),
                    is_due: Rc::default(),
                    changes: Rc::default(),
                    beside: Rc::default(),
                    before: Rc::default(),
                    to_disk: self.to_disk.clone(),
                })
                .clone(),
        };
        kept.before.replace(work.before.clone());
        let ahead = now() / 1000 - clock;
        let mut before = work.before.clone();
        for step in &mut before {
            step.until += ahead;
        }
        let answer = kept.answer();
        kept.send(ToDisk::Open {
            key,
            before,
            answer,
        });
        kept
    }

    /// Waits till all that was changed is on disk, or cannot be written.
    pub fn flush(&self) {
        self.write();
        let (is_done, done) = unbounded();
        if self.to_disk.send(ToDisk::Flush(is_done)).is_ok() {
            let _ = done.recv();
        }
    }

    fn write(&self) {
        for work in self.works.borrow().values() {
            work.write();
        }
    }
}

impl<T: Kept> WorkKept<T> {
    /// Whether both are those of the same piece of work.
    pub fn is_same(&self, other: &Self) -> bool {
        self.key == other.key
    }

    /// None till they are read.
    pub fn all(&self) -> Store<Option<Vec<T>>> {
        self.all
    }

    pub fn work(&self) -> &WorkName {
        &self.key.2
    }

    /// The one that lasts as long as they are kept.
    pub(super) fn scope(&self) -> Scope {
        self.scope
    }

    /// Where they are on the disk.
    pub(super) fn folder(&self) -> &KeptFolder<T> {
        &self.folder
    }

    /// Has the disk get what was changed, within a second.
    pub(super) fn has_changed(&self) {
        self.changes.set(self.changes.get() + 1);
        if self.is_due.replace(true) {
            return;
        }
        let work = self.clone();
        let ask = self.scope.create_sender(move |()| work.write());
        self.send(ToDisk::Changed(Box::new(move || ask(()))));
    }

    /// Sends them to the disk, if there is a change since that was done last.
    pub fn write(&self) {
        if !self.is_due.replace(false) {
            return;
        }
        let change = self.all.with_untracked(|all| {
            let all = all.as_deref().unwrap_or_default();
            T::to_write(all, &mut self.beside.borrow_mut())
        });
        let answer = self.answer();
        self.send(ToDisk::Write(
            self.key.clone(),
            Box::new(Write { change, answer }),
        ));
    }

    /// Takes in what is on disk. More can have been changed here since that was asked for.
    fn answer(&self) -> Answer<T> {
        let (all, beside) = (self.all, self.beside.clone());
        let (changes, asked_at) = (self.changes.clone(), self.changes.get());
        Box::new(self.scope.create_sender(
            move |(on_disk, texts): (Vec<T>, Texts)| {
                let has_changed = changes.get() != asked_at;
                let ours = all.get_untracked().unwrap_or_default();
                let beside = &mut beside.borrow_mut();
                let now = T::taken_in(ours, on_disk, has_changed, beside, texts);
                all.patch(Some(now));
            },
        ))
    }

    fn send(&self, job: ToDisk<T>) {
        if self.to_disk.send(job).is_err() {
            tracing::error!("Review {} are not written any more", T::NAME);
        }
    }
}

struct Waiting<T: Kept> {
    /// What to ask for, and when.
    asks: VecDeque<(Instant, Ask)>,
    /// What could not be written, and when to try again.
    writes: HashMap<Key, Box<Write<T>>>,
    try_again: Option<Instant>,
    try_again_after: Duration,
}

fn run<T: Kept>(
    folder: &Path,
    jobs: &Receiver<ToDisk<T>>,
    try_again_after: Duration,
) {
    let mut waiting = Waiting {
        asks: VecDeque::new(),
        writes: HashMap::new(),
        try_again: None,
        try_again_after,
    };
    loop {
        let job = match waiting.till() {
            Some(till) => jobs.recv_deadline(till),
            None => jobs.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match job {
            Ok(ToDisk::Changed(ask)) => {
                waiting.asks.push_back((Instant::now() + WRITE_AFTER, ask));
            }
            Ok(ToDisk::Write(key, write)) => {
                waiting.add(key, write);
                waiting.write_all(folder);
            }
            Ok(ToDisk::Open {
                key,
                before,
                answer,
            }) => {
                // It can take those of other work that are still on their way.
                waiting.write_all(folder);
                let folder = folder_of::<T>(folder, &key);
                match folder.open(&key.2, &before) {
                    Ok(read) => answer(read),
                    Err(err) => {
                        tracing::error!(
                            "Review {} cannot be read: {err:?}",
                            T::NAME
                        );
                        answer(Default::default());
                    }
                }
            }
            Ok(ToDisk::Flush(is_done)) => {
                waiting.write_all(folder);
                let _ = is_done.send(());
            }
            Err(RecvTimeoutError::Timeout) => waiting.go_on(folder),
            Err(RecvTimeoutError::Disconnected) => {
                waiting.write_all(folder);
                return;
            }
        }
    }
}

impl<T: Kept> Waiting<T> {
    fn add(&mut self, key: Key, mut write: Box<Write<T>>) {
        if let Some(before) = self.writes.remove(&key) {
            write.change = T::both(before.change, write.change);
        }
        self.writes.insert(key, write);
    }

    fn till(&self) -> Option<Instant> {
        let ask = self.asks.front().map(|(at, _)| *at);
        ask.into_iter().chain(self.try_again).min()
    }

    fn go_on(&mut self, folder: &Path) {
        let now = Instant::now();
        while let Some((_, ask)) = self.asks.pop_front_if(|(at, _)| *at <= now) {
            ask();
        }
        if self.try_again.is_some_and(|at| at <= now) {
            self.write_all(folder);
        }
    }

    fn write_all(&mut self, folder: &Path) {
        self.try_again = None;
        for (key, write) in std::mem::take(&mut self.writes) {
            match folder_of::<T>(folder, &key).join(&key.2, &write.change) {
                Ok(on_disk) => (write.answer)(on_disk),
                Err(err) => {
                    tracing::error!("Review {} cannot be written: {err:?}", T::NAME);
                    self.writes.insert(key, write);
                    self.try_again = Some(Instant::now() + self.try_again_after);
                }
            }
        }
    }
}

fn folder_of<T: Kept>(
    folder: &Path,
    (machine, repository, _): &Key,
) -> KeptFolder<T> {
    KeptFolder::new(folder, machine, repository)
}

#[cfg(test)]
mod tests {
    use crossbeam_channel::bounded;
    use floem::reactive::SignalUpdate;
    use lapce_rpc::source_control::text_id;

    use super::*;
    use crate::review::comment::{About, Comment, CommentSide, CommentsToWrite};

    #[test]
    fn a_comment_is_after_those_before_it_whatever_the_clock_says() {
        let disk = tempfile::tempdir().unwrap();
        let all = AllKept::<Comment>::new(disk.path().join("comments"));
        let work = PieceOfWork {
            repository: "/r/.git".into(),
            real_root: "/r".into(),
            root: "/r".into(),
            name: WorkName::Branch("refs/heads/main".into()),
            before: Vec::new(),
        };
        let of_work = all.open("Local".into(), &work, now() / 1000);
        of_work.all().set(Some(Vec::new()));
        let mut first = Comment::new("first".into(), Vec::new(), true);
        // The clock is set back after it.
        first.written += 3_600_000;
        of_work.add(first);
        of_work.add(Comment::new("second".into(), Vec::new(), true));
        let written = of_work.all().get_untracked().unwrap();
        assert!(written[0].written <= written[1].written);
    }

    #[test]
    fn what_could_not_be_written_is_tried_again() {
        let within = tempfile::tempdir().unwrap();
        let folder = within.path().join("comments");
        std::fs::write(&folder, "in its place").unwrap();
        let (to_disk, jobs) = unbounded();
        let its_folder = folder.clone();
        let disk = thread::spawn(move || {
            run::<Comment>(&its_folder, &jobs, Duration::from_millis(50))
        });

        let about = About {
            side: CommentSide::New,
            lines: 0..1,
            path: "a.txt".into(),
            base_path: None,
            text: text_id(b"on"),
        };
        let work = WorkName::Branch("refs/heads/main".into());
        let key = ("Local".to_string(), PathBuf::from("/r/.git"), work);
        let (answer, answers) = unbounded();
        let write = Write {
            change: CommentsToWrite {
                comments: vec![Comment::new("why?".into(), vec![about], true)],
                texts: Texts::from_iter([(text_id(b"on"), "on".into())]),
            },
            answer: Box::new(move |on_disk| answer.send(on_disk).unwrap()),
        };
        to_disk.send(ToDisk::Write(key, Box::new(write))).unwrap();
        let (is_done, done) = bounded(1);
        to_disk.send(ToDisk::Flush(is_done)).unwrap();
        done.recv().unwrap();
        assert!(answers.is_empty(), "it cannot be written yet");

        std::fs::remove_file(&folder).unwrap();
        let (on_disk, _) = answers.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!(on_disk[0].text, "why?");
        assert_eq!(on_disk[0].number, Some(1));
        drop(to_disk);
        disk.join().unwrap();
    }
}
