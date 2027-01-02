use std::{io, path::PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    RpcError,
    github::{GithubRepository, PullRequest},
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct DiffInfo {
    pub head: String,
    /// The id of the last commit, if there is one.
    pub commit: Option<String>,
    pub branches: Vec<String>,
    pub tags: Vec<String>,
    pub diffs: Vec<FileDiff>,
    #[serde(default)]
    pub is_merging: bool,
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
    /// `root` without links, which is the same whichever way a window was opened on it.
    pub real_root: PathBuf,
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

/// All work there is in a repository, the newest first.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AllWork {
    /// The folder that all worktrees of the repository have in common.
    pub repository: PathBuf,
    pub list: Vec<ListedWork>,
    /// Whether each branch and worktree that was there at first has been looked at. Work that is told of
    /// later has come since. It stays true.
    pub is_all: bool,
}

/// Tells one of the work in a repository from the others.
#[derive(
    Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord,
)]
pub enum WorkId {
    /// A branch by its full name, as "refs/heads/main".
    Branch(String),
    /// The folder of a worktree that is on no branch, without links.
    Worktree(PathBuf),
}

impl From<&PieceOfWork> for WorkId {
    fn from(work: &PieceOfWork) -> Self {
        match &work.name {
            WorkName::Branch(name) => Self::Branch(name.clone()),
            WorkName::Commit(_) => Self::Worktree(work.real_root.clone()),
        }
    }
}

/// A branch with changes, or a worktree with changes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ListedWork {
    pub id: WorkId,
    /// What its comments belong to, with the repository.
    pub name: WorkName,
    /// As it is shown: the branch, or the name of the folder.
    pub short: String,
    /// The folder of its worktree.
    pub worktree: Option<PathBuf>,
    /// Whether it is what the workspace is at.
    pub is_this_windows: bool,
    /// Whether it has commits beside those of what it stands on.
    pub has_commits: bool,
    /// Whether it is a branch that can be the default one.
    pub is_default: bool,
    /// That of the last of them that is no merge, empty if that has no words or is not known. None
    /// where all of them are merges.
    pub title: Option<String>,
    pub stands_on: StandsOn,
    /// When the last commit was made or the newest changed file written, in seconds since 1970 by
    /// the clock of the repository's machine.
    pub changed: i64,
    /// Whether the default branch has it, as far as that was found out.
    pub is_merged: bool,
    /// Whether its worktree has changes that are not committed.
    pub has_changes: bool,
    /// None till they are counted.
    pub lines: Option<ChangedLines>,
    /// Against the base that it has by itself. None as long as that was not looked at, and for work
    /// with more files than are counted.
    pub content: Option<WorkContent>,
    /// When `content` was read.
    pub read: ReadAt,
}

/// From when to when something was read, in milliseconds since 1970 by the clock of the repository's
/// machine. What is written between the two can be in it or not.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
)]
pub struct ReadAt {
    pub began: i64,
    pub ended: i64,
}

/// By what a piece of work is known again.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct WorkContent {
    /// Of its changed lines, committed or not. It is the same wherever in a file they are, and
    /// whatever else the base has.
    pub lines: String,
    /// Of its last commit and what is not committed. Lines that are others while this is the same are
    /// so by another base, or by a file of a filter that was staged.
    pub state: String,
}

/// A piece of work as it is at one moment, against the base that it has by itself.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkFiles {
    /// The one of [`ListedWork`], None too where one of `files` cannot be read.
    pub content: Option<WorkContent>,
    pub read: ReadAt,
    /// The folder that the paths of `files` are in.
    pub root: PathBuf,
    /// The commits that have the old texts, and the new ones of what is committed.
    pub commit: Option<String>,
    pub head: Option<String>,
    /// Empty where they were not asked for.
    pub files: Vec<WorkFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkFile {
    pub diff: FileDiff,
    /// None if one cannot be read.
    pub texts: Option<TextIds>,
    /// The new text where no commit has it, but for one that is no text or too large.
    pub not_committed: Option<String>,
}

/// What the lines of a piece of work are counted against.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StandsOn {
    /// What a review of it takes.
    pub base: ReviewBase,
    /// As it is shown.
    pub short: String,
    /// The commit where the work began. None where there is none, and till it is found.
    pub commit: Option<String>,
}

/// What a worktree is made of.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum WorktreeOf {
    /// A branch that is here, by its full name.
    Branch(String),
    /// One whose branch is not here, with the repository that it is made to.
    PullRequest(GithubRepository, Box<PullRequest>),
}

/// Where a worktree would be made.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NewWorktree {
    /// The full name of its branch, which is not there yet for a pull request.
    pub branch: String,
    pub folder: PathBuf,
    /// The folder that such worktrees are in.
    pub within: PathBuf,
    /// `folder` as a person reads it, with "~" for the home folder of the machine that it is on.
    pub shown: String,
}

/// Where the worktree of a branch would be, or is.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum PlaceOfWorktree {
    New(NewWorktree),
    /// That of a pull request was made already, and the list does not have it yet.
    There(PathBuf),
}

/// A worktree that is there now.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MadeWorktree {
    pub folder: PathBuf,
    /// What git said, if it was not content for all that: a hook of the repository failed.
    pub words: Option<String>,
}

/// Why there is none.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct NotMade {
    /// git's own words, or another sentence for a person.
    pub words: String,
    /// The host at which nobody is signed in, where that can be why.
    pub sign_in_at: Option<String>,
}

impl From<RpcError> for NotMade {
    fn from(err: RpcError) -> Self {
        Self {
            words: err.message,
            sign_in_at: None,
        }
    }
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
    /// As the list of all work has it for the branch, but only against the base that it has by itself.
    /// None for the default branch and where there is no branch.
    pub content: Option<WorkContent>,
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
    id_from_hash(Sha256::digest(text).as_slice())
}

/// As [`text_id`], for one that is too large to be held.
pub fn text_id_of(mut text: impl io::Read) -> io::Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut text, &mut hash)?;
    Ok(id_from_hash(hash.finalize().as_slice()))
}

fn id_from_hash(hash: &[u8]) -> String {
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
