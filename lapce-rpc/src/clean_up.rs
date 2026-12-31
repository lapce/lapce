//! What of the work that is merged or closed can be deleted without losing any of it.

use std::{borrow::Cow, cmp::Reverse, path::PathBuf};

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
    pub app: AppHas,
}

/// What only the app knows.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppHas {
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
    pub number: u64,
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

/// Work that a person has chosen, as it was shown.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToGo {
    pub can_go: CanGo,
    pub walked: Option<Walked>,
}

/// One time that a person has deleted what is done.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CleanedUp {
    pub number: u64,
    /// How often it was other than before: news can come after what is newer.
    pub changes: u64,
    pub pieces: Vec<Piece>,
    /// What there is to say where nothing is known of its pieces.
    pub unread: Option<Unread>,
}

/// What was written down of a Clean Up, if it cannot be read, and where all is that it told of.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Unread {
    pub why: String,
    pub record: PathBuf,
    /// The name in git that leads to the commits.
    pub commits: String,
    /// Those that are still there of the folders that things were moved to.
    pub folders: Vec<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Piece {
    pub id: WorkId,
    pub worktree: Option<PathBuf>,
    /// How many bytes the worktree took.
    pub size: u64,
    pub how: How,
    /// Where all that git had left out is, until the line is closed: then it goes to the trash.
    pub left_out: Option<PathBuf>,
    /// By what names git leaves out what is in there.
    pub left_out_names: Vec<String>,
    /// Where its worktree waits as long as it cannot come back. Nothing but the line tells of that, so
    /// the line cannot be closed before it is back or a person has deleted it.
    pub waits_in: Option<PathBuf>,
    /// What could not be deleted of the worktree. It has nothing that is not in a commit, or that is
    /// no build file.
    pub left_over: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum How {
    Waits,
    IsGoing,
    Gone,
    Stays(Why),
    /// It was made again.
    CameBack,
    /// It could not be, or not all of it, by the words. It can be tried again.
    CannotComeBack(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum Why {
    ChangedSince,
    /// Lapce ended before its turn, or in it.
    Ended,
    /// It could not come back at first, and is at its place again.
    IsBack,
    /// Something failed, by its words.
    Failed(String),
}

impl CleanedUp {
    pub fn is_going_on(&self) -> bool {
        let is = |piece: &Piece| matches!(piece.how, How::Waits | How::IsGoing);
        self.pieces.iter().any(is)
    }
}

impl CanGo {
    /// What stands against it, the most important first.
    pub fn against<'a>(&'a self, walked: Option<&'a Walked>) -> Vec<&'a Reason> {
        let of_walk = walked.into_iter().flat_map(|walked| &walked.reasons);
        let mut all: Vec<_> = self.reasons.iter().chain(of_walk).collect();
        // An agent can be at work where something has just changed.
        all.sort_by_key(|reason| {
            (Reverse(reason.tick()), **reason != Reason::ChangedToday)
        });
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

impl Stopped {
    fn name(self) -> &'static str {
        match self {
            Self::Rebase => "rebase",
            Self::Merge => "merge",
            Self::Bisect => "bisect",
            Self::CherryPick => "cherry-pick",
            Self::Revert => "revert",
            Self::Am => "am",
        }
    }

    fn with_article(self) -> String {
        let article = if self == Self::Am { "an" } else { "a" };
        format!("{article} {}", self.name())
    }

    fn with_big_article(self) -> String {
        self.with_article().replacen('a', "A", 1)
    }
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
    /// One in another worktree goes back to the branch as it ends.
    GoesBack(Stopped),
    /// How many commits the pull request does not have.
    NotInPullRequest {
        count: usize,
        number: u64,
    },
    /// Which commits it has cannot be told, as its last one is not here.
    NotAtPullRequest {
        number: u64,
    },
    /// The default branch of this name does not have all of it, and no pull request is known.
    NotInBase(String),
    /// The default branch has what it changes, but not its commits.
    MergedAsOthers,
    /// In how many files.
    NotSaved(usize),
    HasMessage,
    /// By this name one that is deleted would be the branch itself.
    HasOtherName(String),
    HasSubmodule,
    /// A repository of its own, with its place in the folder.
    HasClone(String),
    /// A folder in it that cannot be read or written.
    NoAccess(String),
    /// A file or folder in it that nobody can delete until it is unlocked.
    Locked(String),
    HasWorktree,
    /// Another disk is mounted in the folder.
    HasDisk,
    /// The folder of the worktree is not there.
    NoFolder,
    /// A link stands at the place of the worktree, and leads to it.
    IsLink,
    /// A program that runs in the folder.
    Runs(String),
    /// Files that git says are not changed, as the filter of this name takes the difference out.
    Filtered {
        filter: String,
        names: Vec<String>,
    },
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
            | Self::Filtered { .. }
            | Self::MergedAsOthers
            | Self::Closed
            | Self::StoodOnBy(_)
            | Self::ChangedToday
            | Self::ProgramsNotSeen => Tick::NotAtFirst,
            _ => Tick::Never,
        }
    }

    /// Short enough for a row.
    pub fn words(&self) -> String {
        self.words_with(self.name().as_deref().unwrap_or_default())
    }

    /// What of its words is a name, which can be of any length.
    pub fn name(&self) -> Option<Cow<'_, str>> {
        match self {
            Self::NotInBase(name)
            | Self::HasOtherName(name)
            | Self::Runs(name)
            | Self::StoodOnBy(name) => Some(name.into()),
            Self::Skipped(names) | Self::NoTrash(names) | Self::LeftOut(names) => {
                names.first().map(Into::into)
            }
            _ => None,
        }
    }

    /// Its words with `name` in the place of that of [`Self::name`].
    pub fn words_with(&self, name: &str) -> String {
        let some_of = |names: &[String]| match names.len() {
            0 | 1 => name.to_string(),
            count => format!("{name} and {} more", count - 1),
        };
        match self {
            Self::NotKnown(_) => "git can't read it".to_string(),
            Self::NotCommitted(count) => format!("{} not committed", files(*count)),
            Self::NotSaved(count) => format!("text not saved in {}", files(*count)),
            Self::HasMessage => "commit message begun".to_string(),
            Self::Skipped(names) => format!("git skips {}", some_of(names)),
            Self::HasStopped(what) => format!("unfinished {}", what.name()),
            Self::GoesBack(what) => format!("{} stands on it", what.with_article()),
            Self::NotInPullRequest { count: 1, number } => {
                format!("1 commit not in #{number}")
            }
            Self::NotInPullRequest { count, number } => {
                format!("{count} commits not in #{number}")
            }
            Self::NotAtPullRequest { number } => format!("differs from #{number}"),
            Self::NotInBase(_) => format!("commits not in {name}"),
            Self::MergedAsOthers => "merged as other commits".to_string(),
            Self::HasOtherName(_) => format!("{name} is another name for it"),
            Self::HasSubmodule => "has a submodule".to_string(),
            Self::HasWorktree => "has a worktree in it".to_string(),
            Self::HasClone(_) => "has a repository in it".to_string(),
            Self::HasDisk => "has a mounted disk in it".to_string(),
            Self::NoAccess(_) => "can't read all of it".to_string(),
            Self::Locked(_) => "has a locked file in it".to_string(),
            Self::IsLink => "its folder is a link".to_string(),
            Self::NoFolder => "its folder is gone".to_string(),
            Self::Runs(_) => format!("{name} runs in it"),
            Self::Filtered { .. } => "a filter hides changes".to_string(),
            Self::NoTrash(names) => format!("no trash here for {}", some_of(names)),
            Self::LeftOut(names) if names.len() == 1 => {
                format!("{name} is not in git")
            }
            Self::LeftOut(names) => format!("{} not in git", some_of(names)),
            Self::Closed => "closed without a merge".to_string(),
            Self::StoodOnBy(_) => format!("{name} stands on it"),
            Self::ChangedToday => "changed in the last day".to_string(),
            Self::ProgramsNotSeen => "can't see what runs in it".to_string(),
        }
    }

    /// A sentence of its own.
    pub fn sentence(&self) -> String {
        let are = |names: &[String]| match names {
            [one] => format!("{one} is"),
            _ => format!("{} are", all_of(names)),
        };
        match self {
            Self::NotKnown(why) => format!("git can't read it: {why}"),
            Self::NotCommitted(1) => {
                "1 file is changed or new and not committed.".to_string()
            }
            Self::NotCommitted(count) => {
                format!("{count} files are changed or new and not committed.")
            }
            Self::NotSaved(count) => {
                format!("Lapce has text that is not saved in {}.", files(*count))
            }
            Self::HasMessage => "A commit message is begun in it.".to_string(),
            Self::Skipped(names) => format!(
                "git was told to skip {}, so it does not say whether that changed.",
                all_of(names)
            ),
            Self::HasStopped(what) => {
                format!("{} in it has stopped halfway.", what.with_big_article())
            }
            Self::GoesBack(what) => format!(
                "{} in another worktree goes back to it as it ends.",
                what.with_big_article()
            ),
            Self::NotInPullRequest { count: 1, number } => {
                format!("1 commit is not in pull request #{number}.")
            }
            Self::NotInPullRequest { count, number } => {
                format!("{count} commits are not in pull request #{number}.")
            }
            Self::NotAtPullRequest { number } => format!(
                "The last commit of pull request #{number} is not in this clone."
            ),
            Self::NotInBase(base) => format!("It has commits that {base} has not."),
            Self::MergedAsOthers => {
                "All that it changes is in the default branch, by other commits."
                    .to_string()
            }
            Self::HasOtherName(name) => format!("{name} is another name for it."),
            Self::HasSubmodule => {
                "git deletes no worktree that has a submodule.".to_string()
            }
            Self::HasWorktree => {
                "The folder of another worktree is in it.".to_string()
            }
            Self::HasClone(place) => {
                format!("{place} in it is a repository of its own.")
            }
            Self::HasDisk => "Another disk is mounted in it.".to_string(),
            Self::NoAccess(place) => {
                format!("{place} in it can't be read or written.")
            }
            Self::Locked(place) => {
                format!("{place} in it is locked and can't be deleted.")
            }
            Self::IsLink => {
                "There is a link in the place of its folder.".to_string()
            }
            Self::NoFolder => "Its folder is not there.".to_string(),
            Self::Runs(program) => format!("{program} runs in its folder."),
            Self::Filtered { filter, names } => format!(
                "The filter {filter} has git take {} for unchanged.",
                all_of(names)
            ),
            Self::NoTrash(names) => {
                format!("{} not in git, and there is no trash here.", are(names))
            }
            Self::LeftOut(names) => {
                format!("{} not in git and would go to the trash.", are(names))
            }
            Self::Closed => {
                "Its pull request was closed without a merge.".to_string()
            }
            Self::StoodOnBy(branch) => format!("The branch {branch} stands on it."),
            Self::ChangedToday => {
                "A file in it was changed in the last day.".to_string()
            }
            Self::ProgramsNotSeen => {
                "Lapce can't see whether a program runs in its folder.".to_string()
            }
        }
    }
}

fn files(count: usize) -> String {
    match count {
        1 => "1 file".to_string(),
        _ => format!("{count} files"),
    }
}

/// "a, b and 4 more".
pub fn all_of(names: &[String]) -> String {
    const MOST: usize = 5;
    match names {
        [] => String::new(),
        [one] => one.clone(),
        _ if names.len() > MOST => {
            let more = names.len() - MOST;
            format!("{} and {more} more", names[..MOST].join(", "))
        }
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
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
        walked.reasons.push(Reason::ChangedToday);
        let all = [&walked.reasons[0], &Reason::ChangedToday, &Reason::Closed];
        assert_eq!(work.against(Some(&walked)), all);
    }

    #[test]
    fn names_and_counts_are_said_as_one_does() {
        let names = |names: &[&str]| -> Vec<String> {
            names.iter().map(|name| name.to_string()).collect()
        };
        let words = |reason: Reason| reason.words();
        let one = names(&[".env"]);
        assert_eq!(words(Reason::LeftOut(one.clone())), ".env is not in git");
        assert_eq!(words(Reason::NoTrash(one)), "no trash here for .env");
        let more = names(&[".env", "a", "b"]);
        assert_eq!(words(Reason::LeftOut(more)), ".env and 2 more not in git");
        assert_eq!(words(Reason::NotCommitted(1)), "1 file not committed");
        assert_eq!(words(Reason::NotCommitted(2)), "2 files not committed");
        assert_eq!(words(Reason::NotSaved(2)), "text not saved in 2 files");
        let lacks = |count| Reason::NotInPullRequest { count, number: 7 };
        assert_eq!(words(lacks(1)), "1 commit not in #7");
        assert_eq!(words(lacks(3)), "3 commits not in #7");
    }
}
