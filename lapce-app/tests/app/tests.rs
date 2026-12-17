use crate::{
    Test,
    driver::{CountingListener, Fixture, Lapce, count_nodes, has_node},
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

/// How long a test watches for a connection that should not come.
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
