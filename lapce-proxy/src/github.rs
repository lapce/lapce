//! The pull requests of a repository at GitHub, asked for by its own program.

use std::{collections::HashMap, path::Path, thread};

use anyhow::Result;
use crossbeam_channel::{Receiver, Sender, unbounded};
use lapce_core::directory::Directory;
use lapce_rpc::{
    core::{CoreNotification, CoreRpcHandler},
    github::{
        FromGithub, GithubError, GithubRepository, OfBranch, OpenPullRequests,
    },
};
use parking_lot::Mutex;

pub(crate) use self::fetch::{branch_for, fetch, worktree_of};
use self::{
    checks::ask_for_last_checks,
    gh::{GITHUB, Gh},
    kept::Kept,
    matched::matched,
    remotes::{Found, SshHosts, branches, repositories},
};
use crate::dispatch::WorkspaceRepository;

pub(crate) use self::bases::{Base, Bases, LastBases};

mod bases;
mod checks;
mod fetch;
mod gh;
mod kept;
mod matched;
mod question;
mod remotes;

enum News {
    /// The app has a window tab of the folder, and wants what is known already.
    Opened,
    /// The app wants what is new at GitHub.
    Asked,
    /// Something in the repository is another.
    Git,
}

/// Asks GitHub each time that the app wants it, on a thread of its own that ends with this.
#[derive(Default)]
pub struct AsksGithub {
    thread: Mutex<Option<Sender<News>>>,
    bases: LastBases,
}

impl AsksGithub {
    pub(crate) fn bases(&self) -> &LastBases {
        &self.bases
    }

    /// Tells what is kept of GitHub's last answer, without asking for another.
    pub fn opened(
        &self,
        workspace: &Path,
        core_rpc: &CoreRpcHandler,
        on_bases: impl Fn() + Send + 'static,
    ) {
        self.send(News::Opened, workspace, core_rpc, on_bases);
    }

    pub fn ask(
        &self,
        workspace: &Path,
        core_rpc: &CoreRpcHandler,
        on_bases: impl Fn() + Send + 'static,
    ) {
        self.send(News::Asked, workspace, core_rpc, on_bases);
    }

    /// The first one's `on_bases` is called each time that the branches stand on others.
    fn send(
        &self,
        news_of: News,
        workspace: &Path,
        core_rpc: &CoreRpcHandler,
        on_bases: impl Fn() + Send + 'static,
    ) {
        let mut thread = self.thread.lock();
        let sender = thread.get_or_insert_with(|| {
            let (sender, news) = unbounded();
            let workspace = workspace.to_path_buf();
            let told = Told {
                repositories: Vec::new(),
                branches: Vec::new(),
                bases: self.bases.clone(),
                on_bases: Box::new(on_bases),
                core_rpc: core_rpc.clone(),
            };
            thread::spawn(move || run(&workspace, news, told));
            sender
        });
        if let Err(err) = sender.send(news_of) {
            tracing::error!("{err:?}");
        }
    }

    /// Something in the workspace's repository is another, as a branch that has new commits.
    pub fn has_news(&self) {
        if let Some(sender) = &*self.thread.lock()
            && let Err(err) = sender.send(News::Git)
        {
            tracing::error!("{err:?}");
        }
    }
}

/// What the app has.
struct Told {
    repositories: Vec<FromGithub>,
    branches: Vec<OfBranch>,
    bases: LastBases,
    on_bases: Box<dyn Fn() + Send>,
    core_rpc: CoreRpcHandler,
}

impl Told {
    fn tell(&mut self, repositories: Vec<FromGithub>, branches: Vec<OfBranch>) {
        if self.bases.set(&repositories, &branches) {
            (self.on_bases)();
        }
        if self.repositories == repositories && self.branches == branches {
            return;
        }
        self.repositories = repositories;
        self.branches = branches;
        self.core_rpc.notification(CoreNotification::FromGithub {
            repositories: self.repositories.clone(),
            branches: self.branches.clone(),
            program: Gh::default().program(),
        });
    }
}

fn run(workspace: &Path, news: Receiver<News>, mut told: Told) {
    let Some(folder) = Directory::cache_directory() else {
        return;
    };
    let kept = Kept::new(folder.join("github"));
    while let Ok(first) = news.recv() {
        // Those that came while it was asking want one answer.
        let all: Vec<_> = [first].into_iter().chain(news.try_iter()).collect();
        let has = |of: fn(&News) -> bool| all.iter().any(of);
        let is_asked = has(|news| matches!(news, News::Asked));
        let is_opened = has(|news| matches!(news, News::Opened));
        let done = match is_asked {
            true => {
                let before = told.repositories.clone();
                let mut tell = |all: &[FromGithub], branches: Vec<OfBranch>| {
                    told.tell(all.to_vec(), branches);
                };
                let ssh = SshHosts::default();
                ask(&Gh::default(), &kept, workspace, ssh, before, &mut tell)
            }
            false if is_opened => tell_kept(&kept, workspace, &mut told),
            false => matched_again(workspace, &mut told),
        };
        if let Err(err) = done {
            tracing::error!("{err:?}");
        }
    }
}

fn tell_kept(kept: &Kept, workspace: &Path, told: &mut Told) -> Result<()> {
    let (repositories, branches) = bases::told_before(kept, workspace)?;
    if !repositories.is_empty() {
        told.tell(repositories, branches);
    }
    Ok(())
}

/// Without asking GitHub.
fn matched_again(workspace: &Path, told: &mut Told) -> Result<()> {
    if told.repositories.is_empty() {
        return Ok(());
    }
    let files = WorkspaceRepository::open(workspace)?;
    let branches = branches(&files.repo, &[], &mut SshHosts::default())?;
    let matched = matched(&files.repo, &branches, &told.repositories);
    told.tell(told.repositories.clone(), matched);
    Ok(())
}

/// Some of all that are open, those after `after`.
pub fn open_ones(
    repository: &GithubRepository,
    after: Option<&str>,
) -> Result<OpenPullRequests, GithubError> {
    open_ones_by(&Gh::default(), repository, after)
}

fn open_ones_by(
    gh: &Gh,
    repository: &GithubRepository,
    after: Option<&str>,
) -> Result<OpenPullRequests, GithubError> {
    let host = &repository.host;
    gh.login(host)?;
    let answer = gh.ask(host, &question::open_ones(repository, after))?;
    let mut some = question::parse_open_ones(host, answer)?;
    ask_for_last_checks(gh, repository, some.pull_requests.iter_mut());
    Ok(some)
}

/// Tells what is kept if nothing was told `before`, and then what is new.
fn ask(
    gh: &Gh,
    kept: &Kept,
    workspace: &Path,
    mut ssh: SshHosts,
    before: Vec<FromGithub>,
    tell: &mut dyn FnMut(&[FromGithub], Vec<OfBranch>),
) -> Result<()> {
    let Ok(files) = WorkspaceRepository::open(workspace) else {
        tell(&[], Vec::new());
        return Ok(());
    };
    let repo = &files.repo;
    let mut logins = HashMap::new();
    let mut found = repositories(repo, &mut ssh)?;
    // Another host is one of GitHub's only if somebody is signed in there.
    found.retain(|found| {
        let host = &found.repository.host;
        let login = logins.entry(host.clone()).or_insert_with(|| gh.login(host));
        host == GITHUB || login.is_ok()
    });
    if found.is_empty() {
        tell(&[], Vec::new());
        return Ok(());
    }
    let branches = branches(repo, &found, &mut ssh)?;
    if let Err(err) = kept.put_hosts(ssh.known()) {
        tracing::error!("{err:#}");
    }
    let mut tell = |all: &[FromGithub]| tell(all, matched(repo, &branches, all));
    let mut all = before;
    if all.is_empty() {
        all = with_parents(&found, &|found| kept.told(found, &branches));
        tell(&all);
    }
    let mut new: Vec<FromGithub> = Vec::new();
    let mut n = 0;
    while n < found.len() {
        let of = &found[n];
        let from = match &logins[&of.repository.host] {
            Err(err) => kept.told_with(of, &branches, err.clone()),
            Ok(()) => kept.ask(gh, of, &branches),
        };
        if let Some(parent) = &from.parent
            && !of.remotes.is_empty()
            && found.iter().all(|found| found.repository != *parent)
        {
            found.push(Found {
                repository: parent.clone(),
                remotes: Vec::new(),
            });
        }
        new.push(from);
        n += 1;
        // What was known of the others stays till they are asked.
        let is_new =
            |of: &FromGithub| new.iter().any(|new| new.repository == of.repository);
        all.retain(|of| !is_new(of));
        tell(&[&new[..], &all[..]].concat());
    }
    tell(&new);
    Ok(())
}

/// What `known` tells of each, and of the ones that they are forks of.
fn with_parents(
    found: &[Found],
    known: &dyn Fn(&Found) -> Option<FromGithub>,
) -> Vec<FromGithub> {
    let mut all: Vec<_> = found.iter().filter_map(known).collect();
    let parents: Vec<_> = all.iter().filter_map(|of| of.parent.clone()).collect();
    for repository in parents {
        let is_there = found.iter().any(|of| of.repository == repository)
            || all.iter().any(|of| of.repository == repository);
        let parent = Found {
            repository,
            remotes: Vec::new(),
        };
        if !is_there && let Some(parent) = known(&parent) {
            all.push(parent);
        }
    }
    all
}

#[cfg(all(test, unix))]
mod tests {
    use std::{
        collections::HashMap,
        fs,
        io::Write,
        os::unix::fs::PermissionsExt,
        path::{Path, PathBuf},
        process::{Command, Stdio},
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        thread,
        time::Duration,
    };

    use lapce_core::process::Start;
    use lapce_rpc::{
        core::CoreRpcHandler,
        github::{Checks, FromGithub, GithubError, OfBranch, PullRequestState},
    };
    use serde_json::{Value, json};
    use tempfile::TempDir;

    use super::{
        Base, Bases, LastBases, Told, ask, bases, gh::Gh, kept::Kept, open_ones_by,
        remotes::SshHosts, repositories,
    };
    use crate::piece_of_work::tests::Repo;

    const TOKEN: &str = "gho_never_seen";

    /// Plays `answer-<n>` for the n-th question, or `answer` where there is none.
    const PROGRAM: &str = r#"#!/bin/sh
cd "$(dirname "$0")" || exit 9
echo "$*" >> calls
case "$1 $2" in
"auth token")
    [ -c /dev/fd/1 ] && echo null >> outputs || echo kept >> outputs
    echo gho_never_seen
    echo gho_never_seen >&2
    exit "$(cat "login-$4" 2>/dev/null || echo 1)"
    ;;
"--version ")
    cat version
    exit 0
    ;;
esac
question=$(cat)
kind=asked
case "$question" in *LastChecks*) kind=checks ;; esac
n=1
while ! mkdir "$kind-$n" 2>/dev/null; do n=$((n + 1)); done
printf '%s' "$question" > "$kind-$n/question"
if [ $kind = checks ]; then
    cat checks
    exit
fi
[ -e slow ] && sleep 0.5
[ -e hangs ] && exec sleep 100
[ -e floods ] && . ./floods
answer="answer-$n"
[ -e "$answer" ] || answer=answer
cat "$answer"
[ -e "$answer.errors" ] && cat "$answer.errors" >&2
exit "$(cat "$answer.end" 2>/dev/null || echo 0)"
"#;

    /// A `gh` that is signed in at github.com, and a clone.
    struct Setup {
        folder: TempDir,
        repo: Repo,
        young: Duration,
    }

    impl Setup {
        fn new(remotes: &[(&str, &str)]) -> Self {
            let folder = tempfile::tempdir().unwrap();
            let program = folder.path().join("gh");
            // Another test that starts a program meanwhile would have the file open for writing if
            // it was written here, and then it does not start.
            let mut writes = Command::new("sh")
                .args(["-c", "cat > \"$0\" && chmod +x \"$0\""])
                .arg(&program)
                .stdin(Stdio::piped())
                .start()
                .unwrap();
            let mut input = writes.stdin.take().unwrap();
            input.write_all(PROGRAM.as_bytes()).unwrap();
            drop(input);
            assert!(writes.wait().unwrap().success());
            let mut repo = Repo::new();
            for (name, url) in remotes {
                repo.git(&format!("remote add {name} {url}"));
            }
            let setup = Self {
                folder,
                repo,
                young: Duration::ZERO,
            };
            setup.put("version", "gh version 2.88.1 (2026-03-12)");
            setup.put("login-github.com", "0");
            setup
        }

        fn of_lapce() -> Self {
            let setup = Self::new(&[("origin", "https://github.com/lapce/lapce")]);
            setup.answers(1, include_str!("github/recorded/about.json"));
            setup.put("answer", &whole(r#"{"data":{"repository":{}}}"#));
            setup
        }

        /// As by a push without `-u`.
        fn pushed(&mut self, name: &str) {
            let to = format!("refs/remotes/origin/{name}");
            self.repo.git(&format!("update-ref {to} refs/heads/{name}"));
        }

        fn put(&self, name: &str, text: &str) {
            fs::write(self.folder.path().join(name), text).unwrap();
        }

        fn answers(&self, n: usize, body: &str) {
            self.put(&format!("answer-{n}"), &whole(body));
        }

        fn read(&self, name: &str) -> String {
            let text = fs::read_to_string(self.folder.path().join(name));
            text.unwrap_or_default()
        }

        fn questions(&self) -> Vec<Value> {
            self.questions_of("asked")
        }

        fn questions_of(&self, kind: &str) -> Vec<Value> {
            let read = |n: usize| self.read(&format!("{kind}-{n}/question"));
            let all = (1..).map(read).take_while(|text| !text.is_empty());
            all.map(|text| serde_json::from_str(&text).unwrap())
                .collect()
        }

        fn kept(&self) -> Kept {
            Kept::new(self.folder.path().join("kept/github")).young(self.young)
        }

        fn gh(&self) -> Gh {
            let program = self.folder.path().join("gh").into_os_string();
            Gh::of_tests(program, Duration::from_secs(20))
        }

        /// All that is told.
        fn ask_with(&self, gh: &Gh) -> Vec<Vec<FromGithub>> {
            let mut told = Vec::new();
            let mut tell = |all: &[FromGithub], _| told.push(all.to_vec());
            let ssh = SshHosts::default();
            let (kept, root) = (self.kept(), &self.repo.root);
            ask(gh, &kept, root, ssh, Vec::new(), &mut tell).unwrap();
            told
        }

        fn ask(&self) -> Vec<FromGithub> {
            self.ask_with(&self.gh()).pop().unwrap()
        }

        fn ask_one(&self) -> FromGithub {
            let mut all = self.ask();
            assert_eq!(all.len(), 1, "{all:?}");
            all.remove(0)
        }
    }

    fn whole(body: &str) -> String {
        format!("HTTP/2.0 200 OK\nContent-Type: application/json\r\n\r\n{body}")
    }

    /// The recorded answer to the first question, with other parts of it.
    fn about(parts: &[(&str, Value)]) -> String {
        let answer = include_str!("github/recorded/about.json");
        let mut answer: Value = serde_json::from_str(answer).unwrap();
        for (path, value) in parts {
            *answer.pointer_mut(path).unwrap() = value.clone();
        }
        answer.to_string()
    }

    fn numbers(of: &FromGithub) -> Vec<u64> {
        let mut numbers: Vec<_> =
            of.pull_requests.iter().map(|of| of.number).collect();
        numbers.sort_unstable();
        numbers
    }

    fn files_below(folder: &Path) -> Vec<std::path::PathBuf> {
        let mut files = Vec::new();
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            match path.is_dir() {
                true => files.extend(files_below(&path)),
                false => files.push(path),
            }
        }
        files
    }

    #[test]
    fn what_a_branch_stands_on_is_told_and_kept() {
        let mut setup = Setup::of_lapce();
        setup.answers(2, include_str!("github/recorded/heads.json"));
        setup.repo.git("checkout -q -b make-a-worktree main");
        setup.repo.commit();
        setup.pushed("make-a-worktree");
        // A second account, by a name of the user's own for the host.
        let config = setup.folder.path().join("ssh-config");
        fs::write(&config, "Host work\n  HostName github.com\n").unwrap();
        setup
            .repo
            .git("remote set-url origin git@work:lapce/lapce.git");
        // Its last commit is not here, so the time tells that it is its.
        setup
            .repo
            .git("config branch.make-a-worktree.remote origin");
        let merge = "config branch.make-a-worktree.merge refs/pull/4301/head";
        setup.repo.git(merge);
        let kept = || bases::kept(&setup.kept(), &setup.repo.root).unwrap();
        assert!(kept().is_empty(), "GitHub was never asked");

        let core_rpc = CoreRpcHandler::new();
        let last = LastBases::default();
        let on_bases = Arc::new(AtomicUsize::new(0));
        let of_told = on_bases.clone();
        let mut told = Told {
            repositories: Vec::new(),
            branches: Vec::new(),
            bases: last.clone(),
            on_bases: Box::new(move || {
                of_told.fetch_add(1, Ordering::SeqCst);
            }),
            core_rpc,
        };
        let mut all = Vec::new();
        let mut tell = |of: &[FromGithub], branches: Vec<OfBranch>| {
            all = of.to_vec();
            told.tell(of.to_vec(), branches);
        };
        let mut ssh = SshHosts::default();
        ssh.config = Some(config);
        let root = &setup.repo.root;
        ask(&setup.gh(), &setup.kept(), root, ssh, Vec::new(), &mut tell).unwrap();
        let base = Base {
            name: "master".to_string(),
            remotes: vec!["origin".to_string()],
            commit: "e786cc15e7d5bc9d80a6c03907baa760d10a1800".to_string(),
        };
        let name = "refs/heads/make-a-worktree".to_string();
        let expected = Arc::new(HashMap::from([(name, base)]));
        assert_eq!(last.now(), expected);
        assert_eq!(kept(), expected);
        assert_eq!(on_bases.load(Ordering::SeqCst), 1);
        // A program that hangs would hold a review: a name that ssh did not tell of stands for itself.
        let before = setup.kept().hosts();
        assert_eq!(before, [("work".into(), "github.com".into())].into());
        let mut ssh = SshHosts::from_known(HashMap::new());
        ssh.config = Some(setup.folder.path().join("ssh-config"));
        let git = git2::Repository::open(&setup.repo.root).unwrap();
        let found = repositories(&git, &mut ssh).unwrap();
        assert_eq!(found[0].repository.host, "work");
        told.tell(all.clone(), told.branches.clone());
        assert_eq!(on_bases.load(Ordering::SeqCst), 1, "nothing is another");
        told.tell(all, Vec::new());
        assert_eq!(on_bases.load(Ordering::SeqCst), 2);
        assert!(last.now().is_empty());
    }

    #[test]
    fn what_a_review_reads_from_the_disk_is_not_told() {
        let base = Base {
            name: "master".to_string(),
            remotes: Vec::new(),
            commit: String::new(),
        };
        let kept: Bases = Arc::new([("refs/heads/a".to_string(), base)].into());
        let last = LastBases::default();
        assert_eq!(last.now_or(|| kept.clone()), kept);
        // Else the list, which has looked before that, would not hear of them.
        assert!(last.now().is_empty());
        last.put(Bases::default());
        assert!(
            last.now_or(|| kept.clone()).is_empty(),
            "GitHub's thread has told"
        );
    }

    #[test]
    fn a_base_is_a_branch_here_or_at_its_remotes() {
        let mut base = Base {
            name: "a/b".to_string(),
            remotes: vec!["one/two".to_string()],
            commit: String::new(),
        };
        assert!(base.is("refs/heads/a/b"));
        assert!(base.is("refs/remotes/one/two/a/b"));
        assert!(!base.is("refs/remotes/origin/a/b"));
        assert!(!base.is("refs/heads/b"));
        // Of a clone that has the fork alone.
        base.remotes.clear();
        assert!(base.is("refs/remotes/origin/a/b"));
        assert!(!base.is("refs/remotes/origin/b"));
    }

    #[test]
    fn the_pull_requests_of_a_repository_are_told() {
        let mut setup = Setup::of_lapce();
        setup.answers(2, include_str!("github/recorded/heads.json"));
        // Each has a later commit than the one before.
        for name in ["none", "number", "patch-1", "make-a-worktree"] {
            setup.repo.git(&format!("checkout -q -b {name} main"));
            setup.repo.commit();
            setup.pushed(name);
        }
        for (name, number) in [("number", 4170), ("none", 99999999)] {
            let of = format!("config branch.{name}");
            setup.repo.git(&format!("{of}.remote origin"));
            let merge = format!("refs/pull/{number}/head");
            setup.repo.git(&format!("{of}.merge {merge}"));
        }
        let told = setup.ask_one();
        assert_eq!(told.error, None);
        assert_eq!(told.login.as_deref(), Some("me"));
        assert_eq!(told.default_branch.as_deref(), Some("master"));
        assert_eq!(told.open, Some(82));
        assert_eq!(told.remotes, ["origin"]);
        assert!(told.answered.is_some());
        let all = [
            1455, 2253, 2596, 3495, 3573, 3615, 3853, 3858, 4170, 4301, 4304,
        ];
        assert_eq!(numbers(&told), all);
        let of = |number: u64| {
            let mut all = told.pull_requests.iter();
            all.find(|of| of.number == number).unwrap()
        };
        assert!(of(3615).is_reviewed && !of(3573).is_reviewed);
        assert_eq!(of(4301).state, PullRequestState::Merged);
        let of = of(3858);
        assert_eq!(of.author.as_deref(), Some("themasch"));
        assert_eq!(of.head_repository, None);
        assert!(of.is_from_another);
        assert_eq!(of.updated, 1_770_564_068);
        assert_eq!(of.lines, None);

        let questions = setup.questions();
        assert_eq!(questions.len(), 2);
        let first = &questions[0]["variables"];
        let asks = "repo:lapce/lapce is:pr is:open author:@me sort:updated-desc";
        assert_eq!(first["own"], asks);
        let heads = json!({
            "owner": "lapce", "name": "lapce",
            "h0": "make-a-worktree", "h1": "patch-1", "h2": 4170, "h3": 99999999,
        });
        assert_eq!(questions[1]["variables"], heads);
    }

    #[test]
    fn the_token_goes_nowhere() {
        let setup = Setup::of_lapce();
        let told = setup.ask_with(&setup.gh());
        assert_eq!(setup.read("outputs"), "null\n");
        assert!(!format!("{told:?}").contains(TOKEN));
        for file in files_below(setup.folder.path()) {
            let text = String::from_utf8(fs::read(&file).unwrap()).unwrap();
            let is_program = file.ends_with("gh");
            assert!(is_program || !text.contains(TOKEN), "{}", file.display());
        }
    }

    #[test]
    fn what_is_kept_only_the_user_can_read() {
        let setup = Setup::of_lapce();
        setup.ask();
        let folder = setup.folder.path().join("kept/github");
        let mode =
            |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&folder), 0o700);
        let files = files_below(&folder);
        assert_eq!(files.len(), 2);
        for file in files {
            assert_eq!(mode(&file), 0o600, "{}", file.display());
        }
    }

    #[test]
    fn what_was_kept_is_told_at_once() {
        let setup = Setup::of_lapce();
        setup.ask();
        setup.put("login-github.com", "1");
        let told = setup.ask_with(&setup.gh());
        assert_eq!(told[0][0].error, None);
        assert_eq!(numbers(&told[0][0]).len(), 4);
        let last = told.last().unwrap();
        assert_eq!(last[0].error, Some(GithubError::NotSignedIn));
        assert_eq!(numbers(&last[0]).len(), 4, "it stays under the word");
    }

    #[test]
    fn nothing_is_asked_without_a_login() {
        let setup = Setup::of_lapce();
        setup.put("login-github.com", "1");
        assert_eq!(setup.ask_one().error, Some(GithubError::NotSignedIn));
        setup.put("version", "gh version 2.4.0+dfsg1 (2022-03-23)");
        assert_eq!(setup.ask_one().error, Some(GithubError::TooOld));
        let calls = setup.read("calls");
        let asks = "auth token --hostname github.com\n--version\n";
        assert_eq!(calls, asks.repeat(2));
        let gh = Gh::of_tests("no-such-gh".into(), Duration::from_secs(20));
        let told = setup.ask_with(&gh).pop().unwrap();
        assert_eq!(told[0].error, Some(GithubError::NoProgram));
        assert!(setup.questions().is_empty());
    }

    #[test]
    fn a_repository_that_is_not_at_github_hears_nothing_of_it() {
        let told = |setup: &Setup| setup.ask_with(&setup.gh()).concat();
        let setup = Setup::new(&[]);
        assert!(told(&setup).is_empty());
        assert_eq!(setup.read("calls"), "");
        let setup = Setup::new(&[("origin", "https://gitlab.example/a/b")]);
        assert!(told(&setup).is_empty());
        let calls = "auth token --hostname gitlab.example\n--version\n";
        assert_eq!(setup.read("calls"), calls);
    }

    #[test]
    fn a_host_of_a_company_is_asked_where_somebody_is_signed_in() {
        let setup = Setup::new(&[
            ("origin", "https://git.example/a/b"),
            ("other", "https://github.com/lapce/lapce"),
        ]);
        setup.put("login-git.example", "0");
        setup.put("login-github.com", "1");
        setup.answers(1, include_str!("github/recorded/about.json"));
        let told = setup.ask();
        assert_eq!(told[0].repository.host, "git.example");
        assert_eq!(told[0].error, None);
        assert_eq!(told[1].error, Some(GithubError::NotSignedIn));
        let calls = setup.read("calls");
        let asked: Vec<_> = calls
            .lines()
            .filter(|call| call.starts_with("api"))
            .collect();
        let call = "api graphql --hostname git.example --include --input -";
        assert_eq!(asked, [call]);
    }

    #[test]
    fn two_windows_ask_once() {
        let mut setup = Setup::of_lapce();
        setup.young = Duration::from_secs(10);
        setup.put("slow", "");
        setup.repo.git("branch work");
        setup.pushed("work");
        setup.answers(2, r#"{"data":{"repository":{"h0":{"nodes":[]}}}}"#);
        thread::scope(|scope| {
            let asks = [(); 2].map(|()| {
                let (gh, kept) = (setup.gh(), setup.kept());
                let root = &setup.repo.root;
                scope.spawn(move || {
                    let mut last = Vec::new();
                    let mut tell = |all: &[FromGithub], _| last = all.to_vec();
                    let ssh = SshHosts::default();
                    ask(&gh, &kept, root, ssh, Vec::new(), &mut tell).unwrap();
                    last
                })
            });
            let [one, other] = asks.map(|ask| ask.join().unwrap());
            assert_eq!(one, other);
            assert_eq!(numbers(&one[0]).len(), 4);
        });
        assert_eq!(setup.questions().len(), 2);
        // Another clone has a branch that was not asked for.
        setup.repo.git("branch other");
        setup.pushed("other");
        setup.answers(3, r#"{"data":{"repository":{"h0":{"nodes":[]}}}}"#);
        assert_eq!(setup.ask_one().error, None);
        let questions = setup.questions();
        assert_eq!(questions.len(), 3);
        assert_eq!(questions[2]["variables"]["h0"], "other");
        assert_eq!(questions[2]["variables"]["h1"], Value::Null);
    }

    #[test]
    fn a_check_that_ran_again_counts_as_it_was_last() {
        let setup = Setup::of_lapce();
        let of = |setup: &Setup, number: u64| {
            let mut all = setup.ask_one().pull_requests.into_iter();
            all.find(|of| of.number == number).unwrap().checks
        };
        // Without an answer the ones that were cancelled say nothing.
        let running = Checks {
            running: 1,
            ..Checks::default()
        };
        setup.answers(2, &about(&[]));
        assert_eq!(of(&setup, 4304), running);
        assert_eq!(setup.ask_one().error, None);
        let passed = Checks {
            passed: 8,
            ..Checks::default()
        };
        setup.put(
            "checks",
            &whole(include_str!("github/recorded/checks.json")),
        );
        let counts = "/data/own/nodes/0/commits/nodes/0/commit/statusCheckRollup\
            /contexts/checkRunCountsByState";
        let one_failed = json!([{"state": "FAILURE", "count": 1}]);
        setup.answers(3, &about(&[(counts, one_failed)]));
        assert_eq!(of(&setup, 4304), passed);
        let questions = setup.questions_of("checks");
        assert_eq!(questions.len(), 3);
        assert_eq!(questions[2]["variables"]["h0"], 4304);
        assert_eq!(questions[2]["variables"]["h1"], Value::Null, "no other one");

        // One that is known by its branch alone.
        let mut setup = setup;
        setup.repo.git("branch work");
        setup.pushed("work");
        let mut node: Value = serde_json::from_str(&about(&[])).unwrap();
        let mut node = node.pointer_mut("/data/own/nodes/0").unwrap().take();
        let none = ("/data/own/nodes", json!([]));
        setup.answers(4, &about(&[none]));
        let worked_out = json!({"data": {"repository": {"h0": node.clone()}}});
        for name in ["additions", "deletions", "commits"] {
            node.as_object_mut().unwrap().remove(name);
        }
        let head = json!({"data": {"repository": {"h0": {"nodes": [node]}}}});
        setup.answers(5, &head.to_string());
        setup.answers(6, &worked_out.to_string());
        assert_eq!(of(&setup, 4304), passed);
        assert_eq!(setup.questions().len(), 6);
        assert_eq!(setup.questions_of("checks").len(), 4);
        // Who asks right after another is told the same, without a question.
        setup.young = Duration::from_secs(100);
        assert_eq!(of(&setup, 4304), passed);
        assert_eq!(setup.questions().len(), 6);
        assert_eq!(setup.questions_of("checks").len(), 4);
    }

    #[test]
    fn a_branch_that_was_merged_is_asked_for_once() {
        let mut setup = Setup::of_lapce();
        setup.repo.git("checkout -q -b make-a-worktree main");
        setup.repo.commit();
        setup.pushed("make-a-worktree");
        let first = about(&[]);
        let heads: Value =
            serde_json::from_str(include_str!("github/recorded/heads.json"))
                .unwrap();
        let merged = &heads["data"]["repository"]["h0"];
        let merged = json!({"data": {"repository": {"h0": merged}}}).to_string();
        setup.answers(2, &merged);
        setup.answers(3, &first);
        setup.answers(4, &first);
        setup.answers(5, &merged);
        for _ in 0..2 {
            assert!(numbers(&setup.ask_one()).contains(&4301));
        }
        assert_eq!(setup.questions().len(), 3);
        setup.repo.commit();
        assert!(numbers(&setup.ask_one()).contains(&4301));
        assert_eq!(setup.questions().len(), 5);
    }

    #[test]
    fn a_branch_tells_of_its_own_while_it_is_here() {
        let mut setup = Setup::of_lapce();
        let trunk = ("/data/repository/defaultBranchRef/name", json!("trunk"));
        let first = about(&[trunk]);
        let nodes = |path: &str| {
            let answer: Value = serde_json::from_str(&first).unwrap();
            answer.pointer(path).unwrap().clone()
        };
        for name in ["trunk", "work"] {
            setup.repo.git(&format!("branch {name} main"));
            setup.pushed(name);
        }
        let mut own = nodes("/data/own/nodes");
        own[0]["number"] = json!(7);
        let seen = nodes("/data/seen/nodes");
        for n in [1, 4] {
            setup.answers(n, &first);
        }
        let all = [&own, &seen].map(|of| of.as_array().unwrap().clone());
        let heads = json!({"h0": {"nodes": all.concat()}});
        let mut heads = json!({"data": {"repository": heads}});
        let nodes = heads.pointer_mut("/data/repository/h0/nodes").unwrap();
        for node in nodes.as_array_mut().unwrap() {
            for name in ["additions", "deletions", "commits"] {
                node.as_object_mut().unwrap().remove(name);
            }
        }
        setup.answers(2, &heads.to_string());
        own[0]["additions"] = json!(77);
        let worked_out = json!({"data": {"repository": {"h0": own[0]}}});
        setup.answers(3, &worked_out.to_string());
        let told = setup.ask_one();
        let of = |number: u64| {
            let mut all = told.pull_requests.iter();
            all.find(|of| of.number == number).unwrap()
        };
        assert_eq!(of(7).lines.unwrap().added, 77);
        assert_eq!(of(7).checks, of(4304).checks);
        assert_ne!(of(7).checks, Default::default());
        assert!(told.pull_requests.iter().all(|of| of.lines.is_some()));
        assert_eq!(numbers(&told), [7, 1455, 3573, 3615, 4304]);
        let reviewed = told.pull_requests.iter().filter(|of| of.is_reviewed);
        assert_eq!(reviewed.count(), 2);
        let questions = setup.questions();
        assert_eq!(questions[1]["variables"]["h0"], "work");
        assert_eq!(questions[1]["variables"]["h1"], Value::Null, "no trunk");
        assert_eq!(questions.len(), 3);
        assert_eq!(questions[2]["variables"]["h0"], 7, "it is in no list");
        assert_eq!(questions[2]["variables"]["h1"], Value::Null);
        setup.repo.git("branch -D work");
        for told in setup.ask_with(&setup.gh()) {
            assert_eq!(numbers(&told[0]), [1455, 3573, 3615, 4304]);
        }
    }

    #[test]
    fn what_is_of_no_list_any_more_is_not_kept() {
        let setup = Setup::of_lapce();
        setup.ask();
        let none = json!([]);
        let paths = ["/data/own/nodes", "/data/seen/nodes"];
        setup.answers(2, &about(&paths.map(|path| (path, none.clone()))));
        assert!(setup.ask_one().pull_requests.is_empty());
        for file in files_below(&setup.folder.path().join("kept")) {
            let text = fs::read_to_string(&file).unwrap();
            assert!(!text.contains("PATH"), "{text}");
        }
    }

    #[test]
    fn the_name_of_a_branch_goes_only_to_a_host_that_has_it() {
        let mut setup = Setup::of_lapce();
        setup
            .repo
            .git("remote add lab https://gitlab.example/me/lapce");
        setup.put("login-gitlab.example", "0");
        setup.put("login-github.example", "0");
        setup
            .repo
            .git("remote add work https://github.example/me/lapce");
        for name in ["secret", "of-lab", "here", "both", "at-work", "own"] {
            setup.repo.git(&format!("branch {name}"));
        }
        for (remote, name) in [
            ("lab", "of-lab"),
            ("origin", "here"),
            ("origin", "both"),
            ("work", "both"),
            ("work", "at-work"),
        ] {
            let to = format!("refs/remotes/{remote}/{name}");
            setup.repo.git(&format!("update-ref {to} {name}"));
        }
        // It was pushed under another name, and the ref of that one was pruned.
        setup.repo.git("config branch.own.remote origin");
        setup.repo.git("config branch.own.merge refs/heads/theirs");
        let mut answer: Value = serde_json::from_str(&about(&[])).unwrap();
        for n in 0..3 {
            answer["data"]["repository"][format!("h{n}")] = json!({"nodes": []});
        }
        setup.put("answer", &whole(&answer.to_string()));
        fs::remove_file(setup.folder.path().join("answer-1")).unwrap();
        for of in setup.ask() {
            assert_eq!(of.error, None);
        }
        let calls = setup.read("calls");
        let questions = setup.questions();
        let hosts = calls.lines().filter_map(|call| {
            let of = call.strip_prefix("api graphql --hostname ")?;
            of.split_whitespace().next()
        });
        let mut asked = Vec::new();
        for (host, question) in hosts.zip(&questions) {
            let text = question.to_string();
            assert!(!text.contains("secret"), "{text}");
            let names = question["variables"].as_object().unwrap().iter();
            let names = names.filter(|(name, _)| name.starts_with('h'));
            for (_, name) in names {
                asked.push(format!("{host} {}", name.as_str().unwrap()));
            }
        }
        asked.sort();
        let all = [
            "github.com both",
            "github.com here",
            "github.com theirs",
            "github.example at-work",
            "github.example both",
            "gitlab.example of-lab",
        ];
        assert_eq!(asked, all);
        for file in files_below(&setup.folder.path().join("kept")) {
            let text = fs::read_to_string(&file).unwrap();
            assert!(!text.contains("secret"), "{text}");
        }
    }

    #[test]
    fn all_that_are_open_are_asked_for_in_pages() {
        let setup = Setup::of_lapce();
        let lapce = setup.ask_one().repository;
        let node: Value = serde_json::from_str(&about(&[])).unwrap();
        let node = &node["data"]["own"]["nodes"][0];
        let page = json!({"data": {"repository": {"open": {
            "nodes": [node],
            "pageInfo": {"endCursor": "a \"b\"", "hasNextPage": true},
        }}}});
        setup.answers(2, &page.to_string());
        setup.put(
            "checks",
            &whole(include_str!("github/recorded/checks.json")),
        );
        let first = open_ones_by(&setup.gh(), &lapce, None).unwrap();
        assert_eq!(first.pull_requests.len(), 1);
        let checks = first.pull_requests[0].checks;
        assert_eq!((checks.cancelled, checks.passed), (0, 8));
        let next = first.next.as_deref();
        assert_eq!(next, Some("a \"b\""));
        setup.put("answer-3", "");
        let failed = open_ones_by(&setup.gh(), &lapce, next).unwrap_err();
        assert_eq!(failed, GithubError::NotReached);
        let questions = setup.questions();
        assert_eq!(questions[1]["variables"]["after"], Value::Null);
        assert_eq!(questions[2]["variables"]["after"], "a \"b\"");
        setup.put("login-github.com", "1");
        let failed = open_ones_by(&setup.gh(), &lapce, None).unwrap_err();
        assert_eq!(failed, GithubError::NotSignedIn);
        assert_eq!(setup.questions().len(), 3);
    }

    #[test]
    fn many_branches_are_asked_for_by_hundreds() {
        let mut setup = Setup::of_lapce();
        let empty: serde_json::Map<_, _> = (0..100)
            .map(|n| (format!("h{n}"), json!({"nodes": []})))
            .collect();
        let empty = json!({"data": {"repository": empty}}).to_string();
        setup.put("answer", &whole(&empty));
        setup.repo.commit();
        let head = setup.repo.head();
        for n in 0..301 {
            setup
                .repo
                .git(&format!("update-ref refs/heads/b{n} {head}"));
            setup.pushed(&format!("b{n}"));
        }
        // No name is a word of a command.
        for name in ["-f", "$(touch${IFS}x)", "`x`", "\"x\"", "a;x"] {
            setup.repo.git("checkout -q --detach");
            setup.repo.commit();
            setup
                .repo
                .git(&format!("update-ref refs/heads/{name} HEAD"));
            setup.pushed(name);
        }
        assert_eq!(setup.ask_one().error, None);
        let questions = setup.questions();
        assert_eq!(questions.len(), 4);
        let asked: Vec<_> = questions[1..]
            .iter()
            .flat_map(|of| of["variables"].as_object().unwrap())
            .filter(|(name, _)| name.starts_with('h'))
            .collect();
        assert_eq!(asked.len(), 300);
        assert_eq!(questions[1]["variables"]["h0"], "a;x");
        assert_eq!(questions[1]["variables"]["h4"], "-f");
        let query = questions[1]["query"].as_str().unwrap();
        assert!(!query.contains("a;x"), "{query}");
        assert_eq!(setup.questions_of("checks").len(), 1);
        let ask = "api graphql --hostname github.com --include --input -\n";
        let calls = format!("auth token --hostname github.com\n{}", ask.repeat(5));
        assert_eq!(setup.read("calls"), calls);
    }

    #[test]
    fn the_repository_that_one_is_a_fork_of_is_asked_too() {
        let setup = Setup::new(&[("origin", "https://github.com/me/lapce")]);
        let parent = json!({"name": "lapce", "owner": {"login": "lapce"}});
        setup.answers(1, &about(&[("/data/repository/parent", parent)]));
        setup.answers(2, include_str!("github/recorded/about.json"));
        let told = setup.ask();
        assert_eq!(told.len(), 2);
        assert_eq!(told[0].parent.as_ref(), Some(&told[1].repository));
        assert_eq!(told[1].repository.key(), "github.com/lapce/lapce");
        assert!(told[1].remotes.is_empty());
        let questions = setup.questions();
        assert_eq!(questions.len(), 2);
        assert_eq!(questions[1]["variables"]["owner"], "lapce");
        // Both are there at once the next time.
        assert_eq!(setup.ask_with(&setup.gh())[0].len(), 2);
    }

    #[test]
    fn who_signs_in_as_another_has_answers_of_ones_own() {
        let setup = Setup::of_lapce();
        setup.ask();
        let none = json!([]);
        setup.answers(
            2,
            &about(&[
                ("/data/viewer/login", json!("other")),
                ("/data/own/nodes", none.clone()),
                ("/data/seen/nodes", none),
            ]),
        );
        let told = setup.ask_one();
        assert_eq!(told.login.as_deref(), Some("other"));
        assert!(told.pull_requests.is_empty());
        setup.put("answer-3", "");
        let told = setup.ask_one();
        assert_eq!(told.login.as_deref(), Some("other"));
        assert!(told.pull_requests.is_empty());
        setup.answers(4, &about(&[]));
        assert_eq!(numbers(&setup.ask_one()).len(), 4);
    }

    #[test]
    fn an_answer_that_does_not_come_is_told_of_and_the_last_one_stays() {
        let setup = Setup::of_lapce();
        let first = setup.ask_one();
        let mut n = 1;
        let mut said = |answer: &str, errors: &str, end: &str| {
            n += 1;
            setup.put(&format!("answer-{n}"), answer);
            setup.put(&format!("answer-{n}.errors"), errors);
            setup.put(&format!("answer-{n}.end"), end);
            let told = setup.ask_one();
            assert_eq!(told.pull_requests, first.pull_requests);
            assert_eq!(told.answered, first.answered);
            told.error.unwrap()
        };
        let other = |words: &str| GithubError::Other(words.to_string());
        let bad = "HTTP/2.0 401 Unauthorized\nA: b\r\n\r\n{\"message\":\"Bad\"}";
        let words = "gh: Bad credentials (HTTP 401)";
        assert_eq!(said(bad, words, "1"), GithubError::NotSignedIn);
        let words = "error connecting to github.com\ncheck your internet";
        assert_eq!(said("", words, "1"), GithubError::NotReached);
        let words = "Post \"https://api.github.com/graphql\": dial tcp: refused";
        assert_eq!(said("", words, "1"), GithubError::NotReached);
        let half = whole(&about(&[])[..900]);
        assert_eq!(said(&half, "", "1"), GithubError::NotReached);
        let limited = "HTTP/2.0 403 Forbidden\nA: b\r\n\r\n\
            {\"message\":\"You are asking\\n too often.\"}";
        assert_eq!(said(limited, "", "1"), other("You are asking too often."));
        let page = "HTTP/2.0 502 Bad Gateway\nA: b\r\n\r\n<html>";
        let words = "GitHub answers with HTTP 502.";
        assert_eq!(said(page, "", "1"), other(words));
        let gone = whole(&about(&[("/data/repository", Value::Null)]));
        assert_eq!(said(&gone, "", "1"), GithubError::NotReached);
        assert_eq!(said("", "unknown flag\n", "1"), other("unknown flag"));
        // It has a token and takes it for none.
        let words = "To get started with GitHub CLI, please run:  gh auth login";
        assert_eq!(said("", words, "4"), GithubError::NotSignedIn);
    }

    #[test]
    fn one_that_hangs_is_ended() {
        let setup = Setup::of_lapce();
        setup.put("hangs", "");
        let program = setup.folder.path().join("gh").into_os_string();
        let gh = Gh::of_tests(program, Duration::from_secs(5));
        let begun = std::time::Instant::now();
        let told = setup.ask_with(&gh).pop().unwrap();
        assert_eq!(told[0].error, Some(GithubError::NotReached));
        assert!(begun.elapsed() < Duration::from_secs(60));
    }

    #[test]
    fn one_that_writes_without_end_is_ended_long_before_its_time() {
        for floods in [
            "exec cat /dev/zero",
            "exec cat /dev/zero >&2",
            "head -c 20000000 /dev/zero; exit 0",
        ] {
            let setup = Setup::of_lapce();
            setup.put("floods", floods);
            let program = setup.folder.path().join("gh").into_os_string();
            let gh = Gh::of_tests(program, Duration::from_secs(100));
            let begun = std::time::Instant::now();
            let told = setup.ask_with(&gh).pop().unwrap();
            let words = "gh writes more than an answer can have.";
            assert_eq!(told[0].error, Some(GithubError::Other(words.to_string())));
            assert!(begun.elapsed() < Duration::from_secs(50), "by its time");
        }
    }

    #[test]
    fn a_word_on_a_part_of_an_answer_stays_with_it() {
        let mut setup = Setup::of_lapce();
        setup.repo.git("branch work");
        setup.pushed("work");
        let with_a_word = |answer: &str, words: &str| {
            let mut answer: Value = serde_json::from_str(answer).unwrap();
            answer["errors"] = json!([{"type": "FORBIDDEN", "message": words}]);
            answer.to_string()
        };
        let no_branch = r#"{"data":{"repository":{"h0":{"nodes":[]}}}}"#;
        let other = |words: &str| Some(GithubError::Other(words.to_string()));
        setup.answers(1, &with_a_word(&about(&[]), "Of the parent."));
        setup.answers(2, no_branch);
        let first = setup.ask_one();
        assert_eq!(first.error, other("Of the parent."));
        setup.young = Duration::from_secs(1000);
        for _ in 0..2 {
            assert_eq!(setup.ask_one(), first);
        }
        assert_eq!(setup.questions().len(), 2);
        // One of the branches' own.
        setup.young = Duration::ZERO;
        setup.answers(3, &about(&[]));
        setup.answers(4, &with_a_word(no_branch, "Of the branches."));
        assert_eq!(setup.ask_one().error, other("Of the branches."));
        setup.young = Duration::from_secs(1000);
        assert_eq!(setup.ask_one().error, other("Of the branches."));
        assert_eq!(setup.questions().len(), 4);
        setup.repo.git("branch another");
        setup.pushed("another");
        setup.answers(5, no_branch);
        assert_eq!(setup.ask_one().error, None, "they were asked for anew");
        setup.young = Duration::ZERO;
        setup.answers(6, &about(&[]));
        let of_two =
            r#"{"data":{"repository":{"h0":{"nodes":[]},"h1":{"nodes":[]}}}}"#;
        setup.answers(7, &with_a_word(of_two, "Of the branches."));
        assert_eq!(setup.ask_one().error, other("Of the branches."));
        for name in ["work", "another"] {
            setup.repo.git(&format!("branch -q -D {name}"));
        }
        setup.answers(8, &about(&[]));
        assert_eq!(setup.ask_one().error, None, "there are none any more");
    }

    #[test]
    fn an_answer_that_cannot_be_kept_is_told() {
        let setup = Setup::of_lapce();
        let kept = setup.folder.path().join("kept/github");
        let first = setup.ask_one();
        assert_eq!(first.pull_requests.len(), 4);
        let mut files = files_below(&kept).into_iter();
        let is_json = |file: &PathBuf| file.extension() == Some("json".as_ref());
        let file = files.find(is_json).unwrap();
        // In the way of the file, and then of the folder.
        fs::remove_file(&file).unwrap();
        fs::create_dir_all(file.join("within")).unwrap();
        for n in 2..4 {
            if n == 3 {
                fs::remove_dir_all(&kept).unwrap();
                fs::write(&kept, "").unwrap();
            }
            setup.answers(n, include_str!("github/recorded/about.json"));
            let told = setup.ask_one();
            assert_eq!(told.error, None);
            assert_eq!(told.pull_requests, first.pull_requests);
        }
    }
}
