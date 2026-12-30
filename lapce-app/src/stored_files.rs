//! Files that a thread of their own writes, and that are read as they were last given to it.

use std::{
    borrow::Cow,
    collections::HashMap,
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

/// A text by the file it has.
pub struct Listed {
    pub path: PathBuf,
    /// If it is not there yet, nor on its way.
    pub text: Option<Rope>,
}

#[derive(Clone)]
struct Waiting {
    id: u64,
    path: PathBuf,
    step: Step,
    /// Not before what was put at these is written.
    after: Vec<PathBuf>,
    /// It could not be done, and is tried again with the next one and as Lapce ends.
    has_failed: bool,
}

#[derive(Default)]
struct Queue {
    /// In the order they were given, which is the one they are done in.
    steps: Vec<Waiting>,
    last_id: u64,
    /// The one that is done now.
    now: Option<u64>,
    /// The texts that each list names on the disk, as it was last written.
    listed: HashMap<PathBuf, Vec<PathBuf>>,
}

impl Queue {
    fn waiting(
        &mut self,
        path: PathBuf,
        step: Step,
        after: Vec<PathBuf>,
    ) -> Waiting {
        self.last_id += 1;
        Waiting {
            id: self.last_id,
            path,
            step,
            after,
            has_failed: false,
        }
    }

    fn try_all_again(&mut self) {
        for one in &mut self.steps {
            one.has_failed = false;
        }
    }

    /// Whether one failed that is tried again by itself.
    fn has_failed(&self) -> bool {
        self.steps
            .iter()
            .any(|one| one.has_failed && one.step.is_told())
    }
}

impl Step {
    fn is_told(&self) -> bool {
        match self {
            Step::Write { care, .. } => *care == Care::Told,
            Step::Remove => false,
            Step::Run(_) => true,
        }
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

    /// Has the file at `path` list `texts`, once they are there. An older list that still waits is of
    /// no use then, nor is a text that only that one names, and `gone` go: those of the last list
    /// that are not in this one.
    pub fn put_list(
        &self,
        path: PathBuf,
        contents: impl Serialize + Send + Sync + 'static,
        texts: Vec<Listed>,
        gone: &[PathBuf],
    ) {
        let queue = &mut *self.files.waiting.lock();
        queue.try_all_again();
        let after: Vec<_> = texts.iter().map(|text| text.path.clone()).collect();
        // Those that go once the list is written: it is another's place to name them till then.
        let mut is_named = queue.listed.get(&path).cloned().unwrap_or_default();
        let now = queue.now;
        queue.steps.retain(|one| match &one.step {
            Step::Write { .. } if gone.contains(&one.path) => false,
            Step::Write { .. } if one.path == path && now == Some(one.id) => {
                is_named.extend(one.after.iter().cloned());
                true
            }
            Step::Remove => !after.contains(&one.path),
            _ => true,
        });
        let is_old = |one: &Waiting| {
            let is_write = matches!(one.step, Step::Write { .. });
            is_write && one.path == path && now != Some(one.id)
        };
        // At the place of the old one, as others wait for that.
        let place = queue.steps.iter().position(is_old);
        queue.steps.retain(|one| !is_old(one));
        let mut place = place.unwrap_or(queue.steps.len());
        let safely = |contents| Step::Write {
            contents,
            care: Care::Told,
        };
        for text in texts {
            if let Some(contents) = text.text {
                let step = safely(Arc::new(contents) as Arc<dyn Contents>);
                let step = queue.waiting(text.path, step, Vec::new());
                queue.steps.insert(place, step);
                place += 1;
            }
        }
        let step = safely(Arc::new(Json(contents)));
        let step = queue.waiting(path.clone(), step, after);
        queue.steps.insert(place, step);
        for gone in gone {
            let after = match is_named.contains(gone) {
                true => vec![path.clone()],
                false => Vec::new(),
            };
            let step = queue.waiting(gone.clone(), Step::Remove, after);
            queue.steps.push(step);
        }
        self.wake();
    }

    /// Removes the file at `path` once what was put at all of `after` is written.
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
        let step = queue.waiting(path, step, after.to_vec());
        queue.steps.push(step);
        drop(queue);
        self.wake();
    }

    /// The text that was put there last, written or not.
    pub fn read_text(&self, path: &Path) -> Result<String> {
        let queue = self.files.waiting.lock();
        let last = queue.steps.iter().rev().find(|one| one.path == path);
        let last = last.map(|last| last.step.clone());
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

    #[cfg(test)]
    pub fn count_waiting(&self) -> usize {
        self.files.waiting.lock().steps.len()
    }

    /// Does nothing of what waits, as where Lapce is killed.
    #[cfg(test)]
    pub fn forget(&self) {
        self.files.waiting.lock().steps.clear();
    }

    /// Has the thread wait before it writes, or go on.
    #[cfg(feature = "test-support")]
    pub fn hold(&self, is_held: bool) {
        *self.held.0.lock() = is_held;
        self.held.1.notify_all();
    }
}

impl Files {
    /// Does what waits longest, or says that nothing does.
    fn do_next(&self, _writing: &MutexGuard<()>) -> Option<Result<()>> {
        let mut queue = self.waiting.lock();
        let index = queue.steps.iter().position(|one| !one.has_failed)?;
        let next = queue.steps[index].clone();
        let mut before = queue.steps[..index].iter();
        let is_ready = !before.any(|one| next.after.contains(&one.path));
        queue.now = Some(next.id);
        // It is read from here till the file is there.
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
            Step::Remove => match fs::remove_file(&next.path) {
                Err(err) if err.kind() != ErrorKind::NotFound => {
                    (Err(err.into()), Care::None)
                }
                _ => (Ok(()), Care::None),
            },
            Step::Run(run) => (run(), Care::Told),
        };
        let queue = &mut *self.waiting.lock();
        queue.now = None;
        // It can have been given up meanwhile.
        let index = queue.steps.iter().position(|one| one.id == next.id);
        if let Err(err) = done {
            tracing::error!("{}: {err:?}", next.path.display());
            if let Some(index) = index {
                queue.steps[index].has_failed = true;
            }
            return Some(if care == Care::Told { Err(err) } else { Ok(()) });
        }
        match next.step {
            Step::Write { .. } if !next.after.is_empty() && care == Care::Told => {
                queue.listed.insert(next.path.clone(), next.after);
            }
            Step::Remove => drop(queue.listed.remove(&next.path)),
            _ => {}
        }
        let Some(index) = index else {
            return Some(Ok(()));
        };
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
        assert!(files.files.waiting.lock().steps.is_empty());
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

    /// Lists of texts put one after another, with writes that fail, and an end at any point.
    #[test]
    fn a_list_on_the_disk_has_all_of_its_texts() {
        let mut random = 7u64;
        let mut any = move |of: usize| {
            random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
            (random >> 33) as usize % of
        };
        for round in 0..40 {
            let folder = tempfile::tempdir().unwrap();
            let in_it = |name: &str| folder.path().join(name);
            let [list, old, waits] = ["list", "old", "waits"].map(in_it);
            fs::write(&old, "old").unwrap();
            let files = StoredFiles::new();
            let writing = files.hold_writing();
            let mut last: Vec<String> = Vec::new();
            let mut all = Vec::new();
            for turn in 0..12 {
                let mut now: Vec<_> = (0..3).map(|_| any(5).to_string()).collect();
                now.sort();
                now.dedup();
                let texts = now.iter().map(|name| Listed {
                    path: in_it(name),
                    text: (!last.contains(name)).then(|| name.as_str().into()),
                });
                let gone = last.iter().filter(|name| !now.contains(name));
                let gone: Vec<_> = gone.map(|name| in_it(name)).collect();
                files.put_list(list.clone(), now.clone(), texts.collect(), &gone);
                if turn == 0 {
                    files.remove(old.clone(), std::slice::from_ref(&list));
                    files.put_whole(waits.clone(), 1, std::slice::from_ref(&list));
                }
                all.push(now.clone());
                last = now;
                for _ in 0..any(6) {
                    files.fail_writes(any(3) == 0);
                    let _ = files.files.do_next(&writing);
                    // As a kill would leave it.
                    match fs::read_to_string(&list) {
                        Ok(text) => {
                            let of: Vec<String> =
                                serde_json::from_str(&text).unwrap();
                            assert!(all.contains(&of));
                            for name in of {
                                let text = fs::read_to_string(in_it(&name));
                                assert_eq!(text.unwrap(), name, "round {round}");
                            }
                        }
                        Err(_) => assert!(old.exists() && !waits.exists()),
                    }
                }
            }
            files.fail_writes(false);
            drop(writing);
            files.write_all().unwrap();
            let mut names = names(folder.path());
            names.retain(|name| *name != "list" && *name != "waits");
            assert_eq!(names, last, "round {round}");
            assert_eq!(files.count_waiting(), 0);
        }
    }

    #[test]
    fn a_list_put_while_the_one_before_is_written_has_all_of_its_texts() {
        let folder = tempfile::tempdir().unwrap();
        let list = folder.path().join("list");
        let files = StoredFiles::new();
        let mut last: Vec<usize> = Vec::new();
        for turn in 0..600 {
            let now: Vec<_> = [turn / 3 % 7, 10 + turn % 5].into();
            let in_it = |n: &usize| folder.path().join(n.to_string());
            let texts = now.iter().map(|n| Listed {
                path: in_it(n),
                text: (!last.contains(n)).then(|| n.to_string().into()),
            });
            let gone: Vec<_> = last
                .iter()
                .filter(|n| !now.contains(n))
                .map(in_it)
                .collect();
            files.fail_writes(turn % 4 == 0);
            files.put_list(list.clone(), now.clone(), texts.collect(), &gone);
            std::thread::sleep(Duration::from_micros(turn as u64 % 11 * 40));
            last = now;
        }
        files.fail_writes(false);
        files.write_all().unwrap();
        assert_eq!(files.read::<Vec<usize>>(&list).unwrap(), last);
        for n in &last {
            let text = fs::read_to_string(folder.path().join(n.to_string()));
            assert_eq!(text.unwrap(), n.to_string());
        }
        assert_eq!(names(folder.path()).len(), 3);
        assert_eq!(files.count_waiting(), 0);
    }
}
