//! The comments of all windows of a Lapce, one state for each piece of work, and their way to the
//! disk.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque, hash_map::Entry},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use anyhow::Result;
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};
use floem::reactive::{Scope, SignalGet, SignalWith};
use floem_store::{Handle, InnerStep, KeyStep, RootPath, Store, StoreRoot};
use lapce_rpc::source_control::{PieceOfWork, WorkBefore, WorkName};

use super::{
    comment::{About, Comment, joined, now},
    comment_folder::{CommentFolder, Texts, text_id},
};

/// None till they are read. Deleted ones are among them.
pub type Comments = Option<Vec<Comment>>;

/// One of them, by its id.
pub type OneComment =
    Handle<StoreRoot<Comments>, KeyStep<InnerStep<RootPath<Comments>>, Comment>>;

/// How long a change waits for others that come right after it.
const WRITE_AFTER: Duration = Duration::from_millis(500);

/// How long what could not be written waits.
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(5);

/// The machine, the repository's common folder on it, and the name of the work.
type Key = (String, PathBuf, WorkName);

type Ask = Box<dyn FnOnce() + Send>;

type Answer = Box<dyn FnOnce((Vec<Comment>, Texts)) + Send>;

enum ToDisk {
    Open {
        key: Key,
        before: Vec<WorkBefore>,
        answer: Answer,
    },
    /// Something was changed. What is to be written is asked for a little later.
    Changed(Ask),
    Write(Key, Box<Write>),
    Flush(Sender<()>),
}

struct Write {
    comments: Vec<Comment>,
    texts: Texts,
    answer: Answer,
}

#[derive(Clone)]
pub struct AllComments {
    scope: Scope,
    works: Rc<RefCell<HashMap<Key, WorkComments>>>,
    to_disk: Sender<ToDisk>,
}

/// The comments of one piece of work, which all windows on it share.
#[derive(Clone)]
pub struct WorkComments {
    key: Key,
    scope: Scope,
    all: Store<Comments>,
    /// Whether what was changed is still to be sent to the disk.
    is_due: Rc<Cell<bool>>,
    texts: Rc<RefCell<Texts>>,
    /// What the work came from, as it was told last.
    before: Rc<RefCell<Vec<WorkBefore>>>,
    to_disk: Sender<ToDisk>,
}

impl AllComments {
    /// One that keeps them in `folder`.
    pub fn new(folder: PathBuf) -> Self {
        let (to_disk, jobs) = unbounded();
        let thread = thread::Builder::new().name("Comments".to_string());
        if let Err(err) = thread.spawn(move || run(&folder, &jobs, TRY_AGAIN_AFTER))
        {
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
        // What is opened can take comments of other work.
        self.write();
        let comments = match self.works.borrow_mut().entry(key.clone()) {
            Entry::Occupied(known) => {
                let known = known.get().clone();
                let has_any = known.all.inner().try_with_untracked(|all| {
                    all.is_some_and(|all| !all.is_empty())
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
                    all: self.scope.enter(|| Store::new(None)),
                    is_due: Rc::default(),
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

impl WorkComments {
    /// Whether both are those of the same piece of work.
    pub fn is_same(&self, other: &Self) -> bool {
        self.key == other.key
    }

    pub fn all(&self) -> Store<Comments> {
        self.all
    }

    pub fn one(&self, id: &str) -> OneComment {
        self.all.inner().by_key(id.to_string())
    }

    /// What they are about, all together, tracked.
    pub fn about(&self) -> Vec<About> {
        if self.all.is_none() {
            return Vec::new();
        }
        let all = self.all.inner();
        let about = |id| all.by_key(id).about().try_get();
        let about = all.keys().into_iter().filter_map(about);
        about.flatten().collect()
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

    /// Adds one for all windows, and on the disk within a second. Does nothing before they are read.
    pub fn add(&self, comment: Comment) {
        if self.all.with_untracked(Option::is_some) {
            self.all.inner().push(comment);
            self.has_changed();
        }
    }

    /// Changes one as [`Self::add`] adds one. Who reads a part of it that stays is not told.
    pub fn change(&self, id: &str, change: impl FnOnce(&mut Comment)) {
        let one = self.one(id);
        let Some(mut comment) = one.try_get_untracked() else {
            return;
        };
        change(&mut comment);
        if one.with_untracked(|before| *before != comment) {
            one.patch(comment);
            self.has_changed();
        }
    }

    fn has_changed(&self) {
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
        let comments = self.all.get_untracked().unwrap_or_default();
        let texts = self.texts.borrow();
        let about = comments.iter().flat_map(|comment| &comment.about);
        let texts = about
            .filter_map(|about| texts.get_key_value(&about.text))
            .map(|(id, text)| (id.clone(), text.clone()))
            .collect();
        let write = Write {
            comments,
            texts,
            answer: self.answer(),
        };
        self.send(ToDisk::Write(self.key.clone(), Box::new(write)));
    }

    /// Takes in what is on disk. More can have been changed here since that was asked for.
    fn answer(&self) -> Answer {
        let (all, texts) = (self.all, self.texts.clone());
        Box::new(self.scope.create_sender(
            move |(on_disk, more): (Vec<Comment>, Texts)| {
                texts.borrow_mut().extend(more);
                let ours = all.get_untracked().unwrap_or_default();
                all.patch(Some(joined(ours, &on_disk)));
            },
        ))
    }

    fn send(&self, job: ToDisk) {
        if self.to_disk.send(job).is_err() {
            tracing::error!("Comments are not written any more");
        }
    }
}

struct Waiting {
    /// What to ask for, and when.
    asks: VecDeque<(Instant, Ask)>,
    /// What could not be written, and when to try again.
    writes: HashMap<Key, Box<Write>>,
    try_again: Option<Instant>,
    try_again_after: Duration,
}

fn run(folder: &Path, jobs: &Receiver<ToDisk>, try_again_after: Duration) {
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
                waiting.writes.insert(key, write);
                waiting.write_all(folder);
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
            Err(RecvTimeoutError::Timeout) => waiting.go_on(folder),
            Err(RecvTimeoutError::Disconnected) => {
                waiting.write_all(folder);
                return;
            }
        }
    }
}

impl Waiting {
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
            match write_one(&folder_of(folder, &key), &key.2, &write) {
                Ok(on_disk) => (write.answer)(on_disk),
                Err(err) => {
                    tracing::error!("Comments cannot be written: {err:?}");
                    self.writes.insert(key, write);
                    self.try_again = Some(Instant::now() + self.try_again_after);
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

#[cfg(test)]
mod tests {
    use crossbeam_channel::bounded;

    use super::*;
    use crate::review::comment::CommentSide;

    #[test]
    fn what_could_not_be_written_is_tried_again() {
        let within = tempfile::tempdir().unwrap();
        let folder = within.path().join("comments");
        std::fs::write(&folder, "in its place").unwrap();
        let (to_disk, jobs) = unbounded();
        let its_folder = folder.clone();
        let disk = thread::spawn(move || {
            run(&its_folder, &jobs, Duration::from_millis(50))
        });

        let about = About {
            side: CommentSide::New,
            lines: 0..1,
            path: "a.txt".into(),
            base_path: None,
            text: text_id("on"),
        };
        let work = WorkName::Branch("refs/heads/main".into());
        let key = ("Local".to_string(), PathBuf::from("/r/.git"), work);
        let (answer, answers) = unbounded();
        let write = Write {
            comments: vec![Comment::new("why?".into(), vec![about], true)],
            texts: Texts::from_iter([(text_id("on"), "on".into())]),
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
