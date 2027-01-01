//! What Lapce writes down of each time that work is deleted, before it does it: from where to where
//! each thing goes. A start of Lapce that finds a note goes by that.

#[cfg(unix)]
use std::fs::TryLockError;
use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use anyhow::Result;
use git2::{ObjectType, Oid};
use lapce_rpc::clean_up::{CleanedUp, How, Piece};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Note {
    /// The milliseconds since 1970.
    pub(super) number: u64,
    /// The folder of git.
    pub(super) repository: PathBuf,
    pub(super) is_closed: bool,
    pub(super) changes: u64,
    pub(super) pieces: Vec<Noted>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Noted {
    pub(super) piece: Piece,
    /// The full name.
    pub(super) branch: String,
    pub(super) commit: String,
    /// The last commit of its pull request, as GitHub told it.
    pub(super) last_at_github: Option<String>,
    /// Whether it goes although only other commits have what it changes.
    pub(super) is_as_others: bool,
    pub(super) step: Step,
    /// Whether git was told to remove the worktree, so that files can be missing from it.
    pub(super) is_removed: bool,
    /// Whether what git left out was moved, or some of it.
    pub(super) has_left_out: bool,
    /// Whether anything of it can wait beside its place, by the last look at its disk.
    pub(super) waits: bool,
    pub(super) tree: Option<Tree>,
}

impl Noted {
    /// Whether an undo goes on with what is there.
    pub(super) fn can_come_back_later(&self) -> bool {
        self.step != Step::Ended || matches!(self.piece.how, How::CannotComeBack(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(super) enum Step {
    Waits,
    /// Its worktree is moved, and what git leaves out taken from it.
    Moves,
    /// git removes the worktree and then the branch. Nothing is in the worktree by then that is not
    /// in the commit or can be made again.
    IsRemoved,
    Ended,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Tree {
    pub(super) place: PathBuf,
    /// Beside `place`, so on its disk, and where nobody writes into it by its name.
    pub(super) aside: PathBuf,
    /// Where what git leaves out waits.
    pub(super) left_out: PathBuf,
    /// git's own folder of the worktree.
    pub(super) own: PathBuf,
    pub(super) sparse: Option<Vec<u8>>,
    pub(super) config: Option<Vec<u8>>,
    /// Who can look into it, on Unix.
    pub(super) mode: Option<u32>,
    pub(super) above: Option<Above>,
}

/// The folder that has the worktree, by its real path, and where the disk of that is mounted.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Above {
    pub(super) folder: PathBuf,
    pub(super) disk: PathBuf,
}

impl Tree {
    /// The folder that has the other two.
    pub(super) fn beside(&self) -> &Path {
        self.aside.parent().unwrap_or(&self.aside)
    }

    /// Where git makes a new entry for it. By the last name, as git calls the entry by that.
    pub(super) fn anew(&self) -> PathBuf {
        let mut above = self.aside.clone().into_os_string();
        above.push("-new");
        let name = self.place.file_name().unwrap_or("worktree".as_ref());
        PathBuf::from(above).join(name)
    }
}

impl Note {
    pub(super) fn line(&self) -> CleanedUp {
        CleanedUp {
            number: self.number,
            changes: self.changes,
            pieces: self
                .pieces
                .iter()
                .map(|noted| noted.piece.clone())
                .collect(),
            unread: None,
        }
    }

    /// Those that were there still as it was begun.
    pub(super) fn at_work(&self) -> impl Iterator<Item = &Noted> {
        self.pieces.iter().filter(|noted| noted.step != Step::Ended)
    }
}

/// How long one that wants the lock waits for others that only see whether it is taken.
const LOOKS_AT_IT: Duration = Duration::from_millis(200);

/// git has it for its input, and so it is not free until git has ended too.
#[cfg(unix)]
fn take(file: &Path) -> io::Result<Option<File>> {
    let lock = File::create(file)?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(lock)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(err)) => Err(err),
    }
}

#[cfg(unix)]
fn is_taken(file: &Path) -> bool {
    File::open(file).is_ok_and(|lock| {
        matches!(lock.try_lock_shared(), Err(TryLockError::WouldBlock))
    })
}

/// Another process has it open, by <https://learn.microsoft.com/windows/win32/debug/system-error-codes>
pub(super) const ERROR_SHARING_VIOLATION: i32 = 32;

/// By no share instead of a lock: that ends with the process that took it, while git has this one
/// open for its input.
#[cfg(windows)]
fn take(file: &Path) -> io::Result<Option<File>> {
    use std::os::windows::fs::OpenOptionsExt;

    let mut options = File::options();
    match options.write(true).create(true).share_mode(0).open(file) {
        Ok(lock) => Ok(Some(lock)),
        Err(err) if err.raw_os_error() == Some(ERROR_SHARING_VIOLATION) => Ok(None),
        Err(err) => Err(err),
    }
}

#[cfg(windows)]
fn is_taken(file: &Path) -> bool {
    File::open(file)
        .is_err_and(|err| err.raw_os_error() == Some(ERROR_SHARING_VIOLATION))
}

/// On Windows nothing can be moved, written over or deleted while a program has it or a file in it
/// open, as a scanner does for a moment after git has written one, or a git that ends just now.
pub(super) fn patiently<T>(
    mut does: impl FnMut() -> io::Result<T>,
) -> io::Result<T> {
    const LASTS: Duration = Duration::from_secs(2);
    let begun = Instant::now();
    loop {
        match does() {
            Err(err)
                if cfg!(windows)
                    && (err.kind() == io::ErrorKind::PermissionDenied
                        || err.raw_os_error() == Some(ERROR_SHARING_VIOLATION))
                    && begun.elapsed() < LASTS =>
            {
                thread::sleep(Duration::from_millis(20));
            }
            done => return done,
        }
    }
}

pub(super) fn rename(from: &Path, to: &Path) -> io::Result<()> {
    patiently(|| fs::rename(from, to))
}

/// How the name of a note ends that could not be read, once a person knows.
const UNREAD: &str = "unread";
const FOLDERS: &str = "folders";

fn read(file: &Path) -> Result<Note> {
    Ok(serde_json::from_slice(&fs::read(file)?)?)
}

/// Those of one repository.
pub(super) struct Notes {
    folder: PathBuf,
}

impl Notes {
    pub(super) fn open(data: &Path, common: &Path) -> Result<Self> {
        let name = common.as_os_str().as_encoded_bytes();
        let name = Oid::hash_object(ObjectType::Blob, name)?.to_string();
        Ok(Self {
            folder: data.join("clean-up").join(name),
        })
    }

    /// For who works on them. None if another one does, in this Lapce or not, or git of one that
    /// has ended.
    pub(super) fn lock(&self) -> Result<Option<File>> {
        fs::create_dir_all(&self.folder)?;
        let file = self.folder.join("lock");
        let begun = Instant::now();
        loop {
            let lock = take(&file)?;
            if lock.is_some() || begun.elapsed() > LOOKS_AT_IT {
                return Ok(lock);
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// The notes of all repositories on which somebody works.
    pub(super) fn everywhere(data: &Path) -> Vec<Note> {
        let all = fs::read_dir(data.join("clean-up")).into_iter().flatten();
        let all = all.flatten().map(|entry| Self {
            folder: entry.path(),
        });
        let is_at_work = |of: &Self| is_taken(&of.folder.join("lock"));
        all.filter(is_at_work).flat_map(|of| of.all()).collect()
    }

    /// The files that end so, by their numbers, the oldest first.
    fn files(&self, ending: &str) -> Vec<(u64, PathBuf)> {
        let entries = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        let mut all: Vec<_> = entries
            .map(|entry| entry.path())
            .filter(|path| path.extension() == Some(ending.as_ref()))
            .filter_map(|path| {
                Some((path.file_stem()?.to_str()?.parse().ok()?, path))
            })
            .collect();
        all.sort();
        all
    }

    /// The oldest first.
    pub(super) fn all(&self) -> Vec<Note> {
        let all = self.files("json").into_iter();
        all.filter_map(|(_, path)| read(&path).ok()).collect()
    }

    pub(super) fn last(&self) -> u64 {
        let all = ["json", UNREAD].into_iter().flat_map(|of| self.files(of));
        all.map(|(number, _)| number).max().unwrap_or(0)
    }

    /// Those that cannot be read, with the file of each and the words of why.
    pub(super) fn all_unread(&self) -> Vec<(u64, PathBuf, String)> {
        let words = |(number, path): (u64, PathBuf)| {
            let err = read(&path).err()?;
            Some((number, path, err.to_string()))
        };
        self.files("json").into_iter().filter_map(words).collect()
    }

    pub(super) fn unread(&self, number: u64) -> Option<String> {
        let all = self.all_unread().into_iter();
        all.filter(|of| of.0 == number).map(|of| of.2).next()
    }

    /// A person knows of it that it cannot be read.
    pub(super) fn put_away(&self, number: u64) -> Result<()> {
        let file = self.file(number);
        Ok(rename(&file, &file.with_extension(UNREAD))?)
    }

    pub(super) fn put_away_ones(&self) -> Vec<u64> {
        let all = self.files(UNREAD).into_iter();
        all.map(|(number, _)| number).collect()
    }

    fn file(&self, number: u64) -> PathBuf {
        self.folder.join(format!("{number}.json"))
    }

    /// Where the folders are that Lapce makes for it, for when the note cannot be read any more.
    pub(super) fn write_folders(&self, note: &Note) -> Result<()> {
        let trees = note.pieces.iter().filter_map(|of| of.tree.as_ref());
        let mut folders: Vec<_> = trees.map(|tree| tree.beside()).collect();
        folders.sort();
        folders.dedup();
        fs::create_dir_all(&self.folder)?;
        let file = self.file(note.number).with_extension(FOLDERS);
        Ok(fs::write(file, serde_json::to_vec(&folders)?)?)
    }

    pub(super) fn folders(&self, number: u64) -> Vec<PathBuf> {
        let text = fs::read(self.file(number).with_extension(FOLDERS));
        let folders = text
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok());
        folders.unwrap_or_default()
    }

    /// Either whole or not at all.
    pub(super) fn write(&self, note: &Note) -> Result<()> {
        fs::create_dir_all(&self.folder)?;
        let mut file = tempfile::NamedTempFile::new_in(&self.folder)?;
        file.write_all(&serde_json::to_vec(note)?)?;
        file.as_file().sync_all()?;
        let to = self.file(note.number);
        // Closed by now, as Windows moves no open file.
        let mut whole = Some(file.into_temp_path());
        Ok(patiently(|| {
            match whole.take().map(|file| file.persist(&to)) {
                Some(Err(err)) => {
                    whole = Some(err.path);
                    Err(err.error)
                }
                _ => Ok(()),
            }
        })?)
    }

    pub(super) fn remove(&self, number: u64) -> Result<()> {
        let file = self.file(number);
        let put_away = file.with_extension(UNREAD);
        let _ = fs::remove_file(file.with_extension(FOLDERS));
        let file = if put_away.exists() { put_away } else { file };
        Ok(patiently(|| fs::remove_file(&file))?)
    }
}
