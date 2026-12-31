//! The branch of a pull request, fetched by git for one who wants to open it.

use std::{
    collections::HashSet,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

use anyhow::{Result, anyhow};
use git2::{BranchType, ConfigLevel, Oid, Reference, Repository};
use lapce_rpc::{
    github::{GithubError, GithubRepository, PullRequest},
    source_control::NotMade,
};

use super::{
    gh::Gh,
    remotes::{SshHosts, repositories},
};
use crate::{
    dispatch::git_message,
    new_worktree::{Known, holds, run_git},
    review::{all_default_branches, name_of_default, seconds_since_1970},
};

fn full(name: &str) -> String {
    format!("refs/heads/{name}")
}

/// Whether git can have a branch of that name. One that begins with "-" would be an option of its
/// commands.
fn can_be(name: &str) -> bool {
    // git has "@" for HEAD.
    !name.starts_with('-') && name != "@" && Reference::is_valid_name(&full(name))
}

/// Those that the branch of `pr` can have here, and the one for where none of them can be: a branch
/// by the name of the author is in the way of all of theirs.
fn names_for(pr: &PullRequest) -> (Vec<String>, String) {
    let author = pr.author.as_ref().or(pr.head_owner.as_ref());
    let with_author = author.map(|author| format!("{author}/{}", pr.head));
    let names = [Some(pr.head.clone()), with_author].into_iter().flatten();
    let names = names.filter(|name| can_be(name)).collect();
    (names, format!("pull-{}", pr.number))
}

/// The full name of the branch that `pr` would have here: that of its head, or if that is taken with
/// its author before it, or that with a number after it.
pub(crate) fn branch_for(repo: &Repository, pr: &PullRequest) -> Result<String> {
    // A disk can hold two names that differ in capitals alone for one.
    let mut taken: HashSet<String> =
        ["head", "main", "master"].map(str::to_string).into();
    for (name, ..) in all_default_branches(repo)? {
        taken.insert(name_of_default(&name).to_lowercase());
    }
    for branch in repo.branches(Some(BranchType::Local))? {
        let name = String::from_utf8_lossy(branch?.0.name_bytes()?).to_lowercase();
        taken.insert(name);
    }
    let is_free = |name: &str| {
        let name = name.to_lowercase();
        // "a" and "a/b" are a file and a folder.
        let is_over = |of: &str, name: &str| {
            let rest = name.strip_prefix(of);
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        taken
            .iter()
            .all(|taken| !is_over(taken, &name) && !is_over(&name, taken))
    };
    let (names, last) = names_for(pr);
    let with_number = |name: String| (2..1_000).map(move |n| format!("{name}-{n}"));
    let mut all = names
        .iter()
        .cloned()
        .chain(names.last().cloned().into_iter().flat_map(with_number))
        .chain([last.clone()])
        .chain(with_number(last));
    let free = all.find(|name| is_free(name));
    free.map(|name| full(&name))
        .ok_or_else(|| anyhow!("There is no name left for {}.", pr.head))
}

/// Where the commits of a pull request come from, which its branch follows then.
struct Source {
    repository: GithubRepository,
    /// A remote, or an address.
    from: String,
    /// The name of the ref there.
    name: String,
}

impl Source {
    /// The branch itself if its repository is a remote here, as one can push there.
    fn of(
        repo: &Repository,
        to: &GithubRepository,
        pr: &PullRequest,
    ) -> Result<Self> {
        let found = repositories(repo, &mut SshHosts::default())?;
        let remote_of = |repository: &GithubRepository| {
            let mut all = found.iter();
            let found = all.find(|found| found.repository == *repository)?;
            found.remotes.first().cloned()
        };
        let own = pr.head_repository.as_ref().and_then(|own| {
            let (owner, name) = own.split_once('/')?;
            let own = GithubRepository {
                host: to.host.clone(),
                owner: owner.to_string(),
                name: name.to_string(),
            };
            Some((remote_of(&own)?, own))
        });
        let head = full(&pr.head);
        Ok(match own.filter(|_| Reference::is_valid_name(&head)) {
            Some((from, repository)) => Self {
                repository,
                from,
                name: head,
            },
            None => Self {
                repository: to.clone(),
                from: remote_of(to).unwrap_or_else(|| address(to)),
                name: format!("refs/pull/{}/head", pr.number),
            },
        })
    }
}

/// The worktree of a branch that has the name and follows what that of `pr` would.
pub(crate) fn worktree_of(
    repo: &Repository,
    to: &GithubRepository,
    pr: &PullRequest,
) -> Result<Option<PathBuf>> {
    let source = Source::of(repo, to, pr)?;
    let config = repo.config()?.snapshot()?;
    let worktrees = Known::all(repo.commondir());
    let (names, last) = names_for(pr);
    // One that was begun from the branch of `pr` can follow the same.
    let is_its_name = |name: &str| {
        let is = |name: &str| name == last || names.iter().any(|of| of == name);
        let is_number = |n: &str| n.bytes().all(|of| of.is_ascii_digit());
        let without = name.rsplit_once('-').filter(|(_, n)| is_number(n));
        is(name) || without.is_some_and(|(name, _)| is(name))
    };
    for branch in repo.branches(Some(BranchType::Local))? {
        let (branch, _) = branch?;
        let Ok(Some(name)) = branch.name() else {
            continue;
        };
        let is = |key: &str, value: &str| {
            let key = format!("branch.{name}.{key}");
            config.get_str(&key).is_ok_and(|of| of == value)
        };
        if !is_its_name(name)
            || !is("merge", &source.name)
            || !is("remote", &source.from)
        {
            continue;
        }
        let its = |of: &&Known| holds(&of.own, &full(name)) && of.folder.is_dir();
        if let Some(found) = worktrees.iter().find(its) {
            return Ok(Some(found.folder.clone()));
        }
    }
    Ok(None)
}

fn address(of: &GithubRepository) -> String {
    let GithubRepository { host, owner, name } = of;
    format!("https://{host}/{owner}/{name}.git")
}

/// A branch that was made of what git fetched.
pub(crate) struct Fetched<'a> {
    repo: &'a Repository,
    branch: String,
    commit: Oid,
}

impl Fetched<'_> {
    /// Unless somebody has gone on with it.
    pub(crate) fn take_back(self) {
        let taken = || {
            let branch = self.repo.find_reference(&self.branch)?;
            if branch.target() == Some(self.commit) {
                git2::Branch::wrap(branch).delete()?;
            }
            Ok::<_, git2::Error>(())
        };
        if let Err(err) = taken() {
            tracing::error!("{}: {err:?}", self.branch);
        }
    }
}

/// How long git may tell nothing. A slow line has it tell how far it is.
const STALLS_AFTER: Duration = Duration::from_secs(120);
const STALLED: &str = "GitHub has not answered for two minutes.";

/// Where fetches put what they get. One that was killed leaves its ref there.
const FETCHED: &str = "refs/lapce/fetch/";

/// By its name, which begins with the time.
fn remove_old_ones(repo: &Repository, now: i64) -> Result<()> {
    const DAY: i64 = 24 * 60 * 60;
    for old in repo.references_glob(&format!("{FETCHED}*"))? {
        let mut old = old?;
        let begun = old.name().ok().and_then(|name| {
            let name = name.strip_prefix(FETCHED)?;
            name.split('-').next()?.parse::<i64>().ok()
        });
        if begun.is_some_and(|begun| begun < now - DAY) {
            old.delete()?;
        }
    }
    Ok(())
}

/// Makes `branch` of the last commit of `pr`, which is one of `to`.
pub(crate) fn fetch<'a>(
    git: &dyn Fn() -> Command,
    repo: &'a Repository,
    to: &GithubRepository,
    pr: &PullRequest,
    branch: &str,
) -> Result<Fetched<'a>, NotMade> {
    fetch_by(&Gh::default(), STALLS_AFTER, git, repo, to, pr, branch)
}

fn fetch_by<'a>(
    gh: &Gh,
    stalls_after: Duration,
    git: &dyn Fn() -> Command,
    repo: &'a Repository,
    to: &GithubRepository,
    pr: &PullRequest,
    branch: &str,
) -> Result<Fetched<'a>, NotMade> {
    let not_made = |err| NotMade {
        words: git_message(&err),
        sign_in_at: None,
    };
    let source = Source::of(repo, to, pr).map_err(not_made)?;
    let host = &source.repository.host;
    // Not into the branch: git would move one that somebody has made meanwhile.
    static FETCHES: AtomicUsize = AtomicUsize::new(0);
    let n = FETCHES.fetch_add(1, Ordering::Relaxed);
    let now = seconds_since_1970();
    if let Err(err) = remove_old_ones(repo, now) {
        tracing::error!("{err:?}");
    }
    let place = format!("{FETCHED}{now}-{}-{n}", std::process::id());
    let fetch_from = |mut command: Command, from: &str| {
        command
            .current_dir(repo.path())
            // Without an index git tells no progress of a pack that is small in number.
            .args(["-c", "fetch.unpackLimit=1"])
            // Its upkeep would be quiet too, where a person has it wait for that. An old git has no
            // option for this.
            .args(["-c", "gc.auto=0", "-c", "maintenance.auto=false"])
            .args(["fetch", "--progress", "--no-tags"])
            .args(["--no-recurse-submodules", "--"])
            .args([from, &format!("+{}:{place}", source.name)]);
        let Some((status, words)) = run_git(&mut command, Some(stalls_after))?
        else {
            return Ok(Some(STALLED.to_string()));
        };
        Ok(match status.success() {
            true => None,
            false if words.is_empty() => Some(format!("git ended with {status}.")),
            false => Some(words),
        })
    };
    let mut failed = fetch_from(git(), &source.from).map_err(not_made)?;
    let mut sign_in_at = None;
    if failed.is_some() {
        match gh.login(host) {
            Ok(()) => {
                let mut command = git();
                gh.sign_git_in(host, &mut command);
                let address = address(&source.repository);
                failed = fetch_from(command, &address).map_err(not_made)?;
            }
            Err(GithubError::NotSignedIn) => {
                let has_stalled = failed.as_deref() == Some(STALLED);
                sign_in_at = (!has_stalled).then(|| host.clone());
            }
            Err(err) => tracing::debug!("{err:?}"),
        }
    }
    if let Some(words) = failed {
        return Err(NotMade { words, sign_in_at });
    }
    let made = make_branch(repo, &place, branch, &source, pr);
    let removed = repo.find_reference(&place).and_then(|mut it| it.delete());
    if let Err(err) = removed {
        tracing::error!("{place}: {err:?}");
    }
    made.map_err(not_made)
}

fn make_branch<'a>(
    repo: &'a Repository,
    place: &str,
    branch: &str,
    source: &Source,
    pr: &PullRequest,
) -> Result<Fetched<'a>> {
    let commit = repo.find_reference(place)?.peel_to_commit()?.id();
    let told = format!("fetch: pull request {}", pr.number);
    repo.reference(branch, commit, false, &told)?;
    let fetched = Fetched {
        repo,
        branch: branch.to_string(),
        commit,
    };
    let follow = || {
        let mut config = repo.config()?.open_level(ConfigLevel::Local)?;
        let name = branch.strip_prefix("refs/heads/").unwrap_or(branch);
        config.set_str(&format!("branch.{name}.remote"), &source.from)?;
        config.set_str(&format!("branch.{name}.merge"), &source.name)
    };
    if let Err(err) = follow() {
        fetched.take_back();
        return Err(err.into());
    }
    Ok(fetched)
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        io::{BufRead, BufReader, Read, Write},
        net::{Shutdown, TcpListener, TcpStream},
        path::{Path, PathBuf},
        process::{Command, Stdio},
        thread,
        time::{Duration, Instant},
    };

    use git2::Repository;
    use lapce_core::process::Start;
    use lapce_rpc::github::{
        Checks, GithubRepository, PullRequest, PullRequestState,
    };
    use lapce_rpc::source_control::{NewWorktree, PlaceOfWorktree, WorktreeOf};

    use super::{FETCHED, branch_for, fetch_by, remove_old_ones};
    use crate::{
        dispatch::git_without_upkeep, github::gh::Gh, new_worktree,
        piece_of_work::tests::Repo,
    };

    fn lapce() -> GithubRepository {
        GithubRepository {
            host: "github.com".to_string(),
            owner: "lapce".to_string(),
            name: "lapce".to_string(),
        }
    }

    /// One by mossy from their own clone.
    fn pull_request(number: u64, head: &str) -> PullRequest {
        PullRequest {
            number,
            url: String::new(),
            title: String::new(),
            state: PullRequestState::Open,
            is_draft: false,
            author: Some("mossy".to_string()),
            head: head.to_string(),
            head_commit: String::new(),
            head_repository: Some("mossy/lapce".to_string()),
            head_owner: Some("mossy".to_string()),
            base: "main".to_string(),
            base_commit: String::new(),
            is_from_another: true,
            lines: None,
            updated: 0,
            checks: Checks::default(),
            asks_review: false,
            is_reviewed: false,
        }
    }

    #[test]
    fn a_branch_has_the_name_of_the_head_or_one_that_is_free() {
        let mut repo = Repo::new();
        repo.git("branch taken");
        repo.git("branch Other");
        repo.git("branch over/it");
        repo.git("branch twice");
        repo.git("branch mossy/twice");
        repo.git("branch mossy/twice-2");
        repo.git("remote add origin https://github.com/lapce/lapce");
        repo.git("update-ref refs/remotes/origin/trunk main");
        repo.git("symbolic-ref refs/remotes/origin/HEAD refs/remotes/origin/trunk");
        let opened = Repository::open(&repo.root).unwrap();
        let of = |pr: &PullRequest| {
            let name = branch_for(&opened, pr).unwrap();
            name.strip_prefix("refs/heads/").unwrap().to_string()
        };
        for (head, name) in [
            ("patch-1", "patch-1"),
            ("a/b", "a/b"),
            ("$(x)", "$(x)"),
            ("taken", "mossy/taken"),
            ("other", "mossy/other"),
            ("over", "mossy/over"),
            ("taken/it", "mossy/taken/it"),
            ("twice", "mossy/twice-3"),
            // The default ones, here or not.
            ("main", "mossy/main"),
            ("master", "mossy/master"),
            ("trunk", "mossy/trunk"),
            ("HEAD", "mossy/HEAD"),
            ("-f", "mossy/-f"),
            ("@", "mossy/@"),
            // GitHub has none of these.
            ("a b", "pull-7"),
            ("", "pull-7"),
            ("a..b", "pull-7"),
            ("x:refs/heads/main", "pull-7"),
        ] {
            assert_eq!(of(&pull_request(7, head)), name, "{head:?}");
        }
        let mut nobodys = pull_request(7, "taken");
        nobodys.author = None;
        assert_eq!(of(&nobodys), "mossy/taken", "by whose clone it is");
        nobodys.head_owner = None;
        assert_eq!(of(&nobodys), "taken-2");

        // The author's own is a branch.
        repo.git("branch -D mossy/twice mossy/twice-2");
        repo.git("branch mossy");
        assert_eq!(of(&pull_request(7, "patch-1")), "patch-1");
        for head in ["main", "taken"] {
            assert_eq!(of(&pull_request(7, head)), "pull-7", "{head}");
        }
        repo.git("branch pull-7");
        assert_eq!(of(&pull_request(7, "main")), "pull-7-2");
    }

    const TOKEN: &str = "gho_never_kept";

    /// As git's config and its shell take it on Windows too, where a "\\" is none of a path.
    fn in_git(path: &Path) -> String {
        path.to_str().unwrap().replace('\\', "/")
    }

    /// A clone, and beside it what is at GitHub, by the paths of its addresses, with a pull request
    /// of a branch that only its own ref has.
    struct Setup {
        repo: Repo,
        beside: tempfile::TempDir,
        gh: Gh,
        stalls_after: Duration,
        head: String,
    }

    impl Setup {
        fn new(remotes: &[(&str, &str)]) -> Self {
            let beside = tempfile::tempdir().unwrap();
            let mut repo = Repo::new();
            for name in ["lapce", "me", "mossy"] {
                let folder = beside.path().join(name).join("lapce.git");
                repo.git(&format!("clone -q --bare . {}", in_git(&folder)));
            }
            for (name, url) in remotes {
                repo.git(&format!("remote add {name} {url}"));
            }
            // Windows starts no script, but one of its own that hands it on.
            let gh = match cfg!(windows) {
                true => beside.path().join("gh.cmd"),
                false => beside.path().join("gh"),
            };
            let mut setup = Self {
                repo,
                gh: Gh::of_tests(gh.into(), Duration::from_secs(20)),
                stalls_after: Duration::from_secs(60),
                beside,
                head: String::new(),
            };
            setup.head = setup.push("lapce", "refs/pull/7/head");
            // As a person can have one, for each host and for this one.
            setup.write(
                "config",
                &format!(
                    "[credential]\nhelper = !{0}/theirs\n\
                     [credential \"http://127.0.0.1\"]\nhelper = !{0}/theirs\n",
                    in_git(setup.beside.path())
                ),
            );
            let theirs = "while read -r line; do echo \"$1 $line\"; done \
                >> \"${0%/*}/told\"\n";
            setup.program("theirs", theirs);
            setup.write("gh.cmd", "@sh \"%~dp0gh\" %*\r\n");
            setup.signed_in(false);
            setup
        }

        /// A new commit at GitHub, which the clone does not have.
        fn push(&mut self, whose: &str, name: &str) -> String {
            let folder = self.beside.path().join(whose).join("lapce.git");
            let tree = self.repo.git_in(&folder, "rev-parse main^{tree}");
            let commit = self
                .repo
                .git_in(&folder, &format!("commit-tree -p main -m x {tree}"));
            self.repo
                .git_in(&folder, &format!("update-ref {name} {commit}"));
            self.repo.git_in(&folder, "update-server-info");
            commit
        }

        fn write(&self, name: &str, text: &str) {
            fs::write(self.beside.path().join(name), text).unwrap();
        }

        /// Another test that starts a program meanwhile would have the file open for writing if it
        /// was written here, and then it does not start.
        fn program(&self, name: &str, text: &str) {
            let text = format!("#!/bin/sh\n{text}");
            if cfg!(windows) {
                return self.write(name, &text);
            }
            self.write("text", &text);
            let words = "cat text > \"$0\" && chmod +x \"$0\"";
            let made = Command::new("sh")
                .args(["-c", words, name])
                .current_dir(self.beside.path())
                .start_for_status();
            assert!(made.unwrap().success());
        }

        fn signed_in(&self, is_in: bool) {
            let end = if is_in { 0 } else { 1 };
            self.program(
                "gh",
                &format!(
                    "cd \"${{0%[/\\\\]*}}\"\n\
                     case \"$*\" in\n\
                     'auth token --hostname github.com') exit {end} ;;\n\
                     --version) echo 'gh version 2.88.1 (2026-03-12)' ;;\n\
                     'auth git-credential get') cat > asked\n\
                     echo \"$GH_PROMPT_DISABLED$GH_ENTERPRISE_TOKEN\" > env\n\
                     printf 'username=x\\npassword={TOKEN}\\n' ;;\n\
                     esac"
                ),
            );
        }

        fn read(&self, name: &str) -> String {
            fs::read_to_string(self.beside.path().join(name)).unwrap_or_default()
        }

        /// Without what `github.com` is, which the person's own config says for this one.
        fn git(&self, github: &str) -> impl Fn() -> Command + use<> {
            let config = self.beside.path().join("config");
            let at = format!("url.{github}.insteadOf=https://github.com/");
            move || {
                let mut command = git_without_upkeep();
                command
                    .args(["-c", &at])
                    .env("GIT_CONFIG_NOSYSTEM", "1")
                    .env("GIT_CONFIG_GLOBAL", &config);
                command
            }
        }

        fn at_files(&self) -> impl Fn() -> Command + use<> {
            self.git(&format!("{}/", in_git(self.beside.path())))
        }

        #[track_caller]
        fn fetch(
            &mut self,
            git: &dyn Fn() -> Command,
            pr: &PullRequest,
        ) -> Result<String, (String, Option<String>)> {
            let opened = Repository::open(&self.repo.root).unwrap();
            let branch = branch_for(&opened, pr).unwrap();
            let fetched = fetch_by(
                &self.gh,
                self.stalls_after,
                git,
                &opened,
                &lapce(),
                pr,
                &branch,
            );
            let left = self.repo.git("for-each-ref refs/lapce");
            assert_eq!(left, "", "nothing is left of the fetch");
            let short = branch["refs/heads/".len()..].to_string();
            match fetched {
                Ok(_) => Ok(short),
                Err(err) => {
                    let (there, _) = self.repo.run(&self.repo.root.clone(), &{
                        format!("rev-parse -q --verify {branch}")
                    });
                    assert!(!there, "no branch");
                    Err((err.words, err.sign_in_at))
                }
            }
        }

        fn follows(&mut self, branch: &str) -> [String; 2] {
            ["remote", "merge"]
                .map(|key| self.repo.git(&format!("config branch.{branch}.{key}")))
        }
    }

    const ORIGIN: (&str, &str) = ("origin", "https://github.com/lapce/lapce");

    #[test]
    fn a_branch_follows_its_pull_request_or_its_own_where_one_can_push() {
        let mut setup = Setup::new(&[ORIGIN]);
        let git = setup.at_files();
        let theirs = pull_request(7, "patch-1");
        let tag = format!("update-ref refs/tags/of-7 {}", setup.head);
        let github = setup.beside.path().join("lapce/lapce.git");
        setup.repo.git_in(&github, &tag);
        assert_eq!(setup.fetch(&git, &theirs).as_deref(), Ok("patch-1"));
        assert_eq!(setup.repo.git("rev-parse patch-1"), setup.head);
        assert_eq!(setup.follows("patch-1"), ["origin", "refs/pull/7/head"]);
        assert_eq!(
            setup.repo.git("rev-parse main"),
            setup.repo.git("rev-parse HEAD")
        );

        // It goes on there, and the one that is here does not.
        let first = setup.head.clone();
        setup.head = setup.push("lapce", "refs/pull/7/head");
        assert_eq!(setup.fetch(&git, &theirs).as_deref(), Ok("mossy/patch-1"));
        assert_eq!(setup.repo.git("rev-parse patch-1"), first);
        assert_eq!(setup.repo.git("rev-parse mossy/patch-1"), setup.head);

        // Of the repository itself.
        let own = setup.push("lapce", "refs/heads/own");
        let mut pr = pull_request(8, "own");
        pr.head_repository = Some("lapce/lapce".to_string());
        assert_eq!(setup.fetch(&git, &pr).as_deref(), Ok("own"));
        assert_eq!(setup.repo.git("rev-parse own"), own);
        assert_eq!(setup.follows("own"), ["origin", "refs/heads/own"]);
        assert_eq!(setup.repo.git("rev-parse own@{upstream}"), own);

        // Git would take this for two names.
        let mut odd = pull_request(7, "own:refs/heads/main");
        odd.head_repository = Some("lapce/lapce".to_string());
        assert_eq!(setup.fetch(&git, &odd).as_deref(), Ok("pull-7"));
        assert_eq!(setup.follows("pull-7"), ["origin", "refs/pull/7/head"]);
        assert_eq!(setup.repo.git("tag"), "");

        // Of a clone of one's own, whose pull request is at one that is no remote here.
        let mut setup = Setup::new(&[("mine", "https://github.com/me/lapce")]);
        let git = setup.at_files();
        let own = setup.push("me", "refs/heads/own");
        pr.head_repository = Some("me/lapce".to_string());
        assert_eq!(setup.fetch(&git, &pr).as_deref(), Ok("own"));
        assert_eq!(setup.repo.git("rev-parse own"), own);
        assert_eq!(setup.follows("own"), ["mine", "refs/heads/own"]);
        assert_eq!(setup.fetch(&git, &theirs).as_deref(), Ok("patch-1"));
        let lapce = "https://github.com/lapce/lapce.git";
        assert_eq!(setup.follows("patch-1"), [lapce, "refs/pull/7/head"]);
    }

    #[test]
    fn the_ssh_of_the_person_is_used_and_asks_nobody() {
        let mut setup = Setup::new(&[("origin", "git@github.com:lapce/lapce.git")]);
        let folder = in_git(setup.beside.path());
        setup.program(
            "ssh",
            &format!(
                "echo \"$GIT_TERMINAL_PROMPT $SSH_ASKPASS_REQUIRE $SSH_ASKPASS\" > {folder}/env\n\
                 git-upload-pack {folder}/lapce/lapce.git"
            ),
        );
        let ssh = format!("config core.sshCommand {folder}/ssh");
        setup.repo.git(&ssh);
        let git = setup.git("http://127.0.0.1:1/");
        let pr = pull_request(7, "patch-1");
        let of_a_killed_one = format!("update-ref {FETCHED}1000-7-0 HEAD");
        setup.repo.git(&of_a_killed_one);
        assert_eq!(setup.fetch(&git, &pr).as_deref(), Ok("patch-1"));
        let asks = if cfg!(windows) { "force" } else { "never" };
        let told = format!("0 {asks} lapce-has-nobody-to-ask\n");
        assert_eq!(setup.read("env"), told);
        assert_eq!(setup.follows("patch-1"), ["origin", "refs/pull/7/head"]);
    }

    /// Gives the files under `root` to who has the token, one at a time.
    fn serve(root: PathBuf) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/", listener.local_addr().unwrap());
        let answer = move |mut stream: TcpStream| -> std::io::Result<()> {
            let mut lines = BufReader::new(stream.try_clone()?).lines();
            let first = lines.next().unwrap_or(Ok(String::new()))?;
            let mut is_in = false;
            for line in lines {
                let line = line?;
                if line.is_empty() {
                    break;
                }
                // "x:gho_never_kept"
                is_in |= line == "Authorization: Basic eDpnaG9fbmV2ZXJfa2VwdA==";
            }
            let path = first.split(' ').nth(1).unwrap_or("/");
            let path = path.split('?').next().unwrap_or("/");
            let file = fs::read(root.join(path.trim_start_matches('/')));
            let (status, body) = match file {
                _ if !is_in => ("401 No\r\nWWW-Authenticate: Basic", Vec::new()),
                Ok(body) => ("200 OK", body),
                Err(_) => ("404 None", Vec::new()),
            };
            let length = body.len();
            let end = "Connection: close\r\n\r\n";
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {length}\r\n{end}"
            )?;
            stream.write_all(&body)
        };
        thread::spawn(move || {
            for stream in listener.incoming() {
                let _ = answer(stream.unwrap());
            }
        });
        address
    }

    #[test]
    fn the_login_of_gh_is_the_second_way_and_no_other_helper_is_told_it() {
        let mut setup = Setup::new(&[ORIGIN]);
        let address = serve(setup.beside.path().to_path_buf());
        setup.program("window", "touch \"$(dirname \"$0\")/opened\"\n");
        let window = setup.beside.path().join("window");
        let window = format!("config core.askPass {}", in_git(&window));
        setup.repo.git(&window);
        let git = setup.git(&address);
        let pr = pull_request(7, "patch-1");
        let (words, host) = setup.fetch(&git, &pr).unwrap_err();
        assert!(words.starts_with("fatal: "), "{words}");
        assert!(!setup.beside.path().join("opened").exists(), "no question");
        assert_eq!(host.as_deref(), Some("github.com"));
        assert_eq!(setup.read("asked"), "", "nobody is signed in");
        let told = setup.read("told");
        assert!(
            told.contains("get host=127.0.0.1"),
            "the person's own: {told}"
        );

        setup.signed_in(true);
        let trace = setup.beside.path().join("trace");
        let traced = || {
            let mut command = git();
            command
                .env("GIT_TRACE", &trace)
                .env("GH_ENTERPRISE_TOKEN", "for another host");
            command
        };
        assert_eq!(setup.fetch(&traced, &pr).as_deref(), Ok("patch-1"));
        let trace = setup.read("trace");
        assert!(trace.contains("fetch"), "the first try, by their own git");
        assert!(!trace.contains("auth git-credential"), "{trace}");
        assert_eq!(setup.read("env"), "1\n");
        assert_eq!(setup.repo.git("rev-parse patch-1"), setup.head);
        assert!(setup.read("asked").contains("host=127.0.0.1"));
        let told = setup.read("told");
        assert!(!told.contains(TOKEN), "{told}");
        let has = |folder: &Path| {
            let words = ["-r", "-a", "-l", TOKEN];
            let mut grep = Command::new("grep");
            let found = grep.args(words).arg(folder).start_for_output().unwrap();
            String::from_utf8(found.stdout).unwrap()
        };
        assert_eq!(has(&setup.repo.root), "");

        // There is no such pull request, which is told as git says it.
        let none = pull_request(9, "none");
        let (words, host) = setup.fetch(&git, &none).unwrap_err();
        assert!(words.contains("refs/pull/9/head"), "{words}");
        assert_eq!(host, None, "somebody is signed in");
    }

    #[test]
    fn a_fetch_that_hangs_is_ended_with_all_that_it_started() {
        let mut setup = Setup::new(&[("origin", "git@github.com:lapce/lapce.git")]);
        let folder = in_git(setup.beside.path());
        // The shell of git for Windows has numbers of its own for what it starts.
        let (group, second) = match cfg!(windows) {
            true => (
                format!("cat /proc/$$/winpid > {folder}/group"),
                format!("cat /proc/$!/winpid >> {folder}/group"),
            ),
            false => (format!("ps -o pgid= -p $$ > {folder}/group"), String::new()),
        };
        setup.program(
            "ssh",
            &format!(
                "trap 'echo > {folder}/told' TERM\n{group}\nsleep 300 &\n\
                 {second}\nsleep 300"
            ),
        );
        setup
            .repo
            .git(&format!("config core.sshCommand {folder}/ssh"));
        setup.repo.git("config ssh.variant simple");
        // Long enough for a loaded machine to start the ssh.
        // A shell starts slowly on Windows.
        let limit = if cfg!(windows) { 10 } else { 4 };
        setup.stalls_after = Duration::from_secs(limit);
        let git = setup.git("http://127.0.0.1:1/");
        let begun = Instant::now();
        let pr = pull_request(7, "patch-1");
        let (words, host) = setup.fetch(&git, &pr).unwrap_err();
        assert_eq!(host, None, "a login is not what is missing");
        assert_eq!(words, "GitHub has not answered for two minutes.");
        assert!(begun.elapsed() < Duration::from_secs(30));
        let group = setup.read("group");
        let mut left = left_of(group.trim());
        // Windows gives no word on when one that was ended is gone.
        let ended = Instant::now();
        while !left.is_empty() && ended.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(100));
            left = left_of(group.trim());
        }
        assert!(left.is_empty(), "{left:?}");
        if cfg!(unix) {
            assert_eq!(setup.read("told"), "\n", "it can take its files away");
        }
    }

    /// Which processes of the group run still.
    #[cfg(unix)]
    fn left_of(group: &str) -> Vec<String> {
        assert!(!group.is_empty());
        let left = Command::new("ps")
            .args(["-A", "-o", "pgid=,stat=,command="])
            .start_for_output()
            .unwrap();
        let left = String::from_utf8_lossy(&left.stdout).into_owned();
        let runs = |line: &&str| {
            let mut words = line.split_whitespace();
            words.next() == Some(group)
                && words.next().is_some_and(|state| !state.starts_with('Z'))
        };
        left.lines().filter(runs).map(str::to_string).collect()
    }

    /// Which of these processes run still, each with what started it.
    #[cfg(windows)]
    fn left_of(processes: &str) -> Vec<String> {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
            System::Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW,
                Process32NextW, TH32CS_SNAPPROCESS,
            },
        };

        let mut all = Vec::new();
        // SAFETY: the handle is checked, and closed once; `entry` says its size.
        unsafe {
            let shot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            assert_ne!(shot, INVALID_HANDLE_VALUE);
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(shot, &mut entry) != 0;
            while more {
                let name = entry.szExeFile.split(|letter| *letter == 0).next();
                let name = String::from_utf16_lossy(name.unwrap());
                all.push((entry.th32ProcessID, entry.th32ParentProcessID, name));
                more = Process32NextW(shot, &mut entry) != 0;
            }
            CloseHandle(shot);
        }
        let own = std::process::id();
        assert!(all.iter().any(|(id, ..)| *id == own), "of all: {all:?}");
        let ids = processes.lines().map(|id| id.trim().parse().unwrap());
        let ids: Vec<u32> = ids.collect();
        assert_eq!(ids.len(), 2, "{processes}");
        let told = |(id, parent, name): &(u32, u32, String)| {
            let above = all.iter().find(|(id, ..)| id == parent);
            let above = above.map_or("gone", |(.., name)| name);
            format!("{name} {id}, started by {parent}, which is {above}")
        };
        let left = all.iter().filter(|(id, ..)| ids.contains(id));
        left.map(told).collect()
    }

    /// Gives the repositories under `root` as `git daemon` does, 250 KB in a second.
    fn serve_slowly(root: PathBuf) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("git://{}/", listener.local_addr().unwrap());
        thread::spawn(move || {
            let (mut to, _) = listener.accept().unwrap();
            let mut from = to.try_clone().unwrap();
            // "003agit-upload-pack /lapce/lapce.git\0host=127.0.0.1:1234\0"
            let mut length = [0; 4];
            from.read_exact(&mut length).unwrap();
            let length = std::str::from_utf8(&length).unwrap();
            let mut asked = vec![0; usize::from_str_radix(length, 16).unwrap() - 4];
            from.read_exact(&mut asked).unwrap();
            let asked = String::from_utf8(asked).unwrap();
            let path = asked.split(['/', '\0']).skip(1).take(2);
            let mut git = git_without_upkeep()
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", root.join("config"))
                .arg("upload-pack")
                .arg(root.join(path.collect::<PathBuf>()))
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .start()
                .unwrap();
            let mut answers = git.stdin.take().unwrap();
            // Not `io::copy`, which gives nothing on Linux before the connection ends.
            thread::spawn(move || {
                let mut some = [0; 4096];
                while let Ok(length @ 1..) = from.read(&mut some) {
                    if answers.write_all(&some[..length]).is_err() {
                        break;
                    }
                }
            });
            let mut text = git.stdout.take().unwrap();
            let (begun, mut given) = (Instant::now(), 0);
            let mut some = vec![0; 65536];
            while let Ok(length @ 1..) = text.read(&mut some) {
                given += length as u64;
                let then = Duration::from_micros(given * 4);
                thread::sleep(then.saturating_sub(begun.elapsed()));
                if to.write_all(&some[..length]).is_err() {
                    break;
                }
            }
            let _ = to.shutdown(Shutdown::Both);
            let _ = git.wait();
        });
        address
    }

    /// One that a slow line has, which tells how far it is.
    #[test]
    fn a_fetch_that_goes_on_is_waited_for() {
        let mut setup = Setup::new(&[ORIGIN]);
        // Few objects, which git unpacks without a word if it is let.
        let mut random = 1_u64;
        let big = std::iter::repeat_with(|| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random.to_le_bytes()
        });
        let big: Vec<u8> = big.take(300_000).flatten().collect();
        let tree = setup.beside.path().join("tree");
        fs::create_dir(&tree).unwrap();
        fs::write(tree.join("big"), big).unwrap();
        let github = setup.beside.path().join("lapce/lapce.git");
        let mut git_there = |words: &str| setup.repo.git_in(&github, words);
        git_there(&format!("--work-tree={} add big", in_git(&tree)));
        let tree = git_there("write-tree");
        let commit = git_there(&format!("commit-tree -p main -m x {tree}"));
        git_there(&format!("update-ref refs/pull/7/head {commit}"));
        setup.stalls_after = Duration::from_secs(4);
        let git = setup.git(&serve_slowly(setup.beside.path().to_path_buf()));
        let pr = pull_request(7, "patch-1");
        let begun = Instant::now();
        assert_eq!(setup.fetch(&git, &pr).as_deref(), Ok("patch-1"));
        assert!(begun.elapsed() > setup.stalls_after * 2);
    }

    #[test]
    fn a_fetch_begins_no_upkeep() {
        let mut setup = Setup::new(&[ORIGIN]);
        setup.repo.git("gc -q");
        let words = "echo > \"$(dirname \"$0\")/begun\"";
        let hooks = setup.beside.path().join("hooks");
        fs::create_dir(&hooks).unwrap();
        setup.program("hooks/pre-auto-gc", words);
        let hooks = format!("core.hooksPath={}", in_git(&hooks));
        let git = setup.at_files();
        // As a person has it, who waits for it.
        let set = ["gc.auto=1", "gc.autoPackLimit=1", "gc.autoDetach=false"];
        let set = [&set[..], &["maintenance.auto=true", &hooks]].concat();
        let git = || {
            let mut command = git();
            for set in &set {
                command.args(["-c", *set]);
            }
            command
        };
        let pr = pull_request(7, "patch-1");
        assert_eq!(setup.fetch(&git, &pr).as_deref(), Ok("patch-1"));
        assert_eq!(setup.read("hooks/begun"), "");
        // It would have.
        let mut upkeep = git();
        let upkeep = upkeep.args(["gc", "--auto", "-q"]);
        let upkeep = upkeep.current_dir(&setup.repo.root).start_for_output();
        assert!(upkeep.unwrap().status.success());
        assert_eq!(setup.read("hooks/begun"), "\n");
    }

    #[test]
    fn what_a_killed_fetch_has_left_goes_after_a_day() {
        let setup = Setup::new(&[ORIGIN]);
        let opened = Repository::open(&setup.repo.root).unwrap();
        let head = opened.head().unwrap().target().unwrap();
        for name in ["1000-7-0", "90000-7-0", "1000/a"] {
            let name = format!("{FETCHED}{name}");
            opened.reference(&name, head, true, "").unwrap();
        }
        remove_old_ones(&opened, 90_000).unwrap();
        let left = opened.references_glob("refs/lapce/*").unwrap();
        let left: Vec<_> = left
            .map(|of| of.unwrap().name().unwrap().to_string())
            .collect();
        let stay = ["1000/a", "90000-7-0"].map(|name| format!("{FETCHED}{name}"));
        assert_eq!(left, stay);
    }

    #[test]
    fn no_branch_stays_that_cannot_follow_its_pull_request() {
        let mut setup = Setup::new(&[ORIGIN]);
        let git = setup.at_files();
        let pr = pull_request(7, "patch-1");
        // Another git writes the config.
        let lock = setup.repo.root.join(".git/config.lock");
        fs::write(&lock, "").unwrap();
        let (words, host) = setup.fetch(&git, &pr).unwrap_err();
        assert!(words.contains("config"), "{words}");
        assert_eq!(host, None);
        let is_there = "for-each-ref refs/heads/patch-1";
        assert_eq!(setup.repo.git(is_there), "");
        fs::remove_file(lock).unwrap();
        assert_eq!(setup.fetch(&git, &pr).as_deref(), Ok("patch-1"));
    }

    #[test]
    fn no_branch_stays_where_git_makes_no_worktree() {
        let mut setup = Setup::new(&[("origin", "git@github.com:lapce/lapce.git")]);
        let github = setup.beside.path().join("lapce/lapce.git");
        let ssh = format!("git-upload-pack '{}' #", in_git(&github));
        for (name, value) in [("ssh.variant", "simple"), ("core.sshCommand", &ssh)] {
            let opened = Repository::open(&setup.repo.root).unwrap();
            opened.config().unwrap().set_str(name, value).unwrap();
        }
        let taken = setup.beside.path().join("taken");
        fs::create_dir(&taken).unwrap();
        fs::write(taken.join("a"), "").unwrap();
        let of =
            WorktreeOf::PullRequest(lapce(), Box::new(pull_request(7, "patch-1")));
        let mut new = NewWorktree {
            branch: "refs/heads/patch-1".to_string(),
            folder: taken,
            shown: String::new(),
            within: setup.beside.path().to_path_buf(),
        };
        let root = setup.repo.root.clone();
        let words = new_worktree::make(&root, &of, &new).unwrap_err().words;
        assert!(words.contains("already exists"), "{words}");
        assert_eq!(setup.repo.git("branch --list patch-1"), "");
        new.folder = setup.beside.path().join("free");
        let place = || new_worktree::place(&root, &of, "").unwrap();
        assert!(matches!(place(), PlaceOfWorktree::New(_)));
        assert!(new_worktree::make(&root, &of, &new).is_ok());
        // The list can be of before that.
        let PlaceOfWorktree::There(folder) = place() else {
            panic!("a second one");
        };
        assert_eq!(
            folder.canonicalize().unwrap(),
            new.folder.canonicalize().unwrap()
        );
        assert_eq!(setup.repo.git("rev-parse patch-1"), setup.head);

        // Another branch of that repository, and one of another by the same name.
        for (key, other) in [("merge", "refs/pull/8/head"), ("remote", "mossy")] {
            let key = format!("branch.patch-1.{key}");
            let before = setup.repo.git(&format!("config {key}"));
            setup.repo.git(&format!("config {key} {other}"));
            assert!(matches!(place(), PlaceOfWorktree::New(_)), "{key}");
            setup.repo.git(&format!("config {key} {}", before.trim()));
        }
        // One that was begun from it.
        setup.repo.git("branch -m patch-1 child");
        assert!(matches!(place(), PlaceOfWorktree::New(_)));
        for own in ["mossy/patch-1", "mossy/patch-1-2", "pull-7", "patch-1"] {
            let before = setup.repo.git_in(&new.folder, "branch --show-current");
            setup.repo.git(&format!("branch -m {before} {own}"));
            assert!(matches!(place(), PlaceOfWorktree::There(_)), "{own}");
        }
        setup.repo.git_in(&new.folder, "switch -q --detach");
        assert!(matches!(place(), PlaceOfWorktree::New(_)), "elsewhere");
        setup.repo.git_in(&new.folder, "switch -q patch-1");
        assert!(matches!(place(), PlaceOfWorktree::There(_)));
        fs::remove_dir_all(&new.folder).unwrap();
        assert!(matches!(place(), PlaceOfWorktree::New(_)), "gone");
    }

    #[test]
    fn what_was_made_goes_again_unless_somebody_has_gone_on() {
        let setup = Setup::new(&[ORIGIN]);
        let git = setup.at_files();
        let pr = pull_request(7, "patch-1");
        let opened = Repository::open(&setup.repo.root).unwrap();
        let fetch = || {
            let name = "refs/heads/patch-1";
            fetch_by(
                &setup.gh,
                setup.stalls_after,
                &git,
                &opened,
                &lapce(),
                &pr,
                name,
            )
        };
        fetch().ok().unwrap().take_back();
        assert!(opened.find_reference("refs/heads/patch-1").is_err());
        let config = fs::read_to_string(opened.path().join("config")).unwrap();
        assert!(!config.contains("refs/pull"), "{config}");
        let fetched = fetch().ok().unwrap();
        // One that is there by now is not moved.
        assert!(fetch().is_err());
        opened
            .reference(
                "refs/heads/patch-1",
                opened.head().unwrap().target().unwrap(),
                true,
                "",
            )
            .unwrap();
        fetched.take_back();
        assert!(opened.find_reference("refs/heads/patch-1").is_ok());
    }
}
