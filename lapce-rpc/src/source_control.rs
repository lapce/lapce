use std::{io, path::PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct DiffInfo {
    pub head: String,
    /// The id of the last commit, if there is one.
    pub commit: Option<String>,
    pub branches: Vec<String>,
    pub tags: Vec<String>,
    pub diffs: Vec<FileDiff>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum FileDiff {
    Modified(PathBuf),
    Added(PathBuf),
    Deleted(PathBuf),
    /// `edited` where the text is another than the old file's too.
    Renamed {
        old: PathBuf,
        new: PathBuf,
        edited: bool,
    },
}

impl FileDiff {
    pub fn path(&self) -> &PathBuf {
        match &self {
            FileDiff::Modified(p)
            | FileDiff::Added(p)
            | FileDiff::Deleted(p)
            | FileDiff::Renamed { new: p, .. } => p,
        }
    }

    pub fn kind(&self) -> FileDiffKind {
        match self {
            FileDiff::Modified(_) => FileDiffKind::Modified,
            FileDiff::Added(_) => FileDiffKind::Added,
            FileDiff::Deleted(_) => FileDiffKind::Deleted,
            FileDiff::Renamed { .. } => FileDiffKind::Renamed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileDiffKind {
    Modified,
    Added,
    Deleted,
    Renamed,
}

/// What the files on disk are reviewed against.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum ReviewBase {
    /// The default branch, by the one that lacks the fewest commits of HEAD.
    Automatic,
    /// A name that git knows: a branch, a tag or the id of a commit.
    Named(String),
}

/// A branch or a tag to review against.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Reference {
    pub kind: ReferenceKind,
    /// As it is shown. A branch and a tag can have the same.
    pub short: String,
    /// That git tells it from any other by, as "refs/heads/main".
    pub name: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum ReferenceKind {
    Branch,
    RemoteBranch,
    Tag,
}

/// What the comments of a review belong to: the worktrees of a repository that have the same branch
/// are at the same work.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PieceOfWork {
    /// The folder that all worktrees of the repository have in common.
    pub repository: PathBuf,
    /// The folder of this worktree.
    pub root: PathBuf,
    pub name: WorkName,
    /// What it came from, the nearest first.
    pub before: Vec<WorkBefore>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum WorkName {
    /// A branch by its full name, as "refs/heads/main". While git rebases it is the one that is
    /// rebased.
    Branch(String),
    /// The commit that HEAD is at without a branch.
    Commit(String),
}

/// Work that went on under another name.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkBefore {
    pub name: WorkName,
    /// When it went on, in seconds since 1970 by the clock of the repository's machine.
    pub until: i64,
    /// Whether it was begun on the base's own branch, which goes on without it.
    pub is_of_base: bool,
}

/// What a branch would change if all that is on disk were committed now.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Review {
    /// The name of the base, which is git's own for an automatic one.
    pub base: String,
    /// The commit that is compared, where HEAD and the base part. None where HEAD is the base and
    /// has none, so that every file is new.
    pub commit: Option<String>,
    /// Whether HEAD and the base have a commit in common. `commit` is the base's own if not.
    pub is_related: bool,
    pub files: Vec<ReviewFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReviewFile {
    pub diff: FileDiff,
    /// None for a binary file, one that is too large to count, and those after the first 5,000.
    pub lines: Option<ChangedLines>,
    /// Whether it is a repository of its own, which is a folder and has no text.
    pub is_repository: bool,
    /// The id of its text in git's index where the disk does not have it, as where a sparse checkout
    /// leaves it out. The text is the one at [`INDEX`].
    pub left_out: Option<String>,
    /// None where they were not worked out.
    pub texts: Option<TextIds>,
}

/// The ids of the old and the new text of a file, by [`text_id`]. None for a side that has no such
/// file.
pub type TextIds = [Option<String>; 2];

/// A text of a file that is reviewed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReviewText {
    pub id: String,
    /// None for one that is not in UTF-8, as a picture, or too large to count its lines.
    pub text: Option<String>,
}

/// What a text is known by, on whatever machine: the first of its SHA-256. It is short, as Windows
/// takes no path of more than 260 letters, and there are three such in one.
pub fn text_id(text: &[u8]) -> String {
    id_of(Sha256::digest(text).as_slice())
}

/// As [`text_id`], for one that is too large to be held.
pub fn text_id_of(mut text: impl io::Read) -> io::Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut text, &mut hash)?;
    Ok(id_of(hash.finalize().as_slice()))
}

fn id_of(hash: &[u8]) -> String {
    let start = hash[..10].iter();
    start.map(|byte| format!("{byte:02x}")).collect()
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChangedLines {
    pub added: usize,
    pub removed: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum ReviewError {
    /// The workspace is in no repository.
    NoRepository,
    /// git knows no such name, as that of a branch that was deleted.
    UnknownBase(String),
    /// What git said.
    Git(String),
}

/// The version of a file that the last commit has. Any other goes by the id of its commit.
pub const HEAD: &str = "head";

/// The version of a file that git's index has.
pub const INDEX: &str = "index";

/// The text that a commit has of a file, or git's index.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum OldText {
    Text(String),
    /// The commit has no such file, or there is no commit.
    Absent,
    /// Why the text cannot be read: the commit is gone, or it is no UTF-8.
    Unreadable(String),
}
