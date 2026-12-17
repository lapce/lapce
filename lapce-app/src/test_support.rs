//! Lapce's app on a floem headless app, for integration tests: the windows `lapce` opens for a
//! folder, built by the same code, with no display and none of `launch()`'s start-up work.

use std::{path::Path, sync::Arc};

use floem::{
    HeadlessApp,
    reactive::{Effect, Scope, SignalGet},
};
use lapce_core::directory::Directory;
use lapce_rpc::file::PathObject;

use crate::{app::AppData, db::LapceDb};

/// Set, Lapce raises one floem disposed-reader diagnostic as it starts, a source for tests of the
/// diagnostics check that no fix to Lapce removes.
pub const RAISE_DIAGNOSTIC_VAR: &str = "LAPCE_TEST_RAISE_DIAGNOSTIC";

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

/// Lapce running headless on a profile folder, with one window on a workspace folder.
pub struct HeadlessLapce {
    pub app: HeadlessApp,
    pub app_data: AppData,
    _log: Option<tracing_appender::non_blocking::WorkerGuard>,
}

impl HeadlessLapce {
    /// Starts Lapce on `workspace` with every Lapce folder under `profile`, and `flags`.
    ///
    /// # Panics
    ///
    /// If this process already set another profile folder, or the database cannot be created.
    pub fn start(profile: &Path, workspace: &Path, flags: Flags) -> Self {
        assert!(
            Directory::set_profile_dir(profile.to_path_buf())
                || Directory::profile_dir().as_deref()
                    == std::path::absolute(profile).ok().as_deref(),
            "this process already uses another profile folder"
        );
        crate::app::set_start_flags(flags.offline, flags.disable_plugins);
        crate::app::register_vendored_fonts();
        let (tracing_handle, log) = crate::app::logging::logging();
        let db = Arc::new(
            LapceDb::new().expect("Lapce's database in the profile folder"),
        );
        let watcher =
            notify::recommended_watcher(|_: notify::Result<notify::Event>| {})
                .expect("a file watcher");
        let (app_data, app) = AppData::start(
            floem::Application::new_headless(floem::AppConfig::default()),
            db,
            vec![PathObject {
                path: workspace.to_path_buf(),
                linecol: None,
                is_dir: true,
            }],
            Arc::new(Vec::new()),
            tracing_handle,
            watcher,
        );
        HeadlessLapce {
            app: app.run_headless(),
            app_data,
            _log: log,
        }
    }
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
