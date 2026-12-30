//! What of the work that is merged or closed can be deleted without losing any of it.

use std::{cmp::Reverse, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    github::PullRequestState,
    source_control::{ReviewBase, WorkId},
};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct WhatCanGo {
    pub work: Vec<DoneWork>,
    /// The bases that a person chose.
    pub bases: Vec<(WorkId, ReviewBase)>,
    /// The folders of all window tabs on the machine of the repository.
    pub open: Vec<PathBuf>,
    /// What a review shows.
    pub shown: Vec<WorkId>,
    /// Each text that is not saved, in a tab or kept for the next start: by its file, or by the
    /// folder it was written for if it has none.
    pub not_saved: Vec<PathBuf>,
    /// The folders in which a commit message is begun.
    pub messages: Vec<PathBuf>,
    /// Whether what git leaves out can go to a trash. Another machine has none that anybody would
    /// look into.
    pub has_trash: bool,
}

/// One that the list has as merged or closed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DoneWork {
    pub id: WorkId,
    pub pull_request: Option<ItsPullRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ItsPullRequest {
    pub state: PullRequestState,
    pub head_commit: String,
}

/// The answer for one by git and by what runs. There is none for work that is never deleted.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CanGo {
    pub id: WorkId,
    /// The branch's last commit as this was found out.
    pub commit: String,
    pub worktree: Option<PathBuf>,
    pub reasons: Vec<Reason>,
}

/// What a walk through the folder of a worktree has found. It can take minutes.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Walked {
    pub folder: PathBuf,
    /// How many bytes it takes on the disk.
    pub size: u64,
    pub reasons: Vec<Reason>,
}

/// From what goes at once to what stays, so that the last of some is what counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tick {
    Ticked,
    NotAtFirst,
    Never,
}

impl CanGo {
    /// What stands against it, the most important first.
    pub fn against<'a>(&'a self, walked: Option<&'a Walked>) -> Vec<&'a Reason> {
        let of_walk = walked.into_iter().flat_map(|walked| &walked.reasons);
        let mut all: Vec<_> = self.reasons.iter().chain(of_walk).collect();
        all.sort_by_key(|reason| Reverse(reason.tick()));
        all
    }

    /// None while it hangs on a walk through its folder that has not ended.
    pub fn tick(&self, walked: Option<&Walked>) -> Option<Tick> {
        let all = self.against(walked);
        let tick = all.first().map_or(Tick::Ticked, |reason| reason.tick());
        let is_known = self.worktree.is_none() || walked.is_some();
        (is_known || tick == Tick::Never).then_some(tick)
    }
}

/// What git has begun and not ended.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Stopped {
    Rebase,
    Merge,
    Bisect,
    CherryPick,
    Revert,
    Am,
}

/// Names are as a person reads them, and are to be cleaned before they are shown.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum Reason {
    /// It could not be looked at, by the words of what failed.
    NotKnown(String),
    /// Files that are changed or new.
    NotCommitted(usize),
    /// Files that git was told to skip, so that it does not tell of changes.
    Skipped(Vec<String>),
    HasStopped(Stopped),
    /// How many commits the pull request does not have.
    NotInPullRequest(usize),
    /// Which commits it has cannot be told, as its last one is not here.
    NotAtPullRequest,
    /// The default branch of this name does not have all of it, and no pull request is known.
    NotInBase(String),
    /// The default branch has what it changes, but not its commits.
    MergedAsOthers,
    /// In how many files.
    NotSaved(usize),
    HasMessage,
    HasSubmodule,
    /// A repository of its own, with its place in the folder.
    HasClone(String),
    /// A folder in it that cannot be read or written.
    NoAccess(String),
    HasWorktree,
    /// Another disk is mounted in the folder.
    HasDisk,
    /// The folder of the worktree is not there.
    NoFolder,
    /// A program that runs in the folder.
    Runs(String),
    /// What git leaves out, where there is no trash for it.
    NoTrash(Vec<String>),
    /// What git leaves out and is no build folder.
    LeftOut(Vec<String>),
    Closed,
    /// Another branch that stands on it.
    StoodOnBy(String),
    ChangedToday,
    /// Whether a program runs in the folder cannot be told.
    ProgramsNotSeen,
}

impl Reason {
    pub fn tick(&self) -> Tick {
        match self {
            Self::LeftOut(_)
            | Self::MergedAsOthers
            | Self::Closed
            | Self::StoodOnBy(_)
            | Self::ChangedToday
            | Self::ProgramsNotSeen => Tick::NotAtFirst,
            _ => Tick::Never,
        }
    }

    pub fn words(&self) -> String {
        match self {
            Self::NotKnown(words) => format!("git cannot look at it: {words}"),
            Self::NotCommitted(1) => "1 file not committed".to_string(),
            Self::NotCommitted(count) => format!("{count} files not committed"),
            Self::Skipped(names) => {
                format!("git was told to skip {}", some_of(names))
            }
            Self::HasStopped(what) => {
                let what = match what {
                    Stopped::Rebase => "a rebase",
                    Stopped::Merge => "a merge",
                    Stopped::Bisect => "a bisect",
                    Stopped::CherryPick => "a cherry-pick",
                    Stopped::Revert => "a revert",
                    Stopped::Am => "git am",
                };
                format!("{what} has stopped halfway")
            }
            Self::NotInPullRequest(1) => {
                "1 commit not in the pull request".to_string()
            }
            Self::NotInPullRequest(count) => {
                format!("{count} commits not in the pull request")
            }
            Self::NotAtPullRequest => {
                "not at the last commit of its pull request".to_string()
            }
            Self::NotInBase(base) => format!("its commits are not in {base}"),
            Self::MergedAsOthers => "merged as other commits".to_string(),
            Self::NotSaved(1) => "text not saved in 1 file".to_string(),
            Self::NotSaved(count) => format!("text not saved in {count} files"),
            Self::HasMessage => "a commit message is begun".to_string(),
            Self::HasClone(place) => format!("a repository is in it: {place}"),
            Self::NoAccess(place) => format!("no access to {place}"),
            Self::HasSubmodule => "has a submodule".to_string(),
            Self::HasWorktree => "another worktree is in it".to_string(),
            Self::HasDisk => "another disk is mounted in it".to_string(),
            Self::NoFolder => "its folder is not there".to_string(),
            Self::Runs(program) => format!("a program runs in it: {program}"),
            Self::NoTrash(names) => {
                format!("{}, and there is no trash here", not_in_git(names))
            }
            Self::LeftOut(names) => not_in_git(names),
            Self::Closed => "closed without a merge".to_string(),
            Self::StoodOnBy(branch) => format!("{branch} stands on it"),
            Self::ChangedToday => "changed in the last day".to_string(),
            Self::ProgramsNotSeen => {
                "cannot see whether a program runs in it".to_string()
            }
        }
    }
}

fn not_in_git(names: &[String]) -> String {
    let are = if names.len() == 1 { "is" } else { "are" };
    format!("{} {are} not in git", some_of(names))
}

/// The first of them, and how many more there are.
fn some_of(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [one, other] => format!("{one} and {other}"),
        [first, others @ ..] => format!("{first} and {} more", others.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::{CanGo, Reason, Tick, Walked};
    use crate::source_control::WorkId;

    #[test]
    fn the_strictest_reason_counts() {
        let mut work = CanGo {
            id: WorkId::Branch("refs/heads/a".to_string()),
            commit: String::new(),
            worktree: None,
            reasons: Vec::new(),
        };
        assert_eq!(work.tick(None), Some(Tick::Ticked));
        work.reasons = vec![Reason::Closed];
        assert_eq!(work.tick(None), Some(Tick::NotAtFirst));
        work.reasons.push(Reason::HasWorktree);
        assert_eq!(work.tick(None), Some(Tick::Never));
        let sorted = [&Reason::HasWorktree, &Reason::Closed];
        assert_eq!(work.against(None), sorted);

        // Not before its folder was walked through, unless it stays whatever is found.
        work.worktree = Some("a".into());
        assert_eq!(work.tick(None), Some(Tick::Never));
        work.reasons = vec![Reason::Closed];
        assert_eq!(work.tick(None), None);
        let mut walked = Walked::default();
        assert_eq!(work.tick(Some(&walked)), Some(Tick::NotAtFirst));
        walked.reasons.push(Reason::NoAccess("b".to_string()));
        assert_eq!(work.tick(Some(&walked)), Some(Tick::Never));
        let all = [&walked.reasons[0], &Reason::Closed];
        assert_eq!(work.against(Some(&walked)), all);
    }

    #[test]
    fn names_and_counts_are_said_as_one_does() {
        let left_out = |names: &[&str]| {
            let names = names.iter().map(|name| name.to_string());
            Reason::LeftOut(names.collect()).words()
        };
        assert_eq!(left_out(&[".env"]), ".env is not in git");
        assert_eq!(left_out(&[".env", "a"]), ".env and a are not in git");
        let more = ".env and 2 more are not in git";
        assert_eq!(left_out(&[".env", "a", "b"]), more);
        let files = |count| Reason::NotCommitted(count).words();
        assert_eq!(files(1), "1 file not committed");
        assert_eq!(files(2), "2 files not committed");
        let commits = |count| Reason::NotInPullRequest(count).words();
        assert_eq!(commits(1), "1 commit not in the pull request");
        assert_eq!(commits(3), "3 commits not in the pull request");
    }
}
