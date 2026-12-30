//! What GitHub has told last, on this machine's disk, where all windows of a repository meet.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use anyhow::Result;
use lapce_rpc::{
    github::{
        FromGithub, GithubError, GithubRepository, PullRequest, PullRequestState,
    },
    source_control::text_id,
};
use serde::{Deserialize, Serialize};

use super::{
    checks::{answer_of_last_checks, is_doubtful, of_last_checks, without_doubtful},
    gh::Gh,
    question::{About, about, answer_of_heads, of_heads},
    remotes::{Branch, Found},
};

/// An answer that is younger is taken for one's own.
const YOUNG: Duration = Duration::from_secs(10);

/// How many branches are asked for in one question, and in all.
const IN_ONE: usize = 100;
const AT_MOST: usize = 300;

/// Of how many pull requests the checks are asked for in one question.
const CHECKS_IN_ONE: usize = 20;

/// How long the answer for a branch stays that is not here.
const STAYS: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// A folder that only the user can read.
pub(super) struct Kept {
    folder: PathBuf,
    young: Duration,
}

/// The file of a repository.
#[derive(Default, Serialize, Deserialize)]
struct OnDisk {
    /// Who was signed in last.
    last: String,
    by_login: BTreeMap<String, Known>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Known {
    /// When it was asked about, in milliseconds since 1970. So is each branch.
    asked: u64,
    default_branch: Option<String>,
    parent: Option<GithubRepository>,
    open: Option<usize>,
    /// What GitHub said of a part that it did not give, of the lists and of the branches.
    #[serde(default)]
    said: [Option<GithubError>; 2],
    /// The numbers of those in the lists of the first question.
    listed: Vec<u64>,
    heads: BTreeMap<String, OfHead>,
    pull_requests: Vec<PullRequest>,
}

#[derive(Clone, Serialize, Deserialize)]
struct OfHead {
    asked: u64,
    /// The last commit of the branch then.
    commit: String,
    /// The latest first.
    numbers: Vec<u64>,
}

fn now() -> u64 {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    now.map_or(0, |now| now.as_millis() as u64)
}

fn is_younger(asked: u64, than: Duration) -> bool {
    // One of the future is of a clock that was put back.
    let age = now().checked_sub(asked);
    age.is_some_and(|age| age < than.as_millis() as u64)
}

impl Kept {
    pub(super) fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            young: YOUNG,
        }
    }

    #[cfg(test)]
    pub(super) fn young(self, young: Duration) -> Self {
        Self { young, ..self }
    }

    /// Without asking.
    pub(super) fn told(
        &self,
        found: &Found,
        branches: &[Branch],
    ) -> Option<FromGithub> {
        let on_disk = self.read(&found.repository);
        let known = on_disk.by_login.get(&on_disk.last)?;
        Some(known.told(found, branches, &on_disk.last, known.said()))
    }

    /// Without a login there is no question, only what is kept.
    pub(super) fn told_with(
        &self,
        found: &Found,
        branches: &[Branch],
        error: GithubError,
    ) -> FromGithub {
        let known = self.told(found, branches);
        let known = known
            .unwrap_or_else(|| Known::default().told(found, branches, "", None));
        FromGithub {
            error: Some(error),
            ..known
        }
    }

    /// Asks for what no other window has just asked for. While one asks the others wait.
    pub(super) fn ask(
        &self,
        gh: &Gh,
        found: &Found,
        branches: &[Branch],
    ) -> FromGithub {
        let of = &found.repository;
        // Without it two windows can ask at once, and nothing worse.
        let lock = self.lock(of);
        if let Err(err) = &lock {
            tracing::error!("{}: {err:#}", self.folder.display());
        }
        let mut on_disk = self.read(of);
        let mut login = on_disk.last.clone();
        let mut known = on_disk.by_login.remove(&login).unwrap_or_default();
        // Those whose checks are as GitHub has counted them.
        let mut counted = Vec::new();
        if !is_younger(known.asked, self.young) {
            let answer = gh.ask(&of.host, &about(of));
            match answer.and_then(|answer| About::of(&of.host, answer)) {
                Ok(about) => {
                    if about.login != login {
                        if !login.is_empty() {
                            on_disk.by_login.insert(login, known);
                        }
                        login = about.login.clone();
                        known = on_disk.by_login.remove(&login).unwrap_or_default();
                    }
                    let is_seen = about.repository.is_some();
                    let error = known.take(about);
                    if !is_seen {
                        return known.told(found, branches, &login, error);
                    }
                    known.said = [error, None];
                    counted.clone_from(&known.listed);
                }
                Err(err) => {
                    return known.told(found, branches, &login, Some(err));
                }
            }
        }
        let wanted = known.wanted(of, branches, self.young);
        let [_, of_branches] = &mut known.said;
        let mut error = of_branches.take().filter(|_| wanted.is_empty());
        let mut asked = Vec::new();
        let mut ask = |heads: &[String], is_worked_out: bool| {
            let answer = gh.ask(&of.host, &of_heads(of, heads, is_worked_out));
            let answer = answer.map_err(|err| error = Some(err)).ok()?;
            let (answers, err) = answer_of_heads(&of.host, heads, answer);
            error = error.take().or(err);
            Some(answers)
        };
        let mut is_reached = true;
        for some in wanted.chunks(IN_ONE) {
            let heads: Vec<_> = some.iter().map(|(head, _)| head.clone()).collect();
            let Some(answers) = ask(&heads, false) else {
                is_reached = false;
                break;
            };
            asked.extend(
                answers
                    .iter()
                    .flat_map(|(_, list)| list)
                    .map(|of| of.number),
            );
            let commits: HashMap<_, _> = some.iter().cloned().collect();
            known.take_heads(answers, &commits);
        }
        let to_work_out = match is_reached {
            true => known.to_work_out(&asked),
            false => Vec::new(),
        };
        for some in to_work_out.chunks(IN_ONE) {
            let Some(answers) = ask(some, true) else {
                break;
            };
            for of in answers.into_iter().flat_map(|(_, list)| list) {
                counted.push(of.number);
                known.put(of);
            }
        }
        known.ask_for_last_checks(gh, of, &counted);
        known.said[1] = error;
        known.forget(of, branches);
        let told = known.told(found, branches, &login, known.said());
        on_disk.last = login.clone();
        on_disk.by_login.insert(login, known);
        if let Err(err) = self.write(of, &on_disk) {
            tracing::error!("{}: {err:#}", self.folder.display());
        }
        told
    }

    pub(super) fn hosts(&self) -> HashMap<String, String> {
        let text = fs::read(self.folder.join(HOSTS)).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    pub(super) fn put_hosts(&self, new: &HashMap<String, String>) -> Result<()> {
        let mut all = self.hosts();
        let before = all.clone();
        all.extend(new.clone());
        if all == before {
            return Ok(());
        }
        make_folder(&self.folder)?;
        // Of two windows that write at once one is missing till it asks again.
        let path = self.folder.join(format!("{HOSTS}.{}", std::process::id()));
        let mut file = own_file(&path)?;
        file.set_len(0)?;
        file.write_all(&serde_json::to_vec(&all)?)?;
        drop(file);
        fs::rename(path, self.folder.join(HOSTS))?;
        Ok(())
    }

    fn path(&self, of: &GithubRepository, ending: &str) -> PathBuf {
        let name = text_id(of.key().as_bytes());
        self.folder.join(format!("{name}{ending}"))
    }

    fn lock(&self, of: &GithubRepository) -> Result<File> {
        make_folder(&self.folder)?;
        let lock = own_file(&self.path(of, ".lock"))?;
        lock.lock()?;
        Ok(lock)
    }

    /// Nothing where it is not there or of another version.
    fn read(&self, of: &GithubRepository) -> OnDisk {
        let path = self.path(of, FILE);
        let text = match fs::read(&path) {
            Ok(text) => text,
            Err(err) => {
                if err.kind() != ErrorKind::NotFound {
                    tracing::error!("{}: {err}", path.display());
                }
                return OnDisk::default();
            }
        };
        let read = serde_json::from_slice(&text);
        read.unwrap_or_else(|err| {
            tracing::error!("{}: {err}", path.display());
            OnDisk::default()
        })
    }

    fn write(&self, of: &GithubRepository, on_disk: &OnDisk) -> Result<()> {
        let new = self.path(of, ".new");
        let mut file = own_file(&new)?;
        file.set_len(0)?;
        file.write_all(&serde_json::to_vec(on_disk)?)?;
        drop(file);
        fs::rename(new, self.path(of, FILE))?;
        Ok(())
    }
}

const FILE: &str = "-1.json";

/// What ssh's own names for hosts stand for, as it said last.
const HOSTS: &str = "ssh-hosts.json";

fn make_folder(folder: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)?;
    Ok(())
}

/// For writing, which nobody else can read from the start. On Windows the folder of the user sees
/// to that.
fn own_file(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).truncate(false).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    Ok(options.open(path)?)
}

impl Known {
    fn pull_request(&self, number: u64) -> Option<&PullRequest> {
        self.pull_requests.iter().find(|of| of.number == number)
    }

    fn put(&mut self, new: PullRequest) {
        match self
            .pull_requests
            .iter_mut()
            .find(|of| of.number == new.number)
        {
            Some(old) => {
                let is_open = new.state == PullRequestState::Open;
                *old = PullRequest {
                    asks_review: old.asks_review,
                    is_reviewed: old.is_reviewed,
                    // What was worked out stays till it is again.
                    checks: match new.lines.is_none() && is_open {
                        true => old.checks,
                        false => new.checks,
                    },
                    lines: new.lines.or(old.lines),
                    ..new
                };
            }
            None => self.pull_requests.push(new),
        }
    }

    /// Has the checks of `counted` by the last of each, or says only what the counts can tell.
    fn ask_for_last_checks(
        &mut self,
        gh: &Gh,
        of: &GithubRepository,
        counted: &[u64],
    ) {
        let mut doubtful: Vec<_> = self
            .pull_requests
            .iter_mut()
            .filter(|of| counted.contains(&of.number) && is_doubtful(&of.checks))
            .collect();
        let mut is_reached = true;
        for some in doubtful.chunks_mut(CHECKS_IN_ONE) {
            let mut last = HashMap::new();
            if is_reached {
                let numbers: Vec<_> = some.iter().map(|of| of.number).collect();
                match gh.ask(&of.host, &of_last_checks(of, &numbers)) {
                    Ok(answer) => last = answer_of_last_checks(&answer),
                    Err(err) => {
                        tracing::error!("{err:?}");
                        is_reached = false;
                    }
                }
            }
            for of in some {
                let known = last.remove(&of.number);
                of.checks = known.unwrap_or_else(|| without_doubtful(&of.checks));
            }
        }
    }

    fn said(&self) -> Option<GithubError> {
        self.said.iter().flatten().next().cloned()
    }

    /// Gives what GitHub says of a part that it did not give. That part stays as it was known.
    fn take(&mut self, about: About) -> Option<GithubError> {
        let About {
            repository,
            own,
            asked,
            seen,
            error,
            ..
        } = about;
        let Some(repository) = repository else {
            return error.or(Some(GithubError::NotReached));
        };
        self.asked = now();
        self.default_branch = repository.default_branch;
        self.open = Some(repository.open);
        if repository.parent.is_some() || error.is_none() {
            self.parent = repository.parent;
        }
        let numbers = |list: &[PullRequest]| {
            list.iter().map(|of| of.number).collect::<HashSet<_>>()
        };
        let (is_asked, is_seen) = (numbers(&asked), numbers(&seen));
        let all: Vec<_> = own.into_iter().chain(asked).chain(seen).collect();
        self.listed = all.iter().map(|of| of.number).collect();
        for of in all {
            self.put(of);
        }
        for of in &mut self.pull_requests {
            of.asks_review = is_asked.contains(&of.number);
            of.is_reviewed = is_seen.contains(&of.number);
        }
        error
    }

    /// The branches to ask for, each with its commit, those with the latest commits first.
    fn wanted(
        &self,
        of: &GithubRepository,
        branches: &[Branch],
        young: Duration,
    ) -> Vec<(String, String)> {
        let here = branches.iter();
        let mut had = HashSet::new();
        here.flat_map(|branch| branch.heads_at(of).map(move |head| (head, branch)))
            .filter(|(head, branch)| {
                let default = head.strip_prefix("refs/heads/");
                let is_default =
                    default.is_some() && default == self.default_branch.as_deref();
                !is_default && !self.is_settled(head, &branch.commit, young)
            })
            .filter(|(head, _)| had.insert(*head))
            .map(|(head, branch)| (head.clone(), branch.commit.clone()))
            .take(AT_MOST)
            .collect()
    }

    /// Those of `numbers` that are open and in none of the lists, which come with all of it.
    fn to_work_out(&self, numbers: &[u64]) -> Vec<String> {
        let numbers: BTreeSet<_> = numbers.iter().collect();
        let is_open = |number: &u64| {
            let of = self.pull_request(*number);
            of.is_some_and(|of| of.state == PullRequestState::Open)
        };
        let open = numbers
            .into_iter()
            .filter(|number| is_open(number) && !self.listed.contains(number));
        open.map(|number| format!("refs/pull/{number}/head"))
            .collect()
    }

    /// Whether the answer that is there is still good.
    fn is_settled(&self, head: &str, commit: &str, young: Duration) -> bool {
        self.heads.get(head).is_some_and(|known| {
            let latest = known.numbers.first();
            let latest = latest.and_then(|number| self.pull_request(*number));
            let is_merged =
                latest.is_some_and(|of| of.state == PullRequestState::Merged);
            is_younger(known.asked, young) || is_merged && known.commit == commit
        })
    }

    fn take_heads(
        &mut self,
        answers: Vec<(String, Vec<PullRequest>)>,
        commits: &HashMap<String, String>,
    ) {
        for (head, list) in answers {
            let known = OfHead {
                asked: now(),
                commit: commits.get(&head).cloned().unwrap_or_default(),
                numbers: list.iter().map(|of| of.number).collect(),
            };
            self.heads.insert(head, known);
            for of in list {
                self.put(of);
            }
        }
    }

    /// Leaves out what is of no list and was not asked for in a long time.
    fn forget(&mut self, of: &GithubRepository, branches: &[Branch]) {
        let here = branches.iter().flat_map(|branch| branch.heads_at(of));
        let here: HashSet<_> = here.collect();
        self.heads.retain(|head, known| {
            here.contains(head) || is_younger(known.asked, STAYS)
        });
        let numbers = self.heads.values().flat_map(|known| &known.numbers);
        let needed: HashSet<_> = numbers.chain(&self.listed).copied().collect();
        self.pull_requests.retain(|of| needed.contains(&of.number));
    }

    /// Those of its lists and of `branches`. Another clone can have asked for other ones.
    fn told(
        &self,
        found: &Found,
        branches: &[Branch],
        login: &str,
        error: Option<GithubError>,
    ) -> FromGithub {
        let of = &found.repository;
        let heads = branches.iter().flat_map(|branch| branch.heads_at(of));
        let numbers = heads.filter_map(|head| Some(&self.heads.get(head)?.numbers));
        let told: HashSet<_> = numbers.flatten().chain(&self.listed).collect();
        let pull_requests = self.pull_requests.iter();
        FromGithub {
            repository: found.repository.clone(),
            remotes: found.remotes.clone(),
            parent: self.parent.clone(),
            login: (!login.is_empty()).then(|| login.to_string()),
            default_branch: self.default_branch.clone(),
            open: self.open,
            pull_requests: pull_requests
                .filter(|of| told.contains(&of.number))
                .cloned()
                .collect(),
            answered: (self.asked > 0).then_some((self.asked / 1000) as i64),
            error,
        }
    }
}
