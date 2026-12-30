//! What the app asks for, with the machine as it is.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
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

#[derive(Clone, Default)]
pub(crate) struct CleansUp {
    /// What only the app knows, as it told last.
    app: Arc<Mutex<AppHas>>,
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

fn data() -> Result<PathBuf> {
    Directory::data_local_directory()
        .ok_or_else(|| anyhow!("Lapce has no folder for its files"))
}

impl CleansUp {
    pub(crate) fn has(&self, app: AppHas) {
        *self.app.lock() = app;
    }

    fn with<T>(
        &self,
        workspace: &Path,
        at_github: Bases,
        core_rpc: &CoreRpcHandler,
        does: impl FnOnce(&Cleaner) -> Result<T>,
    ) -> Result<Option<T>> {
        let app = &*self.app;
        let machine = ThisMachine { app, core_rpc };
        let cleaner = Cleaner::new(workspace, &data()?, at_github, &machine)?;
        cleaner.map(|cleaner| does(&cleaner)).transpose()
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
        let undoes = |cleaner: &Cleaner| cleaner.undo(number);
        self.with(workspace, Bases::default(), core_rpc, undoes)?
            .ok_or_else(is_at_work)
    }

    pub(crate) fn close(
        &self,
        workspace: &Path,
        core_rpc: &CoreRpcHandler,
        number: u64,
    ) -> Result<CleanedUp> {
        let closes = |cleaner: &Cleaner| cleaner.close(number);
        self.with(workspace, Bases::default(), core_rpc, closes)?
            .ok_or_else(is_at_work)
    }

    /// The lines that are not closed. If another window is at it, they are told as they are.
    pub(crate) fn start(
        &self,
        workspace: &Path,
        core_rpc: &CoreRpcHandler,
    ) -> Result<Vec<CleanedUp>> {
        let notes = Notes::of(&data()?, &common_of(workspace)?)?;
        if notes.all().is_empty() {
            return Ok(Vec::new());
        }
        let starts = |cleaner: &Cleaner| Ok(cleaner.start());
        let open = self.with(workspace, Bases::default(), core_rpc, starts)?;
        if let Some(open) = open {
            return Ok(open);
        }
        let notes = notes.all();
        let open = notes.iter().filter(|note| !note.is_closed);
        Ok(open.map(Note::line).collect())
    }
}

fn is_at_work() -> anyhow::Error {
    anyhow!("Another window cleans up in this repository just now")
}
