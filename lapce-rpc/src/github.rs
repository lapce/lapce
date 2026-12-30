//! What GitHub has told of the repositories that a clone has remotes of.

use serde::{Deserialize, Serialize};

use crate::source_control::ChangedLines;

const WORDS_AT_MOST: usize = 300;

/// On one line, without what a terminal or the text around it would follow.
pub fn clean(words: &str) -> String {
    let turns = |letter: char| {
        matches!(letter,
            '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}')
    };
    let words = words.replace(turns, "");
    let is_between = |letter: char| letter.is_whitespace() || letter.is_control();
    let words = words.split(is_between).filter(|word| !word.is_empty());
    let words = words.collect::<Vec<_>>().join(" ");
    match words.char_indices().nth(WORDS_AT_MOST) {
        Some((end, _)) => format!("{}\u{2026}", &words[..end]),
        None => words,
    }
}

/// A repository at a host of GitHub's. Two that differ in capitals alone are one.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GithubRepository {
    /// In small letters, as "github.com".
    pub host: String,
    pub owner: String,
    pub name: String,
}

impl GithubRepository {
    /// The same for all ways to write it.
    pub fn key(&self) -> String {
        let Self { host, owner, name } = self;
        format!("{host}/{owner}/{name}").to_ascii_lowercase()
    }
}

impl PartialEq for GithubRepository {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Eq for GithubRepository {}

impl std::hash::Hash for GithubRepository {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.key().hash(state);
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum PullRequestState {
    Open,
    Closed,
    Merged,
}

/// The checks of a commit by what became of them.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Checks {
    pub failed: usize,
    pub cancelled: usize,
    pub running: usize,
    pub passed: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PullRequest {
    pub number: u64,
    pub url: String,
    /// On one line, without what would turn or hide the text around it.
    pub title: String,
    pub state: PullRequestState,
    pub is_draft: bool,
    /// None for one who is not at GitHub any more.
    pub author: Option<String>,
    /// The name of the branch. Anybody can have given it: it is to be cleaned before it is shown,
    /// and is no word of a command.
    pub head: String,
    pub head_commit: String,
    /// "owner/name", None if it was deleted.
    pub head_repository: Option<String>,
    pub head_owner: Option<String>,
    pub base: String,
    pub base_commit: String,
    /// Whether the head is in another repository than the base.
    pub is_from_another: bool,
    /// None for one that is not open and is known by its branch alone, as GitHub takes long to count
    /// them.
    pub lines: Option<ChangedLines>,
    /// In seconds since 1970.
    pub updated: i64,
    /// None of them once it is not open.
    pub checks: Checks,
    /// Whether one is asked to review it now.
    pub asks_review: bool,
    /// Whether one has reviewed it.
    pub is_reviewed: bool,
}

/// The pull request of a branch that is here.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OfBranch {
    /// By its full name, as "refs/heads/work".
    pub branch: String,
    /// Whether a worktree has it checked out, or rebases it.
    pub is_checked_out: bool,
    /// The one that it is made to.
    pub repository: GithubRepository,
    pub number: u64,
    /// How many commits of the branch the pull request does not have. None if that cannot be told
    /// without the network.
    pub not_pushed: Option<usize>,
}

/// Some of all that are open in a repository, those that changed last first.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct OpenPullRequests {
    pub pull_requests: Vec<PullRequest>,
    /// What the ones after these are asked for with. None after the last.
    pub next: Option<String>,
}

/// Why GitHub's last answer is not there, not whole or not new.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum GithubError {
    /// There is no `gh` on the machine of the folder.
    NoProgram,
    /// It cannot tell yet who is signed in.
    TooOld,
    NotSignedIn,
    NotReached,
    /// In GitHub's words or in those of `gh`, on one line.
    Other(String),
}

/// What is known of one repository, which can be good in part.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FromGithub {
    pub repository: GithubRepository,
    /// The remotes that are it. None are where another one is a fork of it.
    pub remotes: Vec<String>,
    pub parent: Option<GithubRepository>,
    /// Who one is there.
    pub login: Option<String>,
    pub default_branch: Option<String>,
    /// How many pull requests are open, of all people.
    pub open: Option<usize>,
    /// One's own that are open, those that one is asked to review or has reviewed, and those of the
    /// branches that are here.
    pub pull_requests: Vec<PullRequest>,
    /// When GitHub gave it, in seconds since 1970.
    pub answered: Option<i64>,
    pub error: Option<GithubError>,
}
