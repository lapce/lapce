//! What Lapce writes down of each time that work is deleted, before it does it: from where to where
//! each thing goes. A start of Lapce that finds a note goes by that.

use std::{
    fs::{self, File, TryLockError},
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::Result;
use git2::{ObjectType, Oid};
use lapce_rpc::clean_up::{CleanedUp, Piece};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Note {
    /// The milliseconds since 1970.
    pub(super) number: u64,
    /// The folder of git.
    pub(super) repository: PathBuf,
    pub(super) is_closed: bool,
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
    pub(super) tree: Option<Tree>,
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
}

impl Tree {
    /// The folder that has the other two.
    pub(super) fn beside(&self) -> &Path {
        self.aside.parent().unwrap_or(&self.aside)
    }
}

impl Note {
    pub(super) fn line(&self) -> CleanedUp {
        CleanedUp {
            number: self.number,
            pieces: self
                .pieces
                .iter()
                .map(|noted| noted.piece.clone())
                .collect(),
        }
    }
}

/// Those of one repository.
pub(super) struct Notes {
    folder: PathBuf,
}

impl Notes {
    pub(super) fn of(data: &Path, common: &Path) -> Result<Self> {
        let name = common.as_os_str().as_encoded_bytes();
        let name = Oid::hash_object(ObjectType::Blob, name)?.to_string();
        Ok(Self {
            folder: data.join("clean-up").join(name),
        })
    }

    /// For who works on them. None if another one does, in this Lapce or not.
    pub(super) fn lock(&self) -> Result<Option<File>> {
        fs::create_dir_all(&self.folder)?;
        let lock = File::create(self.folder.join("lock"))?;
        match lock.try_lock() {
            Ok(()) => Ok(Some(lock)),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(err)) => Err(err.into()),
        }
    }

    /// The notes of all repositories on which somebody works.
    pub(super) fn everywhere(data: &Path) -> Vec<Note> {
        let all = fs::read_dir(data.join("clean-up")).into_iter().flatten();
        let all = all.flatten().map(|entry| Self {
            folder: entry.path(),
        });
        let is_at_work = |of: &Self| {
            let lock = File::open(of.folder.join("lock"));
            lock.is_ok_and(|lock| {
                matches!(lock.try_lock_shared(), Err(TryLockError::WouldBlock))
            })
        };
        all.filter(is_at_work).flat_map(|of| of.all()).collect()
    }

    /// The oldest first.
    pub(super) fn all(&self) -> Vec<Note> {
        let entries = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        let mut all: Vec<Note> = entries
            .map(|entry| entry.path())
            .filter(|path| path.extension() == Some("json".as_ref()))
            .filter_map(|path| {
                let read = fs::read(&path).map_err(anyhow::Error::from);
                let note = read.and_then(|text| Ok(serde_json::from_slice(&text)?));
                note.inspect_err(|err| {
                    tracing::error!("{}: {err:?}", path.display());
                })
                .ok()
            })
            .collect();
        all.sort_by_key(|note| note.number);
        all
    }

    fn file(&self, number: u64) -> PathBuf {
        self.folder.join(format!("{number}.json"))
    }

    /// Either whole or not at all.
    pub(super) fn write(&self, note: &Note) -> Result<()> {
        fs::create_dir_all(&self.folder)?;
        let mut file = tempfile::NamedTempFile::new_in(&self.folder)?;
        file.write_all(&serde_json::to_vec(note)?)?;
        file.as_file().sync_all()?;
        file.persist(self.file(note.number))?;
        Ok(())
    }

    pub(super) fn remove(&self, number: u64) -> Result<()> {
        Ok(fs::remove_file(self.file(number))?)
    }
}
