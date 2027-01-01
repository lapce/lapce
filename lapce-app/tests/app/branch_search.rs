//! The search over the list of all work.

use std::path::Path;

use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
use lapce_app::{
    command::LapceWorkbenchCommand, panel::kind::PanelKind, window_tab::Focus,
};
use serde_json::{Value, json};
use winit::event::{Ime, WindowEvent};

use crate::{
    branches_panel::{
        KEYS, LOOSE, PANEL, WENT_IN, WORK, at, beside, commit, folders, open_panel,
        wait_for_rows, work_of_each_kind,
    },
    clean_up::{boxes, two},
    driver::{Fixture, Lapce, has_node, nodes},
    github::{OF_ALL, answer, of_each_state},
    github_note::{page, put},
    review_panel::{rows, set_panel_width, start},
    tests::{
        git_in, lapce_focus, move_pointer, pass_time, read_first_tab, turn_wheel,
        with_first_tab,
    },
};

pub const FIELD: &str = "TextInput \"Search branches and pull requests\"";
const LIST: &str = "ListBox \"Branches and Pull Requests\"";
const CROSS: &str = "Button \"Clear Search\"";

fn text(lapce: &Lapce) -> String {
    read_first_tab(lapce, |tab| tab.all_work.search.text().get_untracked())
}

/// What a person has typed so far is asked for half a second later.
fn stop_typing(lapce: &mut Lapce) {
    lapce.settle();
    pass_time(lapce, 500);
    lapce.settle();
}

#[track_caller]
fn has_the_keys(lapce: &mut Lapce, node: &str, after: &str) {
    lapce.settle();
    let outline = lapce.snapshot();
    let focused = nodes(&outline).find(|node| node.contains(" focused"));
    let is_it = focused.is_some_and(|focused| focused.starts_with(node));
    assert!(is_it, "after {after}: {focused:?}");
    let panel = Focus::Panel(PanelKind::Branches);
    assert_eq!(lapce_focus(lapce), panel, "after {after}");
}

fn head(o: &str, name: &str) -> bool {
    has_node(o, &format!("ListBoxOption \"{name}\""))
}

/// The numbers of ann's in the list.
fn numbers(o: &str) -> Vec<u64> {
    let of = |row: &String| {
        let number = row.strip_prefix("Pull request ")?.split(',').next()?;
        number.parse().ok()
    };
    let numbers = rows(o).iter().filter_map(of).collect::<Vec<_>>();
    numbers
        .into_iter()
        .filter(|number| *number >= 100)
        .collect()
}

fn known(lapce: &Lapce) -> usize {
    read_first_tab(lapce, |tab| {
        tab.all_work.others.with_untracked(|others| others.known)
    })
}

/// With ann's in `pages`, and `count` of all others.
fn with_pages(pages: &Value, count: usize) -> (Fixture, std::path::PathBuf) {
    let (fixture, folder) = of_each_state();
    count_of(&folder, count);
    put(&folder, "pages", &pages.to_string());
    (fixture, folder)
}

fn count_of(folder: &Path, count: usize) {
    let text = std::fs::read_to_string(folder.join("answer")).unwrap();
    let mut answer: Value = serde_json::from_str(&text).unwrap();
    // Four are in the list: three that are mine and one that asks for a review.
    answer["data"]["repository"]["open"]["totalCount"] = (count + 4).into();
    put(folder, "answer", &answer.to_string());
}

fn open_and_search(fixture: Fixture) -> Lapce {
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &OF_ALL);
    move_pointer(&lapce, 700.0, 600.0);
    lapce.click_node(FIELD);
    has_the_keys(&mut lapce, FIELD, "a click");
    lapce
}

pub fn a_search_lists_what_matches_and_the_keys_go_on_in_the_field() {
    let mut lapce = start(work_of_each_kind());
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &[LOOSE, KEYS, PANEL, WORK]);
    move_pointer(&lapce, 700.0, 600.0);
    has_the_keys(&mut lapce, LIST, "a click on the icon");
    assert_eq!(at(&mut lapce).as_deref(), Some("work"));
    assert!(!has_node(&lapce.snapshot(), CROSS));
    let top = lapce.node_bounds(LIST).1;
    let field = lapce.node_bounds(FIELD);
    assert_eq!((field.0, field.3.round()), (10.0, 31.0), "as in Extensions");
    assert!(
        (field.1 + field.3 + 10.0 - top).abs() < 0.5,
        "{field:?} {top}"
    );

    // Of the window's own work one is further down.
    lapce.press_key("/", &[]);
    has_the_keys(&mut lapce, FIELD, "a slash");
    assert_eq!(at(&mut lapce).as_deref(), Some("work"));
    lapce.type_text("w");
    wait_for_rows(&mut lapce, "with a w", &[KEYS, PANEL, WORK, WENT_IN]);
    assert_eq!(at(&mut lapce).as_deref(), Some("review-keys"));
    assert!(has_node(&lapce.snapshot(), CROSS));
    assert_eq!(lapce.node_bounds(LIST).1, top, "the cross moves nothing");
    assert_eq!(lapce.node_bounds(FIELD), field, "it stands in the field");
    let cross = lapce.node_bounds(CROSS);
    let end = |of: (f64, f64, f64, f64)| of.0 + of.2;
    assert!(cross.0 > field.0 && end(cross) < end(field), "{cross:?}");
    lapce.type_text("o");
    let o = lapce.wait_for("with wo", |o| rows(o) == [WORK]);
    assert!(!o.contains("merged\""), "no head without a match: {o}");
    assert_eq!(at(&mut lapce).as_deref(), Some("work"));
    lapce.press_key("Backspace", &[]);
    lapce.settle();
    assert_eq!(at(&mut lapce).as_deref(), Some("review-keys"));
    for (key, name) in [
        ("ArrowDown", "review-panel"),
        ("ArrowDown", "work"),
        ("ArrowUp", "review-panel"),
    ] {
        lapce.press_key(key, &[]);
        has_the_keys(&mut lapce, FIELD, key);
        assert_eq!(at(&mut lapce).as_deref(), Some(name), "after {key}");
    }
    // It is among the matches still, but not the first.
    lapce.type_text(" re");
    wait_for_rows(&mut lapce, "with re", &[KEYS, PANEL]);
    assert_eq!(at(&mut lapce).as_deref(), Some("review-keys"));
    for _ in 0..3 {
        lapce.press_key("Backspace", &[]);
    }
    lapce.press_key("ArrowDown", &[]);
    lapce.press_key("Tab", &[]);
    has_the_keys(&mut lapce, LIST, "Tab");
    assert_eq!(at(&mut lapce).as_deref(), Some("review-panel"));
    lapce.press_key("j", &[]);
    lapce.settle();
    assert_eq!(at(&mut lapce).as_deref(), Some("work"));
    assert_eq!(text(&lapce), "w");
}

pub fn each_way_into_the_search_and_out_of_it() {
    let mut lapce = start(work_of_each_kind());
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &[LOOSE, KEYS, PANEL, WORK]);
    move_pointer(&lapce, 700.0, 600.0);
    let back = |lapce: &mut Lapce| {
        lapce.press_key("Escape", &[]);
        has_the_keys(lapce, LIST, "Escape");
    };
    lapce.press_command_key("f", &[]);
    has_the_keys(&mut lapce, FIELD, "the key of find");
    back(&mut lapce);
    lapce.press_key("Tab", &["shift"]);
    has_the_keys(&mut lapce, FIELD, "Shift and Tab");
    back(&mut lapce);
    lapce.press_key("Home", &[]);
    lapce.press_key("ArrowUp", &[]);
    has_the_keys(&mut lapce, FIELD, "Up from the first row");
    assert_eq!(at(&mut lapce).as_deref(), Some("loose"));

    back(&mut lapce);
    lapce.press_key("End", &[]);
    for _ in 0..6 {
        lapce.press_key("k", &[]);
    }
    has_the_keys(&mut lapce, LIST, "K from the first row");
    assert_eq!(at(&mut lapce).as_deref(), Some("loose"));
    assert_eq!(text(&lapce), "");
    // Only the first of two.
    for (key, modifiers) in [("/", &[][..]), ("Tab", &["shift"])] {
        lapce.press_key("End", &[]);
        lapce.press_key("g", &[]);
        lapce.press_key(key, modifiers);
        back(&mut lapce);
        lapce.press_key("g", &[]);
        lapce.settle();
        assert_eq!(at(&mut lapce).as_deref(), Some("1 merged"), "after {key}");
        lapce.press_key("g", &[]);
        lapce.settle();
        assert_eq!(at(&mut lapce).as_deref(), Some("loose"), "after {key}");
    }
    // Many keyboards have it there.
    lapce.press_key("/", &["shift"]);
    has_the_keys(&mut lapce, FIELD, "a slash with Shift");
    back(&mut lapce);
    lapce.press_key("/", &[]);
    has_the_keys(&mut lapce, FIELD, "a slash");

    lapce.type_text("panel /f");
    lapce.settle();
    assert_eq!(text(&lapce), "panel /f", "all of it is the field's");
    lapce.press_key("Escape", &[]);
    has_the_keys(&mut lapce, FIELD, "Escape that empties it");
    assert_eq!(text(&lapce), "");
    wait_for_rows(&mut lapce, "all again", &[LOOSE, KEYS, PANEL, WORK]);
    assert_eq!(at(&mut lapce).as_deref(), Some("work"));
    back(&mut lapce);

    // The text is kept, and selected as the command comes to it.
    lapce.press_key("/", &[]);
    has_the_keys(&mut lapce, FIELD, "a slash");
    lapce.type_text("loose");
    wait_for_rows(&mut lapce, "one", &[LOOSE]);
    lapce.click_panel_switcher("Source Control");
    lapce.settle();
    open_panel(&mut lapce);
    has_the_keys(&mut lapce, LIST, "a click on the icon");
    assert_eq!(rows(&lapce.snapshot()), [LOOSE]);
    // Past the cross.
    lapce.press_key("Tab", &["shift"]);
    has_the_keys(&mut lapce, FIELD, "Shift and Tab with a text");
    let toggle = LapceWorkbenchCommand::ToggleBranchesFocus;
    with_first_tab(&mut lapce, |tab| tab.common.focus.set(Focus::Workbench));
    lapce.run_command("Toggle Branches and Pull Requests Focus");
    has_the_keys(&mut lapce, FIELD, "the command");
    lapce.type_text("work");
    lapce.settle();
    assert_eq!(text(&lapce), "work");

    // As the two keys do. An arrow leaves the text to be written on.
    lapce.press_key("Tab", &[]);
    has_the_keys(&mut lapce, LIST, "Tab");
    lapce.press_key("/", &[]);
    lapce.type_text("w");
    lapce.settle();
    assert_eq!(text(&lapce), "w");
    lapce.press_key("Tab", &[]);
    lapce.press_command_key("f", &[]);
    lapce.type_text("w");
    lapce.settle();
    assert_eq!(text(&lapce), "w");
    lapce.press_key("Tab", &[]);
    lapce.press_key("Home", &[]);
    lapce.press_key("ArrowUp", &[]);
    lapce.type_text("o");
    lapce.settle();
    assert_eq!(text(&lapce), "wo");
    lapce.press_key("Tab", &[]);
    lapce.press_key("Tab", &["shift"]);
    lapce.type_text("r");
    lapce.settle();
    assert_eq!(text(&lapce), "wor");
    lapce.press_key("Tab", &[]);
    has_the_keys(&mut lapce, LIST, "Tab");
    lapce.click_node(CROSS);
    has_the_keys(&mut lapce, FIELD, "the cross");
    assert_eq!(text(&lapce), "");
    with_first_tab(&mut lapce, move |tab| {
        tab.run_workbench_command(toggle, None)
    });
    lapce.settle();
    assert!(!has_node(&lapce.snapshot(), FIELD), "the panel is closed");
}

pub fn the_keys_stay_at_their_row_as_the_search_is_emptied() {
    let mut lapce = start(work_of_each_kind());
    open_panel(&mut lapce);
    let all = [LOOSE, KEYS, PANEL, WORK];
    wait_for_rows(&mut lapce, "all", &all);
    move_pointer(&lapce, 700.0, 600.0);
    lapce.press_key("/", &[]);
    for way in ["Escape", "the cross", "Backspace"] {
        lapce.type_text("w");
        wait_for_rows(&mut lapce, way, &[KEYS, PANEL, WORK, WENT_IN]);
        lapce.press_key("ArrowDown", &[]);
        lapce.settle();
        assert_eq!(at(&mut lapce).as_deref(), Some("review-panel"));
        match way {
            "the cross" => lapce.click_node(CROSS),
            key => lapce.press_key(key, &[]),
        }
        wait_for_rows(&mut lapce, way, &all);
        has_the_keys(&mut lapce, FIELD, way);
        assert_eq!(at(&mut lapce).as_deref(), Some("review-panel"), "{way}");
    }
    // Also at the first match, which no key went to.
    lapce.type_text("w");
    wait_for_rows(&mut lapce, "with a w", &[KEYS, PANEL, WORK, WENT_IN]);
    assert_eq!(at(&mut lapce).as_deref(), Some("review-keys"));
    lapce.press_key("Escape", &[]);
    wait_for_rows(&mut lapce, "all", &all);
    assert_eq!(at(&mut lapce).as_deref(), Some("review-keys"));
    // It is under a head that is closed again.
    lapce.type_text("went");
    wait_for_rows(&mut lapce, "what is merged", &[WENT_IN]);
    assert_eq!(at(&mut lapce).as_deref(), Some("went-in"));
    lapce.press_key("Escape", &[]);
    wait_for_rows(&mut lapce, "all", &all);
    assert_eq!(at(&mut lapce).as_deref(), Some("work"));
}

pub fn the_heads_are_open_and_counted_under_a_search() {
    let pages = json!({ "first": page(100, 12, None) });
    let (fixture, _) = with_pages(&pages, 12);
    let mut lapce = open_and_search(fixture);
    let closed = lapce.snapshot();
    assert!(head(&closed, "12 pull requests by others"), "{closed}");
    assert!(head(&closed, "2 merged"), "{closed}");

    lapce.type_text("#10");
    stop_typing(&mut lapce);
    let o = lapce.wait_for("ten of them", |o| head(o, "10 of 12 by others"));
    assert_eq!(numbers(&o).len(), 10, "{o}");
    assert!(!o.contains("merged\""), "no head without a match: {o}");
    assert!(!o.contains("Looking at"), "{o}");

    // One that is closed is so for this text.
    let others = "ListBoxOption \"10 of 12 by others\"";
    lapce.click_node(others);
    lapce.wait_for("none", |o| numbers(o).is_empty() && has_node(o, others));
    lapce.click_node(FIELD);
    lapce.press_key("End", &[]);
    lapce.type_text("1");
    let o = lapce.wait_for("another text", |o| head(o, "1 of 12 by others"));
    assert_eq!(numbers(&o), [101]);

    lapce.press_key("Escape", &[]);
    lapce.type_text("squashed");
    let o = lapce.wait_for("what is merged", |o| head(o, "1 of 2 merged"));
    assert!(o.contains("Pull request 14,"), "{o}");
    assert!(!o.contains("by others\""), "no head without a match: {o}");
    lapce.press_key("Escape", &[]);
    let o = lapce.wait_for("as before", |o| head(o, "2 merged"));
    assert!(
        numbers(&o).is_empty() && !o.contains("Pull request 14,"),
        "{o}"
    );
    assert!(head(&o, "12 pull requests by others"), "{o}");
}

fn three_pages() -> Value {
    json!({
        "first": page(100, 30, Some("a")),
        "a": page(130, 30, Some("b")),
        "b": page(160, 17, None),
    })
}

pub fn a_search_asks_for_the_missing_pages_once_it_is_typed() {
    let (fixture, folder) = with_pages(&three_pages(), 77);
    let mut lapce = open_and_search(fixture);
    let asked = |name: &str| folder.join(format!("asked-{name}")).exists();
    lapce.type_text("#17");
    lapce.settle();
    pass_time(&mut lapce, 400);
    lapce.type_text("5");
    lapce.settle();
    let o = lapce.snapshot();
    assert!(head(&o, "Looking at 0 of 77 by others..."), "{o}");
    pass_time(&mut lapce, 400);
    lapce.settle();
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!asked("a"), "a word half typed");

    // It waits at the second page.
    pass_time(&mut lapce, 100);
    let o = lapce.wait_for("the one", |o| numbers(o) == [175]);
    assert!(head(&o, "1 of 77 by others"), "{o}");
    lapce.wait_for("their end", |o| !o.contains("Looking at"));
    assert!(asked("last"));
    assert_eq!(known(&lapce), 77);

    // All are there: nothing is asked for again, and what is not found is not there.
    for name in ["a", "b", "last"] {
        std::fs::remove_file(folder.join(format!("asked-{name}"))).unwrap();
    }
    lapce.type_text("9");
    stop_typing(&mut lapce);
    let o = lapce.wait_for("none", |o| o.contains("No match for \\\"#1759\\\"."));
    assert!(rows(&o).is_empty(), "{o}");
    assert_eq!(at(&mut lapce), None, "there is nothing to press");
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!asked("a") && !asked("last"));

    // After the time that they stay all of them are asked for, and those that are known are there.
    lapce.press_key("Escape", &[]);
    pass_time(&mut lapce, 5 * 60 * 1000);
    lapce.type_text("#175");
    stop_typing(&mut lapce);
    lapce.wait_until("all again", || asked("a") && asked("last"));
    let o = lapce.wait_for("the one", |o| numbers(o) == [175]);
    assert!(!o.contains("Looking at"), "{o}");
}

pub fn a_search_asks_for_nothing_that_nobody_waits_for() {
    let (fixture, folder) = with_pages(&three_pages(), 77);
    let mut lapce = open_and_search(fixture);
    let asked = |name: &str| folder.join(format!("asked-{name}")).exists();
    let is_quiet = |lapce: &mut Lapce, why: &str| {
        stop_typing(lapce);
        std::thread::sleep(std::time::Duration::from_millis(300));
        lapce.settle();
        assert!(!asked("b"), "{why}");
    };
    // The first of the first page, where the keys stay. The row that asks as it comes in sight is not under it.
    lapce.click_node("ListBoxOption \"77 pull requests by others\"");
    lapce.wait_until_app("the first page", |lapce| known(lapce) == 30);
    lapce.settle();
    lapce.click_node(FIELD);
    lapce.type_text("#129");
    lapce.wait_for("the one", |o| numbers(o) == [129]);
    pass_time(&mut lapce, 400);
    lapce.settle();
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!asked("b"), "a word half typed");
    let o = lapce.snapshot();
    assert!(!o.contains("Asking GitHub"), "{o}");
    lapce.press_key("Escape", &[]);
    lapce.type_text("zig");
    lapce.press_key("Escape", &[]);
    is_quiet(&mut lapce, "an empty field");
    lapce.type_text("zig");
    lapce.settle();
    lapce.click_panel_switcher("Source Control");
    is_quiet(&mut lapce, "a closed panel");
    open_panel(&mut lapce);
    lapce.wait_until("the second page", || asked("b"));
    lapce.wait_for("none", |o| o.contains("No match for \\\"zig\\\"."));
}

pub fn a_search_asks_for_nothing_behind_another_app() {
    let (fixture, folder) = with_pages(&three_pages(), 77);
    let mut lapce = open_and_search(fixture);
    let window_has_keys = |lapce: &mut Lapce, has: bool| {
        lapce.with_headless(move |lapce| {
            let window = lapce.app.windows()[0];
            let event = WindowEvent::Focused(has);
            lapce.app.send_window_event(window, event);
        });
        lapce.settle();
    };
    lapce.type_text("zig");
    window_has_keys(&mut lapce, false);
    stop_typing(&mut lapce);
    std::thread::sleep(std::time::Duration::from_millis(300));
    lapce.settle();
    assert!(!folder.join("asked-a").exists());
    assert_eq!(known(&lapce), 0);
    window_has_keys(&mut lapce, true);
    lapce.wait_for("none", |o| o.contains("No match for \\\"zig\\\"."));
    assert_eq!(known(&lapce), 77);
}

pub fn pull_requests_of_others_are_listed_without_own_work() {
    let (_, folder) = of_each_state();
    let none = json!({ "own": {"nodes": []}, "asked": {"nodes": []} });
    put(&folder, "answer", &answer(&none));
    put(
        &folder,
        "pages",
        &json!({ "first": page(100, 7, None) }).to_string(),
    );
    let fixture = Fixture::new().file("kept.txt", "kept\n").git("main", &[]);
    let url = "https://github.com/lapce/lapce";
    git_in(fixture.workspace(), &["remote", "add", "origin", url]);
    // No test asks the real one.
    let never = ["config", "protocol.https.allow", "never"];
    git_in(fixture.workspace(), &never);
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    let o = lapce.wait_for("theirs", |o| head(o, "7 pull requests by others"));
    assert!(rows(&o).is_empty(), "{o}");
    assert!(!o.contains("No branches yet."), "{o}");
    lapce.click_node(FIELD);
    lapce.type_text("#103");
    stop_typing(&mut lapce);
    lapce.wait_for("one of them", |o| numbers(o) == [103]);
}

/// It stays where it stood, among those that are merged.
pub fn merged_work_that_becomes_the_windows_is_counted_still() {
    let fixture = work_of_each_kind();
    let folder = fixture.workspace().to_path_buf();
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &[LOOSE, KEYS, PANEL, WORK]);
    move_pointer(&lapce, 700.0, 600.0);
    lapce.click_node(FIELD);
    lapce.type_text("went");
    wait_for_rows(&mut lapce, "the one", &[WENT_IN]);
    git_in(&folder, &["checkout", "-q", "went-in"]);
    let o = lapce.wait_for("the window's", |o| {
        let rows = rows(o);
        rows.len() == 1 && rows[0].contains("merged, This window")
    });
    assert!(head(&o, "1 of 1 merged"), "{o}");
}

pub fn a_search_ends_after_ten_pages() {
    let mut pages = serde_json::Map::new();
    for n in 0..12_u64 {
        let name = if n == 0 {
            "first".to_string()
        } else {
            format!("p{n}")
        };
        let next = format!("p{}", n + 1);
        pages.insert(name, page(1000 + 3 * n, 3, Some(&next)));
    }
    let (fixture, folder) = with_pages(&Value::Object(pages), 4812);
    let mut lapce = open_and_search(fixture);
    lapce.type_text("1029");
    stop_typing(&mut lapce);
    let o = lapce.wait_for("its end", |o| head(o, "30 of 4812 searched."));
    assert!(has_node(&o, "Button \"Search on GitHub\""), "{o}");
    assert_eq!(numbers(&o), [1029]);
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!folder.join("asked-p11").exists());
    // No other system has a stand-in for the browser.
    if cfg!(target_os = "linux") {
        lapce.click_node("Button \"Search on GitHub\"");
        let opened = folder.join("opened");
        lapce.wait_until("the page", || opened.exists());
        assert_eq!(
            std::fs::read_to_string(opened).unwrap(),
            "https://github.com/lapce/lapce/pulls?q=is%3Apr+is%3Aopen+1029"
        );
        lapce.click_node(FIELD);
        lapce.press_key("End", &[]);
    }
    lapce.type_text("9");
    stop_typing(&mut lapce);
    let o = lapce.wait_for("none", |o| rows(o).is_empty());
    assert!(head(&o, "30 of 4812 searched."), "it is not known: {o}");
}

pub fn a_search_that_does_not_reach_github_says_so() {
    let (fixture, folder) = with_pages(&three_pages(), 77);
    let mut lapce = open_and_search(fixture);
    put(&folder, "unreached", "");
    lapce.type_text("#11");
    stop_typing(&mut lapce);
    let why = "No match for \\\"#11\\\". 77 of 77 by others not searched\
               : GitHub can't be reached.\"";
    let o = lapce.wait_for("why", |o| o.contains(why));
    assert!(rows(&o).is_empty(), "{o}");
    let first = at(&mut lapce);
    assert!(first.is_some_and(|name| name.starts_with("No match")));
    // GitHub is asked for the list again, whose line says why then. An answer that is younger than
    // ten seconds would be taken again.
    std::thread::sleep(std::time::Duration::from_secs(10));
    lapce.click_panel_switcher("Source Control");
    lapce.settle();
    open_panel(&mut lapce);
    lapce.wait_for("the line", |o| {
        o.contains("GitHub can't be reached. Pull requests are as of")
            && o.contains("77 of 77 by others not searched.\"")
    });
    std::fs::remove_file(folder.join("unreached")).unwrap();
    lapce.click_node("Button \"Try Again\"");
    lapce.wait_for("all", |o| !o.contains("not searched"));
    assert_eq!(known(&lapce), 77);
    let o = lapce.snapshot();
    assert_eq!(numbers(&o).len(), 10, "{o}");
    let first = rows(&o)[0].split(':').next().unwrap().to_string();
    assert_eq!(
        at(&mut lapce),
        Some(first),
        "not at the last row, which has gone"
    );
}

pub fn what_matches_is_in_sight_in_a_narrow_panel() {
    let mut first = page(100, 1, None);
    let title = "Keep the height of the tabs where a person has put it, zig";
    first["nodes"][0]["title"] = title.into();
    let (fixture, _) = with_pages(&json!({ "first": first }), 1);
    let mut lapce = open_and_search(fixture);
    set_panel_width(&mut lapce, 250.0);
    lapce.type_text("zig");
    stop_typing(&mut lapce);
    let o = lapce.wait_for("it", |o| numbers(o) == [100]);
    let is_cut = |node: &str| node.contains("\"...") && node.contains("zig\"");
    assert!(nodes(&o).any(is_cut), "{o}");
    lapce.press_key("Escape", &[]);
    lapce.type_text("of-100");
    let o = lapce.wait_for("by its branch", |o| numbers(o) == [100]);
    assert!(o.contains("of-100\""), "{o}");
}

/// The bar stays on its row as more come, and Enter opens that one.
pub fn a_row_is_opened_while_more_are_looked_for() {
    let (fixture, _) = with_pages(&three_pages(), 77);
    let own = fixture.workspace().file_name().unwrap();
    let own = own.to_str().unwrap().to_string();
    let mut lapce = open_and_search(fixture);
    lapce.type_text("o");
    lapce.settle();
    let o =
        lapce.wait_for("it asks", |o| head(o, "Looking at 0 of 77 by others..."));
    assert_eq!(rows(&o)[0], LOOSE);
    lapce.press_key("ArrowDown", &[]);
    lapce.settle();
    let row = at(&mut lapce);
    assert_ne!(row.as_deref(), Some("loose"));
    stop_typing(&mut lapce);
    lapce.wait_for("all", |o| head(o, "77 of 77 by others"));
    lapce.settle();
    assert_eq!(at(&mut lapce), row);
    has_the_keys(&mut lapce, FIELD, "more have come");
    lapce.press_key("ArrowUp", &[]);
    lapce.press_key("Enter", &[]);
    lapce.wait_until_app("its tab", |lapce| {
        folders(lapce) == [[own.clone(), "*loose".to_string()]]
    });
    // Each has a text of its own.
    let text = lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        let window = windows.values().next().unwrap();
        let tab = window.active_window_tab().unwrap();
        tab.all_work.search.text().get_untracked()
    });
    assert_eq!(text, "");
    assert_eq!(self::text(&lapce), "o");
}

pub fn the_order_stands_still_under_a_search() {
    let fixture = work_of_each_kind();
    let panel = beside(&fixture, "panel");
    let path = panel.to_str().unwrap();
    let folder = fixture.workspace().to_path_buf();
    git_in(&folder, &["worktree", "add", "-q", path, "review-panel"]);
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &[LOOSE, KEYS, PANEL, WORK]);
    move_pointer(&lapce, 700.0, 600.0);
    lapce.click_node(FIELD);
    move_pointer(&lapce, 700.0, 600.0);
    lapce.type_text("review");
    wait_for_rows(&mut lapce, "the two", &[KEYS, PANEL]);
    let names = |o: &str| -> Vec<String> {
        let name = |row: String| row.split(':').next().unwrap().to_string();
        rows(o).into_iter().map(name).collect()
    };
    commit(&panel, "a.txt", "More files", -1200);
    let o = lapce.wait_for("its title", |o| o.contains("More files"));
    assert_eq!(names(&o), ["review-keys", "review-panel"]);
    lapce.press_key("Escape", &[]);
    let o = lapce.wait_for("all", |o| names(o).len() == 4);
    assert_eq!(names(&o)[0], "review-panel");
}

pub fn the_row_of_the_search_is_brought_in_sight() {
    let pages = json!({ "first": page(100, 30, Some("a")) });
    let (fixture, _) = with_pages(&pages, 77);
    let mut lapce = open_and_search(fixture);
    let wheel = |lapce: &mut Lapce, down: f32| {
        let (x, y, _, _) = lapce.node_bounds(LIST);
        turn_wheel(lapce, x + 100.0, y + 100.0, 0.0, down);
        move_pointer(lapce, 700.0, 600.0);
        lapce.settle();
        assert_eq!(at(lapce), None, "it is scrolled away");
    };
    lapce.click_node("ListBoxOption \"77 pull requests by others\"");
    lapce.wait_until_app("the first page", |lapce| known(lapce) == 30);
    lapce.settle();
    lapce.click_node(FIELD);
    lapce.settle();
    wheel(&mut lapce, -9.0);
    // At once, as only those of others match it, and the row that asks for more goes with it.
    lapce.send_ime(Ime::Commit("of-1".to_string()));
    lapce.wait_for("some", |o| head(o, "30 of 77 by others"));
    let first = at(&mut lapce);
    assert!(first.is_some(), "a text brings the first one in sight");
    // Emptied before the next page is asked for, whose rows would come in sight too.
    lapce.press_key("Escape", &[]);
    lapce.send_ime(Ime::Commit("#110".to_string()));
    lapce.wait_for("the one", |o| numbers(o) == [110]);
    lapce.press_key("Escape", &[]);
    lapce.wait_for("all", |o| numbers(o).len() > 1);
    lapce.settle();
    let its = at(&mut lapce);
    assert!(its.is_some_and(|name| name.starts_with("Pull request 110,")));
    lapce.send_ime(Ime::Commit("of-1".to_string()));
    lapce.wait_for("some", |o| head(o, "30 of 77 by others"));

    for _ in 0..40 {
        lapce.press_key("ArrowDown", &[]);
    }
    lapce.settle();
    let why = "47 of 77 by others not searched: GitHub can't be reached.";
    let last = Some(why.to_string());
    stop_typing(&mut lapce);
    lapce.wait_for("why", |o| head(o, why));
    lapce.settle();
    assert_eq!(at(&mut lapce), last);
    let whole = |lapce: &mut Lapce| {
        let [row, list] = [format!("ListBoxOption \"{why}\""), LIST.to_string()]
            .map(|node| lapce.node_bounds(&node));
        assert!(
            row.1 + row.3 <= list.1 + list.3 + 0.5,
            "{row:?} in {list:?}"
        );
    };
    whole(&mut lapce);
    wheel(&mut lapce, 10.0);
    lapce.press_key("ArrowDown", &[]);
    lapce.settle();
    assert_eq!(at(&mut lapce), last, "Down does, also at the last one");
    whole(&mut lapce);
}

/// A key of the list is the input method's as long as it composes.
pub fn an_input_method_has_the_keys_of_the_search() {
    let mut lapce = start(work_of_each_kind());
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &[LOOSE, KEYS, PANEL, WORK]);
    move_pointer(&lapce, 700.0, 600.0);
    lapce.click_node(FIELD);
    lapce.type_text("w");
    lapce.settle();
    let before = at(&mut lapce);
    lapce.send_ime(Ime::Preedit("ni".to_string(), Some((2, 2))));
    lapce.settle();
    for key in ["ArrowDown", "Escape"] {
        lapce.press_key(key, &[]);
        lapce.settle();
        assert_eq!(text(&lapce), "w", "after {key}");
        assert_eq!(at(&mut lapce), before, "after {key}");
        lapce.send_ime(Ime::Preedit("ni".to_string(), Some((2, 2))));
        lapce.settle();
    }
    lapce.send_ime(Ime::Preedit(String::new(), None));
    lapce.press_key("ArrowDown", &[]);
    lapce.settle();
    assert_ne!(at(&mut lapce), before);
}

/// The key is the one that the command has, whichever that is.
pub fn the_search_tells_its_key_under_the_pointer() {
    let own = match cfg!(target_os = "macos") {
        true => "meta+shift+b",
        false => "ctrl+shift+b",
    };
    let keymap = |key: &str, command: &str| {
        format!("[[keymaps]]\nkey = \"{key}\"\ncommand = \"{command}\"\n")
    };
    let keys = keymap(own, "-toggle_branches_focus")
        + &keymap("f8", "toggle_branches_focus");
    let mut lapce = start(work_of_each_kind().keymaps(&keys));
    open_panel(&mut lapce);
    let (x, y, width, height) = lapce.node_bounds(FIELD);
    move_pointer(&lapce, x + width / 2.0, y + height / 2.0);
    pass_time(&mut lapce, 1000);
    let told = "Label value=\"By title, branch, number or author  F8\"";
    lapce.wait_for("the tip", |o| has_node(o, told));
}

pub fn tab_stops_at_the_buttons_between_the_search_and_the_list() {
    let (fixture, folder) = of_each_state();
    put(&folder, "signed-out", "");
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    let sign_in = "Button \"Sign In to GitHub\"";
    let closes = "Button \"Close for This Repository\"";
    lapce.wait_for("the line", |o| has_node(o, sign_in));
    lapce.click_node(FIELD);
    has_the_keys(&mut lapce, FIELD, "a click");
    for to in [sign_in, closes, LIST] {
        lapce.press_key("Tab", &[]);
        has_the_keys(&mut lapce, to, "Tab");
    }
    for to in [closes, sign_in, FIELD] {
        lapce.press_key("Tab", &["shift"]);
        has_the_keys(&mut lapce, to, "Shift and Tab");
    }
}

pub fn clean_up_gives_the_search_back() {
    let (merged, _) = two();
    let mut lapce = start(merged.fixture);
    open_panel(&mut lapce);
    lapce.wait_for("what is merged", |o| head(o, "2 merged"));
    lapce.click_node("ListBoxOption \"2 merged\"");
    let clean_up = "Button \"Clean Up...\"";
    lapce.wait_for("its button", |o| has_node(o, clean_up));
    lapce.click_node(FIELD);
    lapce.type_text("without");
    let o = lapce.wait_for("the one", |o| head(o, "1 of 2 merged"));
    assert!(!has_node(&o, clean_up), "it is of all, not of these: {o}");
    lapce.run_command("Clean Up Merged Branches...");
    let o = lapce.wait_for("the boxes", |o| boxes(o).len() == 2);
    assert!(!has_node(&o, FIELD), "{o}");
    lapce.press_key("Escape", &[]);
    let o = lapce.wait_for("the list", |o| head(o, "1 of 2 merged"));
    assert!(has_node(&o, FIELD) && boxes(&o).is_empty(), "{o}");
    assert_eq!(text(&lapce), "without");

    // The key of the panel leads to what is there.
    lapce.run_command("Clean Up Merged Branches...");
    lapce.wait_for("the boxes", |o| boxes(o).len() == 2);
    with_first_tab(&mut lapce, |tab| tab.common.focus.set(Focus::Workbench));
    lapce.run_command("Toggle Branches and Pull Requests Focus");
    has_the_keys(
        &mut lapce,
        "ListBox \"Delete merged or closed branches",
        "the command",
    );
    lapce.press_key("Escape", &[]);
    has_the_keys(&mut lapce, LIST, "Escape");
}

pub fn a_search_asks_for_nothing_while_clean_up_chooses() {
    let (fixture, folder) = with_pages(&three_pages(), 77);
    let mut lapce = open_and_search(fixture);
    lapce.type_text("zig");
    lapce.settle();
    lapce.run_command("Clean Up Merged Branches...");
    lapce.settle();
    assert!(!has_node(&lapce.snapshot(), FIELD));
    stop_typing(&mut lapce);
    std::thread::sleep(std::time::Duration::from_millis(300));
    lapce.settle();
    assert_eq!(known(&lapce), 0);
    assert!(!folder.join("asked-a").exists());
    lapce.press_key("Escape", &[]);
    lapce.wait_for("none", |o| o.contains("No match for \\\"zig\\\"."));
    assert_eq!(known(&lapce), 77);
}
