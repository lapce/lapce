//! Files that a thread of their own writes, and that are read as they were last given to it.

use std::{
    borrow::Cow,
    fs::{self, File},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Result, anyhow};
use crossbeam_channel::{Sender, unbounded};
use floem_rope::Rope;
use parking_lot::{Mutex, MutexGuard};
use serde::{Serialize, de::DeserializeOwned};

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
    /// That, and whoever ends Lapce is told if it can't be written.
    Told,
}

#[derive(Clone)]
enum Step {
    Write {
        contents: Arc<dyn Contents>,
        care: Care,
    },
    Remove,
    /// Something else than a change of a file.
    Run(Arc<dyn Fn() + Send + Sync>),
}

#[derive(Clone)]
struct Waiting {
    path: PathBuf,
    step: Step,
    /// Not before what was put at these is written.
    after: Vec<PathBuf>,
    /// It could not be done, and is tried again with the next one and as Lapce ends.
    has_failed: bool,
}

#[derive(Default)]
struct Files {
    /// In the order they were given, which is the one they are done in.
    waiting: Mutex<Vec<Waiting>>,
    /// Held while a file is written: the thread and the end of Lapce both write.
    writing: Mutex<()>,
    #[cfg(any(test, feature = "test-support"))]
    fails: std::sync::atomic::AtomicBool,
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
                for () in given {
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
    /// after the power goes.
    pub fn put_safely(
        &self,
        path: PathBuf,
        contents: impl Serialize + Send + Sync + 'static,
        after: &[PathBuf],
    ) {
        self.write(path, Arc::new(Json(contents)), Care::Told, after);
    }

    /// As [`Self::put_safely`], but it is no error of [`Self::write_all`] if it can't be written: what
    /// it was before does as well.
    pub fn put_whole(
        &self,
        path: PathBuf,
        contents: impl Serialize + Send + Sync + 'static,
        after: &[PathBuf],
    ) {
        self.write(path, Arc::new(Json(contents)), Care::Flushed, after);
    }

    /// As [`Self::put_safely`], with the text as it is.
    pub fn put_text(&self, path: PathBuf, text: Rope) {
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

    /// Removes the file at `path` once what was put at all of `after` is written.
    pub fn remove(&self, path: PathBuf, after: &[PathBuf]) {
        self.give(path, Step::Remove, after);
    }

    /// Runs `run` on the thread that writes once what was put at all of `after` is written.
    pub fn run(&self, after: &[PathBuf], run: impl Fn() + Send + Sync + 'static) {
        self.give(PathBuf::new(), Step::Run(Arc::new(run)), after);
    }

    fn give(&self, path: PathBuf, step: Step, after: &[PathBuf]) {
        let mut waiting = self.files.waiting.lock();
        // What failed is tried again.
        for one in waiting.iter_mut() {
            one.has_failed = false;
        }
        waiting.push(Waiting {
            path,
            step,
            after: after.to_vec(),
            has_failed: false,
        });
        drop(waiting);
        self.wake();
    }

    /// The text that was put there last, written or not.
    pub fn read_text(&self, path: &Path) -> Result<String> {
        let waiting = self.files.waiting.lock();
        let last = waiting.iter().rev().find(|one| one.path == path);
        let last = last.map(|last| last.step.clone());
        drop(waiting);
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
        for one in self.files.waiting.lock().iter_mut() {
            one.has_failed = false;
        }
        let mut done = Ok(());
        while let Some(this) = self.files.do_next(&writing) {
            if done.is_ok() {
                done = this;
            }
        }
        done
    }

    /// Whether something that is to be safe could not be written. It is tried again then.
    pub fn try_failed_again(&self) -> bool {
        let mut waiting = self.files.waiting.lock();
        let is_to_be_safe = |one: &Waiting| {
            matches!(
                one.step,
                Step::Write {
                    care: Care::Told,
                    ..
                }
            )
        };
        if !waiting
            .iter()
            .any(|one| one.has_failed && is_to_be_safe(one))
        {
            return false;
        }
        for one in waiting.iter_mut() {
            one.has_failed = false;
        }
        drop(waiting);
        self.wake();
        true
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

    /// Has the thread wait till this goes.
    #[cfg(test)]
    pub fn hold_writing(&self) -> MutexGuard<'_, ()> {
        self.files.writing.lock()
    }

    /// Does nothing of what waits, as where Lapce is killed.
    #[cfg(test)]
    pub fn forget(&self) {
        self.files.waiting.lock().clear();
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
        let waiting = self.waiting.lock();
        let index = waiting.iter().position(|one| !one.has_failed)?;
        let next = waiting[index].clone();
        let mut before = waiting[..index].iter();
        let is_ready = !before.any(|one| next.after.contains(&one.path));
        // It is read from here till the file is there.
        drop(waiting);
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
                    write_whole(&next.path, text.as_bytes(), *care != Care::None)
                });
                (written, *care)
            }
            Step::Remove => match fs::remove_file(&next.path) {
                Err(err) if err.kind() != ErrorKind::NotFound => {
                    (Err(err.into()), Care::None)
                }
                _ => (Ok(()), Care::None),
            },
            Step::Run(run) => {
                run();
                (Ok(()), Care::None)
            }
        };
        let mut waiting = self.waiting.lock();
        if let Err(err) = done {
            tracing::error!("{}: {err:?}", next.path.display());
            waiting[index].has_failed = true;
            return Some(if care == Care::Told { Err(err) } else { Ok(()) });
        }
        // Those before it that failed are of no use any more.
        let is_write = !matches!(next.step, Step::Run(_));
        let mut place = 0;
        waiting.retain(|one| {
            place += 1;
            let is_it = place == index + 1;
            !is_it && (!is_write || place > index || one.path != next.path)
        });
        Some(Ok(()))
    }
}

/// Has the file at `path` be the old one or the whole new one, whenever this ends.
fn write_whole(path: &Path, text: &[u8], is_safe: bool) -> Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    // Another Lapce can write the same file.
    let new = beside(path, &format!("{}.new", std::process::id()));
    let mut file = File::create(&new)?;
    file.write_all(text)?;
    if is_safe {
        file.sync_data()?;
    }
    drop(file);
    fs::rename(new, path)?;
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
        files.put_safely(path.clone(), 1, &[]);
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
        files.put_safely(path.clone(), 1, &[]);
        files.put_safely(path.clone(), 2, &[]);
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
        assert!(files.files.waiting.lock().is_empty());
    }
}
