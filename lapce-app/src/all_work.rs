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
    proxy::ProxyRpcHandler,
    source_control::{AllWork, ListedWork, ReviewBase, ReviewError, WorkId},
};

/// How often its clock goes on.
const TICK: Duration = Duration::from_secs(30);

/// A piece of work, with what is known of it from each side.
#[derive(Clone, Debug, PartialEq, Store)]
pub struct WorkRow {
    #[store(key, rename = key)]
    pub id: WorkId,
    /// What git has of it.
    pub git: Option<ListedWork>,
    /// Whether git makes a worktree of it now. `git` stays as it is until that is done, as each file
    /// that is not written yet counts as a deleted one.
    pub makes_worktree: bool,
    /// What git has of it by now, while it makes one.
    pub meanwhile: Option<ListedWork>,
}

impl WorkRow {
    fn changed(&self) -> Option<i64> {
        self.git.as_ref().map(|git| git.changed)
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
    tick: Rc<Cell<Option<Timer>>>,
    proxy: ProxyRpcHandler,
}

impl AllWorkData {
    pub fn new(cx: Scope, proxy: ProxyRpcHandler) -> Self {
        Self {
            rows: cx.enter(|| Store::new(Vec::new())),
            repository: cx.create_rw_signal(None),
            now: cx.create_rw_signal(0),
            tick: Rc::default(),
            proxy,
        }
    }

    /// Asks with the bases that `wanted` gives, and no more while it gives none.
    pub fn ask_while(
        &self,
        cx: Scope,
        wanted: impl Fn() -> Option<Vec<(WorkId, ReviewBase)>> + 'static,
    ) {
        let wanted = cx.create_memo(move |_| wanted());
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
        if let Some(work) = row.meanwhile.take() {
            row.git = Some(work);
        }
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
                let git = match row.makes_worktree {
                    true => &mut row.meanwhile,
                    false => &mut row.git,
                };
                *git = Some(work.clone());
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
                meanwhile: None,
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

    use floem::reactive::{Effect, Scope, SignalGet};
    use lapce_rpc::{
        proxy::ProxyRpcHandler,
        source_control::{
            AllWork, ChangedLines, ListedWork, ReviewBase, ReviewError, StandsOn,
            WorkId, WorkName,
        },
    };

    use super::AllWorkData;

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
    fn a_row_stays_as_it_is_while_git_makes_its_worktree() {
        let cx = Scope::new();
        let data = AllWorkData::new(cx, ProxyRpcHandler::new());
        data.receive(&all(vec![work(1), work(2)]), 1);
        let id = work(2).id;
        let git = || data.rows.by_key(id.clone()).git().get_untracked().unwrap();
        data.set_makes_worktree(&id, true);
        let mut half = work(2);
        half.worktree = Some("/half".into());
        half.changed = 2_000;
        data.receive_changes(&[half.clone()], &[], 2);
        assert_eq!(git(), work(2));
        data.receive(&all(vec![half.clone(), work(1)]), 3);
        assert_eq!(git(), work(2));
        assert_eq!(data.rows.keys(), [work(1).id, id.clone()]);
        data.set_makes_worktree(&id, false);
        assert_eq!(git(), half, "nothing else tells of it");
        assert_eq!(data.rows.keys(), [id.clone(), work(1).id]);
        data.receive_changes(&[work(2)], &[], 4);
        assert_eq!(git(), work(2));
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
