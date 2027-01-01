//! What is kept of reviews on this machine's disk, a folder for each piece of work, which several
//! Lapces can have open at once.

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    ffi::OsStr,
    fs::{self, File},
    io::{ErrorKind, Write},
    marker::PhantomData,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result};
use floem_store::Patch;
use lapce_rpc::source_control::{WorkBefore, WorkName, text_id};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

/// The next number, which all versions have in one file.
const NEXT_NUMBER: &str = "next-number";

const LOCK: &str = "lock";

/// Texts by [`text_id`].
pub type Texts = HashMap<String, Arc<str>>;

/// Something of a piece of work that is kept, a list of it in a file of its own.
pub trait Kept:
    Clone + PartialEq + Serialize + DeserializeOwned + Patch + Send + 'static
{
    /// What all of them are called, also in their file and by it.
    const NAME: &'static str;

    /// The version of the format. An older Lapce goes on with a file of its own version, which is
    /// joined with the one of this.
    const VERSION: u32;

    /// The folder of the texts that they are about. An older Lapce takes those from the folder of
    /// one kind that none of the kind needs.
    const TEXTS: &'static str;

    /// Whether their texts are read with them.
    const IS_READ_WITH_TEXTS: bool;

    /// Whether a text is safe on the disk before what is about it is there. Where it is not, one
    /// that is lost with the power is as one that never was.
    const HAS_SAFE_TEXTS: bool;

    /// What a window has beside them.
    type Beside: Default;

    /// What a window has changed, on its way to the disk.
    type Change: Send;

    fn to_write(all: &[Self], beside: &mut Self::Beside) -> Self::Change;

    /// Two changes as one.
    fn both(before: Self::Change, after: Self::Change) -> Self::Change;

    /// The texts that a change brings along.
    fn texts_with(change: &Self::Change) -> HashMap<&str, Cow<'_, str>>;

    /// Those on the disk with the change. `text` reads one from there.
    fn changed(
        on_disk: Vec<Self>,
        change: &Self::Change,
        text: &(dyn Fn(&str) -> Option<String> + Sync),
    ) -> Vec<Self>;

    /// What a window has after an answer of the disk. `has_changed` if it has changed more since.
    fn taken_in(
        ours: Vec<Self>,
        on_disk: Vec<Self>,
        has_changed: bool,
        beside: &mut Self::Beside,
        texts: Texts,
    ) -> Vec<Self>;

    /// Those of files of two versions.
    fn joined(all: Vec<Self>, others: &[Self]) -> Vec<Self>;

    /// The ids of the texts that it needs.
    fn texts(&self) -> impl Iterator<Item = &str>;

    /// Whether it was there when the work went on under another name.
    fn was_there(&self, before: &WorkBefore) -> bool;

    /// Whether it is but a trace of one, which no other work needs.
    fn is_gone(&self) -> bool;

    /// Notes that it went on from the base's own branch. Whether that is something to write.
    fn goes_along(&mut self) -> bool;

    /// Gives those a number that need one, from `next` on, and says which is the next one then.
    /// None where they have no numbers.
    fn give_numbers(all: &mut [Self], next: Option<u32>) -> Option<u32>;
}

/// Short, as Windows takes no path of more than 260 letters, and there are three in one.
fn short_name(name: &str) -> String {
    text_id(name.as_bytes())
}

/// What a file has.
#[derive(Serialize, Deserialize)]
struct OnDisk<T> {
    /// For a person who looks into the folder.
    of: String,
    /// By their name.
    #[serde(flatten)]
    all: HashMap<String, Vec<T>>,
}

/// Those of one kind of a repository's pieces of work.
#[derive(Debug)]
pub struct KeptFolder<T> {
    folder: PathBuf,
    repository: String,
    version: u32,
    kind: PhantomData<fn() -> T>,
}

impl<T> Clone for KeptFolder<T> {
    fn clone(&self) -> Self {
        Self {
            folder: self.folder.clone(),
            repository: self.repository.clone(),
            version: self.version,
            kind: PhantomData,
        }
    }
}

impl<T: Kept> KeptFolder<T> {
    /// The one within `folder` for a repository, by its machine and its common folder.
    pub fn new(folder: &Path, machine: &str, repository: &Path) -> Self {
        let repository = format!("{machine} {}", repository.display());
        Self {
            folder: folder.join(short_name(&repository)),
            repository,
            version: T::VERSION,
            kind: PhantomData,
        }
    }

    /// As a Lapce of another version has it.
    #[cfg(test)]
    pub(super) fn of_version(self, version: u32) -> Self {
        Self { version, ..self }
    }

    #[cfg(test)]
    pub(super) fn texts_folder(&self, work: &WorkName) -> PathBuf {
        self.folder_of(work).join(T::TEXTS)
    }

    /// Those of `work`. If that never had any it gets those of the nearest work before it that has.
    pub fn open(
        &self,
        work: &WorkName,
        before: &[WorkBefore],
    ) -> Result<(Vec<T>, Texts)> {
        // Nothing is made for one that has none.
        if !self.folder.exists() {
            return Ok(Default::default());
        }
        let _lock = self.lock()?;
        let mut had = self.has_had_any(work);
        for before in before.iter().filter(|before| before.name != *work) {
            if had || !self.has_had_any(&before.name) {
                continue;
            }
            let mut all = self.read(&before.name)?.kept;
            let has_any = !all.is_empty();
            let mut there: Vec<_> =
                all.iter_mut().filter(|of| of.was_there(before)).collect();
            // It had none then, and what is farther back went on past it.
            if there.is_empty() && has_any {
                continue;
            }
            there.retain(|of| !of.is_gone());
            if there.is_empty() {
                break;
            }
            let along: Vec<_> = there.iter().map(|of| (**of).clone()).collect();
            self.copy(&before.name, work, &along)?;
            if before.is_of_base {
                let went = there.iter_mut().map(|of| of.goes_along());
                if went.filter(|is_change| *is_change).count() > 0 {
                    self.write(&before.name, &all)?;
                }
            }
            had = true;
        }
        if !had {
            return Ok(Default::default());
        }
        let kept = self.read(work)?.kept;
        let texts = match T::IS_READ_WITH_TEXTS {
            true => self.texts(work, kept.iter().flat_map(T::texts)),
            false => Texts::new(),
        };
        Ok((kept, texts))
    }

    /// Puts `change` onto what is there, which another Lapce can have written, and gives all that
    /// then are, with the texts that `change` does not have.
    pub fn join(
        &self,
        work: &WorkName,
        change: &T::Change,
    ) -> Result<(Vec<T>, Texts)> {
        let folder = self.folder_of(work).join(T::TEXTS);
        fs::create_dir_all(&folder)?;
        let _lock = self.lock()?;
        let read = self.read(work)?;
        let mut all = T::changed(read.kept, change, &|id| self.text(work, id));
        self.give_numbers(work, &mut all)?;
        let needed: HashSet<_> = all.iter().flat_map(T::texts).collect();
        let texts = T::texts_with(change);
        for id in &needed {
            if let Some(text) = texts.get(id) {
                let path = folder.join(id);
                let there = fs::read(&path).ok();
                if there.is_none_or(|there| there != text.as_bytes()) {
                    write_whole(&path, text.as_bytes(), T::HAS_SAFE_TEXTS)?;
                }
            }
        }
        self.write(work, &all)?;
        if !read.has_others {
            let is_needed = |name: &OsStr| {
                name.to_str().is_some_and(|name| {
                    needed.contains(name) || read.used_by_older.contains(name)
                })
            };
            for entry in fs::read_dir(&folder)?.flatten() {
                if !is_needed(&entry.file_name()) {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        let texts = match T::IS_READ_WITH_TEXTS {
            true => {
                let more = needed.iter().copied();
                self.texts(work, more.filter(|id| !texts.contains_key(id)))
            }
            false => Texts::new(),
        };
        Ok((all, texts))
    }

    /// Those that another Lapce has just taken away are not among them.
    fn texts<'a>(
        &self,
        work: &WorkName,
        ids: impl Iterator<Item = &'a str>,
    ) -> Texts {
        let ids: HashSet<_> = ids.collect();
        ids.into_iter()
            .filter_map(|id| Some((id.to_string(), self.text(work, id)?.into())))
            .collect()
    }

    /// A text that something of `work` is about.
    pub fn text(&self, work: &WorkName, id: &str) -> Option<String> {
        let path = self.folder_of(work).join(T::TEXTS).join(id);
        let text = fs::read_to_string(path).ok()?;
        // It can be one that was not whole on the disk when the power went.
        (text_id(text.as_bytes()) == id).then_some(text)
    }

    fn give_numbers(&self, work: &WorkName, all: &mut [T]) -> Result<()> {
        let path = self.folder_of(work).join(NEXT_NUMBER);
        let kept = fs::read_to_string(&path).ok();
        let kept: Option<u32> = kept.and_then(|next| next.trim().parse().ok());
        let next = T::give_numbers(all, kept);
        if let Some(next) = next.filter(|_| next != kept) {
            // Before those that have them, so that none of these is given again.
            write_whole(&path, next.to_string().as_bytes(), true)?;
        }
        Ok(())
    }

    fn copy(&self, from: &WorkName, to: &WorkName, all: &[T]) -> Result<()> {
        let [from, to_folder] = [from, to].map(|work| self.folder_of(work));
        fs::create_dir_all(to_folder.join(T::TEXTS))?;
        let ids: HashSet<_> = all.iter().flat_map(T::texts).collect();
        for id in ids {
            let [from, to] =
                [&from, &to_folder].map(|folder| folder.join(T::TEXTS).join(id));
            if let Ok(text) = fs::read(from) {
                write_whole(&to, &text, T::HAS_SAFE_TEXTS)?;
            }
        }
        if let Ok(next) = fs::read(from.join(NEXT_NUMBER)) {
            write_whole(&to_folder.join(NEXT_NUMBER), &next, true)?;
        }
        self.write(to, all)
    }

    /// Also if a file of them cannot be read.
    fn has_had_any(&self, work: &WorkName) -> bool {
        let Ok(files) = fs::read_dir(self.folder_of(work)) else {
            return false;
        };
        files
            .flatten()
            .any(|file| version_of(T::NAME, &file.file_name()).is_some())
    }

    fn read(&self, work: &WorkName) -> Result<Read<T>> {
        let folder = self.folder_of(work);
        let mut read = Read {
            kept: Vec::new(),
            used_by_older: HashSet::new(),
            has_others: false,
        };
        for version in 1..=self.version {
            let path = folder.join(file_name(T::NAME, version));
            let text = match fs::read(&path) {
                Ok(text) => text,
                Err(err) if err.kind() == ErrorKind::NotFound => continue,
                Err(err) => {
                    let path = path.display().to_string();
                    return Err(err).context(path);
                }
            };
            match parse_file(&text) {
                Ok(kept) => {
                    if version < self.version {
                        let texts = kept.iter().flat_map(T::texts);
                        read.used_by_older.extend(texts.map(str::to_string));
                    }
                    read.kept = T::joined(read.kept, &kept);
                }
                Err(err) => {
                    let aside = put_aside(&path)?;
                    tracing::error!(
                        "The review {} in {} cannot be read: {err}. They are now in {}.",
                        T::NAME,
                        path.display(),
                        aside.display()
                    );
                }
            }
        }
        if let Ok(files) = fs::read_dir(&folder) {
            read.has_others = files.flatten().any(|file| {
                let name = file.file_name();
                version_of(T::NAME, &name).is_some_and(|version| {
                    version > self.version || name != *file_name(T::NAME, version)
                })
            });
        }
        Ok(read)
    }

    fn write(&self, work: &WorkName, all: &[T]) -> Result<()> {
        let of = match work {
            WorkName::Branch(name) => name,
            WorkName::Commit(id) => id,
        };
        let kept = OnDisk {
            of: format!("{}, {of}", self.repository),
            all: HashMap::from([(T::NAME.to_string(), all.to_vec())]),
        };
        let path = self.folder_of(work).join(file_name(T::NAME, self.version));
        write_whole(&path, &serde_json::to_vec_pretty(&kept)?, true)
    }

    fn folder_of(&self, work: &WorkName) -> PathBuf {
        // A disk can take "A" for "a", and git does not.
        let name = match work {
            WorkName::Branch(name) => format!("branch {name}"),
            WorkName::Commit(id) => format!("commit {id}"),
        };
        self.folder.join(short_name(&name))
    }

    /// One for all works of the repository, as they go from one to another.
    fn lock(&self) -> Result<File> {
        fs::create_dir_all(&self.folder)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.folder.join(LOCK))?;
        lock.lock()?;
        Ok(lock)
    }
}

struct Read<T> {
    kept: Vec<T>,
    used_by_older: HashSet<String>,
    /// Whether there is a file of a newer version, or one that was put aside. They can need texts
    /// that nothing here does.
    has_others: bool,
}

fn parse_file<T: Kept>(text: &[u8]) -> Result<Vec<T>> {
    let mut kept: OnDisk<T> = serde_json::from_slice(text)?;
    let all = kept.all.remove(T::NAME);
    all.with_context(|| format!("it has no {}", T::NAME))
}

fn file_name(kind: &str, version: u32) -> String {
    format!("{kind}-{version}.json")
}

/// The version of a file of this kind, also of one that was put aside.
fn version_of(kind: &str, name: &OsStr) -> Option<u32> {
    let name = name.to_str()?.strip_prefix(kind)?.strip_prefix('-')?;
    let (version, rest) = name.split_once('.')?;
    let is_one = rest == "json" || rest.starts_with("json.unreadable-");
    is_one.then(|| version.parse().ok())?
}

/// Gives it a name that no file has.
fn put_aside(path: &Path) -> Result<PathBuf> {
    for n in 1.. {
        let mut name = path.as_os_str().to_os_string();
        name.push(format!(".unreadable-{n}"));
        let aside = PathBuf::from(name);
        if !aside.exists() {
            fs::rename(path, &aside)?;
            return Ok(aside);
        }
    }
    unreachable!("there is always another number")
}

/// Has the file at `path` be the old one or the whole new one, whenever this ends. If it `is_safe`
/// that is so too where the power goes.
fn write_whole(path: &Path, text: &[u8], is_safe: bool) -> Result<()> {
    let mut new = path.as_os_str().to_os_string();
    new.push(".new");
    let new = PathBuf::from(new);
    let mut file = File::create(&new)?;
    file.write_all(text)?;
    if is_safe {
        file.sync_data()?;
    }
    drop(file);
    fs::rename(new, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{
        process::Command,
        thread,
        time::{Duration, Instant},
    };

    use lapce_core::process::Start as _;

    use super::*;
    use crate::review::comment::{
        About, Comment, CommentSide, CommentsToWrite, now,
    };

    type CommentFolder = KeptFolder<Comment>;

    fn branch(name: &str) -> WorkName {
        WorkName::Branch(format!("refs/heads/{name}"))
    }

    fn folder_in(folder: &Path) -> CommentFolder {
        CommentFolder::new(folder, "Local", Path::new("/r/.git"))
    }

    fn comment(text: &str, on: &str) -> Comment {
        let about = About {
            side: CommentSide::New,
            lines: 0..1,
            path: "a.txt".into(),
            base_path: None,
            text: text_id(on.as_bytes()),
        };
        Comment::new(text.into(), vec![about], true)
    }

    fn texts(all: &[&str]) -> Texts {
        all.iter()
            .map(|text| (text_id(text.as_bytes()), (*text).into()))
            .collect()
    }

    fn join(
        folder: &CommentFolder,
        work: &WorkName,
        ours: &[Comment],
        texts: &Texts,
    ) -> Result<Vec<Comment>> {
        let (comments, texts) = (ours.to_vec(), texts.clone());
        let change = CommentsToWrite { comments, texts };
        folder.join(work, &change).map(|(all, _)| all)
    }

    /// The number and the text of each that is not deleted.
    fn told(comments: &[Comment]) -> Vec<(u32, &str)> {
        let shown = comments.iter().filter(|comment| !comment.is_deleted);
        shown
            .map(|comment| (comment.number.unwrap(), &*comment.text))
            .collect()
    }

    fn kept_texts(folder: &CommentFolder, work: &WorkName) -> usize {
        fs::read_dir(folder.folder_of(work).join(Comment::TEXTS))
            .unwrap()
            .count()
    }

    fn before(name: WorkName, is_of_base: bool) -> WorkBefore {
        WorkBefore {
            name,
            until: now() / 1000 + 1,
            is_of_base,
        }
    }

    #[test]
    fn what_is_kept_is_there_again_with_its_text() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let work = branch("work");
        assert_eq!(folder.open(&work, &[]).unwrap(), Default::default());
        assert_eq!(fs::read_dir(disk.path()).unwrap().count(), 0);
        let ours = [comment("one", "a\n"), comment("two", "a\n")];
        let all = join(&folder, &work, &ours, &texts(&["a\n"])).unwrap();
        assert_eq!(told(&all), [(1, "one"), (2, "two")]);
        let again = folder_in(disk.path()).open(&work, &[]).unwrap();
        assert_eq!(again, (all, texts(&["a\n"])));
        assert_eq!(kept_texts(&folder, &work), 1);
        for other in [branch("Work"), WorkName::Commit("work".into())] {
            assert_eq!(folder.open(&other, &[]).unwrap().0, []);
        }
        let other = CommentFolder::new(disk.path(), "Local", Path::new("/s/.git"));
        assert_eq!(other.open(&work, &[]).unwrap().0, []);
    }

    #[test]
    fn a_number_is_given_once_and_a_text_goes_with_its_last_comment() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let work = branch("work");
        let ours = [comment("one", "a"), comment("two", "b")];
        let mut all = join(&folder, &work, &ours, &texts(&["a", "b"])).unwrap();
        all[1].delete();
        let mut all = join(&folder, &work, &all, &Texts::new()).unwrap();
        assert_eq!(kept_texts(&folder, &work), 2, "it can come back");
        all[1].end_way_back();
        let all = join(&folder, &work, &all, &Texts::new()).unwrap();
        assert_eq!(kept_texts(&folder, &work), 1);
        assert_eq!(told(&all), [(1, "one")]);
        let all =
            join(&folder, &work, &[comment("three", "a")], &texts(&["a"])).unwrap();
        assert_eq!(told(&all), [(1, "one"), (3, "three")]);
    }

    #[test]
    fn two_lapces_come_to_one_state() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let work = branch("work");
        let one = [comment("one", "a")];
        let mut here = join(&folder, &work, &one, &texts(&["a"])).unwrap();
        let mut there = folder.open(&work, &[]).unwrap().0;
        there[0].set_text("changed".into());
        join(&folder, &work, &there, &Texts::new()).unwrap();
        // The later change wins, also over one that is on disk already.
        here[0].changed = there[0].changed;
        here[0].delete();
        let all = join(&folder, &work, &here, &Texts::new()).unwrap();
        assert_eq!(told(&all), []);
        there = all.clone();
        there[0].bring_back();
        join(&folder, &work, &there, &Texts::new()).unwrap();
        let all = join(&folder, &work, &here, &Texts::new()).unwrap();
        assert_eq!(told(&all), [(1, "one")]);
    }

    #[test]
    fn many_that_write_at_once_lose_nothing() {
        let disk = tempfile::tempdir().unwrap();
        let work = branch("work");
        thread::scope(|scope| {
            for n in 0..8 {
                let (work, disk) = (&work, disk.path());
                scope.spawn(move || {
                    let folder = folder_in(disk);
                    let mut ours = Vec::new();
                    for m in 0..10 {
                        ours.push(comment(&format!("{n} {m}"), "a"));
                        ours = join(&folder, work, &ours, &texts(&["a"])).unwrap();
                    }
                });
            }
        });
        let all = folder_in(disk.path()).open(&work, &[]).unwrap().0;
        let numbers: Vec<_> = told(&all).iter().map(|(n, _)| *n).collect();
        assert_eq!(numbers, (1..=80).collect::<Vec<_>>());
    }

    #[test]
    fn an_older_and_a_newer_lapce_go_on_side_by_side() {
        let disk = tempfile::tempdir().unwrap();
        let work = branch("work");
        let old = folder_in(disk.path());
        let new = CommentFolder {
            version: Comment::VERSION + 1,
            ..folder_in(disk.path())
        };
        let mut of_old =
            join(&old, &work, &[comment("one", "a")], &texts(&["a"])).unwrap();
        let all = join(&new, &work, &[comment("two", "b")], &texts(&["b"])).unwrap();
        assert_eq!(told(&all), [(1, "one"), (2, "two")]);
        of_old.push(comment("three", "a"));
        of_old[0].set_text("changed".into());
        let of_old = join(&old, &work, &of_old, &texts(&["a"])).unwrap();
        assert_eq!(told(&of_old), [(1, "changed"), (3, "three")]);
        assert_eq!(kept_texts(&old, &work), 2, "the newer one's too");
        let (mut all, texts) = new.open(&work, &[]).unwrap();
        assert_eq!(told(&all), [(1, "changed"), (2, "two"), (3, "three")]);
        assert_eq!(texts.len(), 2);
        // The older one does not know that these are gone.
        for comment in &mut all {
            comment.delete();
            comment.end_way_back();
        }
        join(&new, &work, &all, &Texts::new()).unwrap();
        let (all, texts) = old.open(&work, &[]).unwrap();
        assert_eq!((told(&all).len(), texts.len()), (2, 1));
    }

    #[test]
    fn a_file_that_cannot_be_read_is_put_aside() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let [work, old] = ["work", "old"].map(branch);
        join(&folder, &work, &[comment("one", "a")], &texts(&["a"])).unwrap();
        join(&folder, &old, &[comment("old", "a")], &texts(&["a"])).unwrap();
        let path = folder
            .folder_of(&work)
            .join(file_name(Comment::NAME, Comment::VERSION));
        for n in 1..3 {
            fs::write(&path, "{ \"of").unwrap();
            // It has had some, and takes none of another work.
            let before = [before(old.clone(), false)];
            for _ in 0..2 {
                assert_eq!(folder.open(&work, &before).unwrap().0, []);
            }
            let aside = format!("{}.unreadable-{n}", path.display());
            assert_eq!(fs::read_to_string(aside).unwrap(), "{ \"of");
        }
        let all =
            join(&folder, &work, &[comment("two", "a")], &texts(&["a"])).unwrap();
        assert_eq!(told(&all), [(2, "two")], "the number is not given again");
        // A person can mend the file, whose comments were written on this text.
        let ours = [comment("three", "b")];
        join(&folder, &work, &ours, &texts(&["b"])).unwrap();
        let mut all = folder.open(&work, &[]).unwrap().0;
        all.iter_mut().for_each(|comment| {
            comment.delete();
            comment.end_way_back();
        });
        join(&folder, &work, &all, &Texts::new()).unwrap();
        assert_eq!(kept_texts(&folder, &work), 2);
    }

    #[test]
    fn work_that_never_had_any_gets_those_of_the_nearest_before_it() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let [work, near, far] = ["work", "near", "far"].map(branch);
        // The numbers go by the time at which each was written.
        let one = comment("one", "a");
        let mut deleted = comment("deleted", "b");
        deleted.delete();
        let mut later = comment("later", "b");
        later.written += 3_600_000;
        let of_near = [one, deleted, later];
        join(&folder, &near, &of_near, &texts(&["a", "b"])).unwrap();
        join(&folder, &far, &[comment("far", "a")], &texts(&["a"])).unwrap();
        let steps = [
            before(WorkName::Commit("none".into()), false),
            before(near.clone(), false),
            before(far.clone(), false),
        ];
        let (all, texts) = folder.open(&work, &steps).unwrap();
        assert_eq!(told(&all), [(1, "one")]);
        assert_eq!(texts.len(), 1);
        assert_eq!(folder.open(&near, &[]).unwrap().0.len(), 3, "copied");
        // Each goes on by itself, and none comes twice.
        let mut all = all;
        all[0].delete();
        join(&folder, &work, &all, &Texts::new()).unwrap();
        assert_eq!(told(&folder.open(&work, &steps).unwrap().0), []);
        let more = [comment("more", "a")];
        let all = join(&folder, &work, &more, &self::texts(&["a"])).unwrap();
        assert_eq!(told(&all), [(4, "more")]);
    }

    #[test]
    fn the_nearest_work_that_has_had_any_ends_the_search() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let [far, near, work, other] = ["far", "near", "work", "other"].map(branch);
        let ours = [comment("one", "a")];
        join(&folder, &far, &ours, &texts(&["a"])).unwrap();
        let to_far = before(far.clone(), false);
        let mut all = folder.open(&near, &[to_far.clone()]).unwrap().0;
        let steps = [before(near.clone(), false), to_far.clone()];
        all[0].delete();
        join(&folder, &near, &all, &Texts::new()).unwrap();
        assert_eq!(folder.open(&work, &steps).unwrap().0, []);
        all[0].end_way_back();
        join(&folder, &near, &all, &Texts::new()).unwrap();
        assert_eq!(folder.open(&work, &steps).unwrap().0, []);

        // What was written after it went on says nothing of what it had then.
        let mut later = comment("later", "a");
        later.written += 3_600_000;
        join(&folder, &other, &[later], &texts(&["a"])).unwrap();
        let steps = [before(other.clone(), false), to_far.clone()];
        assert_eq!(told(&folder.open(&work, &steps).unwrap().0), [(1, "one")]);

        // One whose file cannot be read has had some.
        let broken = folder
            .folder_of(&other)
            .join(file_name(Comment::NAME, Comment::VERSION));
        fs::write(broken, "{").unwrap();
        let again = branch("again");
        assert_eq!(folder.open(&again, &steps).unwrap().0, []);
    }

    #[test]
    fn those_of_the_base_go_along_to_one_branch() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let [main, first, second] = ["main", "first", "second"].map(branch);
        let mut here =
            join(&folder, &main, &[comment("one", "a")], &texts(&["a"])).unwrap();
        let steps = [before(main.clone(), true)];
        assert_eq!(told(&folder.open(&first, &steps).unwrap().0), [(1, "one")]);
        assert_eq!(folder.open(&second, &steps).unwrap().0, []);
        // Here nobody has told of that yet.
        here[0].set_text("changed".into());
        here.push(comment("two", "a"));
        join(&folder, &main, &here, &texts(&["a"])).unwrap();
        assert_eq!(told(&folder.open(&second, &steps).unwrap().0), [(2, "two")]);
        assert_eq!(folder.open(&main, &[]).unwrap().0.len(), 2);
    }

    const WRITES_IN: &str = "LAPCE_TEST_WRITES_COMMENTS_IN";

    /// Writes till it is killed, for the test below.
    #[test]
    fn a_process_that_writes() {
        let Some(disk) = std::env::var_os(WRITES_IN) else {
            return;
        };
        let folder = folder_in(Path::new(&disk));
        // Its parent can end before it is killed.
        let till = Instant::now() + Duration::from_secs(20);
        for n in 0..500 {
            if Instant::now() > till {
                return;
            }
            let text = format!("{n} {}", "long ".repeat(20_000));
            let ours = [comment(&text, &text)];
            join(&folder, &branch("work"), &ours, &texts(&[&text])).unwrap();
        }
    }

    #[test]
    fn a_kill_while_it_writes_leaves_what_was_there() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let work = branch("work");
        let mut had = 0;
        for round in 0..8 {
            let test = "review::kept_folder::tests::a_process_that_writes";
            let mut process = Command::new(std::env::current_exe().unwrap())
                .args([test, "--exact"])
                .env(WRITES_IN, disk.path())
                .stdout(std::process::Stdio::null())
                .start()
                .unwrap();
            while folder.open(&work, &[]).unwrap().0.len() <= had {
                thread::sleep(Duration::from_millis(1));
            }
            thread::sleep(Duration::from_millis(round * 7));
            process.kill().unwrap();
            process.wait().unwrap();
            let (all, texts) = folder.open(&work, &[]).unwrap();
            assert!(all.len() > had);
            had = all.len();
            for comment in &all {
                assert!(texts.contains_key(&comment.about[0].text));
            }
            let is_aside = |file: fs::DirEntry| {
                file.file_name().to_string_lossy().contains("unreadable")
            };
            let mut files = fs::read_dir(folder.folder_of(&work)).unwrap();
            assert!(!files.any(|file| is_aside(file.unwrap())));
        }
    }
}
