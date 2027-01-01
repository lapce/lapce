//! Lapce's app on a floem headless app, for integration tests: the windows `lapce` opens for a
//! folder, built by the same code, with no display and none of `launch()`'s start-up work.

use std::{
    path::Path,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
};

use floem::{
    HeadlessApp,
    reactive::{Effect, Scope, SignalGet},
};
use lapce_core::directory::Directory;
use lapce_rpc::file::PathObject;
use tracing::level_filters::LevelFilter;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{filter::Targets, reload::Handle};

use crate::{app::AppData, db::LapceDb};

/// Set, Lapce raises one floem disposed-reader diagnostic as it starts, a source for tests of the
/// diagnostics check that no fix to Lapce removes.
pub const RAISE_DIAGNOSTIC_VAR: &str = "LAPCE_TEST_RAISE_DIAGNOSTIC";

static DIAGNOSTICS_LOOKED_AT: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn count_a_diagnostic_looked_at() {
    DIAGNOSTICS_LOOKED_AT.fetch_add(1, Ordering::Relaxed);
}

/// How many diagnostics Lapce has looked at to find those of a line, since it started.
pub fn diagnostics_looked_at() -> usize {
    DIAGNOSTICS_LOOKED_AT.load(Ordering::Relaxed)
}

static BRACKET_SEARCHES: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn count_a_bracket_search() {
    BRACKET_SEARCHES.fetch_add(1, Ordering::Relaxed);
}

/// How often Lapce has looked for the brackets around a caret, since it started.
pub fn bracket_searches() -> usize {
    BRACKET_SEARCHES.load(Ordering::Relaxed)
}

static LINES_LAID_OUT: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn count_a_line_laid_out() {
    LINES_LAID_OUT.fetch_add(1, Ordering::Relaxed);
}

/// How many lines of its editors Lapce has laid out, since it started.
pub fn lines_laid_out() -> usize {
    LINES_LAID_OUT.load(Ordering::Relaxed)
}

static PAINTED_BRACKETS: Mutex<Option<(usize, usize)>> = Mutex::new(None);

pub(crate) fn note_painted_brackets(brackets: Option<(usize, usize)>) {
    *PAINTED_BRACKETS.lock().unwrap() = brackets;
}

/// The brackets that the last paint of an editor showed.
pub fn painted_brackets() -> Option<(usize, usize)> {
    *PAINTED_BRACKETS.lock().unwrap()
}

/// The start flags a test runs Lapce with, as `lapce` takes them on its command line.
#[derive(Clone, Copy, Debug)]
pub struct Flags {
    /// `--offline`.
    pub offline: bool,
    /// `--disable-plugins`.
    pub disable_plugins: bool,
}

impl Default for Flags {
    /// Both on, as tests run.
    fn default() -> Self {
        Flags {
            offline: true,
            disable_plugins: true,
        }
    }
}

/// Lapce's logging, set up by the first start in a process: tracing takes one global subscriber
/// per process. Its log writer is never dropped, so lines still queued when the process exits
/// are lost.
static LOGGING: OnceLock<(Handle<Targets>, Option<WorkerGuard>)> = OnceLock::new();

/// Lapce running headless on a profile folder, with one window on a workspace folder.
pub struct HeadlessLapce {
    pub app: HeadlessApp,
    pub app_data: AppData,
}

impl HeadlessLapce {
    /// Starts Lapce on `workspace`, or with the last windows, with every Lapce folder under `profile`, and `flags`.
    ///
    /// # Panics
    ///
    /// If this process already set another profile folder, or the database cannot be created.
    pub fn start(profile: &Path, workspace: Option<&Path>, flags: Flags) -> Self {
        assert!(
            Directory::set_profile_dir(profile.to_path_buf())
                || Directory::profile_dir().as_deref()
                    == std::path::absolute(profile).ok().as_deref(),
            "this process already uses another profile folder"
        );
        crate::app::set_start_flags(flags.offline, flags.disable_plugins);
        crate::app::register_vendored_fonts();
        let tracing_handle =
            LOGGING.get_or_init(crate::app::logging::logging).0.clone();
        // Each look of the list, which a test that fails tells of.
        let targets = crate::app::logging::log_file_targets()
            .with_target("lapce_proxy::all_work", LevelFilter::TRACE);
        tracing_handle.reload(targets).expect("the log's filter");
        let db = Arc::new(
            LapceDb::new().expect("Lapce's database in the profile folder"),
        );
        let watcher =
            notify::recommended_watcher(|_: notify::Result<notify::Event>| {})
                .expect("a file watcher");
        let (app_data, app) = AppData::start(
            floem::Application::new_headless(floem::AppConfig::default()),
            db,
            Vec::from_iter(workspace.map(|workspace| PathObject {
                path: workspace.to_path_buf(),
                linecol: None,
                is_dir: true,
            })),
            Arc::new(Vec::new()),
            tracing_handle,
            watcher,
        );
        HeadlessLapce {
            app: app.run_headless(),
            app_data,
        }
    }

    /// Closes Lapce's windows as a real close does and waits until what that saves is on disk.
    /// The profile and workspace folders can be deleted afterwards. The proxies end here, as they
    /// would with the process: a later notification from one would stay pending for the next
    /// Lapce on this thread.
    pub fn stop(self) {
        let windows = self.app_data.windows.get_untracked();
        drop(self.app);
        for window in windows.values() {
            window.shutdown_proxies();
            window.scope.dispose();
        }
        self.app_data.comments.flush();
        self.app_data.marks.flush();
        self.app_data.folds.flush();
        LapceDb::global().write_all();
    }
}

/// Waits till what is stored for the next start is on disk, as the place of a file that was closed.
pub fn wait_until_stored() {
    LapceDb::global().write_all();
}

/// Raises one floem disposed-reader diagnostic if [`RAISE_DIAGNOSTIC_VAR`] is set: an effect
/// reads a signal whose scope is then disposed.
pub(crate) fn raise_diagnostic_if_asked() {
    if std::env::var_os(RAISE_DIAGNOSTIC_VAR).is_none() {
        return;
    }
    let owner = Scope::new();
    let signal = owner.create_rw_signal(0);
    Effect::new(move |_| {
        signal.get();
    });
    owner.dispose();
}
