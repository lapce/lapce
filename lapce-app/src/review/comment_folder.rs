//! Comments on this machine's disk, a folder for each piece of work, which several Lapces can have
//! open at once.

use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fs::{self, File},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result};
use lapce_rpc::source_control::{WorkBefore, WorkName};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::comment::{Comment, joined};

/// The version of the format of [`Kept`]. An older Lapce goes on with a file of its own version,
/// whose comments are joined with those here.
const VERSION: u32 = 1;

/// The next number, which all versions have in one file.
const NEXT_NUMBER: &str = "next-number";

const TEXTS: &str = "texts";

const LOCK: &str = "lock";

/// The texts that comments were written on, by [`text_id`].
pub type Texts = HashMap<String, Arc<str>>;

pub fn text_id(text: &str) -> String {
    hex(text.as_bytes())
}

/// Short, as Windows takes no path of more than 260 letters, and there are three in one.
fn hex(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    hash[..10]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// What a file has.
#[derive(Default, Serialize, Deserialize)]
struct Kept {
    /// For a person who looks into the folder.
    of: String,
    comments: Vec<Comment>,
}

/// The comments of a repository's pieces of work.
#[derive(Clone, Debug)]
pub struct CommentFolder {
    folder: PathBuf,
    repository: String,
    version: u32,
}

impl CommentFolder {
    /// The one within `folder` for a repository, by its machine and its common folder.
    pub fn new(folder: &Path, machine: &str, repository: &Path) -> Self {
        let repository = format!("{machine} {}", repository.display());
        Self {
            folder: folder.join(hex(repository.as_bytes())),
            repository,
            version: VERSION,
        }
    }

    /// The comments of `work`. If that never had any it gets those of the nearest work before it
    /// that has.
    pub fn open(
        &self,
        work: &WorkName,
        before: &[WorkBefore],
    ) -> Result<(Vec<Comment>, Texts)> {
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
            let all = self.read(&before.name)?.comments;
            let was_there = |comment: &&Comment| {
                comment.written / 1000 <= before.until
                    && !(before.is_of_base && comment.gone_along)
            };
            let there: Vec<_> = all.iter().filter(was_there).cloned().collect();
            // It had none then, and what is farther back went on past it.
            if there.is_empty() && !all.is_empty() {
                continue;
            }
            let along: Vec<_> = there
                .into_iter()
                .filter(|comment| !comment.is_deleted)
                .collect();
            if along.is_empty() {
                break;
            }
            self.copy(&before.name, work, &along)?;
            if before.is_of_base {
                let ids: HashSet<_> =
                    along.iter().map(|comment| &comment.id).collect();
                let mut all = all.clone();
                for comment in &mut all {
                    comment.gone_along |= ids.contains(&comment.id);
                }
                self.write(&before.name, &all)?;
            }
            had = true;
        }
        if !had {
            return Ok(Default::default());
        }
        let read = self.read(work)?;
        let texts = self.texts(work, &read.comments, &Texts::new());
        Ok((read.comments, texts))
    }

    /// Joins `ours` with what another Lapce has written since, and gives all that then are, with
    /// their numbers. `texts` has those that `ours` were written on.
    pub fn join(
        &self,
        work: &WorkName,
        ours: &[Comment],
        texts: &Texts,
    ) -> Result<Vec<Comment>> {
        fs::create_dir_all(self.folder_of(work).join(TEXTS))?;
        let _lock = self.lock()?;
        let read = self.read(work)?;
        let mut all = joined(read.comments, ours);
        self.give_numbers(work, &mut all)?;
        let folder = self.folder_of(work).join(TEXTS);
        for id in texts_of(&all) {
            if let Some(text) = texts.get(id)
                && !folder.join(id).exists()
            {
                write_whole(&folder.join(id), text.as_bytes())?;
            }
        }
        self.write(work, &all)?;
        let mut used: HashSet<_> = texts_of(&all).map(str::to_string).collect();
        used.extend(read.used_by_older);
        if !read.has_others {
            for entry in fs::read_dir(&folder)?.flatten() {
                let name = entry.file_name();
                if !name.to_str().is_some_and(|name| used.contains(name)) {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        Ok(all)
    }

    /// The texts of `comments` that are not `known`, but for those that another Lapce has just
    /// taken away.
    pub fn texts(
        &self,
        work: &WorkName,
        comments: &[Comment],
        known: &Texts,
    ) -> Texts {
        let folder = self.folder_of(work).join(TEXTS);
        let ids: HashSet<_> = texts_of(comments).collect();
        ids.into_iter()
            .filter(|id| !known.contains_key(*id))
            .filter_map(|id| {
                let text = fs::read_to_string(folder.join(id)).ok()?;
                Some((id.to_string(), text.into()))
            })
            .collect()
    }

    fn give_numbers(&self, work: &WorkName, all: &mut [Comment]) -> Result<()> {
        let highest = all.iter().filter_map(|comment| comment.number).max();
        let path = self.folder_of(work).join(NEXT_NUMBER);
        let kept = fs::read_to_string(&path).ok();
        let kept: Option<u32> = kept.and_then(|next| next.trim().parse().ok());
        let first = kept.unwrap_or(1).max(highest.map_or(1, |n| n + 1));
        let mut next = first;
        for comment in all.iter_mut() {
            if comment.number.is_none() && !comment.is_deleted {
                comment.number = Some(next);
                next += 1;
            }
        }
        if kept != Some(next) {
            // Before the comments, so that none of these is given again.
            write_whole(&path, next.to_string().as_bytes())?;
        }
        Ok(())
    }

    fn copy(
        &self,
        from: &WorkName,
        to: &WorkName,
        comments: &[Comment],
    ) -> Result<()> {
        let [from, to_folder] = [from, to].map(|work| self.folder_of(work));
        fs::create_dir_all(to_folder.join(TEXTS))?;
        for id in texts_of(comments) {
            let [from, to] =
                [&from, &to_folder].map(|folder| folder.join(TEXTS).join(id));
            if let Ok(text) = fs::read(from) {
                write_whole(&to, &text)?;
            }
        }
        if let Ok(next) = fs::read(from.join(NEXT_NUMBER)) {
            write_whole(&to_folder.join(NEXT_NUMBER), &next)?;
        }
        self.write(to, comments)
    }

    /// Also if a file of them cannot be read.
    fn has_had_any(&self, work: &WorkName) -> bool {
        let Ok(files) = fs::read_dir(self.folder_of(work)) else {
            return false;
        };
        files
            .flatten()
            .any(|file| version_of(&file.file_name()).is_some())
    }

    fn read(&self, work: &WorkName) -> Result<Read> {
        let folder = self.folder_of(work);
        let mut read = Read::default();
        for version in 1..=self.version {
            let path = folder.join(file_name(version));
            let text = match fs::read(&path) {
                Ok(text) => text,
                Err(err) if err.kind() == ErrorKind::NotFound => continue,
                Err(err) => {
                    let path = path.display().to_string();
                    return Err(err).context(path);
                }
            };
            match serde_json::from_slice::<Kept>(&text) {
                Ok(kept) => {
                    if version < self.version {
                        let texts = texts_of(&kept.comments).map(str::to_string);
                        read.used_by_older.extend(texts);
                    }
                    read.comments = joined(read.comments, &kept.comments);
                }
                Err(err) => {
                    let aside = put_aside(&path)?;
                    tracing::error!(
                        "The comments in {} cannot be read: {err}. They are now in {}.",
                        path.display(),
                        aside.display()
                    );
                }
            }
        }
        if let Ok(files) = fs::read_dir(&folder) {
            read.has_others = files.flatten().any(|file| {
                let name = file.file_name();
                version_of(&name).is_some_and(|version| {
                    version > self.version || name != *file_name(version)
                })
            });
        }
        Ok(read)
    }

    fn write(&self, work: &WorkName, comments: &[Comment]) -> Result<()> {
        let of = match work {
            WorkName::Branch(name) => name,
            WorkName::Commit(id) => id,
        };
        let kept = Kept {
            of: format!("{}, {of}", self.repository),
            comments: comments.to_vec(),
        };
        let path = self.folder_of(work).join(file_name(self.version));
        write_whole(&path, &serde_json::to_vec_pretty(&kept)?)
    }

    fn folder_of(&self, work: &WorkName) -> PathBuf {
        // A disk can take "A" for "a", and git does not.
        let name = match work {
            WorkName::Branch(name) => format!("branch {name}"),
            WorkName::Commit(id) => format!("commit {id}"),
        };
        self.folder.join(hex(name.as_bytes()))
    }

    /// One for all works of the repository, as comments go from one to another.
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

#[derive(Default)]
struct Read {
    comments: Vec<Comment>,
    used_by_older: HashSet<String>,
    /// Whether there is a file of a newer version, or one that was put aside. Their comments can be
    /// written on texts that no comment here is.
    has_others: bool,
}

fn file_name(version: u32) -> String {
    format!("comments-{version}.json")
}

/// The version of a file of comments, also of one that was put aside.
fn version_of(name: &OsString) -> Option<u32> {
    let name = name.to_str()?.strip_prefix("comments-")?;
    let (version, rest) = name.split_once('.')?;
    let is_one = rest == "json" || rest.starts_with("json.unreadable-");
    is_one.then(|| version.parse().ok())?
}

fn texts_of(comments: &[Comment]) -> impl Iterator<Item = &str> {
    let about = comments.iter().flat_map(|comment| &comment.about);
    about.map(|about| &*about.text)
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

/// Has the file at `path` be the old one or the whole new one, whenever this ends.
fn write_whole(path: &Path, text: &[u8]) -> Result<()> {
    let mut new = path.as_os_str().to_os_string();
    new.push(".new");
    let new = PathBuf::from(new);
    let mut file = File::create(&new)?;
    file.write_all(text)?;
    file.sync_data()?;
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
    use crate::review::comment::{About, CommentSide, now};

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
            text: text_id(on),
        };
        Comment::new(text.into(), vec![about], true)
    }

    fn texts(all: &[&str]) -> Texts {
        all.iter()
            .map(|text| (text_id(text), (*text).into()))
            .collect()
    }

    /// The number and the text of each that is not deleted.
    fn told(comments: &[Comment]) -> Vec<(u32, &str)> {
        let shown = comments.iter().filter(|comment| !comment.is_deleted);
        shown
            .map(|comment| (comment.number.unwrap(), &*comment.text))
            .collect()
    }

    fn kept_texts(folder: &CommentFolder, work: &WorkName) -> usize {
        fs::read_dir(folder.folder_of(work).join(TEXTS))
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
        let all = folder.join(&work, &ours, &texts(&["a\n"])).unwrap();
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
        let mut all = folder.join(&work, &ours, &texts(&["a", "b"])).unwrap();
        all[1].delete();
        let mut all = folder.join(&work, &all, &Texts::new()).unwrap();
        assert_eq!(kept_texts(&folder, &work), 2, "it can come back");
        all[1].end_way_back();
        let all = folder.join(&work, &all, &Texts::new()).unwrap();
        assert_eq!(kept_texts(&folder, &work), 1);
        assert_eq!(told(&all), [(1, "one")]);
        let all = folder
            .join(&work, &[comment("three", "a")], &texts(&["a"]))
            .unwrap();
        assert_eq!(told(&all), [(1, "one"), (3, "three")]);
    }

    #[test]
    fn two_lapces_come_to_one_state() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let work = branch("work");
        let one = [comment("one", "a")];
        let mut here = folder.join(&work, &one, &texts(&["a"])).unwrap();
        let mut there = folder.open(&work, &[]).unwrap().0;
        there[0].set_text("changed".into());
        folder.join(&work, &there, &Texts::new()).unwrap();
        // The later change wins, also over one that is on disk already.
        here[0].changed = there[0].changed;
        here[0].delete();
        let all = folder.join(&work, &here, &Texts::new()).unwrap();
        assert_eq!(told(&all), []);
        there = all.clone();
        there[0].bring_back();
        folder.join(&work, &there, &Texts::new()).unwrap();
        let all = folder.join(&work, &here, &Texts::new()).unwrap();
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
                        ours = folder.join(work, &ours, &texts(&["a"])).unwrap();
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
            version: VERSION + 1,
            ..folder_in(disk.path())
        };
        let mut of_old = old
            .join(&work, &[comment("one", "a")], &texts(&["a"]))
            .unwrap();
        let all = new
            .join(&work, &[comment("two", "b")], &texts(&["b"]))
            .unwrap();
        assert_eq!(told(&all), [(1, "one"), (2, "two")]);
        of_old.push(comment("three", "a"));
        of_old[0].set_text("changed".into());
        let of_old = old.join(&work, &of_old, &texts(&["a"])).unwrap();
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
        new.join(&work, &all, &Texts::new()).unwrap();
        let (all, texts) = old.open(&work, &[]).unwrap();
        assert_eq!((told(&all).len(), texts.len()), (2, 1));
    }

    #[test]
    fn a_file_that_cannot_be_read_is_put_aside() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let [work, old] = ["work", "old"].map(branch);
        folder
            .join(&work, &[comment("one", "a")], &texts(&["a"]))
            .unwrap();
        folder
            .join(&old, &[comment("old", "a")], &texts(&["a"]))
            .unwrap();
        let path = folder.folder_of(&work).join(file_name(VERSION));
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
        let all = folder
            .join(&work, &[comment("two", "a")], &texts(&["a"]))
            .unwrap();
        assert_eq!(told(&all), [(2, "two")], "the number is not given again");
        // A person can mend the file, whose comments were written on this text.
        let ours = [comment("three", "b")];
        folder.join(&work, &ours, &texts(&["b"])).unwrap();
        let mut all = folder.open(&work, &[]).unwrap().0;
        all.iter_mut().for_each(|comment| {
            comment.delete();
            comment.end_way_back();
        });
        folder.join(&work, &all, &Texts::new()).unwrap();
        assert_eq!(kept_texts(&folder, &work), 2);
    }

    #[test]
    fn work_that_never_had_any_gets_those_of_the_nearest_before_it() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let [work, near, far] = ["work", "near", "far"].map(branch);
        let mut deleted = comment("deleted", "b");
        deleted.delete();
        let mut later = comment("later", "b");
        later.written += 3_600_000;
        let of_near = [comment("one", "a"), deleted, later];
        folder.join(&near, &of_near, &texts(&["a", "b"])).unwrap();
        folder
            .join(&far, &[comment("far", "a")], &texts(&["a"]))
            .unwrap();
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
        folder.join(&work, &all, &Texts::new()).unwrap();
        assert_eq!(told(&folder.open(&work, &steps).unwrap().0), []);
        let more = [comment("more", "a")];
        let all = folder.join(&work, &more, &self::texts(&["a"])).unwrap();
        assert_eq!(told(&all), [(3, "more")]);
    }

    #[test]
    fn the_nearest_work_that_has_had_any_ends_the_search() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let [far, near, work, other] = ["far", "near", "work", "other"].map(branch);
        let ours = [comment("one", "a")];
        folder.join(&far, &ours, &texts(&["a"])).unwrap();
        let to_far = before(far.clone(), false);
        let mut all = folder.open(&near, &[to_far.clone()]).unwrap().0;
        let steps = [before(near.clone(), false), to_far.clone()];
        all[0].delete();
        folder.join(&near, &all, &Texts::new()).unwrap();
        assert_eq!(folder.open(&work, &steps).unwrap().0, []);
        all[0].end_way_back();
        folder.join(&near, &all, &Texts::new()).unwrap();
        assert_eq!(folder.open(&work, &steps).unwrap().0, []);

        // What was written after it went on says nothing of what it had then.
        let mut later = comment("later", "a");
        later.written += 3_600_000;
        folder.join(&other, &[later], &texts(&["a"])).unwrap();
        let steps = [before(other.clone(), false), to_far.clone()];
        assert_eq!(told(&folder.open(&work, &steps).unwrap().0), [(1, "one")]);

        // One whose file cannot be read has had some.
        let broken = folder.folder_of(&other).join(file_name(VERSION));
        fs::write(broken, "{").unwrap();
        let again = branch("again");
        assert_eq!(folder.open(&again, &steps).unwrap().0, []);
    }

    #[test]
    fn those_of_the_base_go_along_to_one_branch() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let [main, first, second] = ["main", "first", "second"].map(branch);
        let mut here = folder
            .join(&main, &[comment("one", "a")], &texts(&["a"]))
            .unwrap();
        let steps = [before(main.clone(), true)];
        assert_eq!(told(&folder.open(&first, &steps).unwrap().0), [(1, "one")]);
        assert_eq!(folder.open(&second, &steps).unwrap().0, []);
        // Here nobody has told of that yet.
        here[0].set_text("changed".into());
        here.push(comment("two", "a"));
        folder.join(&main, &here, &texts(&["a"])).unwrap();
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
            folder
                .join(&branch("work"), &ours, &texts(&[&text]))
                .unwrap();
        }
    }

    #[test]
    fn a_kill_while_it_writes_leaves_what_was_there() {
        let disk = tempfile::tempdir().unwrap();
        let folder = folder_in(disk.path());
        let work = branch("work");
        let mut had = 0;
        for round in 0..8 {
            let test = "review::comment_folder::tests::a_process_that_writes";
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
