use crate::{
    Test,
    driver::{Fixture, Lapce, count_nodes, has_node},
};

pub const ALL: &[Test] = &[
    Test {
        name: "a_file_opened_from_the_explorer_shows_after_one_settle",
        body: a_file_opened_from_the_explorer_shows_after_one_settle,
        headless_only: true,
    },
    Test {
        name: "the_explorer_lists_the_fixtures_files",
        body: the_explorer_lists_the_fixtures_files,
        headless_only: false,
    },
    Test {
        name: "new_window_opens_a_second_window",
        body: new_window_opens_a_second_window,
        headless_only: false,
    },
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
