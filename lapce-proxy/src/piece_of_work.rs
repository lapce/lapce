//! What piece of work a worktree is at, and what that came from by git's logs.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use anyhow::Result;
use git2::{Oid, Repository};
use lapce_rpc::source_control::{PieceOfWork, ReviewBase, WorkBefore, WorkName};

use crate::{dispatch::WorkspaceRepository, review::is_no_repository};

/// How far the logs are followed back.
const STEPS_AT_MOST: usize = 200;

/// What git writes before the names of what HEAD left and what it went to.
const CHECKOUT: &str = "checkout: moving from ";

/// None where there is no repository.
pub(crate) fn piece_of_work(
    workspace: &Path,
    base: &ReviewBase,
) -> Result<Option<PieceOfWork>> {
    let files = match WorkspaceRepository::open(workspace) {
        Ok(files) => files,
        Err(err) if is_no_repository(&err) => return Ok(None),
        Err(err) => return Err(err),
    };
    let repo = &files.repo;
    let name = name_of(repo)?;
    let common = repo.commondir();
    let root = files.path_of(Path::new(""));
    Ok(Some(PieceOfWork {
        repository: without_links(common),
        real_root: without_links(&root),
        root,
        before: before(repo, &name, base)?,
        name,
    }))
}

/// As it is where that cannot be found out.
pub(crate) fn without_links(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

pub(crate) fn name_of(repo: &Repository) -> Result<WorkName> {
    // git takes the branch off HEAD while it rebases it.
    for state in ["rebase-merge", "rebase-apply"] {
        let name = fs::read_to_string(repo.path().join(state).join("head-name"));
        if let Ok(name) = name
            && name.starts_with("refs/heads/")
        {
            return Ok(WorkName::Branch(name.trim_end().to_string()));
        }
    }
    let head = repo.find_reference("HEAD")?;
    // A branch without a commit has a name too.
    Ok(match head.symbolic_target()? {
        Some(branch) => WorkName::Branch(branch.to_string()),
        None => WorkName::Commit(head.peel_to_commit()?.id().to_string()),
    })
}

pub(crate) struct Entry {
    pub(crate) old: Oid,
    pub(crate) new: Oid,
    pub(crate) at: i64,
    pub(crate) words: String,
}

/// The entries of a log, the last one first. A branch can have none.
pub(crate) fn log_of(repo: &Repository, name: &str) -> Vec<Entry> {
    read_log(repo, name).unwrap_or_default()
}

pub(crate) fn read_log(
    repo: &Repository,
    name: &str,
) -> Result<Vec<Entry>, git2::Error> {
    // To read a log that is not there makes it, and git then writes one that nobody wants.
    if !repo.reference_has_log(name)? {
        return Ok(Vec::new());
    }
    let log = repo.reflog(name)?;
    let entry = |entry: git2::ReflogEntry| Entry {
        old: entry.id_old(),
        new: entry.id_new(),
        at: entry.committer().when().seconds(),
        words: String::from_utf8_lossy(entry.message_bytes().unwrap_or_default())
            .into_owned(),
    };
    Ok(log.iter().map(entry).collect())
}

fn before(
    repo: &Repository,
    name: &WorkName,
    base: &ReviewBase,
) -> Result<Vec<WorkBefore>> {
    let mut before = Vec::new();
    let head = log_of(repo, "HEAD");
    let branch = match name {
        WorkName::Commit(commit) => {
            add_commits(&mut before, &head, Oid::from_str(commit)?, i64::MAX);
            return Ok(before);
        }
        WorkName::Branch(branch) => branch,
    };
    let log = log_of(repo, branch);
    let mut branch = branch.clone();
    for entry in &log {
        if let Some(old) = renamed_from(&entry.words, &branch) {
            before.push(WorkBefore {
                name: WorkName::Branch(old.clone()),
                until: entry.at,
                is_of_base: false,
            });
            branch = old;
        }
    }
    // A log that git has cut does not begin with it.
    let Some(made) = log.last().filter(|entry| entry.old.is_zero()) else {
        return Ok(before);
    };
    if let Some(from) = left_as_it_was_made(&head, made, &branch)
        && bases_own(repo, base)?.contains(&from)
    {
        before.push(WorkBefore {
            name: WorkName::Branch(from),
            until: made.at,
            is_of_base: true,
        });
    }
    before.push(WorkBefore {
        name: WorkName::Commit(made.new.to_string()),
        until: made.at,
        is_of_base: false,
    });
    add_commits(&mut before, &head, made.new, made.at);
    before.truncate(STEPS_AT_MOST);
    Ok(before)
}

/// The commits that HEAD went on from without a branch to come to `commit`, but for those that it
/// only left for another. Where that was not without a branch, there are none.
fn add_commits(
    before: &mut Vec<WorkBefore>,
    head: &[Entry],
    mut commit: Oid,
    until: i64,
) {
    // What HEAD was at is told by the entry that left it.
    let mut is_without_branch = true;
    for entry in head {
        if before.len() >= STEPS_AT_MOST {
            return;
        }
        if let Some(went) = entry.words.strip_prefix(CHECKOUT) {
            let from = went.split(' ').next().unwrap_or_default();
            is_without_branch = Oid::from_str(from).is_ok() && from.len() >= 40;
            continue;
        }
        if is_without_branch
            && entry.new == commit
            && entry.old != commit
            && !entry.old.is_zero()
            && entry.at <= until
        {
            commit = entry.old;
            before.push(WorkBefore {
                name: WorkName::Commit(commit.to_string()),
                until: entry.at,
                is_of_base: false,
            });
        }
    }
}

/// The old full name in the entry of a branch that got the name `branch`.
fn renamed_from(words: &str, branch: &str) -> Option<String> {
    let names = words
        .strip_prefix("Branch: renamed ")
        .or_else(|| words.strip_prefix("branch: renamed "))?;
    let (old, new) = names.split_once(" to ")?;
    (new.trim_end() == branch).then(|| old.to_string())
}

/// The branch that HEAD left for `branch` as that was made.
pub(crate) fn left_as_it_was_made(
    head: &[Entry],
    made: &Entry,
    branch: &str,
) -> Option<String> {
    let short = branch.strip_prefix("refs/heads/")?;
    head.iter().find_map(|entry| {
        let went = entry.words.strip_prefix(CHECKOUT)?;
        let from = went.trim_end().strip_suffix(short)?.strip_suffix(" to ")?;
        // The two are written one after the other, and the clock can go on between them.
        let is_then = (0..=1).contains(&(entry.at - made.at));
        // One that is made of another branch's commit, as of a colleague's, is other work.
        let from_ref = made.words.strip_prefix("branch: Created from ");
        let is_same_work = entry.old == entry.new
            || from_ref.is_some_and(|of| of.rsplit('/').next() == Some(from));
        (is_then && entry.new == made.new && is_same_work)
            .then(|| format!("refs/heads/{from}"))
    })
}

/// The full names that the base's branch can have in this repository.
fn bases_own(
    repo: &Repository,
    base: &ReviewBase,
) -> Result<HashSet<String>, git2::Error> {
    let mut names = HashSet::new();
    let remotes = repo.remotes()?;
    let remotes: Vec<_> = remotes.iter().flatten().flatten().collect();
    let local = |of_remote: &str| {
        remotes.iter().find_map(|remote| {
            let of = of_remote.strip_prefix("refs/remotes/")?;
            let name = of.strip_prefix(remote)?.strip_prefix('/')?;
            Some(format!("refs/heads/{name}"))
        })
    };
    if let ReviewBase::Named(name) = base
        && let Ok(found) = repo.resolve_reference_from_short_name(name)
        && let Ok(name) = found.name()
    {
        names.insert(local(name).unwrap_or_else(|| name.to_string()));
    }
    names.extend(["main", "master"].map(|name| format!("refs/heads/{name}")));
    for remote in &remotes {
        let head = format!("refs/remotes/{remote}/HEAD");
        if let Ok(head) = repo.find_reference(&head)
            && let Ok(Some(target)) = head.symbolic_target()
        {
            names.extend(local(target));
        }
    }
    Ok(names)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{
        collections::{BTreeMap, BTreeSet},
        fs,
        path::{Path, PathBuf},
    };

    use lapce_core::process::Start as _;
    use lapce_rpc::source_control::{PieceOfWork, ReviewBase, WorkName};

    use super::piece_of_work;
    use crate::dispatch::{git_without_upkeep, leave_out_settings_of_the_user};

    pub(crate) struct Repo {
        _folder: tempfile::TempDir,
        pub(crate) root: PathBuf,
        /// The time that git writes, which each command puts a minute on.
        pub(crate) now: i64,
    }

    impl Repo {
        /// On main, with a commit.
        pub(crate) fn new() -> Self {
            leave_out_settings_of_the_user();
            let folder = tempfile::tempdir().unwrap();
            let root = folder.path().join("repo");
            fs::create_dir(&root).unwrap();
            let mut repo = Self {
                _folder: folder,
                root,
                now: 1_700_000_000,
            };
            repo.git("init -q -b main");
            repo.commit();
            repo
        }

        #[track_caller]
        pub(crate) fn git(&mut self, args: &str) -> String {
            let root = self.root.clone();
            self.git_in(&root, args)
        }

        #[track_caller]
        pub(crate) fn git_in(&mut self, folder: &PathBuf, args: &str) -> String {
            let (is_ok, words) = self.run(folder, args);
            assert!(is_ok, "git {args}: {words}");
            words
        }

        pub(crate) fn run(
            &mut self,
            folder: &PathBuf,
            args: &str,
        ) -> (bool, String) {
            self.now += 60;
            let mut command = git_without_upkeep();
            command
                .args(args.split(' '))
                .current_dir(folder)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", folder.join("none"))
                .env("GIT_EDITOR", "true");
            for who in ["AUTHOR", "COMMITTER"] {
                command
                    .env(format!("GIT_{who}_NAME"), "Fixture")
                    .env(format!("GIT_{who}_EMAIL"), "fixture@example.invalid")
                    .env(format!("GIT_{who}_DATE"), format!("{} +0000", self.now));
            }
            let output = command.start_for_output().unwrap();
            let words = String::from_utf8_lossy(&output.stdout).trim().to_string();
            let errors = String::from_utf8_lossy(&output.stderr);
            (output.status.success(), format!("{words}{errors}"))
        }

        /// Gives its id.
        pub(crate) fn commit(&mut self) -> String {
            self.git("commit -q --allow-empty -m more");
            self.head()
        }

        /// One that another change of the same file is in the way of.
        pub(crate) fn commit_file(&mut self, text: &str) -> String {
            fs::write(self.root.join("a.txt"), text).unwrap();
            self.git("add a.txt");
            self.commit()
        }

        pub(crate) fn head(&mut self) -> String {
            self.git("rev-parse HEAD")
        }

        fn work(&self) -> PieceOfWork {
            work_in(&self.root)
        }

        /// The names of what the work came from, each with the time by this clock, and with a star
        /// if it is the base's.
        fn before(&self) -> Vec<String> {
            told(&self.work())
        }
    }

    /// The folder that all worktrees of `folder`'s repository have in common.
    fn git_folder(folder: &Path) -> Option<PathBuf> {
        let git = folder.ancestors().map(|above| above.join(".git"));
        let git = git.into_iter().find(|git| git.exists())?;
        if git.is_dir() {
            return Some(git);
        }
        // Of a worktree it is a file that names its own folder in there.
        let own = fs::read_to_string(git).unwrap();
        let own = Path::new(own.trim().strip_prefix("gitdir: ").unwrap());
        own.ancestors().nth(2).map(Path::to_path_buf)
    }

    /// All that is below `folder`: files with their texts, and folders.
    pub(crate) fn contents(folder: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
        let mut all = BTreeMap::new();
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let text = match path.is_dir() {
                true => {
                    all.extend(contents(&path));
                    None
                }
                false => Some(fs::read(&path).unwrap()),
            };
            all.insert(path, text);
        }
        all
    }

    /// Claims that `folder` is as it was, and names what is not.
    #[track_caller]
    pub(crate) fn assert_is_as_before(
        before: &BTreeMap<PathBuf, Option<Vec<u8>>>,
        folder: &Path,
    ) {
        let now = contents(folder);
        let paths: BTreeSet<_> = before.keys().chain(now.keys()).collect();
        let is_other = |path: &&&PathBuf| before.get(**path) != now.get(**path);
        let others: Vec<_> = paths.iter().filter(is_other).collect();
        assert!(others.is_empty(), "a look has written {others:?}");
    }

    fn work_in(folder: &Path) -> PieceOfWork {
        work_against(folder, &ReviewBase::Automatic).unwrap()
    }

    /// A look, which writes nothing into the repository.
    #[track_caller]
    fn work_against(folder: &Path, base: &ReviewBase) -> Option<PieceOfWork> {
        let git = git_folder(folder);
        let before = git.as_deref().map(contents);
        let work = piece_of_work(folder, base).unwrap();
        if let (Some(git), Some(before)) = (git, before) {
            assert_is_as_before(&before, &git);
        }
        work
    }

    fn told(work: &PieceOfWork) -> Vec<String> {
        let told = work.before.iter().map(|before| {
            let star = if before.is_of_base { "*" } else { "" };
            format!("{}{star}", name(&before.name))
        });
        told.collect()
    }

    fn name(name: &WorkName) -> &str {
        match name {
            WorkName::Branch(name) => name.strip_prefix("refs/heads/").unwrap(),
            WorkName::Commit(id) => id,
        }
    }

    #[test]
    fn worktrees_of_a_repository_with_one_branch_are_at_one_work() {
        let mut repo = Repo::new();
        repo.git("worktree add -q ../other -b other");
        let other = repo.root.with_file_name("other");
        let [here, there] = [repo.work(), work_in(&other)];
        assert_eq!(here.name, WorkName::Branch("refs/heads/main".into()));
        assert_eq!(there.name, WorkName::Branch("refs/heads/other".into()));
        assert_eq!(here.repository, there.repository);
        let git = repo.root.join(".git").canonicalize().unwrap();
        assert_eq!(here.repository, git);
        assert_eq!([here.root, there.root], [repo.root.clone(), other]);
        // By its full name, whatever a remote calls its own.
        repo.git("update-ref refs/remotes/origin/main HEAD");
        assert_eq!(repo.work().name, WorkName::Branch("refs/heads/main".into()));

        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().to_path_buf();
        let work = work_against(&folder, &ReviewBase::Automatic);
        assert_eq!(work, None);
        repo.git_in(&folder, "init -q -b first");
        assert_eq!(name(&work_in(&folder).name), "first", "without a commit");
    }

    #[test]
    fn a_folder_of_the_repository_is_at_its_work() {
        let repo = Repo::new();
        let folder = repo.root.join("folder");
        fs::create_dir(&folder).unwrap();
        assert_eq!(work_in(&folder), repo.work());
    }

    #[test]
    fn a_branch_is_the_work_while_git_rebases_it() {
        for how in ["rebase main", "rebase --apply main"] {
            let mut repo = Repo::new();
            repo.commit_file("main");
            repo.git("checkout -q -b work HEAD~1");
            repo.commit_file("work");
            let before = repo.before();
            let root = repo.root.clone();
            assert!(!repo.run(&root, how).0, "it stops");
            assert_eq!(repo.git("rev-parse --abbrev-ref HEAD"), "HEAD");
            assert_eq!(name(&repo.work().name), "work", "{how}");
            repo.git("rebase --abort");
            assert_eq!(repo.before(), before);
        }
    }

    #[test]
    fn without_a_branch_the_work_is_the_commit_and_goes_on_from_the_last() {
        let mut repo = Repo::new();
        let first = repo.head();
        repo.git("checkout -q --detach");
        assert_eq!(name(&repo.work().name), first);
        assert!(repo.before().is_empty(), "{:?}", repo.before());
        let second = repo.commit();
        let third = repo.commit();
        assert_eq!(name(&repo.work().name), third);
        assert_eq!(repo.before(), [second.clone(), first.clone()]);
        repo.git("commit -q --amend --allow-empty -m other");
        assert_eq!(
            repo.before(),
            [third.clone(), second.clone(), first.clone()]
        );
        // To go there and back is no going on.
        repo.git(&format!("checkout -q {first}"));
        assert!(repo.before().is_empty(), "{:?}", repo.before());
        repo.git(&format!("checkout -q {third}"));
        assert_eq!(repo.before(), [second, first]);
    }

    #[test]
    fn a_branch_made_at_a_commit_goes_on_from_it() {
        let mut repo = Repo::new();
        let first = repo.head();
        repo.git("checkout -q --detach");
        let second = repo.commit();
        repo.git("switch -q -c work");
        let made = repo.now;
        assert_eq!(repo.before(), [second.clone(), first.clone()]);
        assert_eq!(repo.work().before[0].until, made);
        repo.commit();
        repo.git("commit -q --amend --allow-empty -m other");
        let steps = [second.clone(), first];
        assert_eq!(repo.before(), steps, "not by its own commits");
        // What came to the same commit later is not what the branch was made of.
        repo.git("checkout -q --detach main");
        repo.commit();
        repo.git(&format!("reset -q --hard {second}"));
        repo.git("switch -q work");
        assert_eq!(repo.before(), steps);
    }

    #[test]
    fn work_begun_on_the_bases_branch_goes_along_to_the_one_made_of_it() {
        for how in ["switch -q -c", "checkout -q -b"] {
            let mut repo = Repo::new();
            let head = repo.head();
            repo.git(&format!("{how} work"));
            assert_eq!(repo.before(), ["main*", &head], "{how}");
            assert_eq!(repo.work().before[0].until, repo.now);
            // From another branch than the base's, and from one that is checked out later.
            repo.git(&format!("{how} second"));
            assert_eq!(repo.before(), [head.clone()], "{how}");
            repo.git("switch -q main");
            repo.git("branch third");
            repo.git("switch -q third");
            assert_eq!(repo.before(), [head.clone()], "{how}");
            repo.git("switch -q main");
            repo.git(&format!("{how} fourth/of-a-folder"));
            assert_eq!(repo.before(), ["main*", &head], "{how}");
        }
    }

    #[test]
    fn a_worktree_made_with_its_branch_takes_nothing_from_the_base() {
        let mut repo = Repo::new();
        let head = repo.head();
        repo.git("worktree add -q ../other -b other");
        let other = repo.root.with_file_name("other");
        assert_eq!(told(&work_in(&other)), [head.clone()]);
        repo.git_in(&other, "switch -q -c again");
        assert_eq!(told(&work_in(&other)), [head]);
    }

    #[test]
    fn a_branch_of_other_commits_is_other_work() {
        let mut repo = Repo::new();
        let first = repo.head();
        repo.git("switch -q -c theirs");
        let theirs = repo.commit();
        repo.git("update-ref refs/remotes/origin/theirs HEAD");
        repo.git("update-ref refs/remotes/origin/main HEAD");
        repo.git("switch -q main");
        repo.git("checkout -q -b mine origin/theirs");
        assert_eq!(repo.before(), [theirs.clone()]);
        repo.git("switch -q main");
        repo.git("checkout -q -b fresh origin/main");
        assert_eq!(repo.before(), ["main*", &theirs]);
        repo.git("switch -q main");
        repo.git(&format!("switch -q -c old {first}"));
        assert_eq!(repo.before(), ["main*", &first]);
    }

    #[test]
    fn the_default_branch_can_have_any_name() {
        let mut repo = Repo::new();
        repo.git("branch -m trunk");
        let head = repo.head();
        repo.git("switch -q -c one");
        assert_eq!(repo.before(), [head.clone()], "nothing says that it is");
        let base = ReviewBase::Named("trunk".into());
        let work = work_against(&repo.root, &base).unwrap();
        assert_eq!(told(&work), ["trunk*", &head]);
        repo.git("remote add origin nowhere");
        repo.git("update-ref refs/remotes/origin/trunk HEAD");
        repo.git("symbolic-ref refs/remotes/origin/HEAD refs/remotes/origin/trunk");
        assert_eq!(repo.before(), ["trunk*", &head]);
        for base in ["origin/trunk", "HEAD"] {
            let base = ReviewBase::Named(base.into());
            let work = work_against(&repo.root, &base).unwrap();
            assert_eq!(told(&work), ["trunk*", &head], "{base:?}");
        }
    }

    #[test]
    fn a_branch_that_was_renamed_goes_on_from_its_names() {
        let mut repo = Repo::new();
        let head = repo.head();
        repo.git("switch -q -c one");
        repo.commit();
        repo.git("branch -m two");
        let second = repo.now;
        repo.git("branch -m three");
        assert_eq!(name(&repo.work().name), "three");
        assert_eq!(repo.before(), ["two", "one", "main*", &head]);
        let until: Vec<_> = repo
            .work()
            .before
            .iter()
            .map(|before| before.until)
            .collect();
        assert_eq!(until[..2], [repo.now, second]);
    }

    /// git goes on with a log that is there, and a branch cannot be named as the folder of one.
    #[test]
    fn a_look_makes_no_log() {
        let mut repo = Repo::new();
        repo.git("switch -q --orphan feature");
        repo.work();
        repo.git("checkout -q -b feature/one");
        repo.commit();
        repo.git("config core.logAllRefUpdates false");
        fs::remove_dir_all(repo.root.join(".git/logs")).unwrap();
        repo.work();
        repo.git("checkout -q --detach");
        repo.work();
    }

    #[test]
    fn packed_references_are_as_good_as_others() {
        let mut repo = Repo::new();
        let head = repo.head();
        repo.git("switch -q -c work");
        repo.git("pack-refs --all");
        assert_eq!(repo.before(), ["main*", &head]);
    }

    #[test]
    fn a_base_that_is_gone_is_no_reason_to_tell_nothing() {
        let mut repo = Repo::new();
        let head = repo.head();
        repo.git("switch -q -c work");
        repo.git("branch -D main");
        assert_eq!(repo.before(), ["main*", &head]);
        // A log can be off or cut.
        fs::remove_dir_all(repo.root.join(".git/logs")).unwrap();
        assert!(repo.before().is_empty());
    }
}
