//! The work there is in the repository of a window tab: its branches and its worktrees.

use std::{
    cell::Cell,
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
    github::{FromGithub, GithubRepository, PullRequest},
    proxy::ProxyRpcHandler,
    source_control::{AllWork, ListedWork, ReviewBase, ReviewError, WorkId},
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

/// A piece of work, with what is known of it from each side.
#[derive(Clone, Debug, PartialEq, Store)]
pub struct WorkRow {
    #[store(key, rename = key)]
    pub id: WorkId,
    /// What git has of it.
    pub git: Option<ListedWork>,
    /// Whether this tab has git make a worktree of it now.
    pub makes_worktree: bool,
}

impl WorkRow {
    fn changed(&self) -> Option<i64> {
        self.git.as_ref().map(|git| git.changed)
    }
}

/// A pull request by the repository that it is made to and its number.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PullRequestId {
    pub repository: GithubRepository,
    pub number: u64,
}

#[derive(Clone, Debug, PartialEq, Store)]
pub struct PullRequestRow {
    #[store(key, rename = key)]
    pub id: PullRequestId,
    pub of: PullRequest,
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
    pub pull_requests: Store<Vec<PullRequestRow>>,
    /// The repositories at GitHub, without their pull requests, which are in the rows.
    pub github: RwSignal<Vec<FromGithub>>,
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
            pull_requests: cx.enter(|| Store::new(Vec::new())),
            github: cx.create_rw_signal(Vec::new()),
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
        let rows = self.pull_requests;
        let has_running = cx.create_memo(move |_| {
            rows.with(|rows| rows.iter().any(|row| row.of.checks.running > 0))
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

    pub(crate) fn receive_from_github(&self, repositories: &[FromGithub]) {
        let rows = repositories.iter().flat_map(|from| {
            from.pull_requests.iter().map(|of| PullRequestRow {
                id: PullRequestId {
                    repository: from.repository.clone(),
                    number: of.number,
                },
                of: of.clone(),
            })
        });
        self.pull_requests.patch(rows.collect());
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
        let row = self.rows.by_key(id.clone());
        row.makes_worktree().try_get_untracked() == Some(true)
    }

    pub(crate) fn set_makes_worktree(&self, id: &WorkId, makes: bool) {
        let mut rows = self.rows.with_untracked(Vec::clone);
        let Some(row) = rows.iter_mut().find(|row| row.id == *id) else {
            return;
        };
        row.makes_worktree = makes;
        self.show(rows);
    }

    pub(crate) fn receive(&self, all: &Result<AllWork, ReviewError>, now: i64) {
        let (list, repository) = match all {
            Ok(all) => (&all.list[..], Ok(all.repository.clone())),
            Err(err) => (&[][..], Err(err.clone())),
        };
        self.now.set(now);
        self.put(list, |_| false);
        if self
            .repository
            .with_untracked(|known| *known != Some(repository.clone()))
        {
            self.repository.set(Some(repository));
        }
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
        let mut rows = self.rows.with_untracked(Vec::clone);
        rows.retain_mut(|row| match new.remove(&row.id) {
            Some(work) => {
                row.git = Some(work.clone());
                true
            }
            None => stays(&row.id),
        });
        // In the order they came, as those of one time keep theirs.
        rows.extend(list.iter().filter(|work| new.contains_key(&work.id)).map(
            |work| WorkRow {
                id: work.id.clone(),
                git: Some(work.clone()),
                makes_worktree: false,
            },
        ));
        self.show(rows);
    }

    fn show(&self, mut rows: Vec<WorkRow>) {
        rows.sort_by_key(|row| Reverse(row.changed()));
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
        proxy::{ProxyNotification, ProxyRpc, ProxyRpcHandler},
        source_control::{
            AllWork, ChangedLines, ListedWork, ReviewBase, ReviewError, StandsOn,
            WorkId, WorkName,
        },
    };

    use super::{AllWorkData, Sight};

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
        assert_eq!(data.rows.keys()[..2], [work(50).id, work(0).id]);
        runs.borrow_mut().clear();

        data.receive_changes(&[work(200)], &[work(1).id], 5);
        assert!(runs.borrow().is_empty(), "{:?}", runs.borrow());
        assert_eq!(data.rows.keys().len(), 100);
        assert!(!data.rows.contains_key(&work(1).id));
        assert_eq!(data.rows.keys().last(), Some(&work(200).id));
        cx.dispose();
    }

    #[test]
    fn news_of_a_row_does_not_end_the_making_of_its_worktree() {
        let cx = Scope::new();
        let data = AllWorkData::new(cx, ProxyRpcHandler::new());
        data.receive(&all(vec![work(1), work(2)]), 1);
        let id = work(2).id;
        let now = || {
            let row = data.rows.by_key(id.clone()).get_untracked();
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
