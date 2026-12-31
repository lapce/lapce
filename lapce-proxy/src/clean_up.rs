//! What of the work that is merged or closed can be deleted so that nothing goes that is not
//! somewhere else. What cannot be made sure of stays. Nothing here writes.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};

use anyhow::Result;
use git2::{Oid, Repository};
use lapce_core::directory::Directory;
use lapce_rpc::{
    clean_up::{CanGo, DoneWork, ItsPullRequest, Reason, Stopped, WhatCanGo},
    github::PullRequestState,
    source_control::WorkId,
};

use self::programs::Programs;
pub(crate) use self::{by_app::CleansUp, walk::WalksWorktrees};
use crate::{
    all_work::{Branch, InDefault, Looker},
    dispatch::{WorkspaceRepository, git_message},
    github::Bases,
    new_worktree::{Known, real},
};

#[cfg(feature = "test-support")]
pub use self::by_app::set_trash;

mod by_app;
mod cleaner;
mod folder;
mod note;
mod programs;
mod walk;

/// How many worktrees are looked at together.
const TOGETHER: usize = 4;

/// What does not belong to one worktree.
#[cfg_attr(test, derive(Clone))]
struct Machine {
    programs: Programs,
    disks: Vec<PathBuf>,
}

impl Machine {
    fn now() -> Self {
        Self {
            programs: programs::all(),
            disks: folder::disks(),
        }
    }
}

/// Whether any Lapce on this machine deletes `folder` or one above it now.
pub fn is_being_cleaned_up(folder: &Path) -> bool {
    Directory::data_local_directory()
        .is_some_and(|data| cleaner::is_being_cleaned_up(&data, folder))
}

pub(crate) fn what_can_go(
    workspace: &Path,
    of: &WhatCanGo,
    at_github: Bases,
) -> Result<Vec<CanGo>> {
    look(workspace, of, at_github, &Machine::now())
}

fn look(
    workspace: &Path,
    of: &WhatCanGo,
    at_github: Bases,
    machine: &Machine,
) -> Result<Vec<CanGo>> {
    let bases = of.bases.iter().cloned().collect();
    let by_content = of.work.iter().filter(|work| work.pull_request.is_none());
    let by_content: HashSet<_> = by_content.map(|work| work.id.clone()).collect();
    let branches = Looker::branches(workspace, bases, at_github, &by_content)?;
    let next = AtomicUsize::new(0);
    let look_at_some = || -> Result<Vec<(usize, CanGo)>> {
        // git2 has no repository for two threads.
        let looks = Looks::new(workspace, of, machine)?;
        let mut found = Vec::new();
        loop {
            let n = next.fetch_add(1, Ordering::Relaxed);
            let Some(work) = of.work.get(n) else {
                return Ok(found);
            };
            let branch = branches.iter().find(|branch| branch.id == work.id);
            let can_go = branch.and_then(|branch| looks.can_go(work, branch));
            found.extend(can_go.map(|can_go| (n, can_go)));
        }
    };
    let mut found = thread::scope(|scope| {
        let threads: Vec<_> = (0..TOGETHER.min(of.work.len()))
            .map(|_| scope.spawn(look_at_some))
            .collect();
        let mut found = Vec::new();
        for thread in threads {
            found.extend(thread.join().expect("it does not panic")?);
        }
        anyhow::Ok(found)
    })?;
    found.sort_by_key(|(n, _)| *n);
    Ok(found.into_iter().map(|(_, can_go)| can_go).collect())
}

/// A worktree by its real path.
struct Place {
    known: Known,
    folder: PathBuf,
}

struct Looks<'a> {
    machine: &'a Machine,
    repo: Repository,
    /// The clone's own folder, if it has one.
    main: Option<PathBuf>,
    worktrees: Vec<Place>,
    /// Names that stand for another branch, each with that one.
    aliases: Vec<(String, String)>,
    /// Names in use that no branch has by letter, in lower case, each with the commit that it leads
    /// to. Where the disk does not tell cases or accents apart one can be a branch all the same.
    other_names: Vec<(String, Option<Oid>)>,
    /// The folders of the window tabs.
    open: Vec<PathBuf>,
    not_saved: Vec<PathBuf>,
    messages: Vec<PathBuf>,
    of: &'a WhatCanGo,
}

impl<'a> Looks<'a> {
    fn new(
        workspace: &Path,
        of: &'a WhatCanGo,
        machine: &'a Machine,
    ) -> Result<Self> {
        let repo = WorkspaceRepository::of(workspace)?.repo;
        let main = Repository::open(repo.commondir())?;
        let worktrees = Known::all(repo.commondir()).into_iter().map(|known| {
            let folder = real(&known.folder);
            Place { known, folder }
        });
        let worktrees: Vec<_> = worktrees.collect();
        let mut names = HashSet::new();
        let mut aliases = Vec::new();
        for branch in repo.references_glob("refs/heads/*")?.flatten() {
            let Ok(name) = branch.name() else {
                continue;
            };
            names.insert(name.to_string());
            if let Ok(Some(target)) = branch.symbolic_target() {
                aliases.push((name.to_string(), target.to_string()));
            }
        }
        let all_own = worktrees.iter().map(|place| place.known.own.as_path());
        let all_own = all_own.chain([repo.commondir()]);
        let other_names = all_own
            .flat_map(folder::names)
            .filter(|name| !names.contains(name))
            .map(|name| (name.to_lowercase(), repo.refname_to_id(&name).ok()));
        let other_names = other_names.collect();
        let open = of.app.open.iter().map(PathBuf::as_path).chain([workspace]);
        let all_real = |all: &[PathBuf]| all.iter().map(|path| real(path)).collect();
        Ok(Self {
            not_saved: all_real(&of.app.not_saved),
            messages: all_real(&of.app.messages),
            machine,
            main: main.workdir().map(real),
            worktrees,
            open: open.map(real).collect(),
            aliases,
            other_names,
            repo,
            of,
        })
    }

    /// None for what is never deleted.
    fn can_go(&self, work: &DoneWork, branch: &Branch) -> Option<CanGo> {
        let WorkId::Branch(name) = &branch.id else {
            return None;
        };
        let lower = name.to_lowercase();
        let is_it = |(other, commit): &(String, Option<Oid>)| {
            *other == lower || *commit == Some(branch.tip)
        };
        if branch.is_default
            || self.other_names.iter().any(is_it)
            || self.of.app.shown.contains(&branch.id)
            || self.aliases.iter().any(|(alias, _)| alias == name)
            || is_checked_out(self.repo.commondir(), name)
        {
            return None;
        }
        let mut places = self
            .worktrees
            .iter()
            .filter(|place| is_checked_out(&place.known.own, name));
        let place = places.next();
        if places.next().is_some() {
            return None;
        }
        let goes_back = |own: &Path| folder::goes_back(own, name);
        let mut all = self.worktrees.iter();
        let place = place
            .or_else(|| all.find(|place| goes_back(&place.known.own).is_some()));
        if let Some(place) = place {
            let is_open = self.open.iter().any(|of| of.starts_with(&place.folder));
            if is_open
                || place.known.is_locked()
                || Some(&place.folder) == self.main.as_ref()
            {
                return None;
            }
        }
        let mut reasons = match self.is_somewhere_else(work, branch) {
            Ok(Some(reasons)) => reasons,
            Ok(None) => return None,
            Err(err) => vec![Reason::NotKnown(git_message(&err))],
        };
        let alias = self.aliases.iter().find(|(_, of)| of == name);
        reasons.extend(alias.map(|(alias, _)| {
            let short = alias.strip_prefix("refs/heads/").unwrap_or(alias);
            Reason::HasOtherName(short.to_string())
        }));
        reasons.extend(branch.below.first().cloned().map(Reason::StoodOnBy));
        let own = place.map(|place| &place.known.own);
        let others = self.worktrees.iter().map(|place| &place.known.own);
        let others = others.filter(|of| Some(*of) != own).map(PathBuf::as_path);
        let others: Vec<_> = others.chain([self.repo.commondir()]).collect();
        let is_moved = |own: &&&Path| folder::moved_by_a_rebase(own).contains(name);
        let goes_back = others.iter().find_map(|own| goes_back(own));
        let goes_back = goes_back
            .or_else(|| others.iter().find(is_moved).map(|_| Stopped::Rebase));
        reasons.extend(goes_back.map(Reason::GoesBack));
        if let Some(place) = place
            && let Err(err) = self.look_into(place, &mut reasons)
        {
            reasons.push(Reason::NotKnown(git_message(&err)));
        }
        Some(CanGo {
            id: branch.id.clone(),
            commit: branch.tip.to_string(),
            worktree: place.map(|place| place.known.folder.clone()),
            reasons,
        })
    }

    /// What stands against that its commits are all in the base or at GitHub. None if it is not
    /// merged or closed at all.
    fn is_somewhere_else(
        &self,
        work: &DoneWork,
        branch: &Branch,
    ) -> Result<Option<Vec<Reason>>> {
        let is_open =
            |of: &ItsPullRequest| matches!(of.state, PullRequestState::Open);
        if work.pull_request.as_ref().is_some_and(is_open) {
            return Ok(None);
        }
        if matches!(branch.in_default, InDefault::Merged) {
            return Ok(Some(Vec::new()));
        }
        let Some(pr) = &work.pull_request else {
            return Ok(match &branch.in_default {
                InDefault::ByContent => Some(vec![Reason::MergedAsOthers]),
                InDefault::Lacks(base) => {
                    Some(vec![Reason::NotInBase(base.clone())])
                }
                _ => None,
            });
        };
        let mut reasons = Vec::new();
        if !matches!(pr.state, PullRequestState::Merged) {
            reasons.push(Reason::Closed);
        }
        // Whatever its pull request had.
        if matches!(branch.in_default, InDefault::OnLine) {
            return Ok(Some(reasons));
        }
        let last = Oid::from_str(&pr.head_commit).ok();
        let has = |last: &Oid| self.repo.find_commit(*last).is_ok();
        match last {
            Some(last) if last == branch.tip => {}
            Some(last) if has(&last) => {
                let (more, _) = self.repo.graph_ahead_behind(branch.tip, last)?;
                if more > 0 {
                    reasons.push(Reason::NotInPullRequest {
                        count: more,
                        number: pr.number,
                    });
                }
            }
            _ => reasons.push(Reason::NotAtPullRequest { number: pr.number }),
        }
        Ok(Some(reasons))
    }

    fn look_into(&self, place: &Place, reasons: &mut Vec<Reason>) -> Result<()> {
        let Place { known, folder } = place;
        if !known.is_there() {
            reasons.push(Reason::NoFolder);
            return Ok(());
        }
        // git would delete the link or the folder, and not both.
        if known.folder.is_symlink() {
            reasons.push(Reason::IsLink);
        }
        let is_within = |of: &PathBuf| of != folder && of.starts_with(folder);
        let others = self.worktrees.iter().map(|other| &other.folder);
        if others.chain(&self.main).any(is_within) {
            reasons.push(Reason::HasWorktree);
        }
        if self.machine.disks.iter().any(is_within) {
            reasons.push(Reason::HasDisk);
        }
        reasons.extend(folder::stopped(&known.own).map(Reason::HasStopped));
        let is_in = |of: &&PathBuf| of.starts_with(folder);
        let not_saved = self.not_saved.iter().filter(is_in).count();
        if not_saved > 0 {
            reasons.push(Reason::NotSaved(not_saved));
        }
        if self.messages.iter().any(|of| is_in(&of)) {
            reasons.push(Reason::HasMessage);
        }
        if let Some(program) = self.machine.programs.running_in(folder) {
            reasons.push(Reason::Runs(program.to_string()));
        } else if self.machine.programs.are_hidden {
            reasons.push(Reason::ProgramsNotSeen);
        }
        let names = |paths: Vec<PathBuf>| -> Vec<String> {
            let names = paths.iter().map(|path| path.display().to_string());
            names.collect()
        };
        let at = folder::At {
            own: &known.own,
            folder,
        };
        let index = folder::index(at)?;
        if index.has_submodule || known.own.join("modules").exists() {
            reasons.push(Reason::HasSubmodule);
        }
        if !index.skipped.is_empty() {
            reasons.push(Reason::Skipped(names(index.skipped)));
        }
        let files = folder::files(at)?;
        if files.not_committed > 0 {
            reasons.push(Reason::NotCommitted(files.not_committed));
        }
        for (filter, files) in folder::filtered(at)? {
            let names = names(files);
            reasons.push(Reason::Filtered { filter, names });
        }
        if !files.left_out.is_empty() {
            let names = names(files.left_out);
            reasons.push(match self.of.app.has_trash {
                true => Reason::LeftOut(names),
                false => Reason::NoTrash(names),
            });
        }
        Ok(())
    }
}

/// Whether the branch is checked out where git's own files are in `own`.
fn is_checked_out(own: &Path, branch: &str) -> bool {
    let head = std::fs::read_to_string(own.join("HEAD")).unwrap_or_default();
    head.trim_end().strip_prefix("ref: ") == Some(branch)
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::{Path, PathBuf},
        time::{Duration, SystemTime},
    };

    use git2::Repository;
    use lapce_rpc::{
        clean_up::{
            AppHas, CanGo, DoneWork, ItsPullRequest, Reason, Tick, WhatCanGo,
        },
        github::PullRequestState,
        source_control::{ReviewBase, WorkId},
    };

    use super::{Machine, look, programs::Programs, walk::walk};
    use crate::{
        github::Bases,
        new_worktree::real,
        piece_of_work::tests::{Repo, assert_is_as_before, contents},
    };

    use PullRequestState::{Closed, Merged, Open};

    pub(super) fn id(branch: &str) -> WorkId {
        WorkId::Branch(format!("refs/heads/{branch}"))
    }

    pub(super) struct Setup {
        pub(super) repo: Repo,
        pub(super) of: WhatCanGo,
        pub(super) machine: Machine,
        /// Two days after all that a test writes.
        pub(super) now: SystemTime,
    }

    impl Setup {
        pub(super) fn new() -> Self {
            let mut repo = Repo::new();
            repo.write(".gitignore", "target\n.env\nkept\nnode_modules\n");
            repo.write("config.toml", "cfg\n");
            repo.git("add -A");
            repo.commit();
            Self {
                repo,
                of: WhatCanGo {
                    app: AppHas {
                        has_trash: true,
                        ..AppHas::default()
                    },
                    ..WhatCanGo::default()
                },
                machine: Machine {
                    programs: Programs::default(),
                    disks: Vec::new(),
                },
                now: SystemTime::now() + Duration::from_secs(2 * 24 * 60 * 60),
            }
        }

        pub(super) fn beside(&self, name: &str) -> PathBuf {
            self.repo.root.with_file_name(name)
        }

        /// A branch with a commit, in a worktree of its own.
        pub(super) fn branch(&mut self, name: &str) -> PathBuf {
            let folder = self.beside(name);
            self.repo
                .git(&format!("worktree add -q -b {name} ../{name} main"));
            self.commit_in(&folder, name);
            folder
        }

        pub(super) fn commit_in(&mut self, folder: &PathBuf, name: &str) {
            fs::write(folder.join(format!("{name}.txt")), "text\n").unwrap();
            self.repo.git_in(folder, "add -A");
            self.repo.git_in(folder, &format!("commit -q -m {name}"));
        }

        /// As [`Self::branch`], and main has it by a merge.
        pub(super) fn merged(&mut self, name: &str) -> PathBuf {
            let folder = self.branch(name);
            self.merge(name);
            folder
        }

        pub(super) fn merge(&mut self, name: &str) {
            self.repo.git(&format!("merge -q --no-ff --no-edit {name}"));
        }

        pub(super) fn tip(&mut self, name: &str) -> String {
            self.repo.git(&format!("rev-parse {name}"))
        }

        /// The answer for `branch` by itself. Nothing is written for it.
        #[track_caller]
        pub(super) fn ask(
            &mut self,
            branch: &str,
            pull_request: Option<(PullRequestState, &str)>,
        ) -> Option<CanGo> {
            let pull_request = pull_request.map(|(state, head)| ItsPullRequest {
                number: 7,
                state,
                head_commit: head.to_string(),
            });
            let id = id(branch);
            self.of.work = vec![DoneWork { id, pull_request }];
            let above = self.repo.root.parent().unwrap();
            let before = contents(above);
            let found =
                look(&self.repo.root, &self.of, Bases::default(), &self.machine);
            assert_is_as_before(&before, above);
            let mut found = found.unwrap();
            assert!(found.len() < 2);
            found.pop()
        }

        /// The reasons in words, and whether it is ticked, once its folder was walked through.
        #[track_caller]
        pub(super) fn told(
            &mut self,
            branch: &str,
            pull_request: Option<(PullRequestState, &str)>,
        ) -> (Tick, Vec<String>) {
            let answer = self.ask(branch, pull_request).expect("it is there");
            assert_eq!(answer.commit, self.tip(branch));
            let folder = answer.worktree.as_ref().filter(|of| of.exists());
            let walked = folder.map(|folder| {
                let before = contents(folder);
                let walked = walk(folder, self.now, &mut || true).unwrap();
                assert_is_as_before(&before, folder);
                walked
            });
            let words = answer.against(walked.as_ref()).into_iter();
            let words = words.map(Reason::words).collect();
            (answer.tick(walked.as_ref()).expect("it is known"), words)
        }
    }

    fn never(words: &str) -> (Tick, Vec<String>) {
        (Tick::Never, vec![words.to_string()])
    }

    fn not_at_first(words: &str) -> (Tick, Vec<String>) {
        (Tick::NotAtFirst, vec![words.to_string()])
    }

    fn ticked() -> (Tick, Vec<String>) {
        (Tick::Ticked, Vec::new())
    }

    #[test]
    fn what_came_in_by_a_merge_can_go_and_a_new_branch_is_not_there() {
        let mut setup = Setup::new();
        let folder = setup.merged("in");
        let answer = setup.ask("in", None).unwrap();
        assert_eq!(answer.worktree.map(|of| real(&of)), Some(real(&folder)));
        assert_eq!(setup.told("in", None), ticked());
        // Without a worktree.
        setup.repo.git("worktree remove ../in");
        assert_eq!(setup.told("in", None), ticked());
        assert_eq!(setup.ask("in", None).unwrap().worktree, None);

        setup.repo.git("branch fresh");
        setup.repo.git("branch older HEAD~1");
        for new in ["fresh", "older"] {
            assert_eq!(setup.ask(new, None), None, "{new}");
        }
        // In without a merge commit it is as a new one, and its pull request tells it.
        setup.branch("forward");
        setup.repo.git("merge -q --ff-only forward");
        assert_eq!(setup.ask("forward", None), None);
        let tip = setup.tip("forward");
        assert_eq!(setup.told("forward", Some((Merged, &tip))), ticked());
        assert_eq!(setup.ask("gone", None), None);
    }

    #[test]
    fn a_merged_branch_that_went_on_with_the_default_one_can_go() {
        let mut setup = Setup::new();
        let folder = setup.merged("on");
        let tip = setup.tip("on");
        for name in ["one", "two"] {
            setup.repo.write(name, "");
            setup.repo.git("add -A");
            setup.repo.commit();
        }
        setup.repo.git_in(&folder, "merge -q --ff-only main");
        assert_eq!(setup.told("on", Some((Merged, &tip))), ticked());
        let elsewhere = "0123456789012345678901234567890123456789";
        assert_eq!(setup.told("on", Some((Merged, elsewhere))), ticked());
        let closed = not_at_first("closed without a merge");
        assert_eq!(setup.told("on", Some((Closed, &tip))), closed);
        assert_eq!(setup.ask("on", Some((Open, &tip))), None);
        assert_eq!(setup.ask("on", None), None, "as a new one");
    }

    /// Of "in", which is checked out in the clone's own folder.
    #[track_caller]
    fn assert_goes_by_its_pull_request(mut setup: Setup) {
        let root = setup.repo.root.clone();
        setup.commit_in(&root, "its");
        let tip = setup.tip("in");
        setup.commit_in(&root, "nowhere-else");
        setup.repo.git("checkout -q --detach");
        let more = never("1 commit not in #7");
        assert_eq!(setup.told("in", Some((Merged, &tip))), more);
        assert_eq!(setup.ask("in", None), None);
        let tip = setup.tip("in");
        assert_eq!(setup.told("in", Some((Merged, &tip))), ticked());
    }

    #[test]
    fn a_branch_without_a_default_one_goes_by_its_pull_request() {
        let mut setup = Setup::new();
        setup.repo.git("branch -m main trunk");
        setup.repo.git("checkout -q -b in");
        assert_goes_by_its_pull_request(setup);
    }

    #[test]
    fn a_branch_with_nothing_in_common_goes_by_its_pull_request() {
        let mut setup = Setup::new();
        setup.repo.git("checkout -q --orphan in");
        assert_goes_by_its_pull_request(setup);
    }

    #[test]
    fn a_branch_of_a_shallow_clone_goes_by_its_pull_request() {
        let mut setup = Setup::new();
        let from = setup.repo.root.display().to_string().replace('\\', "/");
        let from = format!("file:///{}", from.trim_start_matches('/'));
        setup
            .repo
            .git(&format!("clone -q --depth 1 {from} ../shallow"));
        let shallow = setup.beside("shallow");
        setup.repo.git_in(&shallow, "checkout -q -b in");
        setup.repo.write("later", "");
        setup.repo.git("add -A");
        setup.repo.commit();
        setup.repo.git_in(&shallow, "fetch -q --depth 1");
        setup
            .repo
            .git_in(&shallow, "branch -q -f main refs/remotes/origin/main");
        setup.repo.root = shallow;
        assert_goes_by_its_pull_request(setup);
    }

    #[test]
    fn what_stands_at_the_place_of_a_worktree_is_not_asked_for_it() {
        let mut setup = Setup::new();
        let folder = setup.merged("in");
        let other = setup.merged("other");
        let away = setup.beside("away");
        let none = never("its folder is gone");
        fs::rename(&folder, &away).unwrap();
        assert_eq!(setup.told("in", None), none);
        setup.repo.git("clone -q . ../in");
        setup.commit_in(&folder, "nowhere-else");
        assert_eq!(setup.told("in", None), none);
        setup
            .repo
            .git_in(&folder, "worktree add -q ../in-of-that -b in-of-that");
        let theirs = setup.beside("in-of-that");
        fs::rename(&folder, setup.beside("clone")).unwrap();
        fs::rename(&theirs, &folder).unwrap();
        assert_eq!(setup.told("in", None), none);
        fs::rename(&folder, &theirs).unwrap();
        fs::rename(&other, &folder).unwrap();
        for name in ["in", "other"] {
            assert_eq!(setup.told(name, None), none);
        }
        fs::rename(&folder, &other).unwrap();
        fs::rename(&away, &folder).unwrap();
        for name in ["in", "other"] {
            assert_eq!(setup.told(name, None), ticked());
        }
        // git would look at another folder for it.
        let copy = setup.beside("copy").display().to_string();
        let copy = copy.replace('\\', "/");
        setup.repo.git("clone -q -b in . ../copy");
        setup.repo.git("config extensions.worktreeConfig true");
        let set = format!("config --worktree core.worktree {copy}");
        setup.repo.git_in(&folder, &set);
        assert_eq!(setup.told("in", None), ticked());
        fs::write(folder.join("config.toml"), "mine\n").unwrap();
        assert_eq!(setup.told("in", None), never("1 file not committed"));
    }

    #[test]
    fn a_folder_with_the_clone_in_it_stays() {
        let mut setup = Setup::new();
        let folder = setup.merged("in");
        let main = folder.join("target/repo");
        let beside = folder.with_file_name("third");
        fs::create_dir(folder.join("target")).unwrap();
        tag(&folder.join("target"));
        fs::rename(&setup.repo.root, &main).unwrap();
        setup.repo.root = main;
        let place = folder.display().to_string();
        setup.repo.git(&format!("worktree repair {place}"));
        // By a window tab on another worktree.
        let add = format!("worktree add -q {}", beside.display());
        setup.repo.git(&add);
        setup.repo.root = beside;
        let (tick, told) = setup.told("in", None);
        assert_eq!((tick, &told[0][..]), (Tick::Never, "has a worktree in it"));
    }

    #[test]
    fn a_pull_request_counts_by_the_commits_that_it_has() {
        let mut setup = Setup::new();
        let folder = setup.branch("squashed");
        let first = setup.tip("squashed");
        assert_eq!(setup.told("squashed", Some((Merged, &first))), ticked());
        assert_eq!(setup.ask("squashed", Some((Open, &first))), None);
        let closed = not_at_first("closed without a merge");
        assert_eq!(setup.told("squashed", Some((Closed, &first))), closed);
        let not_in = never("commits not in main");
        assert_eq!(setup.told("squashed", None), not_in);
        // By its content alone, whatever came after.
        setup.branch("copied");
        setup.repo.git("cherry-pick -x copied");
        setup.repo.write("later.txt", "");
        setup.repo.git("add -A");
        setup.repo.commit();
        let as_others = not_at_first("merged as other commits");
        assert_eq!(setup.told("copied", None), as_others);
        let copied = setup.beside("copied");
        setup.commit_in(&copied, "one-more");
        assert_eq!(setup.told("copied", None), not_in);

        setup.commit_in(&folder, "later");
        let more = never("1 commit not in #7");
        assert_eq!(setup.told("squashed", Some((Merged, &first))), more);
        let later = setup.tip("squashed");
        // Its last commit is here, and the branch is behind.
        setup.repo.git("tag keeps squashed");
        setup.repo.git_in(&folder, "reset -q --hard HEAD~1");
        assert_eq!(setup.told("squashed", Some((Merged, &later))), ticked());
        let elsewhere = never("differs from #7");
        for head in ["0123456789012345678901234567890123456789", "", "main"] {
            assert_eq!(setup.told("squashed", Some((Merged, head))), elsewhere);
        }
        // Whatever the pull request has, main has it all.
        setup.merge("squashed");
        assert_eq!(setup.told("squashed", Some((Merged, ""))), ticked());
        assert_eq!(setup.told("squashed", Some((Closed, &first))), ticked());
        assert_eq!(setup.ask("squashed", Some((Open, &first))), None);
    }

    #[test]
    fn what_is_in_use_is_never_there() {
        let mut setup = Setup::new();
        let folder = setup.merged("in");
        assert_eq!(setup.told("in", None), ticked());
        // The default one, by its name or by what a remote says.
        let tip = setup.tip("main");
        assert_eq!(setup.ask("main", Some((Merged, &tip))), None);
        setup
            .repo
            .git("remote add origin https://example.invalid/of/it");
        setup.repo.git("update-ref refs/remotes/origin/in main");
        let head = "refs/remotes/origin/HEAD refs/remotes/origin/in";
        setup.repo.git(&format!("symbolic-ref {head}"));
        assert_eq!(setup.ask("in", None), None);
        setup.repo.git("symbolic-ref -d refs/remotes/origin/HEAD");
        assert_eq!(setup.told("in", None), ticked());

        // A window tab on it, or on a folder in it, but not on one that begins with its name.
        fs::create_dir(folder.join("a")).unwrap();
        fs::create_dir(setup.beside("in-2")).unwrap();
        for (open, is_there) in [("in", false), ("in/a", false), ("in-2", true)] {
            setup.of.app.open = vec![setup.beside(open)];
            assert_eq!(setup.ask("in", None).is_some(), is_there, "{open}");
        }
        setup.of.app.open.clear();
        setup.of.app.shown = vec![id("in")];
        assert_eq!(setup.ask("in", None), None);
        setup.of.app.shown.clear();

        setup.repo.git("worktree lock ../in");
        assert_eq!(setup.ask("in", None), None);
        setup.repo.git("worktree unlock ../in");
        // In a second worktree too, and in the clone's own folder.
        setup.repo.git("worktree add -q -f ../second in");
        assert_eq!(setup.ask("in", None), None);
        setup.repo.git("worktree remove ../second");
        assert_eq!(setup.told("in", None), ticked());
        setup.repo.git("worktree remove ../in");
        setup.repo.git("checkout -q in");
        assert_eq!(setup.ask("in", None), None);
        // Where the workspace is in another worktree.
        let main = setup.repo.root.clone();
        setup.repo.git("worktree add -q ../third main");
        setup.repo.root = setup.beside("third");
        assert_eq!(setup.ask("in", None), None);
        setup.repo.root = main.clone();
        // The window's own, whatever the app tells.
        setup.repo.git("branch -q own HEAD~1");
        setup.repo.git("worktree add -q ../own own");
        let own = setup.beside("own");
        setup.commit_in(&own, "own");
        setup.repo.git("worktree remove ../third");
        setup.repo.git("checkout -q main");
        setup.merge("own");
        assert_eq!(setup.told("own", None), ticked());
        setup.repo.root = own;
        assert_eq!(setup.ask("own", None), None);
        setup.repo.root = main;
        setup.repo.git("checkout -q --detach");
        assert_eq!(setup.told("in", None), ticked());
    }

    #[test]
    fn what_came_into_another_branch_alone_is_not_merged() {
        let mut setup = Setup::new();
        setup.branch("low");
        setup.branch("into");
        let into = setup.beside("into");
        setup.repo.git_in(&into, "merge -q --no-ff --no-edit low");
        let tip = setup.tip("into");
        assert_eq!(setup.told("into", Some((Merged, &tip))), ticked());
        let stays = never("commits not in main");
        assert_eq!(setup.told("low", None), stays);
    }

    #[test]
    fn text_that_only_lapce_has_stays() {
        let mut setup = Setup::new();
        let folder = setup.merged("in");
        setup.of.app.not_saved =
            vec![setup.beside("in-2/a"), setup.repo.root.clone()];
        setup.of.app.messages = vec![setup.repo.root.clone()];
        assert_eq!(setup.told("in", None), ticked());
        setup.of.app.not_saved.push(folder.join("gone/new.txt"));
        assert_eq!(setup.told("in", None), never("text not saved in 1 file"));
        // One that has no file yet.
        setup.of.app.not_saved.push(folder.clone());
        assert_eq!(setup.told("in", None), never("text not saved in 2 files"));
        setup.of.app.not_saved.clear();
        setup.of.app.messages.push(folder);
        assert_eq!(setup.told("in", None), never("commit message begun"));
    }

    /// Those by which git does not see that a file is another one, in each place that has them.
    #[cfg(unix)]
    #[test]
    fn no_setting_hides_a_changed_file() {
        let mut setup = Setup::new();
        let folder = setup.merged("in");
        let file = folder.join("config.toml");
        let old = SystemTime::now() - Duration::from_secs(60 * 60);
        let write = |text: &str| {
            fs::write(&file, text).unwrap();
            let open = fs::File::options().write(true).open(&file).unwrap();
            open.set_modified(old).unwrap();
        };
        let hook = setup.beside("hook");
        setup.repo.git("config extensions.worktreeConfig true");
        // It says that nothing has changed.
        fs::write(&hook, "#!/bin/sh\nprintf 'x\\0'\n").unwrap();
        let made = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        fs::set_permissions(&hook, made).unwrap();
        let hook = hook.display().to_string();
        let all = [
            ("core.checkStat", "minimal", "ctx\n"),
            ("core.trustctime", "false", "ctx\n"),
            ("core.fsmonitor", &hook, "longer\n"),
        ];
        for (name, value, text) in all {
            for place in ["--worktree", "--local"] {
                write("cfg\n");
                setup
                    .repo
                    .git_in(&folder, "update-index -q --really-refresh");
                assert_eq!(setup.told("in", None), ticked(), "{name}");
                let set = format!("config {place} {name} {value}");
                setup.repo.git_in(&folder, &set);
                // git asks the hook once first.
                setup.repo.git_in(&folder, "status");
                // Most builds of git see whole seconds alone.
                std::thread::sleep(Duration::from_millis(1_100));
                write(text);
                let seen = setup.repo.git_in(&folder, "status --porcelain");
                assert_eq!(seen, "", "{name} hides it from git");
                let changed = never("1 file not committed");
                assert_eq!(setup.told("in", None), changed, "{name} {place}");
                let unset = format!("config {place} --unset {name}");
                setup.repo.git_in(&folder, &unset);
            }
        }
        write("cfg\n");
        fs::write(folder.join("new"), "").unwrap();
        for place in ["--worktree", "--local"] {
            let set = format!("config {place} status.showUntrackedFiles no");
            setup.repo.git_in(&folder, &set);
            assert_eq!(setup.told("in", None), never("1 file not committed"));
        }
    }

    /// By a setting that is right on the disk that the clone was copied from.
    #[test]
    fn a_new_file_by_a_known_name_in_another_case_stays() {
        let mut setup = Setup::new();
        let folder = setup.merged("in");
        setup.repo.git("config core.ignorecase true");
        if folder.join(".GIT").exists() {
            // There the rule for "target" is one for this folder too.
            fs::create_dir(folder.join("Target")).unwrap();
            tag(&folder.join("Target"));
            assert_eq!(setup.told("in", None), ticked());
            return;
        }
        fs::write(folder.join("Config.toml"), "mine\n").unwrap();
        let seen = setup.repo.git_in(&folder, "status --porcelain");
        assert_eq!(seen, "", "it is hidden from git");
        assert_eq!(setup.told("in", None), never("1 file not committed"));
    }

    /// Where the disk does not tell cases or accents apart, git goes to a branch by any of its names
    /// and notes the one that was typed.
    #[test]
    fn a_branch_in_hand_by_another_writing_of_its_name_stays() {
        let mut setup = Setup::new();
        let folder = setup.merged("in");
        setup.merged("free");
        let root = setup.repo.root.clone();
        let own = Repository::open(&folder).unwrap().path().to_path_buf();
        for own in [&own, &root.join(".git")] {
            let head = fs::read(own.join("HEAD")).unwrap();
            fs::write(own.join("HEAD"), "ref: refs/heads/IN\n").unwrap();
            assert_eq!(setup.ask("in", None), None, "{own:?}");
            assert!(setup.ask("free", None).is_some());
            // A name that is in no list, and has the commit.
            setup.repo.git("update-ref refs/other/in in");
            fs::write(own.join("HEAD"), "ref: refs/other/in\n").unwrap();
            assert_eq!(setup.ask("in", None), None, "{own:?}");
            assert!(setup.ask("free", None).is_some());
            setup.repo.git("update-ref -d refs/other/in");
            fs::write(own.join("HEAD"), head).unwrap();
            assert_eq!(setup.told("in", None), ticked());

            for (file, name) in [
                ("rebase-merge/head-name", "refs/heads/IN"),
                ("rebase-apply/head-name", "refs/heads/IN"),
                ("BISECT_START", "IN"),
            ] {
                let file = own.join(file);
                let begun = file.parent().unwrap().to_path_buf();
                fs::create_dir_all(&begun).unwrap();
                fs::write(&file, format!("{name}\n")).unwrap();
                assert_eq!(setup.ask("in", None), None, "{file:?}");
                fs::remove_file(&file).unwrap();
                if begun != *own {
                    fs::remove_dir(&begun).unwrap();
                }
                assert_eq!(setup.told("in", None), ticked());
            }
        }
    }

    #[test]
    fn what_a_filter_hides_from_git_is_told() {
        let mut setup = Setup::new();
        let folder = setup.merged("in");
        fs::create_dir(folder.join("a")).unwrap();
        for name in ["a b.note", "a/b.note", "c.other", "same.note"] {
            fs::write(folder.join(name), "text\n").unwrap();
        }
        let attributes =
            "*.note filter=strip\n*.other filter=lfs\n*.txt filter=none\n";
        fs::write(folder.join(".gitattributes"), attributes).unwrap();
        for filter in ["strip", "lfs"] {
            let clean = setup
                .beside("clean")
                .display()
                .to_string()
                .replace('\\', "/");
            let set = format!("config filter.{filter}.clean {clean}");
            setup.repo.git(&set);
        }
        // Not run to find it out.
        let ran = setup.beside("ran");
        let with = |ran: Option<&Path>| {
            let ran = ran.map(|ran| ran.display().to_string().replace('\\', "/"));
            let ran = ran
                .map(|ran| format!("echo > '{ran}'\n"))
                .unwrap_or_default();
            format!("#!/bin/sh\n{ran}sed '/^output/d'\n")
        };
        let clean = setup.beside("clean");
        fs::write(&clean, with(None)).unwrap();
        #[cfg(unix)]
        {
            let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
            fs::set_permissions(&clean, mode).unwrap();
        }
        setup.repo.git_in(&folder, "add -A");
        setup.repo.git_in(&folder, "commit -q -m notes");
        setup.merge("in");
        assert_eq!(setup.told("in", None), ticked());

        for name in ["a b.note", "a/b.note", "c.other", "same.note"] {
            if name != "same.note" {
                fs::write(folder.join(name), "text\noutput 1\n").unwrap();
            }
            // git reads one again, through its filter, that is as young as the index.
            let file = fs::File::options().write(true).open(folder.join(name));
            let old = SystemTime::now() - Duration::from_secs(60 * 60);
            file.unwrap().set_modified(old).unwrap();
        }
        // git looks at the length alone until they are added.
        let changed = never("3 files not committed").1.remove(0);
        assert_eq!(setup.told("in", None).1[0], changed);
        setup.repo.git_in(&folder, "add -A");
        assert_eq!(setup.repo.git_in(&folder, "status --porcelain"), "");
        fs::write(&clean, with(Some(&ran))).unwrap();
        let hides = not_at_first("a filter hides changes");
        assert_eq!(setup.told("in", None), hides);
        assert!(!ran.exists());
        let nested = Path::new("a").join("b.note").display().to_string();
        let found = setup.ask("in", None).unwrap().reasons;
        let strip = Reason::Filtered {
            filter: "strip".to_string(),
            names: vec!["a b.note".to_string(), nested],
        };
        assert_eq!(found, [strip]);
    }

    /// As git-crypt does, whose files are never the ones of the commit.
    #[cfg(unix)]
    #[test]
    fn a_filter_that_writes_a_file_so_hides_nothing() {
        let mut setup = Setup::new();
        let folder = setup.merged("in");
        let script = |setup: &Setup, name: &str, does: &str| {
            let file = setup.beside(name);
            fs::write(&file, format!("#!/bin/sh\n{does}\n")).unwrap();
            let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
            fs::set_permissions(&file, mode).unwrap();
            file.display().to_string()
        };
        let clean = "sed '/^output/d' | tr a-z b-za";
        let clean = script(&setup, "clean", clean);
        // Longer than what it reads.
        let smudge = script(&setup, "smudge", "tr b-za a-z; echo 'output of it'");
        // The name has a dot.
        setup.repo.git(&format!("config filter.a.b.clean {clean}"));
        setup
            .repo
            .git(&format!("config filter.a.b.smudge {smudge}"));
        let attributes = "*.note filter=a.b\n*.txt filter\n*.toml -filter\n";
        fs::write(folder.join(".gitattributes"), attributes).unwrap();
        let names = ["1.note", "2 of it.note", "3.note", "4.note"];
        let write = |text: &str| {
            for name in names {
                fs::write(folder.join(name), text).unwrap();
            }
        };
        write("text\nabc\n");
        setup.repo.git_in(&folder, "add -A");
        setup.repo.git_in(&folder, "commit -q -m notes");
        setup.merge("in");
        for name in names {
            fs::remove_file(folder.join(name)).unwrap();
        }
        setup.repo.git_in(&folder, "checkout -q .");
        let text = fs::read_to_string(folder.join(names[0])).unwrap();
        assert_eq!(text, "text\nabc\noutput of it\n");
        assert_eq!(setup.told("in", None), ticked());
        // The ends of the lines too.
        setup.repo.git("config core.autocrlf true");
        for name in names {
            fs::remove_file(folder.join(name)).unwrap();
        }
        setup.repo.git_in(&folder, "checkout -q .");
        let text = fs::read_to_string(folder.join(names[0])).unwrap();
        assert!(text.contains("\r\n"), "{text:?}");
        assert_eq!(setup.told("in", None), ticked());
        setup.repo.git("config --unset core.autocrlf");
        for name in names {
            fs::remove_file(folder.join(name)).unwrap();
        }
        setup.repo.git_in(&folder, "checkout -q .");

        for name in ["1.note", "3.note"] {
            fs::write(folder.join(name), "text\nabc\noutput 1\n").unwrap();
        }
        fs::write(folder.join("3.note"), "text\nabc\n").unwrap();
        setup.repo.git_in(&folder, "add -A");
        let hides = |names: &[&str]| Reason::Filtered {
            filter: "a.b".to_string(),
            names: names.iter().map(|name| name.to_string()).collect(),
        };
        let found = setup.ask("in", None).unwrap().reasons;
        assert!(found.contains(&hides(&["1.note", "3.note"])), "{found:?}");
        // Which cannot be told if it fails.
        setup.repo.git("config filter.a.b.smudge false");
        setup.repo.git("config filter.a.b.required true");
        let found = setup.ask("in", None).unwrap().reasons;
        assert!(found.contains(&hides(&names)), "{found:?}");
    }

    #[test]
    fn a_repository_of_its_own_in_it_stays() {
        let mut setup = Setup::new();
        let folder = setup.merged("in");
        fs::create_dir(folder.join("target")).unwrap();
        tag(&folder.join("target"));
        setup.repo.git("clone -q . ../in/target/clone");
        let place = Path::new("target").join("clone");
        let words = place.display().to_string();
        let (tick, told) = setup.told("in", None);
        let stays = never("has a repository in it");
        assert_eq!((tick, told), stays);
        let walked = walk(&folder, setup.now, &mut || true).unwrap();
        assert_eq!(walked.reasons, [Reason::HasClone(words)]);
    }

    #[test]
    fn a_branch_that_a_bisect_or_a_rebase_goes_back_to_stays() {
        let mut setup = Setup::new();
        let folder = setup.merged("in");
        setup.commit_in(&folder, "more");
        setup.merge("in");
        setup.repo.git("worktree remove ../in");
        let other = setup.beside("other");
        setup.repo.git("worktree add -q --detach ../other in");
        assert_eq!(setup.told("in", None), ticked(), "at its commit alone");
        setup.repo.git("worktree remove ../other");
        let begins = ["bisect start", "rebase -q -i --exec false HEAD~1"];
        for (does, what) in begins.into_iter().zip(["bisect", "rebase"]) {
            let elsewhere = never(&format!("a {what} stands on it"));
            // The clone's own folder, and a worktree that has gone on to another commit.
            for folder in [setup.repo.root.clone(), other.clone()] {
                if folder == other {
                    setup.repo.git("worktree add -q ../other in");
                } else {
                    setup.repo.git("checkout -q in");
                }
                let begin = format!("-c sequence.editor=true {does}");
                setup.repo.run(&folder, &begin);
                setup.repo.git_in(&folder, "checkout -q --detach in");
                let told = setup.told("in", None);
                match folder == other {
                    true => assert_eq!(told, never(&format!("unfinished {what}"))),
                    false => assert_eq!(told, elsewhere),
                }
                // It can be checked out in another one meanwhile.
                setup.repo.git("worktree add -q -f ../third in");
                assert_eq!(setup.told("in", None), elsewhere);
                setup.repo.git("worktree remove ../third");
                if folder == other {
                    setup.repo.git("worktree remove --force ../other");
                } else {
                    let end = does.split(' ').next().unwrap();
                    let end = match end {
                        "bisect" => "bisect reset",
                        _ => "rebase --quit",
                    };
                    setup.repo.git(end);
                    setup.repo.git("checkout -q main");
                }
                assert_eq!(setup.told("in", None), ticked());
            }
        }
    }

    /// It could not be ended without the branch.
    #[test]
    fn a_branch_that_a_rebase_of_another_moves_stays() {
        let mut setup = Setup::new();
        setup.branch("low");
        setup.repo.git("worktree remove ../low");
        setup.repo.git("worktree add -q -b high ../high low");
        let high = setup.beside("high");
        setup.commit_in(&high, "high");
        setup.repo.write("later.txt", "");
        setup.repo.git("add -A");
        setup.repo.commit();
        let tip = setup.tip("low");
        let on_it = not_at_first("high stands on it");
        assert_eq!(setup.told("low", Some((Merged, &tip))), on_it);
        let begin = "-c sequence.editor=true rebase -q -i --update-refs \
                     --exec false main";
        assert!(!setup.repo.run(&high, begin).0);
        let (tick, told) = setup.told("low", Some((Merged, &tip)));
        let words = "a rebase stands on it";
        assert_eq!((tick, &told[0][..]), (Tick::Never, words), "{told:?}");
        assert_eq!(setup.ask("low", None).unwrap().worktree, None);
        // By another writing of its name.
        let own = Repository::open(&high).unwrap().path().join("rebase-merge");
        let names = fs::read_to_string(own.join("update-refs")).unwrap();
        let names = names.replace("refs/heads/low", "refs/heads/LOW");
        fs::write(own.join("update-refs"), names).unwrap();
        assert_eq!(setup.ask("low", None), None);
    }

    /// Whatever deletes it by its name can delete the other one.
    #[test]
    fn a_second_name_for_a_branch_is_never_there() {
        let mut setup = Setup::new();
        setup.merged("in");
        setup.repo.git("worktree remove ../in");
        setup
            .repo
            .git("symbolic-ref refs/heads/alias refs/heads/in");
        let tip = setup.tip("in");
        for pull_request in [None, Some((Merged, &tip[..]))] {
            assert_eq!(setup.ask("alias", pull_request), None);
            let told = setup.told("in", pull_request);
            assert_eq!(told, never("alias is another name for it"));
        }
    }

    #[test]
    fn a_worktree_on_no_branch_is_never_there() {
        let mut setup = Setup::new();
        setup.merged("in");
        let folder = setup.beside("in");
        setup.repo.git_in(&folder, "checkout -q --detach");
        setup.of.work = vec![DoneWork {
            id: WorkId::Worktree(folder),
            pull_request: None,
        }];
        let ask = |setup: &Setup| {
            let of = &setup.of;
            look(&setup.repo.root, of, Bases::default(), &setup.machine).unwrap()
        };
        assert_eq!(ask(&setup), []);
        // The branch can go without it.
        assert_eq!(setup.ask("in", None).unwrap().worktree, None);
    }

    #[test]
    fn files_that_no_commit_has_stay() {
        let mut setup = Setup::new();
        let folder = setup.merged("in");
        fs::create_dir(folder.join("new")).unwrap();
        for name in ["a", "b"] {
            fs::write(folder.join("new").join(name), "x\n").unwrap();
        }
        assert_eq!(setup.told("in", None), never("2 files not committed"));
        fs::write(folder.join("config.toml"), "mine\n").unwrap();
        assert_eq!(setup.told("in", None), never("3 files not committed"));
        // Whatever a person has set.
        setup.repo.git("config status.showUntrackedFiles no");
        setup.repo.git("config status.short true");
        assert_eq!(setup.told("in", None), never("3 files not committed"));
        fs::remove_dir_all(folder.join("new")).unwrap();
        setup.repo.git_in(&folder, "add config.toml");
        assert_eq!(setup.told("in", None), never("1 file not committed"));
        setup.repo.git_in(&folder, "stash -q");
        assert_eq!(setup.told("in", None), ticked(), "a stash stays");
        setup.repo.git("config status.showStash true");
        setup.repo.git("config status.branch true");
        assert_eq!(setup.told("in", None), ticked());
    }

    #[test]
    fn what_git_was_told_to_skip_stays() {
        let mut setup = Setup::new();
        let folder = setup.merged("in");
        for skips in ["skip-worktree", "assume-unchanged"] {
            let set = format!("update-index --{skips} config.toml");
            setup.repo.git_in(&folder, &set);
            fs::write(folder.join("config.toml"), "mine\n").unwrap();
            let words = "git skips config.toml";
            assert_eq!(setup.told("in", None), never(words), "{skips}");
            let set = format!("update-index --no-{skips} config.toml");
            setup.repo.git_in(&folder, &set);
            setup.repo.git_in(&folder, "checkout -q config.toml");
            assert_eq!(setup.told("in", None), ticked(), "{skips}");
        }
        // What a sparse checkout leaves out is not there.
        setup
            .repo
            .git_in(&folder, "sparse-checkout set --no-cone /in.txt");
        assert!(!folder.join("config.toml").exists());
        assert_eq!(setup.told("in", None), ticked());
    }

    #[test]
    fn what_has_stopped_halfway_stays() {
        let mut setup = Setup::new();
        let write = |folder: &Path, text: &str| {
            fs::write(folder.join("config.toml"), text).unwrap();
        };
        let root = setup.repo.root.clone();
        write(&root, "main's\n");
        setup.repo.git("commit -q -a -m its");
        let all = [
            ("rebase main", "rebase"),
            ("rebase --apply main", "rebase"),
            ("merge main", "merge"),
            ("cherry-pick main", "cherry-pick"),
            ("revert HEAD~1", "revert"),
            ("bisect start", "bisect"),
        ];
        for (n, (does, what)) in all.into_iter().enumerate() {
            let name = format!("s{n}");
            let folder = setup.beside(&name);
            setup
                .repo
                .git(&format!("worktree add -q -b {name} ../{name} HEAD~1"));
            for text in ["one\n", "two\n"] {
                write(&folder, text);
                setup.repo.git_in(&folder, "commit -q -a -m own");
            }
            let tip = setup.tip(&name);
            assert_eq!(setup.told(&name, Some((Merged, &tip))), ticked());
            let (is_done, words) = setup.repo.run(&folder, does);
            assert_eq!(is_done, does == "bisect start", "{does}: {words}");
            let words = format!("unfinished {what}");
            let (tick, told) = setup.told(&name, Some((Merged, &tip)));
            assert!(told.contains(&words), "{does}: {told:?}");
            assert_eq!(tick, Tick::Never);
            let times = told.iter().filter(|of| **of == words).count();
            assert_eq!(times, 1, "{told:?}");
        }

        // With a clean status, which git would remove.
        let folder = setup.merged("clean");
        for name in ["r2", "r3"] {
            setup.commit_in(&folder, name);
        }
        let tip = setup.tip("clean");
        let edit = "-c sequence.editor=true rebase -q -i --exec false HEAD~2";
        assert!(!setup.repo.run(&folder, edit).0);
        assert_eq!(setup.repo.git_in(&folder, "status --porcelain"), "");
        assert_eq!(
            setup.told("clean", Some((Merged, &tip))),
            never("unfinished rebase")
        );

        // Of two that are picked the first is done, so that git has the rest alone.
        for does in ["cherry-pick", "revert"] {
            let folder = setup.merged(&format!("two-{does}"));
            let words = format!("{does} s0 s1");
            assert!(!setup.repo.run(&folder, &words).0);
            let branch = format!("two-{does}");
            write(&folder, "both\n");
            setup.repo.git_in(&folder, "commit -q -a -m both");
            assert_eq!(setup.repo.git_in(&folder, "status --porcelain"), "");
            let tip = setup.tip(&branch);
            let told = setup.told(&branch, Some((Merged, &tip)));
            assert_eq!(told, never(&format!("unfinished {does}")));
        }

        let patch = root.with_file_name("patch");
        let text = setup.repo.git("format-patch --stdout -1 s0");
        fs::write(&patch, text).unwrap();
        let folder = setup.merged("am");
        let apply = format!("am {}", patch.display());
        assert!(!setup.repo.run(&folder, &apply).0);
        assert_eq!(setup.told("am", None), never("unfinished am"));
    }

    #[test]
    fn a_submodule_or_a_worktree_in_it_stays() {
        let mut setup = Setup::new();
        let had_one = setup.merged("had-one");
        let folder = setup.merged("outer");
        fs::create_dir(folder.join("target")).unwrap();
        tag(&folder.join("target"));
        setup
            .repo
            .git("worktree add -q -b inner ../outer/target/inner");
        let (tick, words) = setup.told("outer", None);
        assert_eq!((tick, &words[0][..]), (Tick::Never, "has a worktree in it"));
        setup.repo.git("worktree remove ../outer/target/inner");
        assert_eq!(setup.told("outer", None), ticked());

        let head = setup.tip("main");
        let add = format!("update-index --add --cacheinfo 160000,{head},sub");
        setup.repo.git_in(&folder, &add);
        fs::create_dir(folder.join("sub")).unwrap();
        setup.repo.git_in(&folder, "commit -q -m sub");
        setup.merge("outer");
        assert_eq!(setup.told("outer", None), never("has a submodule"));

        // One that is no more, whose commits git would delete with its own files of the worktree.
        let own = Repository::open(&had_one).unwrap().path().join("modules");
        fs::create_dir(own).unwrap();
        assert_eq!(setup.told("had-one", None), never("has a submodule"));
    }

    pub(super) fn tag(folder: &Path) {
        let text = "Signature: 8a477f597d28d172789f06886806bc55\n# made by x\n";
        fs::write(folder.join("CACHEDIR.TAG"), text).unwrap();
    }

    #[test]
    fn what_git_leaves_out_is_named_but_for_build_folders() {
        let mut setup = Setup::new();
        let folder = setup.merged("in");
        for name in ["target/debug", "node_modules/a", "a/target"] {
            fs::create_dir_all(folder.join(name)).unwrap();
        }
        for name in ["target", "a/target"] {
            fs::write(folder.join(name).join("x"), "").unwrap();
            tag(&folder.join(name));
        }
        fs::write(folder.join("node_modules/a/b"), "").unwrap();
        assert_eq!(setup.told("in", None), ticked());

        fs::write(folder.join(".env"), "KEY=1\n").unwrap();
        let words = ".env is not in git";
        assert_eq!(setup.told("in", None), not_at_first(words));
        setup.of.app.has_trash = false;
        let words = "no trash here for .env";
        assert_eq!(setup.told("in", None), never(words));
        setup.of.app.has_trash = true;
        fs::remove_file(folder.join(".env")).unwrap();

        // A tag that is none, and a folder without one, as a whole.
        let none = "Signature: 8a477f597d28d172789f06886806bc56\n";
        fs::write(folder.join("target/CACHEDIR.TAG"), none).unwrap();
        fs::create_dir(folder.join("a/kept")).unwrap();
        for name in ["a", "b"] {
            fs::write(folder.join("a/kept").join(name), "").unwrap();
        }
        let kept = Path::new("a").join("kept");
        let words = format!("{} and 1 more not in git", kept.display());
        let answer = setup.ask("in", None).unwrap();
        let [Reason::LeftOut(names)] = &answer.reasons[..] else {
            panic!("{answer:?}");
        };
        let mut names = names.clone();
        names.sort();
        assert_eq!(Reason::LeftOut(names).words(), words);
    }

    #[test]
    fn what_finder_writes_into_each_folder_does_not_count() {
        let mut setup = Setup::new();
        let folder = setup.merged("in");
        fs::create_dir(folder.join("a")).unwrap();
        let finders = b"\0\0\0\x01Bud1\0\0\x10\0";
        let today = setup.now;
        let write = |name: &str, text: &[u8]| {
            let mut file = fs::File::create(folder.join(name)).unwrap();
            std::io::Write::write_all(&mut file, text).unwrap();
            file.set_modified(today).unwrap();
        };
        let both = [".DS_Store", "a/.DS_Store"];
        let exclude = setup.repo.root.join(".git/info/exclude");
        for (rules, told) in [
            ("", never("2 files not committed")),
            (
                ".DS_Store\n",
                not_at_first(".DS_Store and 1 more not in git"),
            ),
        ] {
            fs::write(&exclude, rules).unwrap();
            for name in both {
                write(name, finders);
            }
            assert_eq!(setup.told("in", None), ticked());
            // Another's of that name.
            for text in [&b""[..], b"\0\0\0\x01Bud", b"\0\0\0\x01Bud2"] {
                for name in both {
                    write(name, text);
                }
                let mut told = told.clone();
                let at = usize::from(told.0 == Tick::Never);
                told.1.insert(at, "changed in the last day".to_string());
                assert_eq!(setup.told("in", None), told);
            }
        }
        fs::remove_dir_all(folder.join("a")).unwrap();
        fs::write(&exclude, "").unwrap();
        // One that git has is as any other.
        setup.repo.git_in(&folder, "add -A");
        setup.repo.git_in(&folder, "commit -q -m its");
        setup.merge("in");
        write(".DS_Store", finders);
        assert_eq!(setup.told("in", None), never("1 file not committed"));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_by_the_name_of_a_build_folder_is_none() {
        let mut setup = Setup::new();
        let folder = setup.merged("in");
        let out = setup.beside("out");
        fs::create_dir(&out).unwrap();
        tag(&out);
        std::os::unix::fs::symlink(&out, folder.join("node_modules")).unwrap();
        std::os::unix::fs::symlink(&out, folder.join("target")).unwrap();
        let words = "node_modules and 1 more not in git";
        assert_eq!(setup.told("in", None), not_at_first(words));
    }

    #[test]
    fn what_changed_in_the_last_day_is_not_ticked_at_first() {
        let mut setup = Setup::new();
        let folder = setup.merged("in");
        fs::create_dir(folder.join("target")).unwrap();
        tag(&folder.join("target"));
        let hours = |hours: u64| Duration::from_secs(hours * 60 * 60);
        let new = not_at_first("changed in the last day");
        let written = SystemTime::now();
        setup.now = written + hours(23);
        assert_eq!(setup.told("in", None), new);
        setup.now = written + hours(25);
        assert_eq!(setup.told("in", None), ticked());
        // What a build has written alone.
        let set = |name: &str, time: SystemTime| {
            let file = fs::File::options().write(true).open(folder.join(name));
            file.unwrap().set_modified(time).unwrap();
        };
        set("target/CACHEDIR.TAG", written + hours(20));
        assert_eq!(setup.told("in", None), ticked());
        // As a file in it was deleted, which is told as not committed if git knew it.
        #[cfg(unix)]
        {
            let own = fs::File::open(&folder).unwrap();
            own.set_modified(written + hours(20)).unwrap();
            assert_eq!(setup.told("in", None), ticked());
        }
        set("config.toml", written + hours(20));
        assert_eq!(setup.told("in", None), new);
        set("config.toml", written + hours(99));
        assert_eq!(setup.told("in", None), new, "by a clock that goes ahead");
    }

    #[test]
    fn a_branch_that_another_stands_on_is_not_ticked_at_first() {
        let mut setup = Setup::new();
        setup.branch("low");
        let tip = setup.tip("low");
        setup.repo.git("worktree add -q -b high ../high low");
        let high = setup.beside("high");
        setup.commit_in(&high, "high");
        let on_it = not_at_first("high stands on it");
        assert_eq!(setup.told("low", Some((Merged, &tip))), on_it);
        // By the base that a person chose.
        let chosen = ReviewBase::Named("refs/heads/main".to_string());
        setup.of.bases = vec![(id("high"), chosen)];
        assert_eq!(setup.told("low", Some((Merged, &tip))), ticked());
    }

    #[test]
    fn what_a_program_runs_in_stays() {
        let mut setup = Setup::new();
        let folder = real(&setup.merged("in"));
        let target = folder.join("target");
        fs::create_dir(&target).unwrap();
        tag(&target);
        // Windows does not tell of any.
        #[cfg(unix)]
        {
            setup.machine.programs.run(&target, "cargo");
            let runs = never("cargo runs in it");
            assert_eq!(setup.told("in", None), runs);
            setup.machine.programs.are_hidden = true;
            assert_eq!(setup.told("in", None), runs);
            setup.machine.programs = Programs::default();
        }
        setup.machine.programs.are_hidden = true;
        let words = "can't see what runs in it";
        assert_eq!(setup.told("in", None), not_at_first(words));
        // Without a worktree none can.
        setup.repo.git("worktree remove ../in");
        assert_eq!(setup.told("in", None), ticked());
    }

    #[test]
    fn a_folder_that_is_away_or_has_another_disk_stays() {
        let mut setup = Setup::new();
        let folder = setup.merged("in");
        let place = real(&folder);
        setup.machine.disks = vec![place.parent().unwrap().into(), place.clone()];
        assert_eq!(setup.told("in", None), ticked());
        setup.machine.disks.push(place.join("target/x"));
        let words = never("has a mounted disk in it");
        assert_eq!(setup.told("in", None), words);
        setup.machine.disks.clear();
        fs::rename(&folder, setup.beside("away")).unwrap();
        assert_eq!(setup.told("in", None), never("its folder is gone"));
        // git has none there.
        fs::create_dir(&folder).unwrap();
        assert_eq!(setup.told("in", None), never("its folder is gone"));
    }

    #[test]
    fn many_are_answered_in_their_order_and_one_that_fails_alone() {
        let mut setup = Setup::new();
        let names: Vec<_> = (0..9).map(|n| format!("b{n}")).collect();
        for name in &names {
            setup.merged(name);
        }
        let own = Repository::open(setup.beside("b4")).unwrap();
        fs::write(own.path().join("index"), "none").unwrap();
        let done = |name: &String| DoneWork {
            id: id(name),
            pull_request: None,
        };
        setup.of.work = names.iter().rev().map(done).collect();
        let of = &setup.of;
        let found =
            look(&setup.repo.root, of, Bases::default(), &setup.machine).unwrap();
        let ids: Vec<_> = found.iter().map(|can_go| can_go.id.clone()).collect();
        assert_eq!(ids, names.iter().rev().map(|of| id(of)).collect::<Vec<_>>());
        for can_go in found {
            let fails = can_go.id == id("b4");
            let words = can_go.against(None).into_iter().map(Reason::words).next();
            let words = words.unwrap_or_default();
            assert_eq!(words == "git can't read it", fails);
            assert_eq!(can_go.tick(None), fails.then_some(Tick::Never));
        }
    }

    #[test]
    fn a_name_is_only_a_name() {
        let mut setup = Setup::new();
        let folder = setup.merged("in");
        #[cfg(unix)]
        let names = ["-f", "a b", "a\nb", "! .env"];
        #[cfg(not(unix))]
        let names = ["-f", "a b", "a;b", "! .env"];
        for name in names {
            fs::write(folder.join(name), "").unwrap();
        }
        assert_eq!(setup.told("in", None), never("4 files not committed"));
        for name in names {
            fs::remove_file(folder.join(name)).unwrap();
        }
        let git = |folder: &Path, args: &[&str]| {
            use lapce_core::process::Start as _;
            let mut command = crate::dispatch::git_without_upkeep();
            command.args(args).current_dir(folder);
            assert!(command.start_for_output().unwrap().status.success());
        };
        let odd = setup.beside("a worktree ;b");
        let odd = odd.to_str().unwrap();
        git(&setup.repo.root, &["worktree", "move", "../in", odd]);
        fs::write(Path::new(odd).join(".env"), "").unwrap();
        let words = ".env is not in git";
        assert_eq!(setup.told("in", None), not_at_first(words));
    }
}
