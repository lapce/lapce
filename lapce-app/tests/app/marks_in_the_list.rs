//! How far each file of the Review panel is reviewed, and marking files there.

use std::{
    pin::Pin,
    task::{Context, Poll, Waker},
    time::Duration,
};

use floem::accesskit::Live;
use floem::automation::AutomationHandle;
use floem::menu::items::MenuItemKind;
use floem::reactive::{Effect, SignalGet, SignalUpdate};
use lapce_app::{
    command::LapceWorkbenchCommand,
    palette::PaletteStatus,
    panel::kind::PanelKind,
    review::reviewed::Whole,
    test_support::HeadlessLapce,
    window_tab::{Focus, WindowTabData},
};

use winit::{
    event::ElementState,
    keyboard::{Key, KeyCode},
};

use crate::{
    comment_box::press,
    driver::{Fixture, Lapce, bounds, find_node, has_node, nodes},
    new_worktree::key,
    review_files::{files, path_of, text},
    review_marks::open,
    review_on::{has_words, send, start},
    review_panel::{open_panel, rows, set_panel_width},
    tests::{git_in, open_confirmed, pass_time, read_first_tab, with_first_tab},
};

const A: &str = "a.txt: modified, 2 added, 2 removed";
const B: &str = "b.txt: modified, 2 added, 2 removed";
const C: &str = "c.txt: modified, 2 added, 2 removed";

fn told(row: &str, is_at: bool, what: &str) -> String {
    let at = if is_at { "*" } else { "" };
    format!("{at}{row}{what}")
}

/// The panel with files that have changed at two lines each, and the keys on their list.
fn listed(names: &[&str]) -> Lapce {
    listed_of(files(names, &[]), names.len())
}

fn listed_of(fixture: Fixture, count: usize) -> Lapce {
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    lapce.wait_for("the files", |o| rows(o).len() == count);
    lapce.settle();
    let list = "ListBox \"Changed files\" focused";
    lapce.wait_for("the list has the keys", |o| has_node(o, list));
    lapce
}

#[track_caller]
fn wait_for(lapce: &mut Lapce, expected: &[String]) {
    let at = std::panic::Location::caller().line();
    lapce.wait_for(&format!("line {at}: {expected:?}"), |o| rows(o) == expected);
}

fn all_are(outline: &str) -> bool {
    rows(outline).iter().all(|row| row.ends_with(", reviewed"))
}

/// The labels in the row of a file that say something.
fn labels(outline: &str, name: &str) -> Vec<String> {
    let row = find_node(outline, &format!("ListBoxOption \"{name}\"")).unwrap();
    let (_, y, _, height) = bounds(row).unwrap();
    let in_row = |node: &&str| {
        bounds(node).is_some_and(|(_, top, _, _)| top >= y && top < y + height)
    };
    nodes(outline)
        .filter(|node| node.starts_with("Label value=\""))
        .filter(in_row)
        .map(|node| node.split('"').nth(1).unwrap().to_string())
        .filter(|text| !text.is_empty())
        .collect()
}

pub fn space_marks_the_file_that_the_keys_are_at() {
    let mut lapce = listed(&["a.txt", "b.txt"]);
    // Nothing is open, and the keys are at the first one.
    press(&mut lapce, " ");
    let of = |a: &str, b: &str| [told(A, false, a), told(B, false, b)];
    wait_for(&mut lapce, &of(", reviewed", ""));
    let o = lapce.snapshot();
    assert_eq!(labels(&o, "a.txt"), ["a.txt"]);
    assert_eq!(labels(&o, "b.txt"), ["b.txt", "+2", "-2"]);
    press(&mut lapce, "ArrowDown");
    press(&mut lapce, " ");
    let of = |a: &str, b: &str| [told(A, false, a), told(B, true, b)];
    wait_for(&mut lapce, &of(", reviewed", ", reviewed"));
    press(&mut lapce, " ");
    wait_for(&mut lapce, &of(", reviewed", ""));
    press(&mut lapce, "u");
    wait_for(&mut lapce, &of(", reviewed", ", reviewed"));
    lapce.press_command_key("z", &[]);
    wait_for(&mut lapce, &of(", reviewed", ""));
    press(&mut lapce, "u");
    wait_for(&mut lapce, &[told(A, true, ""), told(B, false, "")]);
    let list = "ListBox \"Changed files\" focused";
    assert!(has_node(&lapce.snapshot(), list), "the keys stay");
}

pub fn u_in_the_list_goes_to_the_file_whose_mark_it_takes_back() {
    let mut lapce = listed(&["a.txt", "b.txt", "c.txt"]);
    press(&mut lapce, " ");
    let of = |at: usize, a: &str, b: &str, c: &str| {
        [
            told(A, at == 0, a),
            told(B, at == 1, b),
            told(C, at == 2, c),
        ]
    };
    for _ in 0..2 {
        press(&mut lapce, "ArrowDown");
    }
    wait_for(&mut lapce, &of(2, ", reviewed", "", ""));
    press(&mut lapce, "u");
    wait_for(&mut lapce, &of(0, "", "", ""));
    let list = "ListBox \"Changed files\" focused";
    assert!(has_node(&lapce.snapshot(), list), "the keys stay");

    // All of them are taken back at the row where the keys are.
    send(&mut lapce, LapceWorkbenchCommand::MarkAll);
    wait_for(&mut lapce, &of(0, ", reviewed", ", reviewed", ", reviewed"));
    press(&mut lapce, "ArrowDown");
    press(&mut lapce, "u");
    wait_for(&mut lapce, &of(1, "", "", ""));
}

/// As a worktree is opened from the list of branches.
pub fn the_first_file_that_is_not_reviewed_is_shown_with_the_keys_on_its_row() {
    let mut lapce = listed(&["a.txt", "b.txt", "c.txt"]);
    press(&mut lapce, " ");
    let of = |open: Option<&str>| {
        [
            told(A, open == Some(A), ", reviewed"),
            told(B, open == Some(B), ""),
            told(C, open == Some(C), ""),
        ]
    };
    wait_for(&mut lapce, &of(None));
    press(&mut lapce, "End");
    read_first_tab(&lapce, |tab| tab.review.show_first_open());
    wait_for(&mut lapce, &of(Some(B)));
    crate::review_files::wait_for_kind(&mut lapce, "b.txt", true);
    let list = "ListBox \"Changed files\" focused";
    assert!(has_node(&lapce.snapshot(), list));
}

/// What a person does goes before it.
pub fn the_first_file_waits_till_it_is_known_and_for_no_person() {
    let mut lapce = listed(&["a.txt", "b.txt", "c.txt"]);
    press(&mut lapce, " ");
    let of = |open: Option<&str>| {
        [
            told(A, open == Some(A), ", reviewed"),
            told(B, open == Some(B), ""),
            told(C, open == Some(C), ""),
        ]
    };
    wait_for(&mut lapce, &of(None));
    with_first_tab(&mut lapce, |tab| {
        Effect::batch(|| {
            tab.review.show_first_open();
            tab.common.focus.set(Focus::Workbench);
        });
        tab.common.focus.set(Focus::Panel(PanelKind::Review));
    });
    lapce.settle();
    wait_for(&mut lapce, &of(None));
    // Also with Review begun again, and the keys back in its list.
    crate::review_on::turn_on(&mut lapce);
    lapce.settle();
    with_first_tab(&mut lapce, |tab| {
        tab.common.focus.set(Focus::Panel(PanelKind::Review));
    });
    with_first_tab(&mut lapce, |tab| {
        let files = tab.common.marking.files;
        let known = files.get_untracked();
        files.set(None);
        tab.review.show_first_open();
        tab.begin_act();
        files.set(known);
    });
    lapce.settle();
    wait_for(&mut lapce, &of(None));
    crate::review_files::turn_off(&mut lapce);
    let last = path_of(&lapce, "c.txt");
    with_first_tab(&mut lapce, move |tab| {
        Effect::batch(|| {
            tab.review.show_first_open();
            tab.begin_act();
            tab.review.go_to_file(last);
        });
    });
    lapce.settle();
    wait_for(&mut lapce, &of(Some(C)));

    // One of the two changes is gone while Lapce is not there, so the marks are looked at again.
    // Of the next file one of two is reviewed.
    crate::review_on::turn_on(&mut lapce);
    open(&mut lapce, "b.txt");
    press(&mut lapce, "r");
    let in_part = ", reviewed in part";
    lapce.wait_for("in part", |o| rows(o)[1].ends_with(in_part));
    crate::review_files::turn_off(&mut lapce);
    crate::tests::close_focused_editor(&mut lapce);
    let path = path_of(&lapce, "a.txt");
    let fixture = lapce.fixture.clone();
    drop(lapce);
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("a.txt new 150", "a.txt 150")).unwrap();
    let mut lapce = Lapce::start(fixture);
    with_first_tab(&mut lapce, |tab| {
        tab.common.focus.set(Focus::Panel(PanelKind::Review));
        tab.review.show_first_open();
    });
    let of = [
        "a.txt: modified, 1 added, 1 removed, reviewed".to_string(),
        told(B, true, in_part),
        told(C, false, ""),
    ];
    wait_for(&mut lapce, &of);
}

/// A file that is open as itself has no row in front. The keys are at the first one.
pub fn space_marks_the_row_of_the_keys_with_another_file_open() {
    let mut lapce = listed(&["a.txt", "b.txt", "c.txt"]);
    crate::review_files::go_to(&mut lapce, "b.txt", None, true);
    crate::review_files::wait_for_kind(&mut lapce, "b.txt", false);
    read_first_tab(&lapce, |tab| {
        tab.common.focus.set(Focus::Panel(PanelKind::Review));
    });
    lapce.wait_for("the list has the keys", |o| {
        has_node(o, "ListBox \"Changed files\" focused")
    });
    press(&mut lapce, " ");
    let of = |is_at: bool, b: &str| {
        let [a, c] =
            [(A, ", reviewed"), (C, "")].map(|(of, is)| told(of, false, is));
        [a, told(B, is_at, b), c]
    };
    wait_for(&mut lapce, &of(false, ""));
    // As a difference it has the keys.
    lapce.click_node("ListBoxOption \"b.txt\"");
    wait_for(&mut lapce, &of(true, ""));
    press(&mut lapce, " ");
    wait_for(&mut lapce, &of(true, ", reviewed"));
}

pub fn a_row_tells_of_a_file_that_is_reviewed_in_part() {
    let mut lapce = listed(&["a.txt", "b.txt"]);
    crate::review_on::turn_on(&mut lapce);
    open(&mut lapce, "a.txt");
    press(&mut lapce, "r");
    let of = |a: &str| [told(A, true, a), told(B, false, "")];
    wait_for(&mut lapce, &of(", reviewed in part"));
    let o = lapce.snapshot();
    assert_eq!(labels(&o, "a.txt"), ["a.txt", "+2", "-2"]);
    assert!(has_words(&o, "2 files"), "none of them is reviewed: {o}");
    press(&mut lapce, "r");
    lapce.wait_for("one is", |o| has_words(o, "1 of 2 reviewed"));
    crate::review_files::turn_off(&mut lapce);
    let rows = rows(&lapce.snapshot());
    assert!(rows[0].ends_with(", reviewed"), "with review off: {rows:?}");
}

pub fn the_box_in_the_head_marks_all_files() {
    // One is a picture, and one a repository, which has no text and is not opened.
    let fixture = files(&["a.txt", "b.txt", "c.txt"], &[]);
    let folder = fixture.workspace().to_path_buf();
    std::fs::write(folder.join("p.png"), b"\x89PNG\r\n\x1a\n\0\0").unwrap();
    std::fs::create_dir(folder.join("own")).unwrap();
    git_in(&folder.join("own"), &["init", "-q"]);
    std::fs::write(folder.join("own/x"), "x").unwrap();
    git_in(&folder.join("own"), &["add", "-A"]);
    git_in(&folder.join("own"), &["commit", "-q", "-m", "own"]);
    let mut lapce = listed_of(fixture, 5);
    press(&mut lapce, " ");
    lapce.wait_for("one", |o| has_words(o, "1 of 5 reviewed"));
    lapce.click_node("CheckBox \"All files, reviewed in part\"");
    lapce.wait_for("all", all_are);
    let o = lapce.snapshot();
    assert!(has_words(&o, "5 files"), "{o}");
    lapce.click_node("CheckBox \"All files, reviewed\"");
    let none = "CheckBox \"All files, not reviewed\"";
    lapce.wait_for("none", |o| has_node(o, none));
    press(&mut lapce, "u");
    lapce.wait_for("all again", all_are);
    press(&mut lapce, "u");
    lapce.wait_for("the first", |o| has_words(o, "1 of 5 reviewed"));
    press(&mut lapce, "u");
    lapce.wait_for("none", |o| has_node(o, none));
    send(&mut lapce, LapceWorkbenchCommand::MarkAll);
    lapce.wait_for("by the command", all_are);
}

/// One press marks them, and one key takes that back.
pub fn all_of_320_files_are_marked() {
    let many = (0..320).fold(Fixture::new().file("kept", ""), |fixture, n| {
        fixture.file(&format!("f{n:03}.txt"), &format!("one\n{n}\n"))
    });
    let fixture = many.git("main", &[]);
    for n in 0..320 {
        let path = fixture.workspace().join(format!("f{n:03}.txt"));
        std::fs::write(path, format!("two\n{n}\n")).unwrap();
    }
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    let none = "CheckBox \"All files, not reviewed\"";
    lapce.wait_for("the files", |o| {
        has_words(o, "320 files") && has_node(o, none)
    });
    lapce.click_node(none);
    let all = "CheckBox \"All files, reviewed\"";
    lapce.wait_for("all", |o| has_node(o, all));
    assert!(all_are(&lapce.snapshot()));
    // It took no file into the window tab.
    let is_open = |tab: &WindowTabData| {
        let docs = tab.main_split.docs.get_untracked();
        docs.len()
    };
    assert_eq!(read_first_tab(&lapce, is_open), 0);
    lapce.click_node("ListBoxOption \"f000.txt\"");
    lapce.settle();
    press(&mut lapce, "u");
    lapce.wait_for("none", |o| has_node(o, none));
}

/// An agent writes into one before the list is told of it.
pub fn a_file_that_changes_as_all_are_marked_is_not() {
    let mut lapce = listed(&["a.txt", "b.txt", "c.txt"]);
    let newer = text("b.txt", true).replace("b.txt new 20", "newer");
    let path = path_of(&lapce, "b.txt");
    let (x, y, w, h) = lapce.node_bounds("CheckBox \"All files, not reviewed\"");
    std::fs::write(path, newer).unwrap();
    lapce.click_at(x + w / 2.0, y + h / 2.0);
    let reviewed = [A, B, C].map(|of| told(of, false, ", reviewed"));
    let expected = [&reviewed[0], &told(B, false, ""), &reviewed[2]];
    lapce.wait_for("two of them", |o| rows(o).iter().eq(expected));
    assert!(has_words(&lapce.snapshot(), "2 of 3 reviewed"));
}

pub fn the_menu_of_a_row_opens_and_marks_it() {
    let mut lapce = listed(&["a.txt", "b.txt"]);
    let menu = |lapce: &mut Lapce| {
        let (x, y, w, h) = lapce.node_bounds("ListBoxOption \"b.txt\"");
        lapce.click_at_with("secondary", x + w / 2.0, y + h / 2.0);
        lapce.settle();
        lapce.with_headless(|lapce| {
            let window = lapce.app.windows()[0];
            let menu = lapce.app.context_menu(window).expect("a menu");
            let items = menu.items();
            let items = items.iter().map(|item| match item {
                MenuItemKind::MenuItem(item) => item.text(),
                _ => String::new(),
            });
            items.collect::<Vec<_>>()
        })
    };
    assert_eq!(menu(&mut lapce), ["Open", "Mark File as Reviewed"]);
    lapce.press_key("Escape", &[]);
    press(&mut lapce, "ArrowDown");
    press(&mut lapce, " ");
    let expected = [told(A, false, ""), told(B, true, ", reviewed")];
    wait_for(&mut lapce, &expected);
    assert_eq!(menu(&mut lapce), ["Open", "Mark File as Not Reviewed"]);
}

/// Who clicks the box goes on through the files by keys.
pub fn a_click_on_the_box_for_all_leaves_the_keys_in_the_list() {
    let mut lapce = listed(&["a.txt", "b.txt"]);
    lapce.click_node("CheckBox \"All files, not reviewed\"");
    lapce.wait_for("all", all_are);
    press(&mut lapce, "ArrowDown");
    press(&mut lapce, " ");
    let left = [told(A, false, ", reviewed"), told(B, true, "")];
    wait_for(&mut lapce, &left);
}

pub fn a_key_that_is_held_turns_the_box_for_all_once() {
    let mut lapce = listed(&["a.txt", "b.txt"]);
    lapce.press_key("Tab", &["shift"]);
    lapce.settle();
    let send = |lapce: &mut Lapce, state: ElementState, repeat: bool| {
        lapce.with_headless(move |lapce| {
            let window = lapce.app.windows()[0];
            let space = Key::Character(" ".into());
            let event = key(KeyCode::Space, space, state, repeat);
            lapce.app.send_window_event(window, event);
        });
        lapce.settle();
    };
    for repeat in [false, true, true, true] {
        send(&mut lapce, ElementState::Pressed, repeat);
    }
    let none = "CheckBox \"All files, not reviewed\"";
    assert!(has_node(&lapce.snapshot(), none), "till it is let go");
    send(&mut lapce, ElementState::Released, false);
    lapce.wait_for("all", all_are);
    press(&mut lapce, "u");
    lapce.wait_for("one act", |o| has_node(o, none));
}

pub fn all_cannot_be_marked_without_a_list() {
    let mut lapce = start(files(&["a.txt"], &["b.txt"]));
    open_confirmed(&mut lapce, "b.txt");
    lapce.focus_editor();
    lapce.settle();
    send(&mut lapce, LapceWorkbenchCommand::MarkAll);
    let note = read_first_tab(&lapce, |tab| {
        let note = tab.common.caret_note.get_untracked();
        note.map(|note| note.why.words().into_owned())
    });
    let words = "Changes are marked while Review is on.";
    assert_eq!(note.as_deref(), Some(words));
}

/// The words over the list while the app does not get to anything else, and whether a screen
/// reader is told as they change.
fn words_now(lapce: &mut HeadlessLapce) -> Vec<(String, bool)> {
    let window = lapce.app.windows()[0];
    let handle = AutomationHandle::new();
    let poll = |tree: &mut Pin<Box<dyn Future<Output = _> + Send>>| {
        tree.as_mut().poll(&mut Context::from_waker(Waker::noop()))
    };
    // It is not to be asked on this thread, which answers.
    let ask = std::thread::spawn(move || {
        let mut tree: Pin<Box<dyn Future<Output = _> + Send>> =
            Box::pin(async move { handle.tree(window).await });
        assert!(poll(&mut tree).is_pending());
        tree
    });
    let mut tree = ask.join().unwrap();
    lapce.app.advance_clock(Duration::from_nanos(1));
    let Poll::Ready(tree) = poll(&mut tree) else {
        panic!("the tree is there at once");
    };
    let nodes = tree.unwrap().nodes.into_iter();
    nodes
        .filter_map(|(_, node)| {
            let words = node.value()?.to_string();
            let is_told = node.live() == Some(Live::Polite);
            (words.contains("120 ") || words.contains("arking"))
                .then_some((words, is_told))
        })
        .collect()
}

pub fn marking_many_files_is_told_of_after_a_second() {
    let many = (0..120).fold(Fixture::new().file("kept", ""), |fixture, n| {
        fixture.file(&format!("f{n:03}.txt"), "one\n")
    });
    let fixture = many.git("main", &[]);
    for n in 0..120 {
        let path = fixture.workspace().join(format!("f{n:03}.txt"));
        std::fs::write(path, format!("two {n}\n")).unwrap();
    }
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    let none = "CheckBox \"All files, not reviewed\"";
    lapce.wait_for("the files", |o| has_words(o, "120 files"));
    let told = |words: &str, is_told: bool| vec![(words.to_string(), is_told)];
    // The app takes no more than a few of the answers before the closure ends.
    let act = |lapce: &mut Lapce, what: Whole, other: Whole| {
        lapce.with_headless(move |lapce| {
            let tab = lapce.app_data.active_window_tab().unwrap();
            tab.review.act_on_all(what);
            lapce.app.advance_clock(Duration::from_millis(999));
            let before = words_now(lapce);
            lapce.app.advance_clock(Duration::from_millis(1));
            let after = words_now(lapce);
            tab.review.act_on_all(other);
            [before, after]
        })
    };
    let marking = [told("120 files", false), told("Marking 120 files...", true)];
    assert_eq!(act(&mut lapce, Whole::Mark, Whole::TakeOff), marking);
    lapce.wait_for("all, by one act", |o| {
        all_are(o) && has_words(o, "120 files")
    });
    let taking = [
        told("120 files", false),
        told("Unmarking 120 files...", true),
    ];
    assert_eq!(act(&mut lapce, Whole::TakeOff, Whole::Mark), taking);
    lapce.wait_for("none", |o| has_node(o, none) && has_words(o, "120 files"));
    // Nothing is told of one that was done within the second.
    send(&mut lapce, LapceWorkbenchCommand::MarkAll);
    lapce.wait_for("all at once", all_are);
    pass_time(&mut lapce, 1500);
    assert!(has_words(&lapce.snapshot(), "120 files"));
    lapce.click_node("ListBoxOption \"f000.txt\"");
    lapce.settle();
    press(&mut lapce, "u");
    lapce.wait_for("none of them", |o| has_node(o, none));
    press(&mut lapce, "u");
    lapce.wait_for("all again", all_are);
    press(&mut lapce, "u");
    lapce.wait_for("none again", |o| has_node(o, none));
}

/// The number of files is whole at each width, whatever the lines come to.
pub fn the_number_of_reviewed_files_is_never_cut() {
    let many = (0..120).fold(Fixture::new().file("kept", ""), |fixture, n| {
        fixture.file(&format!("f{n:03}.txt"), &format!("{n}\n").repeat(60))
    });
    let fixture = many.git("main", &[]);
    for n in 0..120 {
        let path = fixture.workspace().join(format!("f{n:03}.txt"));
        std::fs::write(path, format!("new {n}\n").repeat(110)).unwrap();
    }
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    lapce.wait_for("the files", |o| has_words(o, "120 files"));
    send(&mut lapce, LapceWorkbenchCommand::MarkAll);
    lapce.wait_for("all", all_are);
    lapce.click_node("ListBoxOption \"f000.txt\"");
    lapce.settle();
    press(&mut lapce, " ");
    lapce.wait_for("but one", |o| has_words(o, "119 of 120 reviewed"));
    set_panel_width(&mut lapce, 900.0);
    let width_of = |o: &str, text: &str| {
        let label = find_node(o, &format!("Label value=\"{text}\""))?;
        bounds(label).map(|(x, _, width, _)| (x, width))
    };
    let wide = lapce.snapshot();
    let whole = width_of(&wide, "119 of 120 reviewed").unwrap().1;
    for width in [180.0, 250.0, 420.0] {
        set_panel_width(&mut lapce, width);
        let o = lapce.snapshot();
        let (x, taken) = match width_of(&o, "119 of 120 reviewed") {
            Some((x, taken)) => {
                assert!((taken - whole).abs() < 1.0, "{width}: {o}");
                (x, taken)
            }
            None => width_of(&o, "119 of 120").expect("the number"),
        };
        assert!(x + taken <= width - 9.0, "{width}: {o}");
        let lines = ["+13200", "-7200"].map(|text| width_of(&o, text));
        assert_eq!(lines[0].is_some(), lines[1].is_some(), "{width}: {o}");
        if let [Some((added, _)), Some((removed, taken_too))] = lines {
            assert!(x + taken <= added, "{width}: {o}");
            assert!(removed + taken_too <= width - 9.0, "{width}: {o}");
        }
        assert!(lines[0].is_some() || width < 420.0, "{width}: {o}");
    }
}

/// The base, the button for the tree, the box for all, and the files; between these the comments, if there are any.
pub fn tab_goes_through_the_head_to_the_files() {
    let mut lapce = listed(&["a.txt", "b.txt"]);
    let has_keys = |lapce: &mut Lapce, node: &str| {
        let o = lapce.snapshot();
        let is_it = nodes(&o).any(|n| n.starts_with(node) && n.contains(" focused"));
        assert!(is_it, "{node}: {o}");
    };
    let stops = [
        "ListBox \"Changed files\"",
        "CheckBox \"All files, not reviewed\"",
        "Button \"Show as Tree\"",
        "Button \"Base\"",
    ];
    for stop in &stops[1..] {
        lapce.press_key("Tab", &["shift"]);
        lapce.settle();
        has_keys(&mut lapce, stop);
    }
    for stop in stops[..3].iter().rev() {
        lapce.press_key("Tab", &[]);
        lapce.settle();
        has_keys(&mut lapce, stop);
    }
    lapce.press_key("Tab", &["shift"]);
    press(&mut lapce, " ");
    lapce.wait_for("all by a key", |o| {
        has_node(o, "CheckBox \"All files, reviewed\"")
    });
    lapce.press_key("Tab", &["shift"]);
    lapce.settle();
    press(&mut lapce, "ArrowDown");
    has_keys(&mut lapce, stops[0]);
    let is_at = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let path = tab.main_split.active_path();
            path.is_some_and(|path| path.ends_with("a.txt"))
        })
    };
    assert!(is_at(&lapce), "the first is open");
    for key in ["Enter", " "] {
        for _ in 0..3 {
            lapce.press_key("Tab", &["shift"]);
        }
        lapce.settle();
        has_keys(&mut lapce, stops[3]);
        press(&mut lapce, key);
        let has_picker = |lapce: &Lapce| {
            read_first_tab(lapce, |tab| {
                tab.palette.status.get_untracked() != PaletteStatus::Inactive
            })
        };
        lapce.wait_until_app("the picker", has_picker);
        press(&mut lapce, "Escape");
        assert!(!has_picker(&lapce));
        read_first_tab(&lapce, |tab| {
            tab.panel.show_panel(&PanelKind::Review);
        });
        lapce.click_node("ListBoxOption \"a.txt\"");
        lapce.settle();
    }
}
