//! What the app asks for, with the machine as it is.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, SystemTime},
};

use anyhow::{Result, anyhow};
use lapce_core::directory::Directory;
use lapce_rpc::{
    clean_up::{AppHas, CleanedUp, ToGo, WhatCanGo},
    core::{CoreNotification, CoreRpcHandler},
};
use parking_lot::Mutex;

use super::{
    Machine,
    cleaner::{Cleaner, Outside, common_of},
    note::{Note, Notes},
};
use crate::github::Bases;

#[cfg(feature = "test-support")]
static TRASH: std::sync::OnceLock<fn(&Path) -> Result<()>> =
    std::sync::OnceLock::new();

/// Has `trash` take the place of the machine's own, for as long as this process lives.
#[cfg(feature = "test-support")]
pub fn set_trash(trash: fn(&Path) -> Result<()>) {
    let _ = TRASH.set(trash);
}

/// How often one that waits for its turn sees whether it has come.
const SEES_AGAIN: Duration = Duration::from_millis(200);

#[derive(Clone, Default)]
pub(crate) struct CleansUp {
    /// What only the app knows, as it told last.
    app: Arc<Mutex<AppHas>>,
    /// Whether a start waits for its turn.
    waits: Arc<AtomicBool>,
    /// Where the notes are. None for where Lapce has its files.
    data: Option<PathBuf>,
}

struct ThisMachine<'a> {
    app: &'a Mutex<AppHas>,
    core_rpc: &'a CoreRpcHandler,
}

impl Outside for ThisMachine<'_> {
    fn app(&self) -> AppHas {
        self.app.lock().clone()
    }

    fn machine(&self) -> Machine {
        Machine::now()
    }

    fn now(&self) -> SystemTime {
        SystemTime::now()
    }

    fn trash(&self, folder: &Path) -> Result<()> {
        #[cfg(feature = "test-support")]
        if let Some(trash) = TRASH.get() {
            return trash(folder);
        }
        Ok(trash_context().delete(folder)?)
    }

    fn tell(&self, line: &CleanedUp) {
        let line = line.clone();
        let it = CoreNotification::CleanedUp { line };
        self.core_rpc.notification(it);
    }
}

#[cfg(not(target_os = "macos"))]
fn trash_context() -> trash::TrashContext {
    trash::TrashContext::new()
}

/// Without a script, so macOS asks no question.
#[cfg(target_os = "macos")]
fn trash_context() -> trash::TrashContext {
    use trash::macos::{DeleteMethod, TrashContextExtMacos};
    let mut context = trash::TrashContext::new();
    context.set_delete_method(DeleteMethod::NsFileManager);
    context
}

impl CleansUp {
    pub(crate) fn has(&self, app: AppHas) {
        *self.app.lock() = app;
    }

    fn data(&self) -> Result<PathBuf> {
        let data = self.data.clone().or_else(Directory::data_local_directory);
        data.ok_or_else(|| anyhow!("Lapce has no folder for its files"))
    }

    /// None if it is the turn of another one.
    fn with<T>(
        &self,
        workspace: &Path,
        at_github: Bases,
        core_rpc: &CoreRpcHandler,
        does: impl FnOnce(&Cleaner) -> Result<T>,
    ) -> Result<Option<T>> {
        let app = &*self.app;
        let machine = ThisMachine { app, core_rpc };
        let cleaner = Cleaner::new(workspace, &self.data()?, at_github, &machine)?;
        cleaner.map(|cleaner| does(&cleaner)).transpose()
    }

    /// Waits for its turn: git of a Lapce that has ended can be at work for a while.
    fn in_turn<T>(
        &self,
        workspace: &Path,
        core_rpc: &CoreRpcHandler,
        does: impl Fn(&Cleaner) -> Result<T>,
    ) -> Result<T> {
        loop {
            let done = self.with(workspace, Bases::default(), core_rpc, &does)?;
            if let Some(done) = done {
                return Ok(done);
            }
            thread::sleep(SEES_AGAIN);
        }
    }

    /// `begun` hears of it before the first is deleted.
    pub(crate) fn delete(
        &self,
        workspace: &Path,
        at_github: Bases,
        core_rpc: &CoreRpcHandler,
        of: &WhatCanGo,
        to_go: &[ToGo],
        begun: impl FnOnce(CleanedUp),
    ) -> Result<()> {
        self.has(of.app.clone());
        let done = self.with(workspace, at_github, core_rpc, |cleaner| {
            let mut note = cleaner.begin(of, to_go)?;
            begun(note.line());
            cleaner.run(&mut note, of, to_go);
            Ok(())
        });
        done?.ok_or_else(is_at_work)
    }

    pub(crate) fn undo(
        &self,
        workspace: &Path,
        core_rpc: &CoreRpcHandler,
        number: u64,
    ) -> Result<CleanedUp> {
        self.in_turn(workspace, core_rpc, |cleaner| cleaner.undo(number))
    }

    pub(crate) fn close(
        &self,
        workspace: &Path,
        core_rpc: &CoreRpcHandler,
        number: u64,
    ) -> Result<CleanedUp> {
        self.in_turn(workspace, core_rpc, |cleaner| cleaner.close(number))
    }

    /// The lines that are not closed. If somebody is at it, they are told as they are, and once more
    /// when it is their turn, `then` with them.
    pub(crate) fn start(
        &self,
        workspace: &Path,
        core_rpc: &CoreRpcHandler,
        then: impl Fn() + Send + 'static,
    ) -> Result<Vec<CleanedUp>> {
        let notes = Notes::open(&self.data()?, &common_of(workspace)?)?;
        if notes.last() == 0 {
            return Ok(Vec::new());
        }
        let starts = |cleaner: &Cleaner| Ok(cleaner.start());
        let open = self.with(workspace, Bases::default(), core_rpc, starts)?;
        if let Some(open) = open {
            return Ok(open);
        }
        self.start_in_turn(workspace.to_path_buf(), core_rpc.clone(), then);
        let notes = notes.all();
        let open = notes.iter().filter(|note| !note.is_closed);
        Ok(open.map(Note::line).collect())
    }

    fn start_in_turn(
        &self,
        workspace: PathBuf,
        core_rpc: CoreRpcHandler,
        then: impl Fn() + Send + 'static,
    ) {
        if self.waits.swap(true, Ordering::AcqRel) {
            return;
        }
        // The window tab can be closed meanwhile.
        let app = Arc::downgrade(&self.app);
        let (waits, data) = (self.waits.clone(), self.data.clone());
        thread::spawn(move || {
            let open = loop {
                thread::sleep(SEES_AGAIN);
                let Some(app) = app.upgrade() else {
                    return;
                };
                let cleans_up = Self {
                    app,
                    waits: waits.clone(),
                    data: data.clone(),
                };
                let starts = |cleaner: &Cleaner| Ok(cleaner.start());
                let open =
                    cleans_up.with(&workspace, Bases::default(), &core_rpc, starts);
                match open {
                    Ok(None) => {}
                    Ok(Some(open)) => break open,
                    Err(err) => {
                        tracing::error!("{err:?}");
                        break Vec::new();
                    }
                }
            };
            waits.store(false, Ordering::Release);
            for line in open {
                core_rpc.notification(CoreNotification::CleanedUp { line });
            }
            then();
        });
    }
}

fn is_at_work() -> anyhow::Error {
    anyhow!("Lapce is still cleaning up in this repository")
}

#[cfg(test)]
mod tests {
    use std::{
        sync::mpsc,
        thread,
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };

    use lapce_rpc::{
        clean_up::{CleanedUp, How, Piece, Why},
        core::{CoreNotification, CoreRpc, CoreRpcHandler},
    };

    use super::CleansUp;
    use crate::clean_up::{
        cleaner::common_of,
        note::{Note, Noted, Notes, Step},
        tests::{Setup, id},
    };

    /// With a note of one that had not begun when Lapce ended.
    fn one_that_ended() -> (Setup, CleansUp, Notes) {
        let mut setup = Setup::new();
        setup.branch("in");
        let data = setup.beside("data");
        let common = common_of(&setup.repo.root).unwrap();
        let notes = Notes::open(&data, &common).unwrap();
        let noted = Noted {
            piece: Piece {
                id: id("in"),
                worktree: None,
                size: 0,
                how: How::Waits,
                left_out: None,
                left_out_names: Vec::new(),
                waits_in: None,
                left_over: None,
            },
            branch: "refs/heads/in".to_string(),
            commit: setup.tip("in"),
            last_at_github: None,
            is_as_others: false,
            step: Step::Waits,
            is_removed: false,
            has_left_out: false,
            waits: false,
            tree: None,
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let note = Note {
            number: now.as_millis() as u64,
            repository: common,
            is_closed: false,
            changes: 0,
            pieces: vec![noted],
        };
        notes.write(&note).unwrap();
        let cleans_up = CleansUp {
            data: Some(data),
            ..CleansUp::default()
        };
        (setup, cleans_up, notes)
    }

    fn how(line: &CleanedUp) -> &How {
        &line.pieces[0].how
    }

    #[test]
    fn a_start_that_finds_somebody_at_it_goes_on_in_its_turn() {
        let (setup, cleans_up, notes) = one_that_ended();
        let lock = notes.lock().unwrap().expect("nobody has it");
        let core_rpc = CoreRpcHandler::new();
        let (sender, then) = mpsc::channel();
        for _ in 0..2 {
            let sender = sender.clone();
            let then = move || sender.send(()).unwrap();
            let open = cleans_up.start(&setup.repo.root, &core_rpc, then);
            assert_eq!(how(&open.unwrap()[0]), &How::Waits);
        }
        thread::sleep(Duration::from_millis(600));
        assert!(core_rpc.rx().is_empty());
        #[cfg(unix)]
        lock.unlock().unwrap();
        drop(lock);
        then.recv_timeout(Duration::from_secs(60)).unwrap();
        let told: Vec<_> = core_rpc.rx().try_iter().collect();
        let Some(CoreRpc::Notification(last)) = told.last() else {
            panic!("nothing is told");
        };
        let CoreNotification::CleanedUp { line } = &**last else {
            panic!("{last:?}");
        };
        assert_eq!(how(line), &How::Stays(Why::Ended));
        let again = then.recv_timeout(Duration::from_millis(600));
        assert!(again.is_err(), "one waits for all");
    }

    #[test]
    fn an_undo_waits_for_its_turn() {
        let (setup, cleans_up, notes) = one_that_ended();
        let lock = notes.lock().unwrap().expect("nobody has it");
        let begun = Instant::now();
        thread::scope(|scope| {
            scope.spawn(move || {
                thread::sleep(Duration::from_secs(1));
                #[cfg(unix)]
                lock.unlock().unwrap();
                drop(lock);
            });
            let core_rpc = CoreRpcHandler::new();
            let undone = cleans_up.undo(&setup.repo.root, &core_rpc, notes.last());
            assert_eq!(how(&undone.unwrap()), &How::Stays(Why::Ended));
        });
        assert!(begun.elapsed() >= Duration::from_secs(1));
    }
}
