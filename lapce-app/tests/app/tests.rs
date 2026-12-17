use crate::{
    Test,
    driver::{CountingListener, Fixture, Lapce, count_nodes, has_node, logged},
};

pub const ALL: &[Test] = &[
    Test::both(
        "the_explorer_lists_the_fixtures_files",
        the_explorer_lists_the_fixtures_files,
    ),
    Test::headless_only(
        "a_file_opened_from_the_explorer_shows_after_one_settle",
        a_file_opened_from_the_explorer_shows_after_one_settle,
    ),
    Test::both(
        "new_window_opens_a_second_window",
        new_window_opens_a_second_window,
    ),
    Test::both(
        "a_diagnostic_lapce_raises_fails_the_test_unless_expected",
        a_diagnostic_lapce_raises_fails_the_test_unless_expected,
    ),
    Test::inner(
        "inner_closing_an_editor_without_expecting_its_diagnostic",
        inner_closing_an_editor_without_expecting_its_diagnostic,
    ),
    Test::both(
        "closing_an_editor_with_its_diagnostic_expected_passes",
        closing_an_editor_with_its_diagnostic_expected_passes,
    ),
    Test::headless_only(
        "a_test_that_never_settles_fails_at_its_bound_and_leaves_no_process",
        a_test_that_never_settles_fails_at_its_bound_and_leaves_no_process,
    ),
    Test::inner(
        "inner_holding_pending_work_forever",
        inner_holding_pending_work_forever,
    ),
    Test::both(
        "with_plugins_disabled_a_matching_plugin_is_not_activated",
        with_plugins_disabled_a_matching_plugin_is_not_activated,
    ),
    Test::both(
        "without_the_flags_a_matching_plugin_is_activated",
        without_the_flags_a_matching_plugin_is_activated,
    ),
    Test::both(
        "two_tests_in_parallel_each_see_their_own_settings",
        two_tests_in_parallel_each_see_their_own_settings,
    ),
    Test::inner("inner_modal_on", inner_modal_on),
    Test::inner("inner_modal_off", inner_modal_off),
    #[cfg(unix)]
    Test::both(
        "a_test_passes_with_home_empty_and_unwritable",
        a_test_passes_with_home_empty_and_unwritable,
    ),
    Test::both(
        "a_test_writes_nothing_to_home",
        a_test_writes_nothing_to_home,
    ),
    Test::inner("inner_opens_a_file", inner_opens_a_file),
    Test::both(
        "a_git_fixture_shows_its_branch_and_that_it_has_changes",
        a_git_fixture_shows_its_branch_and_that_it_has_changes,
    ),
    Test::both(
        "a_workspace_without_git_shows_no_branch",
        a_workspace_without_git_shows_no_branch,
    ),
    Test::both(
        "with_the_flags_lapce_makes_no_connection_to_the_proxy",
        with_the_flags_lapce_makes_no_connection_to_the_proxy,
    ),
    Test::both(
        "without_the_flags_lapce_reaches_the_proxy",
        without_the_flags_lapce_reaches_the_proxy,
    ),
];

fn the_explorer_lists_the_fixtures_files() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .file("b.txt", "beta\n"),
    );
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, "Label value=\"a.txt\"")
            && has_node(&outline, "Label value=\"b.txt\""),
        "the explorer lists a.txt and b.txt; outline:\n{outline}"
    );
}

fn new_window_opens_a_second_window() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    assert_eq!(lapce.windows().len(), 1, "windows at start");
    lapce.run_command("New Window");
    assert_eq!(lapce.windows().len(), 2, "windows after New Window");
}

fn a_file_opened_from_the_explorer_shows_after_one_settle() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    let label = "Label value=\"a.txt\"";
    assert_eq!(
        count_nodes(&lapce.snapshot(), label),
        1,
        "a.txt in the explorer only"
    );
    lapce.click_node(label);
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        count_nodes(&outline, label) > 1,
        "a.txt in the explorer and on an editor tab; outline:\n{outline}"
    );

    assert_eq!(
        lapce.document_text("a.txt").as_deref(),
        Some("alpha\n"),
        "a.txt's document"
    );
}

/// How long a test watches for something that should not happen.
const QUIET: std::time::Duration = std::time::Duration::from_secs(5);

fn with_the_flags_lapce_makes_no_connection_to_the_proxy() {
    let proxy = CountingListener::start();
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .env("https_proxy", proxy.url())
            .env("HTTPS_PROXY", proxy.url()),
    );
    lapce.settle();
    lapce.never(QUIET, "Lapce connected to the proxy", || {
        proxy.connections() > 0
    });
}

fn without_the_flags_lapce_reaches_the_proxy() {
    let proxy = CountingListener::start();
    let mut lapce = Lapce::start(
        Fixture::new()
            .without_flags()
            .file("a.txt", "alpha\n")
            .env("https_proxy", proxy.url())
            .env("HTTPS_PROXY", proxy.url()),
    );
    lapce.wait_until("a connection to the proxy", || proxy.connections() > 0);
}

/// Opens a.txt from the explorer and closes its editor, which raises floem's disposed-reader
/// diagnostic: the editor's effects outlive the scope of the signals they read.
fn open_and_close_an_editor(lapce: &mut Lapce) {
    lapce.settle();
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    lapce.focus_editor();
    lapce.press_command_key("w", &[]);
    lapce.settle();
}

fn inner_closing_an_editor_without_expecting_its_diagnostic() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    open_and_close_an_editor(&mut lapce);
}

fn closing_an_editor_with_its_diagnostic_expected_passes() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.expect_diagnostic(floem::diagnostics::DiagnosticKind::DisposedReader);
    open_and_close_an_editor(&mut lapce);
}

fn a_diagnostic_lapce_raises_fails_the_test_unless_expected() {
    let outcome = crate::run_in_child(
        "inner_closing_an_editor_without_expecting_its_diagnostic",
    );
    let output = outcome.expect_err("the test passed with an unexpected diagnostic");
    assert!(
        output.contains("unexpected diagnostic: an effect stops updating because a signal it read was disposed"),
        "the failure does not name the diagnostic:\n{output}"
    );
}

/// Where the inner test writes the pids of the processes it started.
const PIDS_FILE: &str = "LAPCE_TEST_PIDS_FILE";

fn inner_holding_pending_work_forever() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    let me = std::process::id();
    lapce.wait_until("the terminal's shell starts", || {
        !crate::descendants(me).is_empty()
    });
    // A command that outlives the shell's hangup, as a test's terminal command may.
    lapce.focus_terminal();
    lapce.type_keys("nohup sleep 600 >/dev/null 2>&1 &");
    lapce.press_key("Enter", &[]);
    lapce.wait_until("the command starts", || crate::descendants(me).len() > 1);
    let pids: Vec<String> = crate::descendants(me)
        .into_iter()
        .map(|pid| pid.to_string())
        .collect();
    std::fs::write(std::env::var(PIDS_FILE).unwrap(), pids.join("\n")).unwrap();
    lapce.with_app(|_| {
        std::mem::forget(
            floem::settle::PendingWork::current().guard("held forever by the test"),
        )
    });
    lapce.settle();
}

fn a_test_that_never_settles_fails_at_its_bound_and_leaves_no_process() {
    let pids = tempfile::NamedTempFile::new().unwrap();
    let started = std::time::Instant::now();
    let outcome = crate::run_in_child_with(
        "inner_holding_pending_work_forever",
        &[
            ("LAPCE_TEST_BOUND_SECS", "10"),
            (PIDS_FILE, pids.path().to_str().unwrap()),
        ],
    );
    let output = outcome.expect_err("a test that never settles passed");
    assert!(
        output.contains("held forever by the test"),
        "the failure does not name the guard:\n{output}"
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(60),
        "the test ran past its bound: {:?}",
        started.elapsed()
    );
    let pids: Vec<u32> = std::fs::read_to_string(pids.path())
        .unwrap()
        .lines()
        .filter_map(|pid| pid.parse().ok())
        .collect();
    assert!(!pids.is_empty(), "the test started no process to check");
    let alive = |pid: &u32| {
        // SAFETY: signal 0 only checks that the process exists.
        unsafe { libc::kill(*pid as libc::pid_t, 0) == 0 }
    };
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while pids.iter().any(alive) && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let left: Vec<&u32> = pids.iter().filter(|pid| alive(pid)).collect();
    assert!(
        left.is_empty(),
        "processes left behind: {left:?} of {pids:?}"
    );
}

/// A plugin that activates in any workspace with a .txt file, whose wasm cannot load, so its
/// activation logs an error.
const ACTIVATING_PLUGIN: &[(&str, &[u8])] = &[
    (
        "volt.toml",
        b"name = \"activates-on-txt\"\nversion = \"0.1.0\"\ndisplay-name = \"Activates on txt\"\nauthor = \"test\"\ndescription = \"test\"\nwasm = \"lapce.wasm\"\n[activation]\nworkspace-contains = [\"**/*.txt\"]\n",
    ),
    ("lapce.wasm", b"not wasm"),
];

/// Logged when Lapce starts the plugin's wasm, which fails to load.
const ACTIVATED: &str = "test.activates-on-txt/lapce.wasm:1:1";

fn with_plugins_disabled_a_matching_plugin_is_not_activated() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .plugin("test.activates-on-txt", ACTIVATING_PLUGIN),
    );
    lapce.settle();
    let profile = lapce.fixture.profile().to_path_buf();
    lapce.never(QUIET, "the plugin was loaded", move || {
        logged(&profile).contains("activates-on-txt")
    });
}

fn without_the_flags_a_matching_plugin_is_activated() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .without_flags()
            .file("a.txt", "alpha\n")
            .plugin("test.activates-on-txt", ACTIVATING_PLUGIN),
    );
    let profile = lapce.fixture.profile().to_path_buf();
    lapce.wait_until("the plugin's activation", move || {
        logged(&profile).contains(ACTIVATED)
    });
}

fn inner_modal_on() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .settings("[core]\nmodal = true\n"),
    );
    lapce.settle();
    lapce.wait_for("modal editing from this profile", |o| {
        has_node(o, "Label value=\"Normal\"")
    });
}

fn inner_modal_off() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .settings("[core]\nmodal = false\n"),
    );
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        !has_node(&outline, "Label value=\"Normal\""),
        "modal editing in a profile without it; outline:\n{outline}"
    );
}

fn two_tests_in_parallel_each_see_their_own_settings() {
    let on = std::thread::spawn(|| crate::run_in_child("inner_modal_on"));
    let off = std::thread::spawn(|| crate::run_in_child("inner_modal_off"));
    let (on, off) = (on.join().unwrap(), off.join().unwrap());
    assert!(
        on.is_ok() && off.is_ok(),
        "modal on: {on:?}\nmodal off: {off:?}"
    );
}

fn inner_opens_a_file() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        count_nodes(&outline, "Label value=\"a.txt\"") > 1,
        "a.txt did not open; outline:\n{outline}"
    );
}

/// Runs `inner_opens_a_file` with `HOME` and the XDG folders at `home`.
fn opens_a_file_with_home_at(home: &std::path::Path) -> Result<String, String> {
    let path = home.to_str().unwrap();
    crate::run_in_child_with(
        "inner_opens_a_file",
        &[
            ("HOME", path),
            ("XDG_CONFIG_HOME", path),
            ("XDG_DATA_HOME", path),
            ("XDG_CACHE_HOME", path),
        ],
    )
}

#[cfg(unix)]
fn a_test_passes_with_home_empty_and_unwritable() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o555))
        .unwrap();
    let outcome = opens_a_file_with_home_at(home.path());
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o755))
        .unwrap();
    assert!(
        outcome.is_ok(),
        "the test failed with HOME unwritable: {outcome:?}"
    );
}

fn a_test_writes_nothing_to_home() {
    let home = tempfile::tempdir().unwrap();
    let outcome = opens_a_file_with_home_at(home.path());
    assert!(outcome.is_ok(), "the test failed: {outcome:?}");
    let written: Vec<_> = walkdir(home.path());
    assert!(written.is_empty(), "written under HOME: {written:?}");
}

fn walkdir(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(walkdir(&path));
        }
        found.push(path);
    }
    found
}

fn a_git_fixture_shows_its_branch_and_that_it_has_changes() {
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", "alpha\n")
            .git("fixture-branch", &[("a.txt", "changed\n")]),
    );
    lapce.settle();
    lapce.wait_for("the fixture's branch with changes in the status bar", |o| {
        has_node(o, "Label value=\"fixture-branch*\"")
    });
}

fn a_workspace_without_git_shows_no_branch() {
    let branch = std::process::Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .unwrap_or_default();
    assert!(
        !branch.is_empty(),
        "the tests run inside the Lapce checkout's git repository"
    );
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    lapce.settle();
    let until = std::time::Instant::now() + QUIET;
    while std::time::Instant::now() < until {
        lapce.settle();
        let outline = lapce.snapshot();
        assert!(
            !has_node(&outline, &format!("Label value=\"{branch}\""))
                && !has_node(&outline, &format!("Label value=\"{branch}*\"")),
            "the checkout's branch {branch} shows for a workspace without git; outline:\n{outline}"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}
