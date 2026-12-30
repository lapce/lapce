//! The work there is in the repository of a window tab: its branches and its worktrees.

use std::{
    cell::{Cell, RefCell},
    cmp::Reverse,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

use floem::{
    Timer,
    reactive::{RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
};
use floem_store::Store;
use lapce_rpc::{
    github::{
        FromGithub, GithubRepository, OfBranch, PullRequest, PullRequestState,
    },
    proxy::ProxyRpcHandler,
    source_control::{
        AllWork, ListedWork, ReviewBase, ReviewError, WorkId, WorkName,
    },
};

/// How often its clock goes on.
const TICK: Duration = Duration::from_secs(30);

/// How often GitHub is asked while checks run.
const WHILE_CHECKS_RUN: Duration = Duration::from_secs(60);

/// How often it is seen to whether a window behind another app shows.
const LOOK_OUT: Duration = Duration::from_secs(5);

/// How the list is seen.
#[derive(Clone, Debug, PartialEq)]
pub enum Sight {
    Front,
    /// Perhaps, as the window is behind another app.
    Behind,
    No,
}

/// What a row stands for: work that the clone has, or a pull request without a branch here.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RowId {
    Work(WorkId),
    PullRequest(PullRequestId),
}

/// A pull request by the repository that it is made to and its number.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PullRequestId {
    pub repository: GithubRepository,
    pub number: u64,
}

/// The pull request of a row.
#[derive(Clone, Debug, PartialEq)]
pub struct PullRequestOfRow {
    pub of: PullRequest,
    /// Whether it is by who is signed in there.
    pub is_own: bool,
    /// Whether its base is another branch than the default one.
    pub is_on_another: bool,
    /// How many commits of the branch it does not have, as far as that is known.
    pub not_pushed: Option<usize>,
    /// Its branch here, by its short name. It has a row of its own if it has commits.
    pub branch: Option<String>,
}

/// A piece of work, with what is known of it from each side.
#[derive(Clone, Debug, PartialEq, Store)]
pub struct WorkRow {
    #[store(key, rename = key)]
    pub id: RowId,
    /// What git has of it.
    pub git: Option<ListedWork>,
    pub pull_request: Option<PullRequestOfRow>,
    /// Whether this tab has git make a worktree of it now.
    pub makes_worktree: bool,
}

impl WorkRow {
    /// By the later of its own last change and that of its pull request.
    pub fn changed(&self) -> Option<i64> {
        let of_git = self.git.as_ref().map(|git| git.changed);
        of_git.max(self.pull_request.as_ref().map(|pr| pr.of.updated))
    }

    /// Whether it is merged or closed, with nothing in it that came after.
    pub fn is_done(&self) -> bool {
        let is_merged = self.git.as_ref().is_some_and(|git| git.is_merged);
        let Some(pr) = &self.pull_request else {
            return is_merged;
        };
        let has_changes = self.git.as_ref().is_some_and(|git| git.has_changes);
        // A squash is known to GitHub alone.
        pr.of.state != PullRequestState::Open
            && (is_merged || !has_changes && pr.not_pushed.unwrap_or(0) == 0)
    }

    pub fn is_closed(&self) -> bool {
        let state = self.pull_request.as_ref().map(|pr| pr.of.state);
        state == Some(PullRequestState::Closed)
    }
}

/// What each side has told last.
#[derive(Default)]
struct Told {
    work: Vec<ListedWork>,
    github: Vec<FromGithub>,
    /// Those of the branches that are here.
    of_branches: Vec<OfBranch>,
    makes_worktree: HashSet<WorkId>,
}

impl Told {
    fn rows(&self) -> Vec<WorkRow> {
        let all: HashMap<_, _> = self
            .github
            .iter()
            .flat_map(|from| from.pull_requests.iter().map(move |of| (from, of)))
            .map(|(from, of)| {
                let repository = from.repository.clone();
                let number = of.number;
                (PullRequestId { repository, number }, (from, of))
            })
            .collect();
        let of_row = |id: &PullRequestId, not_pushed| {
            let (from, of) = all.get(id)?;
            Some(PullRequestOfRow {
                of: (*of).clone(),
                is_own: of.author.is_some() && of.author == from.login,
                is_on_another: from
                    .default_branch
                    .as_ref()
                    .is_some_and(|default| *default != of.base),
                not_pushed,
                branch: None,
            })
        };
        let of_branches: HashMap<_, _> = self
            .of_branches
            .iter()
            .map(|of| {
                let id = PullRequestId {
                    repository: of.repository.clone(),
                    number: of.number,
                };
                (&of.branch, (id, of.not_pushed))
            })
            .collect();
        let mut has_a_branch = HashSet::new();
        let mut rows: Vec<_> = self
            .work
            .iter()
            .map(|work| {
                let of_it = match &work.name {
                    WorkName::Branch(name) => of_branches.get(name),
                    WorkName::Commit(_) => None,
                };
                let pull_request =
                    of_it.and_then(|(id, not_pushed)| of_row(id, *not_pushed));
                has_a_branch.extend(of_it.map(|(id, _)| id));
                WorkRow {
                    id: RowId::Work(work.id.clone()),
                    git: Some(work.clone()),
                    pull_request,
                    makes_worktree: self.makes_worktree.contains(&work.id),
                }
            })
            .collect();
        let others = all.keys().filter(|id| !has_a_branch.contains(id));
        rows.extend(others.filter_map(|id| {
            let its = self
                .of_branches
                .iter()
                .find(|of| of.number == id.number && of.repository == id.repository);
            let mut pr = of_row(id, its.and_then(|of| of.not_pushed))?;
            pr.branch = its.map(|of| {
                let name = of.branch.strip_prefix("refs/heads/");
                name.unwrap_or(&of.branch).to_string()
            });
            let is_wanted = pr.is_own || pr.of.asks_review || pr.of.is_reviewed;
            (is_wanted && pr.of.state == PullRequestState::Open).then(|| WorkRow {
                id: RowId::PullRequest(id.clone()),
                git: None,
                pull_request: Some(pr),
                makes_worktree: false,
            })
        }));
        rows
    }
}

#[derive(Clone)]
pub struct AllWorkData {
    /// The newest first. A row that is the same runs nothing when others change.
    pub rows: Store<Vec<WorkRow>>,
    /// The repository of all of it, or why there is none. None till it is told.
    pub repository: RwSignal<Option<Result<PathBuf, ReviewError>>>,
    /// The clock of the repository's machine, in seconds since 1970. It goes on by half minutes
    /// while the work is asked for.
    pub now: RwSignal<i64>,
    /// The repositories at GitHub, without their pull requests, some of which are in the rows.
    pub github: RwSignal<Vec<FromGithub>>,
    told: Rc<RefCell<Told>>,
    tick: Rc<Cell<Option<Timer>>>,
    asks_again: Rc<Cell<Option<Timer>>>,
    /// Whether the window was covered, hidden or out on a side when that was last seen to.
    is_covered: RwSignal<bool>,
    /// The two timers that see to it: one for the next frame, and one for its absence.
    look_out: Rc<Cell<Option<[Timer; 2]>>>,
    proxy: ProxyRpcHandler,
}

impl AllWorkData {
    pub fn new(cx: Scope, proxy: ProxyRpcHandler) -> Self {
        Self {
            rows: cx.enter(|| Store::new(Vec::new())),
            repository: cx.create_rw_signal(None),
            now: cx.create_rw_signal(0),
            github: cx.create_rw_signal(Vec::new()),
            told: Rc::default(),
            tick: Rc::default(),
            asks_again: Rc::default(),
            is_covered: cx.create_rw_signal(false),
            look_out: Rc::default(),
            proxy,
        }
    }

    /// Asks with `bases` while the list is in sight, and no more while it is not.
    pub fn ask_while(
        &self,
        cx: Scope,
        sight: impl Fn() -> Sight + 'static,
        bases: impl Fn() -> Vec<(WorkId, ReviewBase)> + 'static,
    ) {
        let sight = cx.create_memo(move |_| sight());
        let is_covered = self.is_covered;
        let wanted = cx.create_memo(move |_| {
            let is_seen = match sight.get() {
                Sight::Front => true,
                Sight::Behind => !is_covered.get(),
                Sight::No => false,
            };
            is_seen.then(&bases)
        });
        let data = self.clone();
        cx.create_effect(move |was_asked: Option<bool>| {
            let bases = wanted.get();
            let is_asked = bases.is_some();
            match bases {
                Some(bases) => data.ask(bases),
                None if was_asked == Some(true) => data.ask_no_more(),
                None => {}
            }
            is_asked
        });
        // After the first question, which makes what is told of it.
        let data = self.clone();
        cx.create_effect(move |before: Option<Sight>| {
            let sight = sight.get();
            data.look_out_no_more();
            is_covered.set(false);
            if sight == Sight::Behind {
                data.proxy.look_seldom(true);
                data.look_out();
            } else if before == Some(Sight::Behind) {
                data.proxy.look_seldom(false);
            }
            sight
        });
    }

    /// Sees to it whether the window shows: one that does not has no frames.
    fn look_out(&self) {
        let has_frame = Rc::new(Cell::new(false));
        let (data, has_it) = (self.clone(), has_frame.clone());
        let frame = Timer::next_frame(move || {
            has_it.set(true);
            if data.is_covered.get_untracked() {
                data.is_covered.set(false);
                data.look_out();
            }
        });
        let data = self.clone();
        let rest = Timer::after(LOOK_OUT, move || match has_frame.get() {
            true => data.look_out(),
            // The frame that is still to come says that it shows again.
            false => data.is_covered.set(true),
        });
        self.look_out.set(Some([frame, rest]));
    }

    fn look_out_no_more(&self) {
        for timer in self.look_out.take().into_iter().flatten() {
            timer.cancel();
        }
    }

    /// Asks GitHub as `is_seen` begins to say so, and then once a minute while checks run.
    pub fn ask_github_while(&self, cx: Scope, is_seen: impl Fn() -> bool + 'static) {
        let is_seen = cx.create_memo(move |_| is_seen());
        let rows = self.rows;
        let has_running = cx.create_memo(move |_| {
            let runs = |row: &WorkRow| {
                let pr = row.pull_request.as_ref();
                pr.is_some_and(|pr| pr.of.checks.running > 0)
            };
            rows.with(|rows| rows.iter().any(runs))
        });
        let proxy = self.proxy.clone();
        cx.create_effect(move |_| {
            if is_seen.get() {
                proxy.ask_github();
            }
        });
        let data = self.clone();
        cx.create_effect(move |_| {
            if is_seen.get() && has_running.get() {
                data.ask_github_later();
            } else if let Some(timer) = data.asks_again.take() {
                timer.cancel();
            }
        });
    }

    fn ask_github_later(&self) {
        let data = self.clone();
        let timer = Timer::after(WHILE_CHECKS_RUN, move || {
            // The window tab can be closed by then.
            if data.github.try_with_untracked(|github| github.is_some()) {
                data.proxy.ask_github();
                data.ask_github_later();
            }
        });
        if let Some(before) = self.asks_again.replace(Some(timer)) {
            before.cancel();
        }
    }

    pub(crate) fn receive_from_github(
        &self,
        repositories: &[FromGithub],
        of_branches: &[OfBranch],
    ) {
        {
            let mut told = self.told.borrow_mut();
            told.github = repositories.to_vec();
            told.of_branches = of_branches.to_vec();
        }
        self.show();
        let without = |from: &FromGithub| FromGithub {
            pull_requests: Vec::new(),
            ..from.clone()
        };
        let github: Vec<_> = repositories.iter().map(without).collect();
        if self.github.with_untracked(|known| *known != github) {
            self.github.set(github);
        }
    }

    fn go_on(&self) {
        let data = self.clone();
        let tick = Timer::after(TICK, move || {
            data.now.update(|now| *now += TICK.as_secs() as i64);
            data.go_on();
        });
        if let Some(before) = self.tick.replace(Some(tick)) {
            before.cancel();
        }
    }

    /// Has it told, now and as it changes, with the bases that a person chose. Each look costs the
    /// machine of the repository something, so [`Self::ask_no_more`] while nobody sees it.
    pub fn ask(&self, bases: Vec<(WorkId, ReviewBase)>) {
        self.proxy.list_work(Some(bases));
        self.go_on();
    }

    /// What is known stays.
    pub fn ask_no_more(&self) {
        self.proxy.list_work(None);
        if let Some(tick) = self.tick.take() {
            tick.cancel();
        }
    }

    pub(crate) fn makes_worktree_of(&self, id: &WorkId) -> bool {
        self.told.borrow().makes_worktree.contains(id)
    }

    pub(crate) fn set_makes_worktree(&self, id: &WorkId, makes: bool) {
        {
            let of = &mut self.told.borrow_mut().makes_worktree;
            match makes {
                true => of.insert(id.clone()),
                false => of.remove(id),
            };
        }
        self.show();
    }

    pub(crate) fn receive(&self, all: &Result<AllWork, ReviewError>, now: i64) {
        let (list, repository) = match all {
            Ok(all) => (&all.list[..], Ok(all.repository.clone())),
            Err(err) => (&[][..], Err(err.clone())),
        };
        self.now.set(now);
        let is_new = self
            .repository
            .with_untracked(|known| *known != Some(repository.clone()));
        // Without it there are no rows.
        if is_new {
            self.repository.set(Some(repository));
        }
        self.put(list, |_| false);
    }

    pub(crate) fn receive_changes(
        &self,
        changed: &[ListedWork],
        gone: &[WorkId],
        now: i64,
    ) {
        let gone: HashSet<_> = gone.iter().collect();
        self.now.set(now);
        self.put(changed, |id| !gone.contains(id));
    }

    /// Puts `list` onto what is there, of which the rest stays that `stays`.
    fn put(&self, list: &[ListedWork], stays: impl Fn(&WorkId) -> bool) {
        let mut new: HashMap<_, _> =
            list.iter().map(|work| (&work.id, work)).collect();
        self.told.borrow_mut().work.retain_mut(|work| {
            if let Some(newer) = new.remove(&work.id) {
                *work = newer.clone();
                return true;
            }
            stays(&work.id)
        });
        let new = list.iter().filter(|work| new.contains_key(&work.id));
        self.told.borrow_mut().work.extend(new.cloned());
        self.show();
    }

    fn show(&self) {
        // A pull request would stand alone till its branch is told of.
        let is_told = |known: &Option<Result<_, _>>| matches!(known, Some(Ok(_)));
        let mut rows = match self.repository.with_untracked(is_told) {
            true => self.told.borrow().rows(),
            false => Vec::new(),
        };
        // Those of one time keep the places that they had.
        let places: HashMap<_, _> = self.rows.with_untracked(|rows| {
            rows.iter()
                .enumerate()
                .map(|(at, row)| (row.id.clone(), at))
                .collect()
        });
        rows.sort_by_cached_key(|row| {
            let place = places.get(&row.id).copied().unwrap_or(usize::MAX);
            let number = match &row.id {
                RowId::Work(_) => 0,
                RowId::PullRequest(id) => id.number,
            };
            (Reverse(row.changed()), place, Reverse(number))
        });
        self.rows.patch(rows);
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use floem::{
        headless::{HeadlessHarness, TestRoot},
        reactive::{Effect, Scope, SignalGet, SignalUpdate},
        views::Empty,
    };
    use lapce_rpc::{
        github::{
            Checks, FromGithub, GithubRepository, OfBranch, PullRequest,
            PullRequestState,
        },
        proxy::{ProxyNotification, ProxyRpc, ProxyRpcHandler},
        source_control::{
            AllWork, ChangedLines, ListedWork, ReviewBase, ReviewError, StandsOn,
            WorkId, WorkName,
        },
    };

    use super::{
        AllWorkData, PullRequestId, PullRequestOfRow, RowId, Sight, WorkRow,
    };

    fn pull_request(number: u64, author: &str) -> PullRequest {
        PullRequest {
            number,
            url: String::new(),
            title: format!("Title {number}"),
            state: PullRequestState::Open,
            is_draft: false,
            author: Some(author.to_string()),
            head: "head".to_string(),
            head_commit: String::new(),
            head_repository: None,
            head_owner: None,
            base: "main".to_string(),
            base_commit: String::new(),
            is_from_another: false,
            lines: None,
            updated: 0,
            checks: Checks::default(),
            asks_review: false,
            is_reviewed: false,
        }
    }

    fn told(pull_requests: Vec<PullRequest>) -> FromGithub {
        FromGithub {
            repository: GithubRepository {
                host: "github.com".to_string(),
                owner: "lapce".to_string(),
                name: "lapce".to_string(),
            },
            remotes: vec!["origin".to_string()],
            parent: None,
            login: Some("me".to_string()),
            default_branch: Some("main".to_string()),
            open: Some(80),
            pull_requests,
            answered: None,
            error: None,
        }
    }

    fn of_branch(n: i64, number: u64) -> OfBranch {
        OfBranch {
            branch: format!("refs/heads/b{n}"),
            repository: told(Vec::new()).repository,
            number,
            not_pushed: Some(0),
        }
    }

    /// Each as "b1 #2", or "#2" for a pull request alone.
    fn shown(data: &AllWorkData) -> Vec<String> {
        let row = |row: WorkRow| {
            let git = row.git.map(|git| git.short);
            let pr = row.pull_request.map(|pr| format!("#{}", pr.of.number));
            [git, pr]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ")
        };
        data.rows.get_untracked().into_iter().map(row).collect()
    }

    #[test]
    fn a_pull_request_is_in_the_row_of_its_branch_or_in_its_own() {
        let cx = Scope::new();
        let data = AllWorkData::new(cx, ProxyRpcHandler::new());
        let mut asked = pull_request(3, "ann");
        asked.asks_review = true;
        asked.updated = 995;
        let mut reviewed = pull_request(4, "ann");
        reviewed.is_reviewed = true;
        reviewed.updated = 985;
        let mut closed = pull_request(6, "me");
        closed.state = PullRequestState::Closed;
        let mut later = pull_request(2, "ann");
        later.updated = 2_000;
        let all = vec![
            pull_request(1, "me"),
            later,
            asked,
            reviewed,
            // It is known by the name of its branch alone.
            pull_request(5, "ann"),
            closed,
            pull_request(7, "me"),
        ];
        let of_branches = [of_branch(1, 1), of_branch(3, 2), of_branch(4, 2)];
        data.receive_from_github(&[told(all.clone())], &of_branches);
        assert!(shown(&data).is_empty(), "till the branches are told");
        data.receive(&self::all((0..5).map(work).collect()), 1);
        // 2 has changed later than its two branches.
        let expected = ["b3 #2", "b4 #2", "b0", "#3", "b1 #1", "#4", "b2", "#7"];
        assert_eq!(shown(&data), expected);
        let row = |id: RowId| data.rows.by_key(id).get_untracked();
        let of = |n: i64| row(RowId::Work(work(n).id)).pull_request.unwrap();
        assert!(of(1).is_own && !of(3).is_own);

        // Its branch has no commits of its own any more, then no branch is its, and then the
        // repository has gone.
        let alone = |number| {
            let repository = told(Vec::new()).repository;
            let row = row(RowId::PullRequest(PullRequestId { repository, number }));
            row.pull_request.unwrap().branch
        };
        data.receive_changes(&[], &[work(1).id], 2);
        assert_eq!(alone(1).as_deref(), Some("b1"));
        assert_eq!(alone(7), None);
        data.receive_from_github(&[told(all.clone())], &of_branches[1..]);
        assert_eq!(alone(1), None);
        data.receive_from_github(&[], &[]);
        assert_eq!(shown(&data), ["b0", "b2", "b3", "b4"]);
        data.receive_from_github(&[told(all)], &of_branches);
        data.receive(&Err(ReviewError::NoRepository), 3);
        assert!(shown(&data).is_empty());
        cx.dispose();
    }

    #[test]
    fn rows_of_one_time_keep_their_places() {
        let cx = Scope::new();
        let data = AllWorkData::new(cx, ProxyRpcHandler::new());
        data.receive(&all(vec![work(2), work(1)]), 1);
        assert_eq!(shown(&data), ["b1", "b2"]);
        let mut later = work(2);
        later.changed = work(1).changed;
        data.receive_changes(&[later], &[], 2);
        assert_eq!(shown(&data), ["b1", "b2"]);
        cx.dispose();
    }

    #[test]
    fn what_is_merged_or_closed_is_done_unless_something_came_after() {
        let row = |state, is_merged, has_changes, not_pushed| {
            let mut git = work(1);
            (git.is_merged, git.has_changes) = (is_merged, has_changes);
            let mut of = pull_request(1, "me");
            let pull_request = |state| {
                of.state = state;
                PullRequestOfRow {
                    of,
                    is_own: true,
                    is_on_another: false,
                    not_pushed,
                    branch: None,
                }
            };
            let row = WorkRow {
                id: RowId::Work(git.id.clone()),
                git: Some(git),
                pull_request: Option::map(state, pull_request),
                makes_worktree: false,
            };
            row.is_done()
        };
        let [open, merged, closed] = [
            PullRequestState::Open,
            PullRequestState::Merged,
            PullRequestState::Closed,
        ]
        .map(Some);
        assert!(!row(None, false, false, None));
        assert!(row(None, true, false, None));
        assert!(!row(open, true, false, Some(0)), "GitHub has it open");
        for state in [merged, closed] {
            assert!(row(state, false, false, Some(0)));
            assert!(row(state, false, false, None));
            assert!(!row(state, false, false, Some(1)), "it goes on");
            assert!(!row(state, false, true, Some(0)), "it has changes");
        }
        assert!(row(merged, true, false, Some(2)), "git knows of all of it");
    }

    fn work(n: i64) -> ListedWork {
        let name = format!("refs/heads/b{n}");
        ListedWork {
            id: WorkId::Branch(name.clone()),
            name: WorkName::Branch(name),
            short: format!("b{n}"),
            worktree: None,
            is_this_windows: false,
            title: None,
            stands_on: StandsOn {
                base: ReviewBase::Automatic,
                short: "main".to_string(),
                commit: None,
            },
            changed: 1_000 - n * 10,
            is_merged: false,
            has_changes: false,
            lines: None,
        }
    }

    fn all(list: Vec<ListedWork>) -> Result<AllWork, ReviewError> {
        Ok(AllWork {
            repository: "/repo/.git".into(),
            list,
        })
    }

    #[test]
    fn the_proxy_looks_seldom_only_while_the_window_is_behind_another_app() {
        let _harness = HeadlessHarness::new(TestRoot::new(), Empty::new());
        let cx = Scope::new();
        let proxy = ProxyRpcHandler::new();
        let data = AllWorkData::new(cx, proxy.clone());
        let sight = cx.create_rw_signal(Sight::Front);
        let told = || {
            let sent = proxy.rx().try_iter().filter_map(|sent| match sent {
                ProxyRpc::Notification(ProxyNotification::LookSeldom {
                    is_seldom,
                }) => Some(is_seldom),
                _ => None,
            });
            sent.collect::<Vec<_>>()
        };
        data.ask_while(cx, move || sight.get(), Vec::new);
        assert!(told().is_empty());
        sight.set(Sight::Behind);
        assert_eq!(told(), [true]);
        sight.set(Sight::Front);
        assert_eq!(told(), [false]);
        cx.dispose();
    }

    #[test]
    fn only_the_row_that_is_another_runs_again() {
        let cx = Scope::new();
        let data = AllWorkData::new(cx, ProxyRpcHandler::new());
        data.receive(&all((0..100).map(work).collect()), 1);
        let runs = Rc::new(RefCell::new(Vec::new()));
        let lists = Rc::new(RefCell::new(0));
        cx.enter(|| {
            let rows = data.rows;
            for id in rows.keys() {
                let runs = runs.clone();
                Effect::new(move |_| {
                    let git = rows.by_key(id.clone()).git().get().unwrap();
                    runs.borrow_mut().push(git.short);
                });
            }
            let lists = lists.clone();
            Effect::new(move |_| {
                rows.keys();
                *lists.borrow_mut() += 1;
            });
        });
        assert_eq!(runs.borrow().len(), 100);
        runs.borrow_mut().clear();

        data.receive(&all((0..100).map(work).collect()), 2);
        assert!(runs.borrow().is_empty(), "all is the same");
        let mut other = work(50);
        other.changed += 1;
        data.receive_changes(&[other.clone()], &[], 3);
        assert_eq!(*runs.borrow(), ["b50"]);
        assert_eq!(*lists.borrow(), 1, "in the same order");
        runs.borrow_mut().clear();

        other.changed = 2_000;
        other.lines = Some(ChangedLines {
            added: 1,
            removed: 0,
        });
        data.receive_changes(&[other.clone()], &[], 4);
        assert_eq!(*runs.borrow(), ["b50"], "it goes to the top");
        assert_eq!(*lists.borrow(), 2);
        assert_eq!(
            data.rows.keys()[..2],
            [50, 0].map(|n| RowId::Work(work(n).id))
        );
        runs.borrow_mut().clear();

        data.receive_changes(&[work(200)], &[work(1).id], 5);
        assert!(runs.borrow().is_empty(), "{:?}", runs.borrow());
        assert_eq!(data.rows.keys().len(), 100);
        assert!(!data.rows.contains_key(&RowId::Work(work(1).id)));
        assert_eq!(data.rows.keys().last(), Some(&RowId::Work(work(200).id)));
        cx.dispose();
    }

    #[test]
    fn news_of_a_row_does_not_end_the_making_of_its_worktree() {
        let cx = Scope::new();
        let data = AllWorkData::new(cx, ProxyRpcHandler::new());
        data.receive(&all(vec![work(1), work(2)]), 1);
        let id = work(2).id;
        let now = || {
            let row = data.rows.by_key(RowId::Work(id.clone())).get_untracked();
            (row.git.unwrap(), row.makes_worktree)
        };
        data.set_makes_worktree(&id, true);
        let mut newer = work(2);
        newer.changed = 2_000;
        data.receive_changes(&[newer.clone()], &[], 2);
        assert_eq!(now(), (newer, true));
        data.receive(&all(vec![work(1), work(2)]), 3);
        assert_eq!(now(), (work(2), true));
        data.set_makes_worktree(&id, false);
        assert_eq!(now(), (work(2), false));
        cx.dispose();
    }

    #[test]
    fn a_folder_without_a_repository_has_no_rows() {
        let cx = Scope::new();
        let data = AllWorkData::new(cx, ProxyRpcHandler::new());
        assert_eq!(data.repository.get(), None);
        data.receive(&all(vec![work(1)]), 1);
        assert_eq!(data.repository.get(), Some(Ok("/repo/.git".into())));
        data.receive(&Err(ReviewError::NoRepository), 2);
        let none = Some(Err(ReviewError::NoRepository));
        assert_eq!(data.repository.get(), none);
        assert!(data.rows.keys().is_empty());
        cx.dispose();
    }
}
