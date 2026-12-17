//! Lapce's app on a floem headless app, for integration tests: the windows `lapce` opens for a
//! folder, built by the same code, with no display and none of `launch()`'s start-up work.

use std::{path::Path, sync::Arc};

use floem::HeadlessApp;
use lapce_core::directory::Directory;
use lapce_rpc::file::PathObject;

use crate::{app::AppData, db::LapceDb};

/// Lapce running headless on a profile folder, with one window on a workspace folder.
pub struct HeadlessLapce {
    pub app: HeadlessApp,
    pub app_data: AppData,
    _log: Option<tracing_appender::non_blocking::WorkerGuard>,
}

impl HeadlessLapce {
    /// Starts Lapce on `workspace` with every Lapce folder under `profile`.
    ///
    /// # Panics
    ///
    /// If this process already set another profile folder, or the database cannot be created.
    pub fn start(profile: &Path, workspace: &Path) -> Self {
        assert!(
            Directory::set_profile_dir(profile.to_path_buf())
                || Directory::profile_dir().as_deref()
                    == std::path::absolute(profile).ok().as_deref(),
            "this process already uses another profile folder"
        );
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
