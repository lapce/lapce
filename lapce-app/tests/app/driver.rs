//! The test driver. A test builds a [`Fixture`], starts [`Lapce`] on it, and drives it through
//! floem's MCP tools in either backend: it reads the semantics tree ([`Lapce::snapshot`]),
//! clicks, presses keys and types, waits with [`Lapce::settle`] for the work its input started,
//! and with [`Lapce::wait_for`] for what the app does not know is coming. Floem diagnostics
//! fail the test unless it expects them ([`Lapce::expect_diagnostic`]). A test that reads
//! Lapce's own state with [`Lapce::with_app`] is headless only.
//!
//! Headless, the default: Lapce's app runs on this process's main thread on a floem headless
//! app, serving floem's MCP tools on loopback, and the test body runs on another thread.
//! Window: the Lapce binary, started with `--automation`.

use std::{
    collections::HashMap,
    fmt::Write,
    path::Path,
    sync::{OnceLock, mpsc},
    time::{Duration, Instant},
};

use floem::reactive::{SignalGet, SignalWith};
use floem::window::WindowId;
use lapce_app::command::LapceWorkbenchCommand;
use lapce_core::process::Start as _;
use lapce_rpc::core::CoreRpcHandler;
use serde_json::{Value, json};

use crate::Test;

/// How long a test may take, from its start, before a wait or settle fails:
/// `LAPCE_TEST_BOUND_SECS`, or 180 seconds. The longest takes half a minute on a quiet machine and
/// more than two on a loaded one.
pub fn test_bound() -> Duration {
    let secs = std::env::var("LAPCE_TEST_BOUND_SECS")
        .ok()
        .and_then(|secs| secs.parse().ok())
        .unwrap_or(180);
    Duration::from_secs(secs)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Headless,
    Window,
}

impl Backend {
    pub fn from_env() -> Backend {
        match std::env::var("LAPCE_TEST_BACKEND").as_deref() {
            Ok("window") => Backend::Window,
            Ok("headless") | Err(_) => Backend::Headless,
            Ok(other) => {
                panic!("LAPCE_TEST_BACKEND is headless or window, not {other}")
            }
        }
    }
}

/// Work for the main thread, which runs the headless app.
type Job = Box<dyn FnOnce(&mut MainState) + Send>;

static MAIN: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
static STARTED: OnceLock<Instant> = OnceLock::new();

/// How a wait on settled moments ended.
enum Waited<T> {
    Done(T),
    /// Lapce settled at least once, and the condition never held then.
    NeverHeld,
    /// Lapce never settled, so nothing was judged. It holds what was pending last.
    NeverSettled(String),
}

/// What the main thread holds while a headless Lapce runs.
#[derive(Default)]
pub struct MainState {
    lapce: Option<HeadlessMain>,
    /// Set when a stopped Lapce had raised a diagnostic its test did not expect.
    diagnostics_failed: bool,
}

impl MainState {
    /// Checks the diagnostics raised while Lapce ran, unless `test_failed`: a failed test reports
    /// its own panic. Then stops Lapce, outside that check.
    fn stop(&mut self, test_failed: bool) {
        let Some(HeadlessMain {
            mut diagnostics,
            server,
            lapce,
        }) = self.lapce.take()
        else {
            return;
        };
        if test_failed {
            diagnostics.ignore();
        }
        let check = std::panic::AssertUnwindSafe(|| drop(diagnostics));
        self.diagnostics_failed |= std::panic::catch_unwind(check).is_err();
        drop(server);
        // Before the terminals close: what their shells started is found through them.
        crate::kill_tree(std::process::id());
        lapce.stop();
    }
}

struct HeadlessMain {
    diagnostics: floem::diagnostics::DiagnosticsGuard,
    server: floem_mcp::McpServer,
    lapce: lapce_app::test_support::HeadlessLapce,
}

/// Runs `test` on a thread of its own while this thread serves the headless app, then exits
/// the process: 0 if the test passed, 101 if it failed.
pub fn run_in_this_process(test: &Test) -> ! {
    STARTED.get_or_init(Instant::now);
    let (sender, jobs) = mpsc::channel::<Job>();
    MAIN.set(sender).unwrap();
    let body = test.body;
    let worker = std::thread::Builder::new()
        .name(test.name.to_string())
        .spawn(body)
        .unwrap();
    let mut state = MainState::default();
    while !worker.is_finished() {
        // floem's headless app has no wait for its next event, so the loop runs it on a tick
        // and between jobs: each run answers the MCP requests queued so far.
        if let Ok(job) = jobs.recv_timeout(Duration::from_millis(2)) {
            job(&mut state);
        }
        if let Some(main) = &mut state.lapce {
            let _ = main.lapce.app.settle_within(Duration::ZERO);
        }
    }
    let passed = worker.join().is_ok();
    crate::kill_tree(std::process::id());
    let passed = passed && !state.diagnostics_failed;
    std::process::exit(if passed { 0 } else { 101 });
}

/// Runs `job` on the main thread and returns its result.
fn on_main<T: Send + 'static>(
    job: impl FnOnce(&mut MainState) -> T + Send + 'static,
) -> T {
    let (done, result) = mpsc::channel();
    MAIN.get()
        .expect("the test runs in its own process")
        .send(Box::new(move |state| {
            let _ = done.send(job(state));
        }))
        .unwrap();
    result.recv().expect("the main thread ran the job")
}

/// What floem's settle says before the work that is left.
const NOT_SETTLED: &str = "still pending when the settle bound ran out:";

/// The time left until [`test_bound`].
fn remaining() -> Duration {
    test_bound().saturating_sub(STARTED.get_or_init(Instant::now).elapsed())
}

/// The terminal panel's shell: a fixed command, never the user's shell.
#[cfg(unix)]
const SHELL_SETTINGS: &str = r#"
[terminal.default-profile]
macos = "test"
linux = "test"
freebsd = "test"

[terminal.profiles.test]
command = "/bin/sh"
arguments = []
# An interactive POSIX shell reads the file $ENV names, and no other.
environment = { ENV = "/dev/null" }
"#;
#[cfg(windows)]
const SHELL_SETTINGS: &str = r#"
[terminal.default-profile]
windows = "test"

[terminal.profiles.test]
command = "cmd"
arguments = []
"#;

/// A workspace folder and a profile folder, both fresh, under the OS temp folder, and the start
/// flags: `--offline` and `--disable-plugins` unless the test turns them off.
#[derive(Clone)]
pub struct Fixture {
    workspace: std::rc::Rc<tempfile::TempDir>,
    profile: std::rc::Rc<tempfile::TempDir>,
    settings: String,
    flags: lapce_app::test_support::Flags,
    env: Vec<(String, String)>,
    opens: Option<std::path::PathBuf>,
}

impl Fixture {
    pub fn new() -> Fixture {
        let fixture = Fixture {
            workspace: std::rc::Rc::new(tempfile::tempdir().unwrap()),
            profile: std::rc::Rc::new(tempfile::tempdir().unwrap()),
            settings: SHELL_SETTINGS.to_string(),
            flags: lapce_app::test_support::Flags::default(),
            env: Vec::new(),
            opens: Some(std::path::PathBuf::new()),
        };
        fixture.write_settings();
        // Most tests are of the files alone.
        let db = fixture.profile.path().join("config").join("db");
        std::fs::create_dir_all(&db).unwrap();
        std::fs::write(db.join("review_tree"), "false").unwrap();
        fixture
    }

    /// The files of a review are under their folders, as at the first start.
    pub fn with_review_tree(self) -> Fixture {
        let db = self.profile.path().join("config").join("db");
        std::fs::remove_file(db.join("review_tree")).unwrap();
        self
    }

    /// Installs a plugin in the profile: `volt.toml` and its files, by name.
    pub fn plugin(self, folder: &str, files: &[(&str, &[u8])]) -> Fixture {
        let dir = self.profile.path().join("data/plugins").join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        for (name, contents) in files {
            std::fs::write(dir.join(name), contents).unwrap();
        }
        self
    }

    /// Sets an environment variable for Lapce.
    pub fn env(mut self, key: &str, value: &str) -> Fixture {
        self.env.push((key.to_string(), value.to_string()));
        self
    }

    /// Lapce opens the workspace's `folder` and not the workspace.
    pub fn opens(mut self, folder: &str) -> Fixture {
        self.opens = Some(folder.into());
        self
    }

    /// Lapce opens the windows that it had.
    pub fn opens_the_last_windows(mut self) -> Fixture {
        self.opens = None;
        self
    }

    /// What Lapce is started with.
    fn opened(&self) -> Option<std::path::PathBuf> {
        let folder = self.opens.as_ref()?;
        Some(self.workspace().join(folder))
    }

    /// Starts Lapce without `--offline` and `--disable-plugins`.
    pub fn without_flags(mut self) -> Fixture {
        self.flags = lapce_app::test_support::Flags {
            offline: false,
            disable_plugins: false,
        };
        self
    }

    /// Starts Lapce without `--offline`, and with no plugin, for a test with a server of its own.
    pub fn with_network(mut self) -> Fixture {
        self.flags.offline = false;
        self
    }

    /// Starts Lapce with its plugins, still `--offline`: only the fixture's own are installed.
    pub fn with_plugins(mut self) -> Fixture {
        self.flags.disable_plugins = false;
        self
    }

    fn write_settings(&self) {
        let config = self.profile.path().join("config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join("settings.toml"), &self.settings).unwrap();
    }

    /// Adds a file at `path`, relative to the workspace.
    pub fn file(self, path: &str, contents: &str) -> Fixture {
        let path = self.workspace.path().join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, contents).unwrap();
        self
    }

    /// Makes the workspace a git repository on `branch`, its files committed, then writes
    /// `uncommitted` over its paths.
    pub fn git(self, branch: &str, uncommitted: &[(&str, &str)]) -> Fixture {
        let git = |args: &[&str]| {
            let status = std::process::Command::new("git")
                .args(args)
                .current_dir(self.workspace.path())
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_NAME", "Fixture")
                .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
                .env("GIT_COMMITTER_NAME", "Fixture")
                .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
                .start_for_status()
                .unwrap();
            assert!(status.success(), "git {args:?} failed");
        };
        git(&["init", "--quiet", "--initial-branch", branch]);
        // Git for Windows turns it on for all, and Lapce would write "\r\n".
        git(&["config", "core.autocrlf", "false"]);
        git(&["add", "--all"]);
        git(&["commit", "--quiet", "--allow-empty", "--message", "fixture"]);
        uncommitted.iter().fold(self, |fixture, (path, contents)| {
            fixture.file(path, contents)
        })
    }

    /// Writes `toml` as the profile's keymaps.toml.
    pub fn keymaps(self, toml: &str) -> Fixture {
        let config = self.profile.path().join("config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join("keymaps.toml"), toml).unwrap();
        self
    }

    /// Adds colour themes named `Theme 1` to `Theme <count>` to the profile, with the default
    /// colours.
    pub fn themes(self, count: usize) -> Fixture {
        let themes = self.profile.path().join("data/themes");
        std::fs::create_dir_all(&themes).unwrap();
        for n in 1..=count {
            let theme = format!("[color-theme]\nname = \"Theme {n}\"\n");
            std::fs::write(themes.join(format!("{n}.toml")), theme).unwrap();
        }
        self
    }

    /// Has the shell of the default profile write `word` as it starts.
    pub fn shell_says(mut self, word: &str) -> Fixture {
        let arguments = if cfg!(windows) {
            format!("arguments = [\"/K\", \"echo {word}\"]")
        } else {
            format!("arguments = [\"-c\", \"echo {word}; exec /bin/sh\"]")
        };
        self.settings = self.settings.replace("arguments = []", &arguments);
        self.write_settings();
        self
    }

    /// Adds `toml` to the profile's settings.toml.
    pub fn settings(mut self, toml: &str) -> Fixture {
        self.settings.push('\n');
        self.settings.push_str(toml);
        self.write_settings();
        self
    }

    pub fn workspace(&self) -> &Path {
        self.workspace.path()
    }

    pub fn profile(&self) -> &Path {
        self.profile.path()
    }
}

/// Lapce under test, in either backend.
pub struct Lapce {
    pub fixture: Fixture,
    backend: Backend,
    mcp: Mcp,
    #[cfg(feature = "automation")]
    window: Option<window::LapceProcess>,
}

impl Lapce {
    /// Starts Lapce on `fixture`, in the backend `LAPCE_TEST_BACKEND` names.
    pub fn start(fixture: Fixture) -> Lapce {
        let backend = Backend::from_env();
        #[cfg(feature = "automation")]
        let mut window = None;
        let (url, token) = match backend {
            Backend::Headless => {
                let (profile, workspace, flags, env) = (
                    fixture.profile().to_path_buf(),
                    fixture.opened(),
                    fixture.flags,
                    fixture.env.clone(),
                );
                on_main(move |state| {
                    for (key, value) in env {
                        // SAFETY: Lapce has not started, and the only other thread, the test's,
                        // is blocked waiting for this job, so nothing reads the environment.
                        unsafe { std::env::set_var(key, value) };
                    }
                    start_headless(state, &profile, workspace.as_deref(), flags)
                })
            }
            #[cfg(feature = "automation")]
            Backend::Window => {
                let process = window::LapceProcess::start(&fixture);
                let reach = (process.url.clone(), process.token.clone());
                window = Some(process);
                reach
            }
            #[cfg(not(feature = "automation"))]
            Backend::Window => {
                panic!(
                    "the window backend needs the tests built with the automation feature"
                )
            }
        };
        let mut lapce = Lapce {
            fixture,
            backend,
            mcp: Mcp::new(url, token),
            #[cfg(feature = "automation")]
            window,
        };
        lapce.mcp.initialize();
        // Under --automation no window takes focus, so every tool names the first window.
        let first = loop {
            if let Some(&first) = lapce.windows().first() {
                break first;
            }
            assert!(!remaining().is_zero(), "Lapce opened no window");
            std::thread::sleep(Duration::from_millis(50));
        };
        lapce.mcp.window = Some(first);
        lapce
    }

    /// Waits until Lapce has no work left, failing with what is pending at the test's bound.
    #[track_caller]
    pub fn settle(&mut self) {
        let before = test_bound() - remaining();
        let Err(why) = self.settle_within(remaining()) else {
            return;
        };
        if !remaining().is_zero() {
            panic!("Lapce did not settle: {why}");
        }
        panic!(
            "Lapce did not settle. The test's {:?} are over, {before:.1?} of them before this \
             wait. {why}",
            test_bound()
        );
    }

    /// Waits until Lapce has no work left, or tells what is pending after `bound`, and how long.
    pub fn settle_within(&mut self, bound: Duration) -> Result<(), String> {
        const STEP: Duration = Duration::from_millis(500);
        let until = Instant::now() + bound;
        let mut seen = HashMap::new();
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let step = json!({ "timeout_ms": left.min(STEP).as_millis() as u64 });
            let Err(error) = self.mcp.call("settle", step) else {
                return Ok(());
            };
            let Some((_, pending)) = error.split_once(NOT_SETTLED) else {
                return Err(error);
            };
            let now = Instant::now();
            seen = pending
                .lines()
                .filter(|item| !item.trim().is_empty())
                .map(|item| {
                    (item.to_string(), seen.get(item).copied().unwrap_or(now))
                })
                .collect();
            if now >= until {
                let mut items: Vec<_> = seen.into_iter().collect();
                items.sort_by_key(|(_, since)| *since);
                let mut told = "Still pending:".to_string();
                for (item, since) in items {
                    let age = now - since;
                    let _ = write!(
                        told,
                        "\n{item}, for {age:.1?} or up to {STEP:?} more"
                    );
                }
                return Err(told);
            }
        }
    }

    /// The window's outline, as floem_mcp's snapshot tool writes it.
    ///
    /// floem can answer after a signal is another and before its labels are, so the outline is
    /// asked for until it stays the same over an update.
    pub fn snapshot(&mut self) -> String {
        const TRIES: usize = 5;
        let mut last = self.outline();
        for _ in 0..TRIES {
            // It fails where more is pending, and the update has run then too.
            let _ = self.mcp.call("settle", json!({ "timeout_ms": 0 }));
            let next = self.outline();
            if next == last {
                break;
            }
            last = next;
        }
        last
    }

    fn outline(&mut self) -> String {
        self.mcp.call("snapshot", json!({})).expect("a snapshot")
    }

    /// The ids of Lapce's open windows.
    pub fn windows(&mut self) -> Vec<u64> {
        let listed: Value =
            serde_json::from_str(&self.mcp.call("list_windows", json!({})).unwrap())
                .unwrap();
        listed
            .as_array()
            .unwrap()
            .iter()
            .map(|window| window["id"].as_u64().unwrap())
            .collect()
    }

    /// Polls until Lapce has `count` windows and returns their ids; fails at the test's bound.
    #[cfg(feature = "automation")]
    #[track_caller]
    pub fn wait_for_windows(&mut self, count: usize) -> Vec<u64> {
        let bound = remaining();
        let mut last = Vec::new();
        match self.wait_settled(bound, |lapce| {
            last = lapce.windows();
            (last.len() == count).then(|| last.clone())
        }) {
            Waited::Done(windows) => windows,
            Waited::NeverSettled(pending) => {
                panic!(
                    "Lapce did not settle in {bound:?}, waiting for {count} windows; {pending}"
                )
            }
            Waited::NeverHeld => panic!(
                "Lapce did not reach {count} windows in {bound:?}; settled, it has {last:?}"
            ),
        }
    }

    /// Sends every later tool call but `list_windows` and `diagnostics` to `window`.
    pub fn switch_to_window(&mut self, window: u64) {
        self.mcp.window = Some(window);
    }

    pub fn press_key(&mut self, key: &str, modifiers: &[&str]) {
        self.mcp
            .call("press_key", json!({ "key": key, "modifiers": modifiers }))
            .unwrap();
    }

    /// Presses a key that closes the current window, which may be gone before the press replies.
    pub fn press_key_closing_window(&mut self, key: &str, modifiers: &[&str]) {
        if let Err(err) = self
            .mcp
            .call("press_key", json!({ "key": key, "modifiers": modifiers }))
        {
            assert!(err.contains("no open window"), "{err}");
        }
    }

    /// Presses `key` with the platform's command modifier (Cmd on macOS, Ctrl elsewhere) and
    /// `others` held.
    pub fn press_command_key(&mut self, key: &str, others: &[&str]) {
        let command = if cfg!(target_os = "macos") {
            "meta"
        } else {
            "ctrl"
        };
        let mut modifiers = vec![command];
        modifiers.extend_from_slice(others);
        self.press_key(key, &modifiers);
    }

    /// Clicks a node, as keyboard activation does.
    pub fn click(&mut self, node: u64) {
        self.mcp.call("click", json!({ "node": node })).unwrap();
    }

    /// Focuses a node, as an assistive technology does: floem's focus moves with no click.
    pub fn focus(&mut self, node: u64) {
        self.mcp.call("focus", json!({ "node": node })).unwrap();
    }

    pub fn click_at(&mut self, x: f64, y: f64) {
        self.mcp
            .call("click_at", json!({ "x": x, "y": y }))
            .unwrap();
    }

    /// Clicks at `x`, `y` with `button` (`primary`, `middle`, `secondary`, `back` or
    /// `forward`), the press and release in one batch as a fast click's arrive.
    pub fn click_at_with(&mut self, button: &str, x: f64, y: f64) {
        self.click_at_holding(button, &[], x, y);
    }

    /// Clicks at `x`, `y` with `button` while `modifiers` (`ctrl`, `shift`, `alt`, `meta`) are
    /// held.
    pub fn click_at_holding(
        &mut self,
        button: &str,
        modifiers: &[&str],
        x: f64,
        y: f64,
    ) {
        self.mcp
            .call(
                "click_at",
                json!({ "x": x, "y": y, "button": button, "modifiers": modifiers }),
            )
            .unwrap();
    }

    /// Presses `button` at `x`, `y` without releasing it.
    pub fn pointer_down(&mut self, button: &str, x: f64, y: f64) {
        self.mcp
            .call("pointer_down", json!({ "x": x, "y": y, "button": button }))
            .unwrap();
    }

    /// Releases `button` at `x`, `y`.
    pub fn pointer_up(&mut self, button: &str, x: f64, y: f64) {
        self.mcp
            .call("pointer_up", json!({ "x": x, "y": y, "button": button }))
            .unwrap();
    }

    /// Presses the physical key at `code` (`KeyA`, `Digit7`) with `modifiers` held, as `layout`
    /// (`us`, `de`, ...) on `os` (`linux`, `macos`, `windows`) reports it.
    pub fn press_physical_key(
        &mut self,
        code: &str,
        layout: &str,
        os: &str,
        modifiers: &[&str],
    ) {
        self.mcp
            .call(
                "press_key",
                json!({ "code": code, "layout": layout, "os": os, "modifiers": modifiers }),
            )
            .unwrap();
    }

    /// The work Lapce's window and its thread did since the previous read: `effect_runs`,
    /// `restyles`, `layouts` and `paints`.
    pub fn counts(&mut self) -> Value {
        let reply = self.mcp.call("counts", json!({})).unwrap();
        serde_json::from_str(&reply).unwrap_or_else(|e| panic!("{e}: {reply}"))
    }

    /// The signal writes floem counted in effects on Lapce's thread so far, as (write site,
    /// effect site, writes). Counting is on only with `FLOEM_EFFECT_WRITES_DIR` set when Lapce
    /// starts. Headless backend only: the window backend's Lapce is another process.
    pub fn effect_writes(&mut self) -> Vec<(String, String, u64)> {
        assert!(
            self.backend != Backend::Window,
            "effect writes are counted in Lapce's process"
        );
        on_main(|_| {
            floem::reactive::debug::effect_write_counts()
                .into_iter()
                .map(|c| {
                    (
                        c.write_site.to_string(),
                        c.effect_site.to_string(),
                        c.writes,
                    )
                })
                .collect()
        })
    }

    /// Writes a PNG of the window to `path`, for looking at by hand; no test compares it.
    #[allow(dead_code)]
    pub fn save_screenshot(&mut self, path: &Path) {
        use base64::Engine;
        let response = self.mcp.raw_call("screenshot", json!({})).expect("a reply");
        let data = response["result"]["content"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(|content| content["data"].as_str())
            .unwrap_or_else(|| panic!("no image: {response}"));
        let png = base64::engine::general_purpose::STANDARD
            .decode(data)
            .expect("base64");
        std::fs::write(path, png).expect("the screenshot is written");
    }

    /// The bounds of the first node starting with `role_and_name`.
    #[track_caller]
    pub fn node_bounds(&mut self, role_and_name: &str) -> (f64, f64, f64, f64) {
        let outline = self.snapshot();
        find_node(&outline, role_and_name)
            .and_then(bounds)
            .unwrap_or_else(|| {
                panic!("no {role_and_name} with bounds; outline:\n{outline}")
            })
    }

    /// Scrolls the first node starting with `role_and_name` into view.
    #[track_caller]
    pub fn scroll_into_view(&mut self, role_and_name: &str) {
        let outline = self.snapshot();
        let node = find_node(&outline, role_and_name)
            .and_then(node_id)
            .unwrap_or_else(|| panic!("no {role_and_name}; outline:\n{outline}"));
        self.scroll_node_into_view(node);
    }

    /// Scrolls the node with id `node` into view.
    pub fn scroll_node_into_view(&mut self, node: u64) {
        self.mcp
            .call("scroll_into_view", json!({ "node": node }))
            .unwrap();
    }

    /// Clicks the middle of the first node starting with `role_and_name`.
    #[track_caller]
    pub fn click_node(&mut self, role_and_name: &str) {
        let outline = self.snapshot();
        let (x, y, w, h) = find_node(&outline, role_and_name)
            .and_then(bounds)
            .unwrap_or_else(|| {
                panic!("no {role_and_name} with bounds; outline:\n{outline}")
            });
        let (x, y) = (x + w / 2.0, y + h / 2.0);
        self.pointer_down("primary", x, y);
        self.settle();
        self.pointer_up("primary", x, y);
    }

    /// The text of the open document for `path`, relative to the workspace. Headless only.
    pub fn document_text(&self, path: &str) -> Option<String> {
        let path = self.fixture.workspace().join(path);
        self.with_app(move |app| {
            app.windows.get_untracked().values().find_map(|window| {
                window
                    .window_tabs
                    .get_untracked()
                    .iter()
                    .find_map(|(_, tab)| {
                        let docs = tab.main_split.docs.get_untracked();
                        let doc = docs
                            .iter()
                            .find(|(p, _)| same_file(p, &path))?
                            .1
                            .clone();
                        Some(doc.buffer.with_untracked(|buffer| buffer.to_string()))
                    })
            })
        })
    }

    /// Sends an input method event to Lapce's first window, as the platform delivers it.
    /// Headless only: floem's automation sends commits, not preedits.
    pub fn send_ime(&mut self, ime: winit::event::Ime) {
        assert_eq!(
            self.backend,
            Backend::Headless,
            "IME events are sent headless only"
        );
        on_main(move |state| {
            let app = &mut state.lapce.as_mut().expect("Lapce is running").lapce.app;
            let window = app.windows()[0];
            app.send_window_event(window, winit::event::WindowEvent::Ime(ime));
        });
    }

    /// Asks Lapce's only window to close, as a window manager's close button does, and waits for
    /// it to close: Lapce ends then, except on macOS.
    #[track_caller]
    pub fn close_the_last_window_by_request(&mut self) {
        #[cfg(feature = "automation")]
        if self.backend == Backend::Window {
            self.close_the_last_window_through_automation();
            return;
        }
        on_main(|state| {
            let app = &mut state.lapce.as_mut().expect("Lapce is running").lapce.app;
            let window = app.windows()[0];
            app.send_window_event(window, winit::event::WindowEvent::CloseRequested);
        });
        self.wait_until("Lapce's last window closes", || {
            on_main(|state| {
                state
                    .lapce
                    .as_ref()
                    .is_some_and(|main| closed(&main.lapce.app))
            })
        });
    }

    /// Types `text` into the focused view one key press per character, for views that take key
    /// presses rather than text input.
    pub fn type_keys(&mut self, text: &str) {
        for c in text.chars() {
            let key = if c == ' ' {
                "Space".to_string()
            } else {
                c.to_string()
            };
            self.press_key(&key, &[]);
        }
    }

    /// Types `text` as one IME commit, which Lapce sends to what has its keyboard focus.
    pub fn type_text(&mut self, text: &str) {
        self.mcp.call("type_text", json!({ "text": text })).unwrap();
    }

    /// Clicks into the terminal panel: at the fixed 800x600 the bottom panel spans x 290 to
    /// 800 and y 320 to 570.
    pub fn focus_terminal(&mut self) {
        self.click_at(550.0, 450.0);
        self.settle();
    }

    /// Clicks into the editor: at the fixed 800x600 it spans x 330 to 800 and y 90 to 275,
    /// above the bottom panel.
    pub fn focus_editor(&mut self) {
        self.click_at(550.0, 180.0);
        self.settle();
    }

    /// Runs a command from the palette by its name.
    pub fn run_command(&mut self, name: &str) {
        self.press_command_key("p", &["shift"]);
        self.settle();
        for c in name.chars() {
            self.press_key(&c.to_string(), &[]);
        }
        self.settle();
        self.press_key("Enter", &[]);
        self.settle();
    }

    /// Runs "Go to Location" in the active window. Headless without the palette, where its letters
    /// take a second of processor time.
    pub fn go_to_location(&mut self) {
        if self.backend == Backend::Window {
            return self.run_command("Go to Location");
        }
        self.with_app(|app| {
            let tab = app.active_window_tab().expect("a window tab");
            tab.run_workbench_command(LapceWorkbenchCommand::GoToLocation, None);
        });
        self.settle();
    }

    /// Polls the outline until `done` holds for it, for what Lapce cannot know is coming, and
    /// returns it; fails at the test's bound.
    #[track_caller]
    pub fn wait_for(&mut self, what: &str, done: impl Fn(&str) -> bool) -> String {
        self.wait_for_within(remaining(), what, done)
    }

    /// [`Lapce::wait_for`], failing once `bound` has passed.
    #[track_caller]
    pub fn wait_for_within(
        &mut self,
        bound: Duration,
        what: &str,
        done: impl Fn(&str) -> bool,
    ) -> String {
        let mut last = String::new();
        match self.wait_settled(bound, |lapce| {
            last = lapce.snapshot();
            done(&last).then(|| last.clone())
        }) {
            Waited::Done(outline) => outline,
            Waited::NeverSettled(pending) => panic!(
                "{what}: Lapce did not settle in {bound:?}; {pending}\nlast outline:\n{}",
                self.snapshot()
            ),
            Waited::NeverHeld => panic!(
                "{what} did not happen in {bound:?}; last settled outline:\n{last}{}",
                self.looks_of_the_proxy()
            ),
        }
    }

    /// Waits until `done` holds, settling Lapce meanwhile, for something outside it; fails at the
    /// test's bound.
    #[track_caller]
    pub fn wait_until(&mut self, what: &str, done: impl Fn() -> bool) {
        let bound = remaining();
        match self.wait_settled(bound, |_| done().then_some(())) {
            Waited::Done(()) => {}
            Waited::NeverSettled(pending) => {
                panic!("{what}: Lapce did not settle in {bound:?}; {pending}")
            }
            Waited::NeverHeld => panic!(
                "{what} did not happen in {bound:?}{}",
                self.looks_of_the_proxy()
            ),
        }
    }

    /// [`Lapce::wait_until`], for Lapce's own state. Headless only.
    #[track_caller]
    pub fn wait_until_app(&mut self, what: &str, done: impl Fn(&Lapce) -> bool) {
        self.wait_until_app_or_tell(what, done, |_| String::new());
    }

    /// As [`Lapce::wait_until_app`], and `tell` says how things stand if it does not happen.
    #[track_caller]
    pub fn wait_until_app_or_tell(
        &mut self,
        what: &str,
        done: impl Fn(&Lapce) -> bool,
        tell: impl FnOnce(&Lapce) -> String,
    ) {
        let bound = remaining();
        match self.wait_settled(bound, |lapce| done(lapce).then_some(())) {
            Waited::Done(()) => {}
            Waited::NeverSettled(pending) => {
                let tell = tell(self);
                panic!("{what}: Lapce did not settle in {bound:?}; {pending}{tell}")
            }
            Waited::NeverHeld => {
                let tell = tell(self);
                let looks = self.looks_of_the_proxy();
                panic!("{what} did not happen in {bound:?}{tell}{looks}")
            }
        }
    }

    /// Keeps Lapce running for `period`, settling it, and asserts `wrong` never holds once Lapce
    /// has settled. Fails when no moment in `period` settled.
    #[track_caller]
    pub fn never(&mut self, period: Duration, what: &str, wrong: impl Fn() -> bool) {
        match self.wait_settled(period, |_| wrong().then_some(())) {
            Waited::Done(()) => panic!("{what}"),
            Waited::NeverSettled(pending) => {
                panic!(
                    "{what}: Lapce did not settle in {period:?}, so nothing was judged; {pending}"
                )
            }
            Waited::NeverHeld => {}
        }
    }

    /// The last lines of the log on how the proxy has read the repository.
    fn looks_of_the_proxy(&self) -> String {
        const OF: [&str; 2] = ["lapce_proxy::all_work", "lapce_proxy::review"];
        const AT_MOST: usize = 50;
        // Another thread writes them.
        std::thread::sleep(Duration::from_millis(200));
        let logs = std::fs::read_dir(self.fixture.profile().join("data/logs"));
        let mut logs: Vec<_> = logs
            .into_iter()
            .flatten()
            .filter_map(|log| Some(log.ok()?.path()))
            .collect();
        logs.sort();
        let texts = logs.iter().filter_map(|log| std::fs::read(log).ok());
        let text: String = texts
            .map(|text| String::from_utf8_lossy(&text).into_owned())
            .collect();
        let lines: Vec<_> = text
            .lines()
            .filter(|line| OF.iter().any(|of| line.contains(of)))
            .collect();
        let last = &lines[lines.len().saturating_sub(AT_MOST)..];
        match last.is_empty() {
            true => String::new(),
            false => format!("\nlast of the proxy's log:\n{}", last.join("\n")),
        }
    }

    /// Settles Lapce until `bound` has passed, running `judge` only on moments when it settled,
    /// and returns the first value `judge` gives.
    fn wait_settled<T>(
        &mut self,
        bound: Duration,
        mut judge: impl FnMut(&mut Self) -> Option<T>,
    ) -> Waited<T> {
        let until = Instant::now() + bound;
        let mut settled = false;
        let mut pending = String::new();
        while Instant::now() < until {
            // floem's settle reports pending work this way. Any other failure means there is
            // no window to settle, so the moment is as settled as it gets.
            let error = self.mcp.call("settle", json!({ "timeout_ms": 1000 })).err();
            let left = error.filter(|error| error.contains(NOT_SETTLED));
            if let Some(left) = left {
                pending = left;
            } else {
                settled = true;
                if let Some(value) = judge(self) {
                    return Waited::Done(value);
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if settled {
            Waited::NeverHeld
        } else {
            Waited::NeverSettled(pending)
        }
    }

    /// The automation server's address and token.
    pub fn server(&self) -> (&str, &str) {
        (&self.mcp.url, &self.mcp.token)
    }

    /// Opens Source Control from the left panel's buttons.
    pub fn open_source_control(&mut self) {
        self.click_panel_switcher("Source Control");
        self.wait_for("the explorer gives way to Source Control", |o| {
            !has_node(o, "Label value=\"File Explorer\"")
        });
    }

    /// Opens the File Explorer from the left panel's buttons.
    pub fn open_file_explorer(&mut self) {
        self.click_panel_switcher("File Explorer");
        self.wait_for("the File Explorer shows", |o| {
            has_node(o, "Label value=\"File Explorer\"")
        });
    }

    /// Clicks the panel switcher's button for `panel` with the pointer. The status bar's
    /// "Source Control" button is told apart by its value, the branch.
    #[track_caller]
    pub fn click_panel_switcher(&mut self, panel: &str) {
        let outline = self.snapshot();
        let (x, y, w, h) = nodes(&outline)
            .find(|n| {
                n.starts_with(&format!("Button \"{panel}\""))
                    && !n.contains(" value=")
            })
            .and_then(bounds)
            .unwrap_or_else(|| {
                panic!("no {panel} switcher button; outline:\n{outline}")
            });
        self.click_at(x + w / 2.0, y + h / 2.0);
    }

    /// The Lapce binary's process. Window backend only.
    #[cfg(feature = "automation")]
    pub fn process(&mut self) -> &mut std::process::Child {
        &mut self
            .window
            .as_mut()
            .expect("the window backend runs the Lapce binary")
            .child
    }

    /// Quits Lapce from the palette, as a user does, and waits for its process to exit. Window
    /// backend only.
    #[cfg(feature = "automation")]
    #[track_caller]
    pub fn quit(&mut self) {
        self.press_and_exit("Quit Editor", |lapce| {
            lapce.press_command_key("p", &["shift"]);
            lapce.settle();
            lapce.type_keys("Quit Editor");
            lapce.settle();
            lapce
                .mcp
                .call_ending("press_key", json!({ "key": "Enter" }));
        });
    }

    /// Presses `key`, bound to close the window, in Lapce's only window and waits for Lapce to
    /// exit, as it does when its last window closes.
    #[cfg(all(feature = "automation", not(target_os = "macos")))]
    #[track_caller]
    pub fn close_the_last_window_by_key(&mut self, key: &str, modifiers: &[&str]) {
        self.press_and_exit("closing the last window", |lapce| {
            lapce.mcp.call_ending(
                "press_key",
                json!({ "key": key, "modifiers": modifiers }),
            );
        });
    }

    #[cfg(feature = "automation")]
    #[track_caller]
    fn press_and_exit(&mut self, what: &str, press: impl FnOnce(&mut Lapce)) {
        // The process that reports diagnostics is gone once it has exited.
        let failures = self.diagnostic_failures();
        press(self);
        let status = loop {
            if let Some(status) = self.process().try_wait().unwrap() {
                break status;
            }
            assert!(!remaining().is_zero(), "Lapce did not exit after {what}");
            std::thread::sleep(Duration::from_millis(100));
        };
        self.window = None;
        assert!(
            failures.is_empty(),
            "floem diagnostics:\n{}",
            failures.join("\n")
        );
        assert!(status.success(), "Lapce exited with {status} after {what}");
    }

    /// Runs `read` with Lapce's app state on its own thread. Headless only.
    pub fn with_app<T: Send + 'static>(
        &self,
        read: impl FnOnce(&lapce_app::app::AppData) -> T + Send + 'static,
    ) -> T {
        assert_eq!(
            self.backend,
            Backend::Headless,
            "app state is read headless only"
        );
        on_main(move |state| {
            let main = state.lapce.as_ref().expect("Lapce is running");
            read(&main.lapce.app_data)
        })
    }

    /// Runs `job` with the headless Lapce on its own thread. Headless only.
    pub fn with_headless<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut lapce_app::test_support::HeadlessLapce) -> T
        + Send
        + 'static,
    ) -> T {
        assert_eq!(
            self.backend,
            Backend::Headless,
            "the headless app is reached headless only"
        );
        on_main(move |state| {
            job(&mut state.lapce.as_mut().expect("Lapce is running").lapce)
        })
    }

    /// Expects a floem diagnostic of `kind` before the test ends.
    pub fn expect_diagnostic(&mut self, kind: floem::diagnostics::DiagnosticKind) {
        match self.backend {
            Backend::Headless => on_main(move |state| {
                state
                    .lapce
                    .as_mut()
                    .expect("Lapce is running")
                    .diagnostics
                    .expect(kind);
            }),
            #[cfg(feature = "automation")]
            Backend::Window => {
                self.window
                    .as_mut()
                    .expect("Lapce is running")
                    .expected
                    .push(kind);
            }
            #[cfg(not(feature = "automation"))]
            Backend::Window => unreachable!(),
        }
    }
}

impl Lapce {
    /// Asks one of Lapce's windows to close, as a window manager's close button does. Headless
    /// only.
    pub fn close_by_request(&mut self, window: WindowId) {
        on_main(move |state| {
            let app = &mut state.lapce.as_mut().expect("Lapce is running").lapce.app;
            app.send_window_event(window, winit::event::WindowEvent::CloseRequested);
        });
    }

    /// Each window with where its proxy sends its notifications, to send one after the window
    /// or Lapce has ended, as a terminal that is slow to end does. Headless only.
    pub fn proxies(&self) -> Vec<(WindowId, CoreRpcHandler)> {
        self.with_app(|app| {
            let windows = app.windows.get_untracked();
            windows
                .iter()
                .map(|(id, window)| {
                    let tabs = window.window_tabs.get_untracked();
                    (*id, tabs[0].1.proxy.core_rpc.clone())
                })
                .collect()
        })
    }
}

impl Drop for Lapce {
    /// Stops Lapce before the fixture's folders are deleted, which Lapce would otherwise see
    /// and act on after the test: it marks the editors of deleted files, and saves its windows
    /// into the deleted profile.
    fn drop(&mut self) {
        match self.backend {
            Backend::Headless => {
                let test_failed = std::thread::panicking();
                on_main(move |state| state.stop(test_failed));
            }
            #[cfg(feature = "automation")]
            Backend::Window => self.stop_window(),
            #[cfg(not(feature = "automation"))]
            Backend::Window => {}
        }
    }
}

impl Lapce {
    /// Closes the Lapce binary's last window through floem_mcp's `close_window` and waits for the
    /// process to exit 0. The reply may not arrive, since the close ends the process.
    #[cfg(feature = "automation")]
    fn close_the_last_window_through_automation(&mut self) {
        if let Some(response) = self.mcp.raw_call("close_window", json!({})) {
            assert_eq!(tool_result(&response).as_deref(), Ok("closed"));
        }
        let process = self.window.as_mut().expect("Lapce is running");
        let deadline = Instant::now() + test_bound();
        let status = loop {
            if let Some(status) =
                process.child.try_wait().expect("the process's status")
            {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "Lapce did not exit after its last window closed"
            );
            std::thread::sleep(Duration::from_millis(100));
        };
        assert!(status.success(), "Lapce exited with {status}");
        self.window = None;
    }

    /// Fails the test on a floem diagnostic the Lapce binary raised that it did not expect, or
    /// an expected one it did not raise, as the headless backend's guard does, and ends it.
    #[cfg(feature = "automation")]
    fn stop_window(&mut self) {
        if self.window.is_none() || std::thread::panicking() {
            self.window = None;
            return;
        }
        let failures = self.diagnostic_failures();
        self.window = None;
        assert!(
            failures.is_empty(),
            "floem diagnostics:\n{}",
            failures.join("\n")
        );
    }

    /// The window backend's diagnostics that fail the test: raised and not expected, expected
    /// and not raised, or dropped.
    #[cfg(feature = "automation")]
    fn diagnostic_failures(&mut self) -> Vec<String> {
        let window = self.window.as_ref().expect("Lapce is running");
        let report: Value = serde_json::from_str(
            &self
                .mcp
                .call("diagnostics", json!({}))
                .expect("Lapce reports its diagnostics"),
        )
        .unwrap();
        let raised = report["diagnostics"].as_array().unwrap();
        let kind_of =
            |kind: &floem::diagnostics::DiagnosticKind| format!("{kind:?}");
        let unexpected: Vec<&Value> = raised
            .iter()
            .filter(|d| {
                !window
                    .expected
                    .iter()
                    .any(|kind| d["kind"].as_str() == Some(&kind_of(kind)))
            })
            .collect();
        let unmet: Vec<String> = window
            .expected
            .iter()
            .map(kind_of)
            .filter(|kind| !raised.iter().any(|d| d["kind"].as_str() == Some(kind)))
            .collect();
        let mut failures: Vec<String> = unexpected
            .iter()
            .map(|d| {
                format!(
                    "unexpected diagnostic: {} at {}",
                    d["message"].as_str().unwrap_or_default(),
                    d["sites"]
                )
            })
            .collect();
        failures.extend(
            unmet
                .iter()
                .map(|kind| format!("expected and not raised: {kind}")),
        );
        if report["dropped"] != 0 {
            failures.push(format!(
                "{} diagnostics dropped past the bound",
                report["dropped"]
            ));
        }
        failures
    }
}

#[cfg(feature = "automation")]
mod window {
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Child, Command, Stdio},
    };

    use super::Fixture;

    /// The Lapce binary under `--automation`.
    pub struct LapceProcess {
        pub child: Child,
        pub url: String,
        pub token: String,
        pub expected: Vec<floem::diagnostics::DiagnosticKind>,
    }

    impl LapceProcess {
        pub fn start(fixture: &Fixture) -> LapceProcess {
            // cargo builds the binary with this test's profile.
            if !cfg!(debug_assertions) {
                panic!(
                    "the window backend needs Lapce built with debug assertions, which floem's \
                     disposed-reader diagnostic needs; this build has none"
                );
            }
            let mut command = Command::new(env!("CARGO_BIN_EXE_lapce"));
            command
                .arg("--automation")
                .arg("--profile-dir")
                .arg(fixture.profile());
            if fixture.flags.offline {
                command.arg("--offline");
            }
            if fixture.flags.disable_plugins {
                command.arg("--disable-plugins");
            }
            command
                .args(fixture.opened())
                .envs(fixture.env.iter().map(|(k, v)| (k, v)))
                .stdin(Stdio::null())
                .stdout(Stdio::piped());
            let mut child = command.start().expect("lapce starts");
            let mut stdout = BufReader::new(child.stdout.take().unwrap());
            let (mut url, mut token) = (None, None);
            let mut line = String::new();
            while url.is_none() || token.is_none() {
                line.clear();
                if stdout.read_line(&mut line).unwrap() == 0 {
                    let _ = child.kill();
                    panic!("lapce exited before printing its automation server");
                }
                let line = line.trim();
                if let Some(v) = line.strip_prefix("LAPCE_AUTOMATION_URL=") {
                    url = Some(v.to_string());
                } else if let Some(v) = line.strip_prefix("LAPCE_AUTOMATION_TOKEN=")
                {
                    token = Some(v.to_string());
                }
            }
            // A full pipe would block Lapce's next write.
            std::thread::spawn(move || {
                let mut line = String::new();
                while stdout.read_line(&mut line).is_ok_and(|n| n > 0) {
                    let _ = std::io::stdout().write_all(line.as_bytes());
                    line.clear();
                }
            });
            LapceProcess {
                child,
                url: url.unwrap(),
                token: token.unwrap(),
                expected: Vec::new(),
            }
        }
    }

    impl Drop for LapceProcess {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn start_headless(
    state: &mut MainState,
    profile: &Path,
    workspace: Option<&Path>,
    flags: lapce_app::test_support::Flags,
) -> (String, String) {
    if state
        .lapce
        .as_ref()
        .is_some_and(|main| closed(&main.lapce.app))
    {
        state.stop(false);
    }
    assert!(state.lapce.is_none(), "one running Lapce per test");
    let diagnostics = floem::diagnostics::DiagnosticsGuard::new();
    let lapce =
        lapce_app::test_support::HeadlessLapce::start(profile, workspace, flags);
    let server = floem_mcp::start_with(
        floem::automation::AutomationHandle::new(),
        floem_mcp::Config::default(),
    )
    .expect("floem's MCP server starts");
    let reach = (server.url().to_string(), server.token().to_string());
    state.lapce = Some(HeadlessMain {
        diagnostics,
        server,
        lapce,
    });
    reach
}

/// A client of floem's MCP server.
struct Mcp {
    url: String,
    token: String,
    session: Option<String>,
    http: reqwest::blocking::Client,
    /// The window every tool but `list_windows` and `diagnostics` names.
    window: Option<u64>,
}

impl Mcp {
    fn new(url: String, token: String) -> Mcp {
        Mcp {
            url,
            token,
            session: None,
            window: None,
            // The tests point proxy variables at their own listeners; this client talks to
            // loopback directly.
            http: reqwest::blocking::Client::builder()
                .no_proxy()
                .timeout(test_bound())
                .build()
                .unwrap(),
        }
    }

    /// Calls a tool that ends Lapce, which may exit before or while it replies: a failure to
    /// send the call or read its reply is dropped, as is the error for a window that closed
    /// before the reply, and any other error fails the test.
    #[cfg(feature = "automation")]
    #[track_caller]
    fn call_ending(&mut self, tool: &str, arguments: Value) {
        let message = self.tool_call(tool, arguments);
        let body = self
            .request(&message)
            .send()
            .and_then(|response| response.text());
        let response = body.ok().and_then(|body| message_in(&body).ok().flatten());
        if let Some(Err(err)) = response.as_ref().map(tool_result)
            && !err.contains("no open window")
        {
            panic!("{tool} failed: {err}");
        }
    }

    /// The HTTP request that posts one JSON-RPC message.
    fn request(&self, message: &Value) -> reqwest::blocking::RequestBuilder {
        let mut request = self
            .http
            .post(&self.url)
            .bearer_auth(&self.token)
            .header("Accept", "application/json, text/event-stream")
            .json(message);
        if let Some(session) = &self.session {
            request = request.header("Mcp-Session-Id", session);
        }
        request
    }

    /// The JSON-RPC message that calls `tool`, sent to the current window unless the tool
    /// spans windows.
    fn tool_call(&self, tool: &str, mut arguments: Value) -> Value {
        if let Some(window) = self.window
            && !matches!(tool, "list_windows" | "diagnostics")
        {
            arguments["window"] = json!(window);
        }
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": tool, "arguments": arguments },
        })
    }

    /// Posts one JSON-RPC message and returns the response's message, if it has one.
    fn post(&mut self, message: Value) -> Option<Value> {
        let response = self
            .request(&message)
            .send()
            .expect("the automation server answers");
        assert!(
            response.status().is_success(),
            "{} for {message}",
            response.status()
        );
        if let Some(session) = response.headers().get("Mcp-Session-Id") {
            self.session = Some(session.to_str().unwrap().to_string());
        }
        message_in(&response.text().unwrap()).unwrap()
    }

    fn initialize(&mut self) {
        let response = self.post(json!({
            "jsonrpc": "2.0",
            "id": 0,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "lapce-test", "version": "0" },
            },
        }));
        assert!(
            response.as_ref().is_some_and(|r| r.get("result").is_some()),
            "{response:?}"
        );
        self.post(
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        );
    }

    /// Calls a tool and returns its text, or the tool's error message as `Err`.
    fn call(&mut self, tool: &str, arguments: Value) -> Result<String, String> {
        let message = self.tool_call(tool, arguments);
        let response = self.post(message).expect("a tool call has a response");
        tool_result(&response)
    }

    /// The tool call's whole JSON-RPC response, or `None` when the connection ends first.
    fn raw_call(&mut self, tool: &str, arguments: Value) -> Option<Value> {
        let message = self.tool_call(tool, arguments);
        let response = self.request(&message).send().ok()?;
        if !response.status().is_success() {
            return None;
        }
        message_in(&response.text().ok()?).ok().flatten()
    }
}

/// Whether `a` and `b` name one file, however each spells its folders (macOS's temp folder is
/// reached through a symlink).
fn same_file(a: &Path, b: &Path) -> bool {
    a == b
        || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// The outline's nodes, one per line.
pub fn nodes(outline: &str) -> impl Iterator<Item = &str> {
    outline.lines().map(str::trim)
}

/// Whether a node starts with `role_and_name`, such as `Label value="a.txt"`.
pub fn has_node(outline: &str, role_and_name: &str) -> bool {
    nodes(outline).any(|node| node.starts_with(role_and_name))
}

/// A node's id, from its `#id`.
pub fn node_id(node: &str) -> Option<u64> {
    node.split(" #").nth(1)?.split(' ').next()?.parse().ok()
}

/// A node's bounds, from its `@x,y widthxheight`.
pub fn bounds(node: &str) -> Option<(f64, f64, f64, f64)> {
    let mut at = node.split(" @").nth(1)?.split(' ');
    let (x, y) = at.next()?.split_once(',')?;
    let (w, h) = at.next()?.split_once('x')?;
    Some((
        x.parse().ok()?,
        y.parse().ok()?,
        w.parse().ok()?,
        h.parse().ok()?,
    ))
}

/// How many nodes start with `role_and_name`.
pub fn count_nodes(outline: &str, role_and_name: &str) -> usize {
    nodes(outline)
        .filter(|node| node.starts_with(role_and_name))
        .count()
}

/// The first node starting with `role_and_name`.
pub fn find_node<'a>(outline: &'a str, role_and_name: &str) -> Option<&'a str> {
    nodes(outline).find(|node| node.starts_with(role_and_name))
}

/// The nodes under the first node starting with `role_and_name`, trimmed, or None without it.
pub fn subtree<'a>(outline: &'a str, role_and_name: &str) -> Option<Vec<&'a str>> {
    let depth = |line: &str| line.len() - line.trim_start().len();
    let mut lines = outline.lines();
    let top = lines.find(|line| line.trim().starts_with(role_and_name))?;
    Some(
        lines
            .take_while(|line| depth(line) > depth(top))
            .map(str::trim)
            .collect(),
    )
}

/// A TCP listener on loopback that counts the connections made to it and closes each.
pub struct CountingListener {
    url: String,
    connections: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl CountingListener {
    pub fn start() -> CountingListener {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let connections =
            std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = connections.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                drop(stream);
            }
        });
        CountingListener { url, connections }
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn connections(&self) -> usize {
        self.connections.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// Everything Lapce has logged so far to the log files of the profile at `profile`.
pub fn logged(profile: &Path) -> String {
    let mut text = String::new();
    for entry in std::fs::read_dir(profile.join("data/logs"))
        .into_iter()
        .flatten()
        .flatten()
    {
        text.push_str(&std::fs::read_to_string(entry.path()).unwrap_or_default());
    }
    text
}

/// The JSON-RPC message in a response body: a streamed response carries each on a `data:` line.
fn message_in(body: &str) -> serde_json::Result<Option<Value>> {
    let json = body
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(str::trim)
        .find(|data| !data.is_empty())
        .unwrap_or(body.trim());
    if json.is_empty() {
        return Ok(None);
    }
    serde_json::from_str(json).map(Some)
}

/// A tool call's text, or the tool's error message as `Err`.
fn tool_result(response: &Value) -> Result<String, String> {
    let result = &response["result"];
    let text = result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    if result["isError"].as_bool() == Some(true) || result.is_null() {
        Err(format!("{text}{}", response["error"]))
    } else {
        Ok(text)
    }
}

/// Whether a headless app has ended or, where closing its last window does not end it, has no
/// window left.
fn closed(app: &floem::HeadlessApp) -> bool {
    app.exited() || app.windows().is_empty()
}
