//! Which repositories the remotes of a clone are, and what its branches are called there.

use std::{cmp::Reverse, collections::HashMap, process::Command};

use anyhow::Result;
use git2::{BranchType, Config, Repository};
use lapce_rpc::github::GithubRepository;
use url::Url;

use super::gh::{ENDS_AFTER, GITHUB, run_for_output};
use crate::{
    new_worktree::{of_no_repository, outlive_lapce},
    review::all_default_branches,
};

/// A repository, with the remotes that are it.
#[derive(Debug, PartialEq)]
pub(super) struct Found {
    pub repository: GithubRepository,
    pub remotes: Vec<String>,
}

/// The names of hosts by ssh's own config.
#[derive(Default)]
pub(super) struct SshHosts {
    known: HashMap<String, String>,
    /// Whether ssh is not asked for more.
    is_of_before: bool,
    #[cfg(test)]
    pub(super) config: Option<std::path::PathBuf>,
}

impl SshHosts {
    /// A name that is not `known` stands for itself.
    pub(super) fn from_known(known: HashMap<String, String>) -> Self {
        Self {
            known,
            is_of_before: true,
            #[cfg(test)]
            config: None,
        }
    }

    pub(super) fn known(&self) -> &HashMap<String, String> {
        &self.known
    }

    /// The name itself if ssh cannot tell another.
    fn host(&mut self, name: &str) -> String {
        if let Some(known) = self.known.get(name) {
            return known.clone();
        }
        if self.is_of_before {
            return name.to_string();
        }
        let host = self.ask(name).unwrap_or_else(|| name.to_string());
        self.known.insert(name.to_string(), host.clone());
        host
    }

    /// Without the network.
    fn ask(&self, name: &str) -> Option<String> {
        let mut command = self.ask_command(name)?;
        let ended = run_for_output(&mut command, "", ENDS_AFTER).ok()?;
        let output = String::from_utf8(ended.output).ok()?;
        let mut lines = output.lines();
        let host = lines.find_map(|line| line.strip_prefix("hostname "))?;
        Some(host.trim().to_string())
    }

    fn ask_command(&self, name: &str) -> Option<Command> {
        if name.is_empty()
            || name.starts_with('-')
            || name.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return None;
        }
        let mut command = Command::new("ssh");
        #[cfg(test)]
        if let Some(config) = &self.config {
            command.arg("-F").arg(config);
        }
        command.args(["-G", "--", name]);
        of_no_repository(&mut command);
        outlive_lapce(&mut command);
        Some(command)
    }
}

/// Those of the remotes as git has them, with what its config puts in the place of a part of them.
pub(super) fn repositories(
    repo: &Repository,
    ssh: &mut SshHosts,
) -> Result<Vec<Found>> {
    let names = repo.remotes()?;
    let mut names: Vec<_> = names.iter().flatten().flatten().collect();
    names.sort_by_key(|name| *name != "origin");
    let mut all: Vec<Found> = Vec::new();
    for name in names {
        let Some(repository) = repository_from_remote(repo, name, ssh) else {
            continue;
        };
        match all.iter_mut().find(|found| found.repository == repository) {
            Some(found) => found.remotes.push(name.to_string()),
            None => all.push(Found {
                repository,
                remotes: vec![name.to_string()],
            }),
        }
    }
    Ok(all)
}

fn repository_from_remote(
    repo: &Repository,
    name: &str,
    ssh: &mut SshHosts,
) -> Option<GithubRepository> {
    // `gh` writes the address in the place of the name if there is no remote.
    let remote = repo.find_remote(name);
    let remote = remote.or_else(|_| repo.remote_anonymous(name)).ok()?;
    repository_from_url(remote.url().ok()?, ssh)
}

/// None for what cannot be a repository of GitHub's, as a folder.
fn repository_from_url(url: &str, ssh: &mut SshHosts) -> Option<GithubRepository> {
    let (is_ssh, host, path) = if url.contains("://") {
        let url = Url::parse(url).ok()?;
        let is_ssh = match url.scheme() {
            "ssh" | "git+ssh" | "ssh+git" => true,
            "https" | "http" | "git" => false,
            _ => return None,
        };
        // `gh` knows no host by its port, and ssh's is not that of the questions.
        if !is_ssh && url.port().is_some() {
            return None;
        }
        (is_ssh, url.host_str()?.to_string(), url.path().to_string())
    } else {
        let (host, path) = url.split_once(':')?;
        let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
        // One letter is a drive.
        if host.len() < 2 || host.contains('/') {
            return None;
        }
        (true, host.to_string(), path.to_string())
    };
    // It becomes a word of commands.
    if !is_name(&host) || host.starts_with(['-', '.']) {
        return None;
    }
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, name) = path.split_once('/')?;
    if !is_name(owner) || !is_name(name) {
        return None;
    }
    let host = match own_name(&host) {
        host if is_ssh && host != GITHUB => own_name(&ssh.host(&host)),
        host => host,
    };
    // `gh` takes a token of github.com for a login there, and would send it without TLS.
    if host.split('.').next_back() == Some("localhost") {
        return None;
    }
    (is_name(&host) && !host.starts_with(['-', '.'])).then(|| GithubRepository {
        host,
        owner: owner.to_string(),
        name: name.to_string(),
    })
}

fn is_name(name: &str) -> bool {
    let is_part =
        |letter: char| letter.is_ascii_alphanumeric() || "-_.".contains(letter);
    !name.is_empty() && name.chars().all(is_part)
}

/// The host that is asked. GitHub has others for ssh over the port of HTTPS and for browsers.
fn own_name(host: &str) -> String {
    let host = host.to_ascii_lowercase();
    match host.as_str() {
        "ssh.github.com" | "www.github.com" => GITHUB.to_string(),
        _ => host,
    }
}

/// What a branch is called where it was pushed to.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Head {
    pub host: String,
    /// As "refs/heads/work" or "refs/pull/5/head".
    pub name: String,
}

/// A branch that is here.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Branch {
    /// Its full name.
    pub name: String,
    /// The branch of a repository that it follows.
    pub follows: Option<(GithubRepository, String)>,
    /// What it is asked by where it is known already. One that was never pushed has none: its name
    /// can say what nobody is to hear yet.
    pub heads: Vec<Head>,
    /// The only repository that they are of.
    pub of: Option<GithubRepository>,
    pub commit: String,
}

impl Branch {
    /// The names that it is asked by there.
    pub(super) fn heads_at(
        &self,
        repository: &GithubRepository,
    ) -> impl Iterator<Item = &String> {
        let is_one = self.of.as_ref().is_none_or(|only| only == repository);
        let heads = self.heads.iter().filter(move |_| is_one);
        heads
            .filter(|head| head.host == repository.host)
            .map(|head| &head.name)
    }
}

/// All but the default ones, that with the latest commit first. `found` are the repositories of the
/// remotes.
pub(super) fn branches(
    repo: &Repository,
    found: &[Found],
    ssh: &mut SshHosts,
) -> Result<Vec<Branch>> {
    let config = repo.config()?.snapshot()?;
    let defaults = all_default_branches(repo)?;
    let is_default = |name: &str| {
        defaults.iter().any(|(full, ..)| {
            let of_remote = full.strip_prefix("refs/remotes/");
            let of_remote = of_remote.and_then(|name| name.split_once('/'));
            of_remote.map(|(_, name)| name) == Some(name)
                || full.strip_prefix("refs/heads/") == Some(name)
        })
    };
    let mut all = Vec::new();
    for branch in repo.branches(Some(BranchType::Local))? {
        let (branch, _) = branch?;
        // One that is no text cannot be a name at GitHub.
        let Ok(Some(own)) = branch.name() else {
            continue;
        };
        let Ok(commit) = branch.get().peel_to_commit() else {
            continue;
        };
        let Heads {
            mut heads,
            of,
            follows,
        } = heads(repo, found, &config, own, ssh);
        heads.retain(|head| {
            let name = head.name.strip_prefix("refs/heads/");
            !name.is_some_and(is_default)
        });
        if heads.is_empty() && is_default(own) {
            continue;
        }
        let time = commit.time().seconds();
        let commit = commit.id().to_string();
        let branch = Branch {
            name: format!("refs/heads/{own}"),
            follows,
            heads,
            of,
            commit,
        };
        all.push((time, branch));
    }
    all.sort_by_key(|(time, _)| Reverse(*time));
    Ok(all.into_iter().map(|(_, branch)| branch).collect())
}

struct Heads {
    heads: Vec<Head>,
    of: Option<GithubRepository>,
    follows: Option<(GithubRepository, String)>,
}

/// The pull request or the branch that the branch `own` follows by the config, whose own ref can be
/// pruned, and its own name at the hosts of remotes that have it, as one pushed without `-u`.
fn heads(
    repo: &Repository,
    found: &[Found],
    config: &Config,
    own: &str,
    ssh: &mut SshHosts,
) -> Heads {
    let of_branch = |key: &str| {
        let found = config.get_string(&format!("branch.{own}.{key}"));
        found.unwrap_or_default()
    };
    let (remote, merge) = (of_branch("remote"), of_branch("merge"));
    let mut heads: Vec<Head> = Vec::new();
    let mut follows = None;
    let is_number = number_from_head(&merge).is_some();
    if (is_number || merge.starts_with("refs/heads/"))
        && let Some(of) = repository_from_remote(repo, &remote, ssh)
    {
        let host = of.host.clone();
        if is_number {
            let name = merge;
            return Heads {
                heads: vec![Head { host, name }],
                of: Some(of),
                follows: None,
            };
        }
        follows = Some((of, merge["refs/heads/".len()..].to_string()));
        heads.push(Head { host, name: merge });
    }
    for of in found {
        let mut remotes = of.remotes.iter();
        let is_there = remotes.any(|remote| {
            let name = format!("refs/remotes/{remote}/{own}");
            repo.find_reference(&name).is_ok()
        });
        let head = Head {
            host: of.repository.host.clone(),
            name: format!("refs/heads/{own}"),
        };
        if is_there && !heads.contains(&head) {
            heads.push(head);
        }
    }
    Heads {
        heads,
        of: None,
        follows,
    }
}

/// Of "refs/pull/5/head", if GitHub can be asked for it.
pub(super) fn number_from_head(head: &str) -> Option<u64> {
    let number = head.strip_prefix("refs/pull/")?.strip_suffix("/head")?;
    // It is an `Int` of GraphQL's, or else the whole question fails.
    let is_int = |number: &u64| *number <= i32::MAX as u64;
    number.parse().ok().filter(is_int)
}

#[cfg(test)]
mod tests {
    use git2::Repository;
    use lapce_rpc::github::GithubRepository;

    use super::{
        SshHosts, branches, number_from_head, repositories, repository_from_url,
    };
    use crate::piece_of_work::tests::Repo;

    /// Without asking ssh.
    fn ssh(names: &[(&str, &str)]) -> SshHosts {
        let names = names.iter();
        SshHosts {
            known: names
                .map(|(of, is)| (of.to_string(), is.to_string()))
                .collect(),
            ..SshHosts::default()
        }
    }

    #[test]
    fn a_repository_is_read_from_each_way_to_write_its_address() {
        let mut ssh = ssh(&[
            ("work", "github.com"),
            ("over-443", "ssh.github.com"),
            ("git.example.com", "git.example.com"),
            ("developer", "github.localhost"),
        ]);
        let mut of = |url: &str| Some(repository_from_url(url, &mut ssh)?.key());
        let same = Some("github.com/lapce/lapce".to_string());
        for url in [
            "https://github.com/lapce/lapce",
            "https://github.com/lapce/lapce.git",
            "https://somebody:secret@github.com/lapce/lapce.git/",
            "https://www.github.com/Lapce/Lapce",
            "http://GitHub.com/lapce/lapce",
            "git://github.com/lapce/lapce.git",
            "git@github.com:lapce/lapce.git",
            "github.com:/lapce/lapce",
            "ssh://git@github.com/lapce/lapce.git",
            "ssh://git@ssh.github.com:443/lapce/lapce.git",
            "work:lapce/lapce.git",
            "git@over-443:lapce/lapce",
        ] {
            assert_eq!(of(url), same, "{url}");
        }
        let other = Some("git.example.com/a/b.c".to_string());
        assert_eq!(of("git@git.example.com:a/b.c.git"), other);
        for url in [
            "",
            "/srv/git/lapce.git",
            "../lapce",
            "C:\\code\\lapce",
            "C:/code/lapce",
            "file:///srv/lapce/lapce",
            "https://github.com/lapce",
            "https://github.com/lapce/lapce/tree",
            "https://git.example.com:8443/lapce/lapce",
            "ssh://-oProxyCommand=x/lapce/lapce",
            "-oProxyCommand=x:lapce/lapce",
            "git@github.com:lapce/$(x)",
            "ext::sh -c x",
            "-x:lapce/lapce",
            "ssh://-x/lapce/lapce",
            "http://github.localhost/lapce/lapce",
            "https://api.github.localhost/lapce/lapce",
            "developer:lapce/lapce",
        ] {
            assert_eq!(of(url), None, "{url}");
        }
        let is_option = |name: &String| name.starts_with('-');
        assert!(!ssh.known.keys().any(is_option), "ssh was asked");
    }

    #[test]
    fn remotes_are_those_that_git_resolves() {
        let mut repo = Repo::new();
        repo.git("config url.https://github.com/.insteadOf gh:");
        repo.git("remote add upstream gh:lapce/lapce");
        repo.git("remote add origin git@github.com:me/lapce.git");
        repo.git("remote add again https://github.com/LAPCE/lapce.git");
        repo.git("remote add disk /srv/lapce/lapce");
        let git = Repository::open(&repo.root).unwrap();
        let found = repositories(&git, &mut ssh(&[])).unwrap();
        let found = found
            .iter()
            .map(|of| (of.repository.key(), of.remotes.clone()));
        let of = |key: &str, remotes: &[&str]| {
            let remotes = remotes.iter().map(|name| name.to_string());
            (key.to_string(), remotes.collect::<Vec<_>>())
        };
        assert_eq!(
            found.collect::<Vec<_>>(),
            [
                of("github.com/me/lapce", &["origin"]),
                of("github.com/lapce/lapce", &["again", "upstream"]),
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_name_of_sshs_own_config_is_resolved_by_ssh() {
        let folder = tempfile::tempdir().unwrap();
        let config = folder.path().join("config");
        std::fs::write(&config, "Host work\n  HostName ssh.github.com\n").unwrap();
        let mut ssh = SshHosts {
            config: Some(config),
            ..SshHosts::default()
        };
        let of = repository_from_url("git@work:lapce/lapce", &mut ssh).unwrap();
        assert_eq!(of.key(), "github.com/lapce/lapce");
    }

    #[test]
    fn ssh_hosts_ask_command_terminates_options_and_rejects_dash_prefixed_names() {
        let ssh = SshHosts::default();
        let cmd = ssh.ask_command("work").unwrap();
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(args, ["-G", "--", "work"]);
        for bad in ["", "-V", "-oProxyCommand=id", "work host", "work\n-V"] {
            assert!(
                ssh.ask_command(bad).is_none(),
                "expected None for `{bad:?}`"
            );
        }
    }

    #[test]
    fn a_number_is_one_that_can_be_asked_for() {
        assert_eq!(
            number_from_head("refs/pull/2147483647/head"),
            Some(2147483647)
        );
        for head in [
            "refs/pull/2147483648/head",
            "refs/pull/-1/head",
            "refs/pull/1/merge",
        ] {
            assert_eq!(number_from_head(head), None, "{head}");
        }
    }

    #[test]
    fn a_branch_is_asked_for_by_what_it_follows() {
        let mut repo = Repo::new();
        repo.git("remote add origin https://github.com/lapce/lapce");
        let follow = |repo: &mut Repo, name: &str, remote: &str, merge: &str| {
            repo.git(&format!("checkout -q -b {name} main"));
            repo.commit();
            repo.git(&format!("config branch.{name}.remote {remote}"));
            repo.git(&format!("config branch.{name}.merge {merge}"));
        };
        follow(&mut repo, "by-number", "origin", "refs/pull/5/head");
        let fork = "https://github.com/lapce/lapce.git";
        follow(&mut repo, "by-address", fork, "refs/pull/6/head");
        follow(&mut repo, "of-disk", "/srv/x", "refs/pull/7/head");
        follow(&mut repo, "mine", "origin", "refs/heads/theirs");
        follow(&mut repo, "from-main", "origin", "refs/heads/main");
        follow(&mut repo, "on-top", ".", "refs/heads/mine");
        follow(&mut repo, "never-pushed", "", "");
        follow(&mut repo, "of-lab", "lab", "refs/heads/of-lab");
        for (name, remote) in [
            ("main", "origin"),
            ("from-main", "origin"),
            ("on-top", "origin"),
            ("never-pushed", "disk"),
            ("of-lab", "lab"),
        ] {
            repo.git(&format!("update-ref refs/remotes/{remote}/{name} {name}"));
        }
        repo.git("remote add lab https://gitlab.example/lapce/lapce");
        repo.git("remote add disk /srv/lapce");
        repo.git("branch master main");
        let git = Repository::open(&repo.root).unwrap();
        let found = repositories(&git, &mut ssh(&[])).unwrap();
        let all = branches(&git, &found, &mut ssh(&[])).unwrap();
        let lab = GithubRepository {
            host: "gitlab.example".to_string(),
            owner: "lapce".to_string(),
            name: "lapce".to_string(),
        };
        let at_lab: Vec<_> = all.iter().flat_map(|of| of.heads_at(&lab)).collect();
        assert_eq!(at_lab, ["refs/heads/of-lab"]);
        let origin = &found[0].repository;
        // A number is that of a pull request of one repository alone.
        let fork = GithubRepository {
            owner: "me".to_string(),
            ..origin.clone()
        };
        let at_fork = all.iter().flat_map(|of| of.heads_at(&fork));
        let at_fork: Vec<_> = at_fork.collect();
        let names = ["on-top", "from-main", "theirs"];
        assert_eq!(
            at_fork,
            names.map(|name| format!("refs/heads/{name}")).each_ref()
        );
        let all = all.iter().filter_map(|of| {
            let heads: Vec<_> = of.heads_at(origin).map(String::as_str).collect();
            let of_one = of.of.as_ref().map(|of| of.key());
            (!heads.is_empty()).then(|| (heads.join(" "), of_one))
        });
        let named = |heads: &str| (heads.to_string(), None);
        let numbered = |head: &str| {
            (head.to_string(), Some("github.com/lapce/lapce".to_string()))
        };
        assert_eq!(
            all.collect::<Vec<_>>(),
            [
                named("refs/heads/on-top"),
                named("refs/heads/from-main"),
                // It was pushed, and its ref here was pruned.
                named("refs/heads/theirs"),
                numbered("refs/pull/6/head"),
                numbered("refs/pull/5/head"),
            ]
        );
    }
}
