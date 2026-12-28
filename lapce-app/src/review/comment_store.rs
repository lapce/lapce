//! The comments of all windows of a Lapce, one state for each piece of work, and their way to the
//! disk.

use std::{
    cell::RefCell,
    collections::{HashMap, hash_map::Entry},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use anyhow::Result;
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};
use floem::reactive::{RwSignal, Scope, SignalGet, SignalUpdate, SignalWith};
use lapce_rpc::source_control::{PieceOfWork, WorkBefore, WorkName};

use super::{
    comment::{Comment, joined, now},
    comment_folder::{CommentFolder, Texts, text_id},
};

/// How long a change waits for others that come right after it.
const WRITE_AFTER: Duration = Duration::from_millis(500);

/// How long what could not be written waits.
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(5);

/// The machine, the repository's common folder on it, and the name of the work.
type Key = (String, PathBuf, WorkName);

type Answer = Box<dyn FnOnce((Vec<Comment>, Texts)) + Send>;

enum ToDisk {
    Open {
        key: Key,
        before: Vec<WorkBefore>,
        answer: Answer,
    },
    Write(Key, Box<Write>),
    Flush(Sender<()>),
}

struct Write {
    comments: Vec<Comment>,
    texts: Texts,
    answer: Answer,
}

#[derive(Clone)]
pub struct CommentStore {
    scope: Scope,
    works: Rc<RefCell<HashMap<Key, WorkComments>>>,
    to_disk: Sender<ToDisk>,
}

/// The comments of one piece of work, which all windows on it share.
#[derive(Clone)]
pub struct WorkComments {
    key: Key,
    scope: Scope,
    /// None till they are read.
    all: RwSignal<Option<Vec<Comment>>>,
    texts: Rc<RefCell<Texts>>,
    /// What the work came from, as it was told last.
    before: Rc<RefCell<Vec<WorkBefore>>>,
    to_disk: Sender<ToDisk>,
}

impl CommentStore {
    /// One that keeps them in `folder`.
    pub fn new(folder: PathBuf) -> Self {
        let (to_disk, jobs) = unbounded();
        let thread = thread::Builder::new().name("Comments".to_string());
        if let Err(err) = thread.spawn(move || run(&folder, &jobs)) {
            tracing::error!("{err:?}");
        }
        Self {
            scope: Scope::new(),
            works: Rc::default(),
            to_disk,
        }
    }

    /// The comments of `work` on `machine`, whose clock had `clock` as this was told.
    pub fn open(
        &self,
        machine: String,
        work: &PieceOfWork,
        clock: i64,
    ) -> WorkComments {
        let key = (machine, work.repository.clone(), work.name.clone());
        let comments = match self.works.borrow_mut().entry(key.clone()) {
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
                .insert(WorkComments {
                    key: key.clone(),
                    scope: self.scope,
                    all: self.scope.create_rw_signal(None),
                    texts: Rc::default(),
                    before: Rc::default(),
                    to_disk: self.to_disk.clone(),
                })
                .clone(),
        };
        comments.before.replace(work.before.clone());
        let ahead = now() / 1000 - clock;
        let mut before = work.before.clone();
        for step in &mut before {
            step.until += ahead;
        }
        let answer = comments.answer();
        comments.send(ToDisk::Open {
            key,
            before,
            answer,
        });
        comments
    }

    /// Waits till all that was changed is on disk, or cannot be written.
    pub fn flush(&self) {
        let (is_done, done) = unbounded();
        if self.to_disk.send(ToDisk::Flush(is_done)).is_ok() {
            let _ = done.recv();
        }
    }
}

impl WorkComments {
    /// Whether both are those of the same piece of work.
    pub fn is_same(&self, other: &Self) -> bool {
        self.key == other.key
    }

    /// None till they are read. Deleted ones are among them.
    pub fn all(&self) -> RwSignal<Option<Vec<Comment>>> {
        self.all
    }

    /// The whole text that a comment was written on, by its id.
    pub fn text(&self, id: &str) -> Option<Arc<str>> {
        self.texts.borrow().get(id).cloned()
    }

    /// Keeps `text` for the comments that are written on it, and gives its id.
    pub fn keep_text(&self, text: &str) -> String {
        let id = text_id(text);
        let mut texts = self.texts.borrow_mut();
        texts.entry(id.clone()).or_insert_with(|| text.into());
        id
    }

    /// Changes them for all windows, and on the disk within a second. Does nothing before they are
    /// read.
    pub fn change(&self, change: impl FnOnce(&mut Vec<Comment>)) {
        let Some(mut all) = self.all.get_untracked() else {
            return;
        };
        change(&mut all);
        if self
            .all
            .with_untracked(|before| before.as_ref() == Some(&all))
        {
            return;
        }
        let texts = self.texts.borrow();
        let about = all.iter().flat_map(|comment| &comment.about);
        let texts = about
            .filter_map(|about| texts.get_key_value(&about.text))
            .map(|(id, text)| (id.clone(), text.clone()))
            .collect();
        let write = Write {
            comments: all.clone(),
            texts,
            answer: self.answer(),
        };
        self.send(ToDisk::Write(self.key.clone(), Box::new(write)));
        self.all.set(Some(all));
    }

    /// Takes in what is on disk. More can have been changed here since that was asked for.
    fn answer(&self) -> Answer {
        let (all, texts) = (self.all, self.texts.clone());
        Box::new(self.scope.create_sender(
            move |(on_disk, more): (Vec<Comment>, Texts)| {
                texts.borrow_mut().extend(more);
                let ours = all.get_untracked();
                let now = joined(ours.clone().unwrap_or_default(), &on_disk);
                if ours.as_ref() != Some(&now) {
                    all.set(Some(now));
                }
            },
        ))
    }

    fn send(&self, job: ToDisk) {
        if self.to_disk.send(job).is_err() {
            tracing::error!("Comments are not written any more");
        }
    }
}

/// What waits to be written.
#[derive(Default)]
struct Waiting {
    writes: HashMap<Key, Box<Write>>,
    till: Option<Instant>,
}

fn run(folder: &Path, jobs: &Receiver<ToDisk>) {
    let mut waiting = Waiting::default();
    loop {
        let job = match waiting.till {
            Some(till) => jobs.recv_deadline(till),
            None => jobs.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match job {
            Ok(ToDisk::Write(key, write)) => {
                waiting.writes.insert(key, write);
                let soon = Instant::now() + WRITE_AFTER;
                waiting.till =
                    Some(waiting.till.map_or(soon, |till| till.min(soon)));
            }
            Ok(ToDisk::Open {
                key,
                before,
                answer,
            }) => {
                // It can take comments of other work that are still on their way.
                waiting.write_all(folder);
                let folder = folder_of(folder, &key);
                match folder.open(&key.2, &before) {
                    Ok(read) => answer(read),
                    Err(err) => {
                        tracing::error!("Comments cannot be read: {err:?}");
                        answer(Default::default());
                    }
                }
            }
            Ok(ToDisk::Flush(is_done)) => {
                waiting.write_all(folder);
                let _ = is_done.send(());
            }
            Err(RecvTimeoutError::Timeout) => waiting.write_all(folder),
            Err(RecvTimeoutError::Disconnected) => {
                waiting.write_all(folder);
                return;
            }
        }
    }
}

impl Waiting {
    fn write_all(&mut self, folder: &Path) {
        self.till = None;
        for (key, write) in std::mem::take(&mut self.writes) {
            match write_one(&folder_of(folder, &key), &key.2, &write) {
                Ok(on_disk) => (write.answer)(on_disk),
                Err(err) => {
                    tracing::error!("Comments cannot be written: {err:?}");
                    self.writes.insert(key, write);
                    self.till = Some(Instant::now() + TRY_AGAIN_AFTER);
                }
            }
        }
    }
}

fn folder_of(folder: &Path, (machine, repository, _): &Key) -> CommentFolder {
    CommentFolder::new(folder, machine, repository)
}

/// Gives what is on disk then, and the texts that are not among those of `write`.
fn write_one(
    folder: &CommentFolder,
    work: &WorkName,
    write: &Write,
) -> Result<(Vec<Comment>, Texts)> {
    let all = folder.join(work, &write.comments, &write.texts)?;
    let texts = folder.texts(work, &all, &write.texts);
    Ok((all, texts))
}
