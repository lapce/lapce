//! Files that a thread of their own writes, and that are read as they were last given to it.

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::{Result, anyhow};
use crossbeam_channel::{RecvTimeoutError, Sender, unbounded};
use floem_rope::Rope;
use parking_lot::{Mutex, MutexGuard};
use serde::{Serialize, de::DeserializeOwned};

/// How long it is till what is to be safe and failed is tried again.
const AGAIN: Duration = Duration::from_secs(10);

/// What a file is to hold.
trait Contents: Send + Sync {
    fn text(&self) -> Result<Cow<'_, str>>;
}

struct Json<T>(T);

impl<T: Serialize + Send + Sync> Contents for Json<T> {
    fn text(&self) -> Result<Cow<'_, str>> {
        Ok(serde_json::to_string_pretty(&self.0)?.into())
    }
}

impl Contents for Rope {
    fn text(&self) -> Result<Cow<'_, str>> {
        Ok(self.slice_to_cow(..))
    }
}

/// What is done for a file that is written.
#[derive(Clone, Copy, PartialEq)]
enum Care {
    None,
    /// It is there after the power goes.
    Flushed,
    /// That, and it is what somebody typed: only its owner can read it, it is tried again and again
    /// if it can't be written, and whoever ends Lapce is told then.
    Told,
}

#[derive(Clone)]
enum Step {
    Write {
        contents: Arc<dyn Contents>,
        care: Care,
    },
    Remove,
    /// Something else than a change of a file. If it fails, that is as with [`Care::Told`].
    Run(Arc<dyn Fn() -> Result<()> + Send + Sync>),
}

/// What has to be done before a step.
#[derive(Clone)]
enum After {
    /// What was put at this file before the step.
    File(PathBuf),
    /// That turn of this list, or a later one.
    List(PathBuf, u64),
}

#[derive(Clone)]
struct Waiting {
    path: PathBuf,
    step: Step,
    after: Vec<After>,
    /// It could not be done, and is tried again with the next one and as Lapce ends.
    has_failed: bool,
}

struct ListOfTexts {
    contents: Arc<dyn Contents>,
    /// By their files.
    texts: HashMap<PathBuf, Rope>,
}

/// A list of texts that are in files of their own: what is wanted, and what the disk has. What is to
/// be done comes of those two each time, so no older wish can come after a newer one, nor a list
/// before its texts, nor go a text that the list on the disk names. There can be many hundreds of
/// texts, so they are gone through as something else is wanted, and not for each that is written.
struct List {
    path: PathBuf,
    /// The number of what is wanted last, and that of what was done last.
    turn: u64,
    done: u64,
    /// What `turn` is, till it is done. None if the list is to go.
    wanted: Option<ListOfTexts>,
    /// The files that the list on the disk names, and all that are there.
    named: HashSet<PathBuf>,
    there: HashSet<PathBuf>,
    /// The wanted ones that are not there yet.
    missing: Vec<PathBuf>,
    /// Those that are there and are neither wanted nor named.
    of_no_use: Vec<PathBuf>,
    /// One of these could not be removed.
    has_left_one: bool,
    has_failed: bool,
    #[cfg(test)]
    went_through: usize,
}

enum ForList {
    WriteText(PathBuf, Rope),
    RemoveText(PathBuf),
    Write(Arc<dyn Contents>, HashSet<PathBuf>),
    Remove,
}

impl List {
    /// The wanted text of the file at `path`.
    fn text(&self, path: &Path) -> Option<&Rope> {
        self.wanted.as_ref()?.texts.get(path)
    }

    fn go_through(&mut self) {
        let Self { wanted, there, .. } = &*self;
        let texts = wanted.iter().flat_map(|wanted| wanted.texts.keys());
        let missing = texts.filter(|path| !there.contains(*path));
        let missing = missing.cloned().collect();
        let is_of_no_use = |path: &&PathBuf| {
            self.text(path).is_none() && !self.named.contains(*path)
        };
        let of_no_use = there.iter().filter(is_of_no_use);
        let of_no_use = of_no_use.cloned().collect();
        (self.missing, self.of_no_use) = (missing, of_no_use);
        self.has_left_one = false;
        #[cfg(test)]
        {
            self.went_through += 1;
        }
    }

    fn next(&self) -> Option<ForList> {
        // First, as it can take the room that the others need.
        if let Some(path) = self.of_no_use.last() {
            return Some(ForList::RemoveText(path.clone()));
        }
        if self.is_done() {
            return None;
        }
        let Some(wanted) = &self.wanted else {
            return Some(ForList::Remove);
        };
        if let Some(path) = self.missing.last() {
            let text = wanted.texts[path].clone();
            return Some(ForList::WriteText(path.clone(), text));
        }
        let names = wanted.texts.keys().cloned().collect();
        Some(ForList::Write(wanted.contents.clone(), names))
    }

    fn is_done(&self) -> bool {
        self.done == self.turn
    }

    /// `what` of `turn` was done, or was tried.
    fn has_done(&mut self, what: ForList, turn: u64, is_done: bool) {
        // Else they were gone through since, and it was not done yet then.
        let is_last = turn == self.turn;
        match what {
            ForList::RemoveText(path) => {
                if is_last {
                    take_off(&mut self.of_no_use, &path);
                }
                match is_done {
                    true => _ = self.there.remove(&path),
                    false => self.has_left_one = true,
                }
            }
            _ if !is_done => self.has_failed = true,
            ForList::WriteText(path, _) => {
                if is_last {
                    take_off(&mut self.missing, &path);
                }
                self.there.insert(path);
            }
            ForList::Write(_, named) => self.is_on_the_disk(named, turn),
            ForList::Remove => self.is_on_the_disk(HashSet::new(), turn),
        }
        if !is_last {
            self.go_through();
        }
    }

    fn is_on_the_disk(&mut self, named: HashSet<PathBuf>, turn: u64) {
        (self.named, self.done) = (named, turn);
        if self.is_done() {
            self.wanted = None;
            self.go_through();
        }
    }
}

/// It is nearly always the last. The list can have been gone through since, and be in another order.
fn take_off(paths: &mut Vec<PathBuf>, path: &Path) {
    if let Some(at) = paths.iter().rposition(|of| of == path) {
        paths.remove(at);
    }
}

#[derive(Default)]
struct Queue {
    /// In the order they were given, which is the one they are done in.
    steps: Vec<Waiting>,
    /// Those that have something to do or a text on the disk.
    lists: Vec<List>,
    /// How often a list was wanted. One number for all, as a list that is gone can come again.
    turn: u64,
}

impl Queue {
    fn list(&self, path: &Path) -> Option<&List> {
        self.lists.iter().find(|list| list.path == path)
    }

    fn want_list(&mut self, path: PathBuf, wanted: Option<ListOfTexts>) {
        let at = self.lists.iter().position(|list| list.path == path);
        let at = at.unwrap_or_else(|| {
            self.lists.push(List {
                path,
                turn: self.turn,
                done: self.turn,
                wanted: None,
                named: HashSet::new(),
                there: HashSet::new(),
                missing: Vec::new(),
                of_no_use: Vec::new(),
                has_left_one: false,
                has_failed: false,
                #[cfg(test)]
                went_through: 0,
            });
            self.lists.len() - 1
        });
        self.turn += 1;
        let list = &mut self.lists[at];
        (list.turn, list.wanted, list.has_failed) = (self.turn, wanted, false);
        list.go_through();
    }

    fn try_all_again(&mut self) {
        for one in &mut self.steps {
            one.has_failed = false;
        }
        for list in &mut self.lists {
            list.has_failed = false;
            if list.has_left_one {
                list.go_through();
            }
        }
    }

    /// Whether one failed that is tried again by itself.
    fn has_failed(&self) -> bool {
        let is_told = |one: &Waiting| match &one.step {
            Step::Write { care, .. } => *care == Care::Told,
            Step::Remove => false,
            Step::Run(_) => true,
        };
        self.lists.iter().any(|list| list.has_failed)
            || self.steps.iter().any(|one| one.has_failed && is_told(one))
    }

    /// Whether all is done that the step `index` waits for.
    fn is_ready(&self, index: usize) -> bool {
        self.steps[index].after.iter().all(|after| match after {
            After::File(path) => {
                !self.steps[..index].iter().any(|one| one.path == *path)
            }
            After::List(path, turn) => {
                self.list(path).is_none_or(|list| list.done >= *turn)
            }
        })
    }
}

struct Files {
    waiting: Mutex<Queue>,
    /// Held while a file is written: the thread and the end of Lapce both write.
    writing: Mutex<()>,
    again: Mutex<Duration>,
    #[cfg(any(test, feature = "test-support"))]
    fails: std::sync::atomic::AtomicBool,
}

impl Default for Files {
    fn default() -> Self {
        Self {
            waiting: Mutex::default(),
            writing: Mutex::default(),
            again: Mutex::new(AGAIN),
            #[cfg(any(test, feature = "test-support"))]
            fails: Default::default(),
        }
    }
}

#[derive(Clone)]
pub struct StoredFiles {
    files: Arc<Files>,
    wake: Sender<()>,
    #[cfg(feature = "test-support")]
    held: Arc<(Mutex<bool>, parking_lot::Condvar)>,
}

impl StoredFiles {
    pub fn new() -> Self {
        let (wake, given) = unbounded();
        let stored = Self {
            files: Arc::default(),
            wake,
            #[cfg(feature = "test-support")]
            held: Arc::default(),
        };
        let files = stored.files.clone();
        #[cfg(feature = "test-support")]
        let held = stored.held.clone();
        std::thread::Builder::new()
            .name("SaveEventHandler".to_owned())
            .spawn(move || {
                loop {
                    let has_failed = files.waiting.lock().has_failed();
                    let again = *files.again.lock();
                    let is_ended = match has_failed {
                        true => match given.recv_timeout(again) {
                            Err(RecvTimeoutError::Timeout) => {
                                files.waiting.lock().try_all_again();
                                false
                            }
                            woken => woken.is_err(),
                        },
                        false => given.recv().is_err(),
                    };
                    if is_ended {
                        return;
                    }
                    #[cfg(feature = "test-support")]
                    held.1.wait_while(&mut held.0.lock(), |is_held| *is_held);
                    while files.do_next(&files.writing.lock()).is_some() {}
                }
            })
            .expect("a thread that writes");
        stored
    }

    /// Has the file at `path` hold `contents`, in a while.
    pub fn put(
        &self,
        path: PathBuf,
        contents: impl Serialize + Send + Sync + 'static,
    ) {
        self.write(path, Arc::new(Json(contents)), Care::None, &[]);
    }

    /// As [`Self::put`], once what was put at all of `after` is written, and the file is there too
    /// after the power goes. It is no error of [`Self::write_all`] if it can't be written: what it was
    /// before does as well.
    pub fn put_whole(
        &self,
        path: PathBuf,
        contents: impl Serialize + Send + Sync + 'static,
        after: &[PathBuf],
    ) {
        self.write(path, Arc::new(Json(contents)), Care::Flushed, after);
    }

    #[cfg(test)]
    fn put_safely(&self, path: PathBuf, contents: i32) {
        self.write(path, Arc::new(Json(contents)), Care::Told, &[]);
    }

    #[cfg(test)]
    fn put_text(&self, path: PathBuf, text: Rope) {
        self.write(path, Arc::new(text), Care::Told, &[]);
    }

    fn write(
        &self,
        path: PathBuf,
        contents: Arc<dyn Contents>,
        care: Care,
        after: &[PathBuf],
    ) {
        self.give(path, Step::Write { contents, care }, after);
    }

    /// Has the file at `path` hold `contents`, a list of `texts`, once those are there, each at its
    /// file. A text that is there already is not written again. Those that no list has any more go.
    pub fn put_list(
        &self,
        path: PathBuf,
        contents: impl Serialize + Send + Sync + 'static,
        texts: Vec<(PathBuf, Rope)>,
    ) {
        let contents = Arc::new(Json(contents));
        let texts = texts.into_iter().collect();
        self.want_list(path, Some(ListOfTexts { contents, texts }));
    }

    /// Removes the list at `path`, and its texts after it.
    pub fn end_list(&self, path: PathBuf) {
        self.want_list(path, None);
    }

    fn want_list(&self, path: PathBuf, wanted: Option<ListOfTexts>) {
        let mut queue = self.files.waiting.lock();
        queue.try_all_again();
        queue.want_list(path, wanted);
        drop(queue);
        self.wake();
    }

    /// Removes the file at `path` once what was put at all of `after` is written. If it is a list, its
    /// texts stay.
    pub fn remove(&self, path: PathBuf, after: &[PathBuf]) {
        self.give(path, Step::Remove, after);
    }

    /// Runs `run` on the thread that writes once what was put at all of `after` is written.
    pub fn run(&self, after: &[PathBuf], run: impl Fn() + Send + Sync + 'static) {
        self.try_to_run(after, move || {
            run();
            Ok(())
        });
    }

    /// As [`Self::run`], and again if it fails.
    pub fn try_to_run(
        &self,
        after: &[PathBuf],
        run: impl Fn() -> Result<()> + Send + Sync + 'static,
    ) {
        self.give(PathBuf::new(), Step::Run(Arc::new(run)), after);
    }

    fn give(&self, path: PathBuf, step: Step, after: &[PathBuf]) {
        let mut queue = self.files.waiting.lock();
        // What failed is tried again.
        queue.try_all_again();
        let after = after.iter().map(|path| match queue.list(path) {
            Some(list) => After::List(path.clone(), list.turn),
            None => After::File(path.clone()),
        });
        let after = after.collect();
        queue.steps.push(Waiting {
            path,
            step,
            after,
            has_failed: false,
        });
        drop(queue);
        self.wake();
    }

    /// The text that was put there last, written or not.
    pub fn read_text(&self, path: &Path) -> Result<String> {
        let queue = self.files.waiting.lock();
        let last = queue.steps.iter().rev().find(|one| one.path == path);
        let last = last.map(|last| last.step.clone());
        if last.is_none() {
            let mut texts = queue.lists.iter().filter_map(|list| list.text(path));
            if let Some(text) = texts.next().cloned() {
                drop(queue);
                return Ok(text.text()?.into_owned());
            }
        }
        let of_list = queue.list(path).filter(|list| !list.is_done());
        let of_list = of_list.map(|list| match &list.wanted {
            Some(wanted) => Step::Write {
                contents: wanted.contents.clone(),
                care: Care::Told,
            },
            None => Step::Remove,
        });
        let last = last.or(of_list);
        drop(queue);
        match last {
            Some(Step::Write { contents, .. }) => Ok(contents.text()?.into_owned()),
            Some(_) => Err(std::io::Error::from(ErrorKind::NotFound).into()),
            None => Ok(fs::read_to_string(path)?),
        }
    }

    /// What was put there last, written or not.
    pub fn read<T: DeserializeOwned>(&self, path: &Path) -> Result<T> {
        Ok(serde_json::from_str(&self.read_text(path)?)?)
    }

    /// As [`Self::read`]. A file that is there and makes no sense gets another name, so that
    /// nothing is written over it.
    pub fn read_or_put_aside<T: DeserializeOwned>(&self, path: &Path) -> Result<T> {
        let read = self.read(path);
        if let Err(err) = &read
            && !is_missing(err)
        {
            tracing::error!("{} can't be read: {err:?}", path.display());
            if is_broken(err)
                && let Err(err) = fs::rename(path, name_aside(path))
            {
                tracing::error!("{:?}", err);
            }
        }
        read
    }

    /// As [`Self::read_or_put_aside`], or a new one if there is none now. An error if there is one
    /// that can't be read at the moment.
    pub fn read_or_begin<T: DeserializeOwned + Default>(
        &self,
        path: &Path,
    ) -> Result<T> {
        match self.read_or_put_aside(path) {
            Err(err) if is_missing(&err) || is_broken(&err) => Ok(T::default()),
            read => read,
        }
    }

    /// Does all that waits. An error if something that is to be safe could not be written.
    pub fn write_all(&self) -> Result<()> {
        // The thread would have the error of what it does meanwhile.
        let writing = self.files.writing.lock();
        self.files.waiting.lock().try_all_again();
        let mut done = Ok(());
        while let Some(this) = self.files.do_next(&writing) {
            if done.is_ok() {
                done = this;
            }
        }
        done
    }

    fn wake(&self) {
        if let Err(err) = self.wake.send(()) {
            tracing::error!("{:?}", err);
        }
    }

    /// Has every write fail, as on a full disk, or none any more.
    #[cfg(any(test, feature = "test-support"))]
    pub fn fail_writes(&self, fails: bool) {
        let of = &self.files.fails;
        of.store(fails, std::sync::atomic::Ordering::Relaxed);
    }

    /// Has what failed be tried again after `again`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn try_again_after(&self, again: Duration) {
        *self.files.again.lock() = again;
        self.wake();
    }

    /// Has the thread wait till this goes.
    #[cfg(test)]
    pub fn hold_writing(&self) -> MutexGuard<'_, ()> {
        self.files.writing.lock()
    }

    /// How much is still to be done, by files.
    #[cfg(test)]
    pub fn count_waiting(&self) -> usize {
        let queue = self.files.waiting.lock();
        let of_lists = queue.lists.iter().filter(|list| list.next().is_some());
        queue.steps.len() + of_lists.count()
    }

    /// Does nothing of what waits, as where Lapce is killed.
    #[cfg(test)]
    pub fn forget(&self) {
        *self.files.waiting.lock() = Queue::default();
    }

    /// Has the thread wait before it writes, or go on.
    #[cfg(feature = "test-support")]
    pub fn hold(&self, is_held: bool) {
        *self.held.0.lock() = is_held;
        self.held.1.notify_all();
    }
}

impl Files {
    /// Does the next thing there is, or says that there is none.
    fn do_next(&self, writing: &MutexGuard<()>) -> Option<Result<()>> {
        let queue = self.waiting.lock();
        // Lists can be put again and again, and what waited for one would wait for them all.
        let first = queue.steps.iter().position(|one| !one.has_failed);
        if first.is_some_and(|first| queue.is_ready(first)) {
            drop(queue);
            return self.do_next_step(writing);
        }
        let for_list = queue.lists.iter().find_map(|list| {
            let next = (!list.has_failed).then(|| list.next()).flatten()?;
            Some((list.path.clone(), list.turn, next))
        });
        // What is written is read from the queue till the file is there.
        drop(queue);
        match for_list {
            Some((path, turn, what)) => Some(self.do_for_list(path, turn, what)),
            None => self.do_next_step(writing),
        }
    }

    fn do_for_list(&self, path: PathBuf, turn: u64, what: ForList) -> Result<()> {
        #[cfg(any(test, feature = "test-support"))]
        let fails = self.fails.load(std::sync::atomic::Ordering::Relaxed);
        #[cfg(not(any(test, feature = "test-support")))]
        let fails = false;
        let write = |path: &Path, contents: &dyn Contents| {
            let text = contents.text()?;
            match fails {
                true => Err(anyhow!("No space left on device")),
                false => write_whole(path, text.as_bytes(), Care::Told),
            }
        };
        let done = match &what {
            ForList::WriteText(path, text) => write(path, text),
            ForList::Write(contents, _) => write(&path, &**contents),
            ForList::RemoveText(path) => remove(path),
            ForList::Remove => remove(&path),
        };
        if let Err(err) = &done {
            tracing::error!("{}: {err:?}", path.display());
        }
        let is_written = matches!(what, ForList::WriteText(..) | ForList::Write(..));
        let mut queue = self.waiting.lock();
        if let Some(list) = queue.lists.iter_mut().find(|list| list.path == path) {
            list.has_done(what, turn, done.is_ok());
        }
        queue
            .lists
            .retain(|list| !list.is_done() || !list.there.is_empty());
        match is_written {
            true => done,
            false => Ok(()),
        }
    }

    fn do_next_step(&self, _writing: &MutexGuard<()>) -> Option<Result<()>> {
        let mut queue = self.waiting.lock();
        let index = queue.steps.iter().position(|one| !one.has_failed)?;
        let next = queue.steps[index].clone();
        let is_ready = queue.is_ready(index);
        if is_ready && matches!(next.step, Step::Remove) {
            // Its texts are of whoever has them removed: one can be left as it can't be read.
            queue.lists.retain(|list| list.path != next.path);
        }
        drop(queue);
        let (done, care) = match &next.step {
            _ if !is_ready => {
                (Err(anyhow!("it waits for another file")), Care::None)
            }
            #[cfg(any(test, feature = "test-support"))]
            Step::Write { care, .. }
                if self.fails.load(std::sync::atomic::Ordering::Relaxed) =>
            {
                (Err(anyhow!("No space left on device")), *care)
            }
            Step::Write { contents, care } => {
                let written = contents.text().and_then(|text| {
                    write_whole(&next.path, text.as_bytes(), *care)
                });
                (written, *care)
            }
            Step::Remove => (remove(&next.path), Care::None),
            Step::Run(run) => (run(), Care::Told),
        };
        // Others are only put behind it meanwhile.
        let queue = &mut *self.waiting.lock();
        if let Err(err) = done {
            tracing::error!("{}: {err:?}", next.path.display());
            queue.steps[index].has_failed = true;
            return Some(if care == Care::Told { Err(err) } else { Ok(()) });
        }
        // Those before it that failed are of no use any more.
        let is_write = !matches!(next.step, Step::Run(_));
        let mut place = 0;
        queue.steps.retain(|one| {
            place += 1;
            let is_it = place == index + 1;
            !is_it && (!is_write || place > index || one.path != next.path)
        });
        Some(Ok(()))
    }
}

/// Removes the file at `path` if it is there.
fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() != ErrorKind::NotFound => Err(err.into()),
        _ => Ok(()),
    }
}

/// Has the file at `path` be the old one or the whole new one, whenever this ends.
fn write_whole(path: &Path, text: &[u8], care: Care) -> Result<()> {
    if let Some(folder) = path.parent() {
        match care == Care::Told && !folder.exists() {
            true => make_private_folder(folder)?,
            false => fs::create_dir_all(folder)?,
        }
    }
    // Another Lapce can write the same file.
    let new = beside(path, &format!("{}.new", std::process::id()));
    let written = write_new(&new, text, care).and_then(|()| fs::rename(&new, path));
    if written.is_err() {
        // It would take the room that is left.
        let _ = fs::remove_file(&new);
    }
    Ok(written?)
}

fn write_new(path: &Path, text: &[u8], care: Care) -> std::io::Result<()> {
    let mut file = match care {
        Care::Told => {
            let _ = fs::remove_file(path);
            private().create_new(true).open(path)?
        }
        _ => File::create(path)?,
    };
    file.write_all(text)?;
    match care {
        Care::None => Ok(()),
        _ => file.sync_data(),
    }
}

/// Makes files that only their owner can read. On Windows that is as their folder is.
pub fn private() -> OpenOptions {
    let mut options = File::options();
    options.write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
}

/// Makes a folder that only its owner can look into, or makes the one that is there so.
pub fn make_private_folder(folder: &Path) -> std::io::Result<()> {
    fs::create_dir_all(folder)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(folder)?.permissions().mode() & 0o777;
        // There are disks that know of no owner.
        if mode != 0o700
            && let Err(err) =
                fs::set_permissions(folder, fs::Permissions::from_mode(0o700))
        {
            tracing::warn!("{}: {err:?}", folder.display());
        }
    }
    Ok(())
}

fn beside(path: &Path, more: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".");
    name.push(more);
    PathBuf::from(name)
}

/// In the name of a file that was put aside.
pub const UNREADABLE: &str = "unreadable-";

pub fn name_aside(path: &Path) -> PathBuf {
    let mut names = (1..).map(|n| beside(path, &format!("{UNREADABLE}{n}")));
    let free = names.find(|name| !name.exists());
    free.expect("there is always another number")
}

pub fn is_missing(err: &anyhow::Error) -> bool {
    let io = err.downcast_ref::<std::io::Error>();
    io.is_some_and(|err| err.kind() == ErrorKind::NotFound)
}

/// Whether a file was read and makes no sense. With any other error it can be whole, and be read the
/// next time.
pub fn is_broken(err: &anyhow::Error) -> bool {
    let io = err.downcast_ref::<std::io::Error>();
    io.is_none_or(|err| err.kind() == ErrorKind::InvalidData)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(folder: &Path) -> Vec<String> {
        let entries = fs::read_dir(folder).unwrap();
        let name = |entry: fs::DirEntry| entry.file_name().into_string().unwrap();
        let mut names: Vec<_> = entries.map(|entry| name(entry.unwrap())).collect();
        names.sort();
        names
    }

    #[test]
    fn a_file_is_read_as_it_was_last_put_while_it_waits() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("in").join("a");
        let files = StoredFiles::new();
        // The thread waits here for the first one.
        let writing = files.files.writing.lock();
        for n in 1..=3 {
            files.put(path.clone(), n);
        }
        assert_eq!(files.read::<i32>(&path).unwrap(), 3);
        assert!(!path.exists());
        drop(writing);
        files.write_all().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "3");
        assert_eq!(files.read::<i32>(&path).unwrap(), 3);
        assert_eq!(names(path.parent().unwrap()), ["a"]);
    }

    #[test]
    fn a_file_that_could_not_be_written_is_still_read_and_tried_again() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("in").join("a");
        fs::write(path.parent().unwrap(), "a file where the folder is to be")
            .unwrap();
        let files = StoredFiles::new();
        files.put_safely(path.clone(), 1);
        assert!(files.write_all().is_err());
        assert_eq!(files.read::<i32>(&path).unwrap(), 1);
        fs::remove_file(path.parent().unwrap()).unwrap();
        files.write_all().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "1");
    }

    #[test]
    fn what_failed_does_not_come_over_what_was_put_later() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("in").join("a");
        fs::write(folder.path().join("in"), "no folder").unwrap();
        let files = StoredFiles::new();
        // The thread waits here meanwhile.
        let writing = files.files.writing.lock();
        files.put_safely(path.clone(), 1);
        files.put_safely(path.clone(), 2);
        assert!(files.files.do_next(&writing).unwrap().is_err());
        fs::remove_file(folder.path().join("in")).unwrap();
        files.files.do_next(&writing).unwrap().unwrap();
        drop(writing);
        files.write_all().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "2");
    }

    #[test]
    fn what_failed_is_tried_again_with_the_next_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("in").join("a");
        fs::write(folder.path().join("in"), "no folder").unwrap();
        let files = StoredFiles::new();
        files.put(path.clone(), 1);
        files.write_all().unwrap();
        fs::remove_file(folder.path().join("in")).unwrap();
        files.put(folder.path().join("b"), 2);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !path.exists() {
            assert!(std::time::Instant::now() < end, "it is not tried again");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// Whoever has the old file open, and an end in the middle, find it whole.
    #[test]
    fn a_new_file_takes_the_place_of_the_old_one() {
        let folder = tempfile::tempdir().unwrap();
        let [path, old] = ["a", "old"].map(|name| folder.path().join(name));
        let files = StoredFiles::new();
        for is_safe in [false, true] {
            fs::write(&path, "old").unwrap();
            fs::hard_link(&path, &old).unwrap();
            match is_safe {
                true => files.put_text(path.clone(), "new".into()),
                false => files.put(path.clone(), "new"),
            }
            files.write_all().unwrap();
            assert!(fs::read_to_string(&path).unwrap().contains("new"));
            assert_eq!(fs::read_to_string(&old).unwrap(), "old");
            fs::remove_file(&old).unwrap();
        }
    }

    #[test]
    fn a_file_that_cannot_be_read_is_put_aside() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a");
        let files = StoredFiles::new();
        assert!(files.read_or_put_aside::<Vec<i32>>(&path).is_err());
        assert!(names(folder.path()).is_empty());
        // The second is not even text.
        for cut in [&b"[1, 2"[..], b"[\xff"] {
            fs::write(&path, cut).unwrap();
            assert!(files.read_or_put_aside::<Vec<i32>>(&path).is_err());
            files.put(path.clone(), vec![3]);
            files.write_all().unwrap();
        }
        let all = ["a", "a.unreadable-1", "a.unreadable-2"];
        assert_eq!(names(folder.path()), all);
        assert_eq!(fs::read(folder.path().join(all[1])).unwrap(), b"[1, 2");
        assert_eq!(fs::read(folder.path().join(all[2])).unwrap(), b"[\xff");
        assert_eq!(files.read::<Vec<i32>>(&path).unwrap(), [3]);
    }

    #[test]
    fn a_file_goes_only_once_the_one_that_has_its_text_is_there() {
        let folder = tempfile::tempdir().unwrap();
        let [old, new] = ["old", "in/new"].map(|name| folder.path().join(name));
        fs::write(&old, "typed").unwrap();
        fs::write(folder.path().join("in"), "no folder").unwrap();
        let files = StoredFiles::new();
        let runs = Arc::new(Mutex::new(0));
        files.put_text(new.clone(), Rope::from("typed"));
        files.remove(old.clone(), std::slice::from_ref(&new));
        let count = runs.clone();
        files.run(std::slice::from_ref(&new), move || *count.lock() += 1);
        assert!(files.write_all().is_err());
        assert_eq!(fs::read_to_string(&old).unwrap(), "typed");
        assert_eq!(files.read_text(&new).unwrap(), "typed");
        assert!(files.read_text(&old).is_err(), "it is as good as gone");
        assert_eq!(*runs.lock(), 0);

        fs::remove_file(folder.path().join("in")).unwrap();
        files.write_all().unwrap();
        assert!(!old.exists());
        assert_eq!(fs::read_to_string(&new).unwrap(), "typed");
        assert_eq!(*runs.lock(), 1);
        assert!(files.count_waiting() == 0);
    }

    #[test]
    fn a_write_that_fails_leaves_no_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a");
        // Nothing can take the place of a folder.
        fs::create_dir(&path).unwrap();
        let files = StoredFiles::new();
        for text in ["one", "two"] {
            files.put_text(path.clone(), Rope::from(text));
            assert!(files.write_all().is_err());
            assert_eq!(names(folder.path()), ["a"]);
        }
    }

    fn wait_for(path: &Path) {
        let end = std::time::Instant::now() + Duration::from_secs(20);
        while !path.exists() {
            assert!(std::time::Instant::now() < end, "it is not tried again");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// However long it took to fail.
    #[test]
    fn what_is_to_be_safe_is_tried_again_by_itself() {
        let folder = tempfile::tempdir().unwrap();
        let [path, ran] = ["a", "ran"].map(|name| folder.path().join(name));
        let files = StoredFiles::new();
        files.try_again_after(Duration::from_millis(20));
        files.fail_writes(true);
        let writing = files.hold_writing();
        files.put_text(path.clone(), Rope::from("typed"));
        let (runs, of_run) = (Arc::new(Mutex::new(0)), ran.clone());
        files.try_to_run(&[], move || {
            *runs.lock() += 1;
            match *runs.lock() {
                3 => Ok(fs::write(&of_run, "")?),
                _ => Err(anyhow!("not yet")),
            }
        });
        std::thread::sleep(Duration::from_millis(60));
        drop(writing);
        wait_for(&ran);
        assert!(!path.exists());
        files.fail_writes(false);
        wait_for(&path);
    }

    /// Lists of texts put one after another, now and then none, with writes that fail, and an end at
    /// any point.
    #[test]
    fn a_list_on_the_disk_has_all_of_its_texts() {
        let mut random = 7u64;
        let mut any = move |of: usize| {
            random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
            (random >> 33) as usize % of
        };
        for round in 0..60 {
            let folder = tempfile::tempdir().unwrap();
            let in_it = |name: &str| folder.path().join(name);
            let [list, old, waits] = ["list", "old", "waits"].map(in_it);
            fs::write(&old, "old").unwrap();
            let files = StoredFiles::new();
            let writing = files.hold_writing();
            let mut all: Vec<Vec<String>> = Vec::new();
            for turn in 0..12 {
                let mut now: Vec<_> = (0..3).map(|_| any(5).to_string()).collect();
                now.sort();
                now.dedup();
                if turn > 0 && any(4) == 0 {
                    now.clear();
                    files.end_list(list.clone());
                } else {
                    let texts = now.iter().map(|name| (in_it(name), name.into()));
                    files.put_list(list.clone(), now.clone(), texts.collect());
                }
                if turn == 0 {
                    files.remove(old.clone(), std::slice::from_ref(&list));
                    files.put_whole(waits.clone(), 1, std::slice::from_ref(&list));
                }
                all.push(now);
                for _ in 0..any(6) {
                    files.fail_writes(any(3) == 0);
                    let _ = files.files.do_next(&writing);
                    // As a kill would leave it.
                    match fs::read_to_string(&list) {
                        Ok(text) => {
                            let of: Vec<String> =
                                serde_json::from_str(&text).unwrap();
                            assert!(!of.is_empty() && all.contains(&of));
                            for name in of {
                                let text = fs::read_to_string(in_it(&name));
                                assert_eq!(text.unwrap(), name, "round {round}");
                            }
                        }
                        Err(_) if all.iter().any(Vec::is_empty) => {}
                        Err(_) => assert!(old.exists() && !waits.exists()),
                    }
                }
            }
            files.fail_writes(false);
            drop(writing);
            files.write_all().unwrap();
            assert_is_there(&files, &list, all.last().unwrap());
            assert!(!old.exists() && waits.exists());
        }
    }

    /// The list and its texts, or none of them, and nothing else that is a number.
    #[track_caller]
    fn assert_is_there(files: &StoredFiles, list: &Path, last: &[String]) {
        assert_eq!(list.exists(), !last.is_empty());
        if list.exists() {
            assert_eq!(files.read::<Vec<String>>(list).unwrap(), last);
        }
        let mut names = names(list.parent().unwrap());
        names.retain(|name| name.parse::<usize>().is_ok());
        assert_eq!(names, last);
        assert_eq!(files.count_waiting(), 0);
    }

    #[test]
    fn a_list_put_while_the_one_before_is_written_has_all_of_its_texts() {
        let folder = tempfile::tempdir().unwrap();
        let list = folder.path().join("list");
        let files = StoredFiles::new();
        for turn in 0..900usize {
            let now = match turn % 7 {
                3 => Vec::new(),
                _ => vec![
                    (10 + turn / 3 % 7).to_string(),
                    (20 + turn % 5).to_string(),
                ],
            };
            files.fail_writes(turn % 4 == 0);
            if now.is_empty() {
                files.end_list(list.clone());
            } else {
                let text = |n: &String| (folder.path().join(n), n.into());
                let texts = now.iter().map(text).collect();
                files.put_list(list.clone(), now.clone(), texts);
            }
            std::thread::sleep(Duration::from_micros(turn as u64 % 11 * 40));
            if turn % 50 == 49 {
                files.fail_writes(false);
                files.write_all().unwrap();
                assert_is_there(&files, &list, &now);
            }
        }
    }

    /// Puts another list while it is written itself, which fails.
    struct Meanwhile<F>(F);

    impl<F: Fn()> Serialize for Meanwhile<F> {
        fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            (self.0)();
            Err(serde::ser::Error::custom("no room"))
        }
    }

    #[test]
    fn a_list_that_comes_after_its_end_is_there() {
        let folder = tempfile::tempdir().unwrap();
        let [list, a, b] = ["list", "a", "b"].map(|name| folder.path().join(name));
        let files = StoredFiles::new();
        let writing = files.hold_writing();
        files.put_list(list.clone(), 1, vec![(a, "typed".into())]);
        files.end_list(list.clone());
        files.put_list(list, 2, vec![(b, "typed".into())]);
        drop(writing);
        files.write_all().unwrap();
        assert_eq!(names(folder.path()), ["b", "list"]);
    }

    #[test]
    fn a_list_is_written_after_its_texts_though_one_before_it_fails() {
        let folder = tempfile::tempdir().unwrap();
        let list = folder.path().join("list");
        let files = StoredFiles::new();
        let writing = files.hold_writing();
        let text =
            |n: usize| (folder.path().join(n.to_string()), Rope::from("typed"));
        let (of, two, path) = (files.clone(), text(2), list.clone());
        let meanwhile = Meanwhile(move || {
            of.put_list(path.clone(), 2, vec![two.clone()]);
        });
        files.put_list(list.clone(), meanwhile, vec![text(1)]);
        let next = || files.files.do_next(&writing).unwrap();
        next().unwrap();
        assert!(next().is_err());
        files.put_list(list.clone(), 3, vec![text(2), text(3)]);
        while !list.exists() {
            next().unwrap();
        }
        assert!(text(2).0.exists() && text(3).0.exists());
        drop(writing);
        files.write_all().unwrap();
        assert_eq!(names(folder.path()), ["2", "3", "list"]);
    }

    #[test]
    fn a_text_that_cannot_be_removed_goes_the_next_time() {
        let folder = tempfile::tempdir().unwrap();
        let [list, one, two] =
            ["list", "1", "2"].map(|name| folder.path().join(name));
        let files = StoredFiles::new();
        files.put_list(list.clone(), 1, vec![(one.clone(), "typed".into())]);
        files.write_all().unwrap();
        fs::remove_file(&one).unwrap();
        fs::create_dir(&one).unwrap();
        files.put_list(list, 2, vec![(two, "typed".into())]);
        files.write_all().unwrap();
        assert_eq!(names(folder.path()), ["1", "2", "list"]);
        fs::remove_dir(&one).unwrap();
        fs::write(&one, "typed").unwrap();
        files.write_all().unwrap();
        assert_eq!(names(folder.path()), ["2", "list"]);
    }

    /// Else a list that was taken over stays for as long as somebody types.
    #[test]
    fn what_waited_for_a_list_is_done_before_the_next_one() {
        let folder = tempfile::tempdir().unwrap();
        let in_it = |name: &str| folder.path().join(name);
        let [list, taken] = ["list", "taken"].map(in_it);
        fs::write(&taken, "").unwrap();
        let files = StoredFiles::new();
        let writing = files.hold_writing();
        let put = |name: &str| {
            let texts = vec![(in_it(name), "typed".into())];
            files.put_list(list.clone(), 1, texts);
        };
        put("1");
        files.remove(taken.clone(), std::slice::from_ref(&list));
        let next = || files.files.do_next(&writing).unwrap().unwrap();
        while !list.exists() {
            next();
            assert!(taken.exists());
        }
        put("2");
        next();
        assert!(!taken.exists());
        drop(writing);
        files.write_all().unwrap();
        assert_eq!(names(folder.path()), ["2", "list"]);
    }

    /// A rename by a language server leaves as many files unsaved.
    #[test]
    fn a_long_list_is_not_gone_through_for_each_of_its_texts() {
        let folder = tempfile::tempdir().unwrap();
        let in_it = |name: &str| folder.path().join(name);
        let files = StoredFiles::new();
        let put = |from: usize| {
            let names = (from..from + 200).map(|n| n.to_string());
            let texts = names.map(|name| (in_it(&name), "typed".into()));
            files.put_list(in_it("list"), 1, texts.collect());
        };
        for (from, count) in [(0, 200), (100, 200)] {
            put(from);
            files.write_all().unwrap();
            assert_eq!(names(folder.path()).len(), count + 1);
        }
        let queue = files.files.waiting.lock();
        // As each is wanted, and as each is there.
        assert_eq!(queue.lists[0].went_through, 4);
    }

    fn texts(names: std::ops::Range<usize>) -> Option<ListOfTexts> {
        let texts = names.map(|name| (name.to_string().into(), "typed".into()));
        let contents = Arc::new(Json(1));
        let texts = texts.collect();
        Some(ListOfTexts { contents, texts })
    }

    #[test]
    fn a_text_that_is_wanted_again_while_it_is_removed_is_written_before_its_list() {
        let mut queue = Queue::default();
        let do_all = |queue: &mut Queue| {
            let list = &mut queue.lists[0];
            while let Some(what) = list.next() {
                if let ForList::Write(_, names) = &what {
                    assert!(names.is_subset(&list.there), "{names:?}");
                }
                list.has_done(what, list.turn, true);
            }
        };
        queue.want_list("list".into(), texts(1..3));
        do_all(&mut queue);
        queue.want_list("list".into(), texts(1..2));
        let list = &mut queue.lists[0];
        let removed = loop {
            match list.next().unwrap() {
                what @ ForList::RemoveText(_) => break what,
                what => list.has_done(what, list.turn, true),
            }
        };
        let turn = list.turn;
        queue.want_list("list".into(), texts(1..3));
        queue.lists[0].has_done(removed, turn, true);
        do_all(&mut queue);
        assert_eq!(queue.lists[0].there.len(), 2);
    }

    /// All is tried again then, so the list is gone through while the text is on its way out.
    #[test]
    fn a_step_that_is_given_while_a_text_is_removed_leaves_none_there() {
        let mut queue = Queue::default();
        let mut removals = 0;
        for names in [0..9, 9..10] {
            queue.want_list("list".into(), texts(names));
            while let Some(what) = queue.lists[0].next() {
                let turn = queue.lists[0].turn;
                if matches!(what, ForList::RemoveText(_)) {
                    removals += 1;
                    if removals == 2 {
                        queue.try_all_again();
                    }
                }
                queue.lists[0].has_done(what, turn, removals != 1);
            }
        }
        assert_eq!(queue.lists[0].there, queue.lists[0].named);
    }
}
