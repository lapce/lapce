//! Which pull request is that of a branch.

use std::{cmp::Reverse, collections::HashMap};

use git2::{Oid, Repository};
use lapce_rpc::github::{FromGithub, OfBranch, PullRequest, PullRequestState};

use super::remotes::{Branch, number_of};

type Found<'a> = (&'a FromGithub, &'a PullRequest);

/// For each of `branches` that has one the pull request among `told`. One is that of one branch
/// alone, the nearest: one that goes by its number or has its head's name, then one at its head,
/// then the latest.
pub(super) fn matched(
    repo: &Repository,
    branches: &[Branch],
    told: &[FromGithub],
) -> Vec<OfBranch> {
    let mut nearest = HashMap::new();
    for (place, branch) in branches.iter().enumerate() {
        let Some((from, of)) = pull_request_of(repo, branch, told) else {
            continue;
        };
        let own = branch.name.strip_prefix("refs/heads/");
        let is_its = branch.of.is_some() || own == Some(&of.head);
        let is_at_head = branch.commit == of.head_commit;
        // The latest is the first of them.
        let near = (is_its, is_at_head, Reverse(place));
        let known = nearest.entry((&from.repository, of.number));
        let known = known.or_insert((near, branch, (from, of)));
        if known.0 < near {
            *known = (near, branch, (from, of));
        }
    }
    let mut all: Vec<_> = nearest.into_values().collect();
    all.sort_by_key(|((.., place), ..)| Reverse(*place));
    let of = |(_, branch, found): (_, &Branch, Found)| OfBranch {
        branch: branch.name.clone(),
        repository: found.0.repository.clone(),
        number: found.1.number,
        not_pushed: not_pushed(repo, branch, told, found),
    };
    all.into_iter().map(of).collect()
}

/// The one whose number the branch follows, else that of the branch that it follows, else the one of
/// its name that it was pushed to or whose last commit it has. An open one goes before the others,
/// then the latest.
fn pull_request_of<'a>(
    repo: &Repository,
    branch: &Branch,
    told: &'a [FromGithub],
) -> Option<Found<'a>> {
    let all = || {
        let of = |from: &'a FromGithub| {
            from.pull_requests.iter().map(move |of| (from, of))
        };
        told.iter().flat_map(of)
    };
    let best = |is_it: &dyn Fn(&Found) -> bool| {
        let found = all().filter(is_it);
        found.max_by_key(|(_, of)| (of.state == PullRequestState::Open, of.updated))
    };
    if let Some(only) = &branch.of {
        let number = branch.heads.first().and_then(|head| number_of(&head.name));
        return best(&|(from, of)| {
            from.repository == *only && Some(of.number) == number
        });
    }
    let own = branch.name.strip_prefix("refs/heads/")?;
    let is_followed = |(from, of): &Found| {
        branch.follows.as_ref().is_some_and(|(repository, name)| {
            of.head == *name && is_of(from, of, repository)
        })
    };
    let was_pushed_to = |(from, of): &Found| {
        of.head == own && pushed(repo, told, (from, of)).next().is_some()
    };
    let has_its_commit = |(_, of): &Found| {
        let is_in = || {
            let [head, tip] = [&of.head_commit, &branch.commit]
                .map(|commit| Oid::from_str(commit).ok());
            let (head, tip) = (head?, tip?);
            Some(head == tip || repo.graph_descendant_of(tip, head).ok()?)
        };
        of.head == own && is_in() == Some(true)
    };
    let follows_its_name =
        branch.follows.as_ref().is_some_and(|(_, name)| name == own);
    let followed = || best(&is_followed);
    let of_its_name = || best(&was_pushed_to).or_else(|| best(&has_its_commit));
    // One that was begun from another's branch follows that one still once it was pushed under its
    // own name.
    match follows_its_name {
        true => followed().or_else(of_its_name),
        false => of_its_name().or_else(followed),
    }
}

/// Whether the head is in `repository`.
fn is_of(
    from: &FromGithub,
    of: &PullRequest,
    repository: &lapce_rpc::github::GithubRepository,
) -> bool {
    let name = format!("{}/{}", repository.owner, repository.name);
    from.repository.host == repository.host
        && of
            .head_repository
            .as_ref()
            .is_some_and(|head| head.eq_ignore_ascii_case(&name))
}

/// What this clone knows of the head in the repository that it is in, by each remote that is that.
fn pushed<'a>(
    repo: &'a Repository,
    told: &'a [FromGithub],
    (from, of): Found<'a>,
) -> impl Iterator<Item = Oid> + 'a {
    let its = told
        .iter()
        .filter(move |other| is_of(from, of, &other.repository));
    its.flat_map(|other| &other.remotes)
        .filter_map(move |remote| {
            let name = format!("refs/remotes/{remote}/{}", of.head);
            repo.refname_to_id(&name).ok()
        })
}

/// By what was pushed as this clone knows it or by the commit that GitHub has. Either can be the
/// older one.
fn not_pushed(
    repo: &Repository,
    branch: &Branch,
    told: &[FromGithub],
    found: Found,
) -> Option<usize> {
    let tip = Oid::from_str(&branch.commit).ok()?;
    let at_github = Oid::from_str(&found.1.head_commit).ok();
    let known = pushed(repo, told, found).chain(at_github);
    let counts = known.filter_map(|commit| {
        let (ahead, _) = repo.graph_ahead_behind(tip, commit).ok()?;
        Some(ahead)
    });
    counts.min()
}

#[cfg(test)]
mod tests {
    use git2::Repository;
    use lapce_rpc::github::{
        Checks, FromGithub, GithubRepository, PullRequest, PullRequestState,
    };

    use super::matched;
    use crate::{
        github::remotes::{SshHosts, branches, repositories},
        piece_of_work::tests::Repo,
    };

    fn of(number: u64, head: &str, commit: &str, by: &str) -> PullRequest {
        PullRequest {
            number,
            url: String::new(),
            title: String::new(),
            state: PullRequestState::Open,
            is_draft: false,
            author: None,
            head: head.to_string(),
            head_commit: commit.to_string(),
            head_repository: Some(format!("{by}/lapce")),
            head_owner: Some(by.to_string()),
            base: "main".to_string(),
            base_commit: String::new(),
            is_from_another: by != "lapce",
            lines: None,
            updated: number as i64,
            checks: Checks::default(),
            asks_review: false,
            is_reviewed: false,
        }
    }

    fn told(remotes: &[(&str, &str)], all: Vec<PullRequest>) -> Vec<FromGithub> {
        let from = |(name, owner): &(&str, &str)| FromGithub {
            repository: GithubRepository {
                host: "github.com".to_string(),
                owner: owner.to_string(),
                name: "lapce".to_string(),
            },
            remotes: vec![name.to_string()],
            parent: None,
            login: None,
            default_branch: None,
            open: None,
            pull_requests: Vec::new(),
            answered: None,
            error: None,
        };
        let mut told: Vec<_> = remotes.iter().map(from).collect();
        told[0].pull_requests = all;
        told
    }

    /// Each branch with its number and what is not pushed.
    fn found(repo: &Repo, told: &[FromGithub]) -> Vec<String> {
        let git = Repository::open(&repo.root).unwrap();
        let mut ssh = SshHosts::default();
        let found = repositories(&git, &mut ssh).unwrap();
        let branches = branches(&git, &found, &mut ssh).unwrap();
        let mut found: Vec<_> = matched(&git, &branches, told)
            .into_iter()
            .map(|of| {
                let name = of.branch.strip_prefix("refs/heads/").unwrap();
                format!("{name} #{} {:?}", of.number, of.not_pushed)
            })
            .collect();
        found.sort();
        found
    }

    fn work(repo: &mut Repo, name: &str) -> String {
        repo.git(&format!("checkout -q -b {name} main"));
        repo.commit()
    }

    fn follow(repo: &mut Repo, name: &str, remote: &str, merge: &str) {
        repo.git(&format!("config branch.{name}.remote {remote}"));
        repo.git(&format!("config branch.{name}.merge {merge}"));
    }

    const LAPCE: &str = "https://github.com/lapce/lapce";
    const NONE: &str = "1234567890123456789012345678901234567890";

    #[test]
    fn a_pull_request_belongs_to_a_branch_in_four_ways() {
        let mut repo = Repo::new();
        repo.git(&format!("remote add origin {LAPCE}"));
        repo.git("remote add me git@github.com:me/lapce.git");
        for name in ["number", "remote", "address", "strange", "patch-1"] {
            work(&mut repo, name);
        }
        let named = work(&mut repo, "named");
        repo.commit();
        follow(&mut repo, "number", "origin", "refs/pull/1/head");
        follow(&mut repo, "remote", "me", "refs/heads/theirs");
        let address = "https://github.com/other/lapce.git";
        follow(&mut repo, "address", address, "refs/heads/address");
        let all = vec![
            of(1, "x", NONE, "other"),
            of(2, "theirs", NONE, "me"),
            of(3, "address", NONE, "other"),
            of(4, "named", &named, "gone"),
            // A stranger's of the same name.
            of(5, "patch-1", NONE, "stranger"),
            of(6, "theirs", NONE, "stranger"),
        ];
        let told = told(&[("origin", "lapce"), ("me", "me")], all);
        let expected = ["address #3 None", "named #4 Some(1)", "number #1 None"];
        let expected = [&expected[..], &["remote #2 None"]].concat();
        assert_eq!(found(&repo, &told), expected);
    }

    #[test]
    fn a_branch_pushed_without_following_keeps_its_own() {
        let mut repo = Repo::new();
        repo.git(&format!("remote add origin {LAPCE}"));
        let pushed = work(&mut repo, "work");
        repo.git(&format!("update-ref refs/remotes/origin/work {pushed}"));
        work(&mut repo, "patch-1");
        repo.git("update-ref refs/remotes/origin/patch-1 patch-1");
        repo.git("checkout -q work");
        let told = |commit: &str| {
            // A stranger's of the same name is in another repository.
            let theirs = of(5, "patch-1", NONE, "stranger");
            let all = vec![of(1, "work", commit, "lapce"), theirs];
            told(&[("origin", "lapce")], all)
        };
        assert_eq!(found(&repo, &told(&pushed)), ["work #1 Some(0)"]);
        repo.commit();
        assert_eq!(found(&repo, &told(&pushed)), ["work #1 Some(1)"]);
        // In the place of what was pushed, as an amend puts it.
        repo.git("reset -q --hard main");
        let other = repo.commit();
        assert_eq!(found(&repo, &told(&pushed)), ["work #1 Some(1)"]);
        assert_eq!(found(&repo, &told(NONE)), ["work #1 Some(1)"]);
        repo.commit();
        // GitHub has it, and this clone does not know that.
        assert_eq!(found(&repo, &told(&other)), ["work #1 Some(1)"]);
        repo.git(&format!("update-ref refs/remotes/origin/work {other}"));
        assert_eq!(found(&repo, &told(NONE)), ["work #1 Some(1)"], "fetched");
        repo.git("branch -q -m work another");
        assert!(found(&repo, &told(NONE)).is_empty(), "by its name alone");
    }

    #[test]
    fn an_open_one_goes_before_the_latest() {
        let mut repo = Repo::new();
        repo.git(&format!("remote add origin {LAPCE}"));
        let tip = work(&mut repo, "work");
        repo.git("branch also work");
        let mut merged = of(9, "work", &tip, "lapce");
        merged.state = PullRequestState::Merged;
        let mut all = vec![
            of(7, "work", &tip, "lapce"),
            merged.clone(),
            of(3, "work", &tip, "lapce"),
        ];
        let origin = [("origin", "lapce")];
        let of_all = |all: &Vec<PullRequest>| told(&origin, all.clone());
        assert_eq!(found(&repo, &of_all(&all)), ["work #7 Some(0)"]);
        all.retain(|of| of.number == 9);
        assert_eq!(found(&repo, &of_all(&all)), ["work #9 Some(0)"]);
    }

    #[test]
    fn it_is_that_of_the_nearest_branch_alone() {
        let mut repo = Repo::new();
        repo.git(&format!("remote add origin {LAPCE}"));
        let head = work(&mut repo, "below");
        for name in ["first", "second"] {
            repo.git(&format!("checkout -q -b {name} below"));
            repo.commit();
            follow(&mut repo, name, "origin", "refs/heads/below");
        }
        let all = vec![of(1, "below", &head, "lapce")];
        let told = told(&[("origin", "lapce")], all);
        assert_eq!(found(&repo, &told), ["below #1 Some(0)"]);
        repo.git("branch -q -D below");
        assert_eq!(found(&repo, &told), ["second #1 Some(1)"], "the latest");
        repo.git(&format!("branch -q -f first {head}"));
        assert_eq!(found(&repo, &told), ["first #1 Some(0)"], "at its head");
        work(&mut repo, "number");
        follow(&mut repo, "number", "origin", "refs/pull/1/head");
        assert_eq!(found(&repo, &told), ["number #1 Some(1)"]);
    }

    #[test]
    fn one_begun_from_another_branch_has_its_own() {
        let mut repo = Repo::new();
        repo.git(&format!("remote add origin {LAPCE}"));
        let below = work(&mut repo, "below");
        repo.git("checkout -q -b work below");
        let tip = repo.commit();
        follow(&mut repo, "work", "origin", "refs/heads/below");
        let all = vec![
            of(8, "below", &below, "lapce"),
            of(4, "work", &tip, "lapce"),
        ];
        let told = told(&[("origin", "lapce")], all);
        let expected = ["below #8 Some(0)", "work #4 Some(0)"];
        assert_eq!(found(&repo, &told), expected);
    }

    #[test]
    fn what_is_not_pushed_is_counted_by_what_this_clone_has_pushed() {
        let mut repo = Repo::new();
        repo.git(&format!("remote add origin {LAPCE}"));
        let first = work(&mut repo, "work");
        repo.commit();
        let second = repo.commit();
        repo.commit();
        repo.git(&format!("update-ref refs/remotes/origin/work {second}"));
        // GitHub was asked before the push.
        let told =
            told(&[("origin", "lapce")], vec![of(1, "work", &first, "lapce")]);
        assert_eq!(found(&repo, &told), ["work #1 Some(1)"]);
        // It was pushed by address, so the ref is the older one.
        let last = repo.commit();
        let by_address =
            self::told(&[("origin", "lapce")], vec![of(1, "work", &last, "lapce")]);
        assert_eq!(found(&repo, &by_address), ["work #1 Some(0)"]);
        repo.git("reset -q --hard HEAD~1");
        repo.git("update-ref -d refs/remotes/origin/work");
        assert_eq!(found(&repo, &told), ["work #1 Some(3)"]);
    }
}
