//! What the panel says where GitHub's own command cannot ask, and the pull requests of others.

use std::path::Path;

use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
use serde_json::{Value, json};

use crate::{
    branches_panel::{give_keys_to_the_panel, open_panel, wait_for_rows},
    driver::{Lapce, bounds, find_node, has_node, nodes},
    github::{ANSWERS, OF_ALL, of_each_state, pull_request},
    review_panel::{rows, set_panel_width, start},
    terminal,
    tests::{
        self, move_pointer, pass_time, read_first_tab, restart, with_first_tab,
    },
};

const SIGN_IN: &str = "Button \"Sign In to GitHub\"";
const CROSS: &str = "Button \"Close for This Repository\"";
const NOT_LISTED: &str = "Label value=\"Pull requests are not listed.\"";

pub fn put(folder: &Path, name: &str, text: &str) {
    std::fs::write(folder.join(name), text).unwrap();
}

/// How many terminals there are.
fn terminals(lapce: &Lapce) -> usize {
    tests::terminals(lapce).0.concat().len()
}

fn text_of_the_terminal(lapce: &Lapce) -> String {
    let (ids, tab, terminal) = tests::terminals(lapce);
    terminal::text(lapce, ids[tab][terminal])
}

pub fn a_sign_in_that_ends_well_closes_its_terminal() {
    let (fixture, folder) = of_each_state();
    put(&folder, "signed-out", "");
    put(&folder, "login-waits", "");
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    let o = lapce.wait_for("the line", |o| has_node(o, SIGN_IN));
    assert!(has_node(&o, NOT_LISTED), "{o}");
    assert!(has_node(&o, CROSS), "{o}");
    assert!(rows(&o).len() > 2, "the branches are under it");

    let before = terminals(&lapce);
    lapce.click_node(SIGN_IN);
    lapce.wait_until("gh", || folder.join("login").exists());
    let words = std::fs::read_to_string(folder.join("login")).unwrap();
    assert_eq!(words, "auth login --hostname github.com");
    lapce.wait_until_app("its words", |lapce| {
        text_of_the_terminal(lapce).contains("one-time code: ABCD-1234")
    });
    assert_eq!(terminals(&lapce), before + 1);
    let there_are = tests::terminals(&lapce).0;
    lapce.click_node(SIGN_IN);
    lapce.settle();
    let there_are_now = tests::terminals(&lapce).0;
    assert_eq!(there_are_now, there_are, "it goes to the one there is");
    move_pointer(&lapce, 700.0, 600.0);
    std::fs::remove_file(folder.join("login-waits")).unwrap();
    wait_for_rows(&mut lapce, "all", &OF_ALL);
    lapce.wait_until_app("that it closes", |lapce| terminals(lapce) == before);
    let o = lapce.snapshot();
    assert!(!has_node(&o, SIGN_IN) && !has_node(&o, NOT_LISTED), "{o}");
}

pub fn a_sign_in_that_fails_keeps_its_words() {
    let (fixture, folder) = of_each_state();
    put(&folder, "signed-out", "");
    put(&folder, "login-ends", "1");
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    lapce.wait_for("the line", |o| has_node(o, SIGN_IN));
    let before = terminals(&lapce);
    for _ in 0..2 {
        lapce.click_node(SIGN_IN);
        lapce.wait_until_app("its end", |lapce| {
            read_first_tab(lapce, |tab| {
                let tab = tab.terminal.active_tab(false);
                let terminal = tab.and_then(|tab| tab.active_terminal(false));
                let sign_in = terminal.and_then(|it| it.sign_in.get_untracked());
                sign_in.is_some_and(|sign_in| sign_in.has_failed)
            })
        });
        lapce.settle();
        assert_eq!(terminals(&lapce), before + 1);
        let text = text_of_the_terminal(&lapce);
        assert!(text.contains("one-time code: ABCD-1234"), "{text}");
        assert!(has_node(&lapce.snapshot(), SIGN_IN));
    }
}

pub fn a_sign_in_that_does_not_start_is_begun_again() {
    let (fixture, folder) = of_each_state();
    put(&folder, "signed-out", "");
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    lapce.wait_for("the line", |o| has_node(o, SIGN_IN));
    let before = terminals(&lapce);
    let gh = read_first_tab(&lapce, |tab| tab.all_work.gh.get_untracked());
    with_first_tab(&mut lapce, |tab| {
        tab.all_work.gh.set("no-such-gh".to_string())
    });
    lapce.click_node(SIGN_IN);
    lapce.wait_until_app("that it does not start", |lapce| {
        read_first_tab(lapce, |tab| {
            let tab = tab.terminal.active_tab(false);
            let terminal = tab.and_then(|tab| tab.active_terminal(false));
            terminal.is_some_and(|it| it.launch_error.get_untracked().is_some())
        })
    });
    assert_eq!(terminals(&lapce), before + 1);
    with_first_tab(&mut lapce, |tab| tab.all_work.gh.set(gh));
    put(&folder, "login-waits", "");
    lapce.click_node(SIGN_IN);
    lapce.wait_until("gh", || folder.join("login").exists());
    lapce.settle();
    assert_eq!(terminals(&lapce), before + 1, "in the place of the other");
    std::fs::remove_file(folder.join("login-waits")).unwrap();
    wait_for_rows(&mut lapce, "all", &OF_ALL);
    lapce.wait_until_app("that both close", |lapce| terminals(lapce) == before);
}

pub fn the_cross_closes_the_line_for_good() {
    let (fixture, folder) = of_each_state();
    put(&folder, "signed-out", "");
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    lapce.wait_for("the line", |o| has_node(o, SIGN_IN));
    let (x, y, taken, height) = lapce.node_bounds(CROSS);
    move_pointer(&lapce, x + taken / 2.0, y + height / 2.0);
    pass_time(&mut lapce, 1_000);
    let tip = "Label value=\"Close for This Repository\"";
    lapce.wait_for("what the cross does", |o| has_node(o, tip));
    // By the keys: from the list back to the cross.
    give_keys_to_the_panel(&mut lapce);
    lapce.press_key("Tab", &["shift"]);
    lapce.press_key("Enter", &[]);
    let o = lapce.wait_for("no line", |o| !has_node(o, SIGN_IN));
    assert!(!has_node(&o, NOT_LISTED), "{o}");
    let mut lapce = restart(lapce);
    let is_told = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| !tab.all_work.github.get_untracked().is_empty())
    };
    lapce.wait_until_app("that nobody is signed in", is_told);
    lapce.settle();
    let o = lapce.snapshot();
    assert!(rows(&o).len() > 2 && !has_node(&o, SIGN_IN), "{o}");
    // The command is still there.
    lapce.run_command("Sign In to GitHub");
    lapce.wait_until("gh", || folder.join("login").exists());
    wait_for_rows(&mut lapce, "all", &OF_ALL);
}

pub fn the_line_gives_way_in_a_narrow_panel() {
    let (fixture, folder) = of_each_state();
    put(&folder, "signed-out", "");
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    lapce.wait_for("the line", |o| has_node(o, SIGN_IN));
    let mut heights = Vec::new();
    for width in [130.0, 180.0, 460.0] {
        set_panel_width(&mut lapce, width);
        let o = lapce.snapshot();
        let of = |node: &str| bounds(find_node(&o, node).unwrap()).unwrap();
        let (x, y, taken, _) = of(SIGN_IN);
        assert!(
            x >= 10.0 && x + taken <= width - 10.0,
            "{width}: {x} {taken}"
        );
        let (cross, _, its, _) = of(CROSS);
        assert!(cross + its <= width, "{width}: {cross} {its}");
        let (_, text, text_width, height) = of(NOT_LISTED);
        assert!(text + height <= y, "{width}: the button is under the text");
        assert!(10.0 + text_width <= cross, "{width}: {text_width} {cross}");
        heights.push(height);
    }
    assert!(heights[0] > heights[2], "it wraps: {heights:?}");
}

pub fn github_that_is_not_reached_is_told_of() {
    let (fixture, folder) = of_each_state();
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &OF_ALL);
    put(&folder, "unreached", "");
    // An answer that is younger than ten seconds would be taken again.
    std::thread::sleep(std::time::Duration::from_secs(10));
    let mut lapce = restart(lapce);
    let line = "Label value=\"GitHub can't be reached. Pull requests are as of ";
    let o = lapce.wait_for("the line", |o| o.contains(line));
    assert!(!has_node(&o, CROSS), "{o}");
    // Its lines are counted after a row is there.
    wait_for_rows(&mut lapce, "what was known stays", &OF_ALL);
}

/// `count` of ann's from number `first`, with what the next page is asked for with.
pub fn page(first: u64, count: u64, next: Option<&str>) -> Value {
    let node = |number| {
        let mut node = pull_request(number, &format!("of-{number}"));
        node["author"]["login"] = "ann".into();
        node
    };
    let nodes: Vec<_> = (first..first + count).map(node).collect();
    json!({ "nodes": nodes, "next": next })
}

fn by_ann(outline: &str) -> usize {
    rows(outline)
        .iter()
        .filter(|row| row.contains(": by ann"))
        .count()
}

pub fn others_are_asked_for_as_one_scrolls() {
    let (fixture, folder) = of_each_state();
    let text = std::fs::read_to_string(folder.join("answer")).unwrap();
    let mut answer: Value = serde_json::from_str(&text).unwrap();
    answer["data"]["repository"]["open"]["totalCount"] = 74.into();
    put(&folder, "answer", &answer.to_string());
    // 22 is in the list, as it asks for a review.
    let pages = json!({
        "first": page(100, 30, Some("a")),
        "a": page(130, 30, Some("b")),
        "b": page(160, 10, None),
    });
    put(&folder, "pages", &pages.to_string());
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &OF_ALL);
    move_pointer(&lapce, 700.0, 600.0);
    let head = "ListBoxOption \"70 pull requests by others\"";
    let asked = |name: &str| folder.join(format!("asked-{name}")).exists();
    lapce.wait_for("how many", |o| has_node(o, head));
    lapce.settle();
    assert!(!asked("a"), "nobody wants them yet");

    // GitHub is not reached, and then it is.
    put(&folder, "unreached", "");
    lapce.click_node(head);
    let why = "ListBoxOption \"GitHub can't be reached.\"";
    let again = "Button \"Try Again\"";
    let o = lapce.wait_for("why", |o| has_node(o, why));
    let bounds_of =
        |o: &str, node: &str| bounds(find_node(o, node).unwrap()).unwrap();
    let ((_, top, _, height), (_, y, _, of_button)) =
        (bounds_of(&o, why), bounds_of(&o, again));
    assert!(y > top && y + of_button <= top + height, "{o}");
    // The row under it stands below the button.
    let next = nodes(&o)
        .skip_while(|node| !node.starts_with(why))
        .filter(|node| node.starts_with("ListBoxOption") && !node.starts_with(why));
    let next = next.filter_map(bounds).next().unwrap();
    assert!(next.1 >= top + height - 0.5, "{o}");
    // In a panel that is a little too narrow for them the words take more lines.
    let text = "Label value=\"GitHub can't be reached.\"";
    let (x, _, in_a_line, _) = bounds_of(&o, text);
    set_panel_width(&mut lapce, x + in_a_line - 2.0);
    let o = lapce.wait_for("it has grown", |o| bounds_of(o, why).3 > height + 5.0);
    let ((x, _, width, _), (left, _, all, _)) =
        (bounds_of(&o, text), bounds_of(&o, why));
    assert!(x + width <= left + all, "{o}");
    set_panel_width(&mut lapce, 250.0);
    std::fs::remove_file(folder.join("unreached")).unwrap();
    lapce.click_node(again);
    let o = lapce.wait_for("the first", |o| by_ann(o) > 1);
    assert!(has_node(&o, head), "{o}");
    assert!(
        has_node(&o, "ListBoxOption \"Pull request 128, The title of 128\""),
        "{o}"
    );
    lapce.settle();
    assert!(!asked("b"), "the last of the first are not in sight");
    let known = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let is_others = |row: &&lapce_app::all_work::WorkRow| row.is_others;
            let rows = tab.all_work.rows;
            rows.with_untracked(|rows| rows.iter().filter(is_others).count())
        })
    };
    assert_eq!(known(&lapce), 30);
    give_keys_to_the_panel(&mut lapce);
    for count in [60, 70] {
        // To the end, where the row is that more come after. They come one page at a time, as
        // the end is not in sight then.
        lapce.press_key("End", &[]);
        lapce.wait_until_app("some more", |lapce| known(lapce) == count);
        lapce.settle();
        assert_eq!(known(&lapce), count);
    }
    assert!(asked("last"));

    // From the last of them left goes to the row over them, and then closes it.
    for key in ["ArrowUp", "ArrowLeft", "ArrowLeft"] {
        lapce.press_key(key, &[]);
        lapce.settle();
    }
    lapce.settle();
    let o = lapce.snapshot();
    assert!(has_node(&o, head), "{o}");
    assert_eq!(by_ann(&o), 1, "{o}");

    // As it opens again the first ones are asked for again.
    std::fs::remove_file(folder.join("asked-a")).unwrap();
    lapce.press_key("ArrowRight", &[]);
    lapce.wait_until("the first page", || asked("a"));
}

pub fn others_are_asked_for_anew_as_the_panel_comes_back() {
    let (fixture, folder) = of_each_state();
    let all = json!({ "first": page(100, 3, None) });
    put(&folder, "pages", &all.to_string());
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    let head = lapce.wait_for("how many", |o| o.contains("pull requests by others"));
    move_pointer(&lapce, 700.0, 600.0);
    let head = head
        .lines()
        .find(|line| line.contains("by others"))
        .unwrap();
    let name = head.trim().split('"').nth(1).unwrap().to_string();
    let head = format!("ListBoxOption \"{name}\"");
    lapce.click_node(&head);
    lapce.wait_for("three", |o| by_ann(o) == 4);
    move_pointer(&lapce, 700.0, 600.0);

    // Two are merged meanwhile.
    let one = json!({ "first": page(102, 1, None) });
    put(&folder, "pages", &one.to_string());
    let asked = folder.join("asked-last");
    std::fs::remove_file(&asked).unwrap();
    let leave_and_come_back = |lapce: &mut Lapce| {
        lapce.click_panel_switcher("Source Control");
        lapce.settle();
        open_panel(lapce);
        move_pointer(lapce, 700.0, 600.0);
    };
    leave_and_come_back(&mut lapce);
    std::thread::sleep(std::time::Duration::from_millis(500));
    lapce.settle();
    assert!(!asked.exists(), "they were asked for a moment ago");
    pass_time(&mut lapce, 5 * 60 * 1_000);
    assert!(!asked.exists(), "nobody has left it");
    leave_and_come_back(&mut lapce);
    let o = lapce.wait_for("the one that is left", |o| by_ann(o) == 2);
    assert!(o.contains("Pull request 102,"), "{o}");

    // Not while the row is closed.
    lapce.click_node("ListBoxOption \"1 pull request by others\"");
    lapce.wait_for("no others", |o| by_ann(o) == 1);
    std::fs::remove_file(&asked).unwrap();
    pass_time(&mut lapce, 5 * 60 * 1_000);
    leave_and_come_back(&mut lapce);
    std::thread::sleep(std::time::Duration::from_millis(500));
    lapce.settle();
    assert!(!asked.exists());
}

pub fn trying_again_asks_for_the_rest_too() {
    let (fixture, folder) = of_each_state();
    let one = json!({ "first": page(100, 1, None) });
    put(&folder, "pages", &one.to_string());
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &OF_ALL);
    let line = "Label value=\"GitHub can't be reached. Pull requests are as of ";
    let why = "ListBoxOption \"GitHub can't be reached.\"";
    let again = "Button \"Try Again\"";
    for by_key in [false, true] {
        put(&folder, "unreached", "");
        // An answer that is younger than ten seconds would be taken again.
        std::thread::sleep(std::time::Duration::from_secs(10));
        pass_time(&mut lapce, 5 * 60 * 1_000);
        lapce.click_panel_switcher("Source Control");
        lapce.settle();
        open_panel(&mut lapce);
        let o = lapce.wait_for("the line", |o| o.contains(line));
        if !by_key {
            let head = o.lines().find(|line| line.contains("by others")).unwrap();
            let name = head.trim().split('"').nth(1).unwrap();
            lapce.click_node(&format!("ListBoxOption \"{name}\""));
        }
        lapce.wait_for("why", |o| has_node(o, why));
        std::fs::remove_file(folder.join("unreached")).unwrap();
        if by_key {
            // Under it is the row over those that are merged, which is open.
            give_keys_to_the_panel(&mut lapce);
            for key in ["End", "ArrowLeft", "ArrowUp", "Enter"] {
                lapce.press_key(key, &[]);
            }
        } else {
            lapce.click_node(again);
        }
        let is_all = |o: &str| !o.contains(line) && !has_node(o, why);
        let o = lapce.wait_for("all", is_all);
        assert!(o.contains("Pull request 100,"), "{o}");
    }
}

pub fn a_folder_of_a_repository_without_github_has_no_line() {
    let _ = std::fs::remove_dir_all(std::env::var_os(ANSWERS).unwrap());
    let mut lapce = start(crate::branches_panel::work_of_each_kind());
    open_panel(&mut lapce);
    lapce.wait_for("the branches", |o| rows(o).len() > 2);
    std::thread::sleep(std::time::Duration::from_millis(500));
    lapce.settle();
    assert!(!lapce.snapshot().contains("Pull requests are"));
}
