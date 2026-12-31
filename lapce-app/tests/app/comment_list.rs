//! The list of the comments over the files of Review, and the text that is made of them.

use std::{cell::RefCell, path::PathBuf, time::Duration};

use floem::menu::items::MenuItemKind;
use floem::reactive::{
    Effect, Memo, Scope, SignalGet, SignalTrack, SignalUpdate, SignalWith,
};
use lapce_app::{
    caret_note::Why,
    command::{LapceWorkbenchCommand, WindowCommand},
    config::color::LapceColor,
    db::LapceDb,
    editor::diff_rows::Side,
    editor::unified::DiffView,
    keypress::KeyPressFocus,
    review::comment::{About, Comment, CommentSide, Given},
    window_tab::Focus,
};

use winit::event::{ElementState, MouseButton, WindowEvent};

use lapce_core::{
    cursor::CursorAffinity, process::Start as _, selection::Selection,
};

use crate::{
    comment_box::{
        in_review, is_open, kept, open_from_list, press, put, texts,
        wait_for_the_work,
    },
    diff::close_a_diff,
    driver::{Fixture, Lapce, bounds, find_node, has_node, node_id, nodes, subtree},
    edit_menu::{clipboard, set_clipboard},
    review_files::{files, go_to, path_of, wait_for_kind},
    review_keys::key_event,
    review_on::active,
    review_panel::set_panel_width,
    tests::{
        Screenshot, close_focused_editor, git_in, move_pointer, read_first_tab,
        resized_window_layout, restart, ring_shown, with_first_tab,
    },
    unified::{active_diff, put_caret_on, show_as},
};

const LIST: &str = "ListBox \"Comments\"";

/// What the rows tell, from the top.
pub fn rows(lapce: &mut Lapce) -> Vec<String> {
    let outline = lapce.snapshot();
    let lines = outline.lines();
    let mut lines = lines.skip_while(|line| !line.trim_start().starts_with(LIST));
    let Some(list) = lines.next() else {
        return Vec::new();
    };
    let indent = |line: &str| line.len() - line.trim_start().len();
    let depth = indent(list);
    let within = lines.take_while(|line| indent(line) > depth);
    let label = |line: &str| {
        let row = line.trim_start().strip_prefix("ListBoxOption \"")?;
        Some(row.split("\" ").next()?.trim_end_matches('"').to_string())
    };
    within.filter_map(label).collect()
}

/// The word of the button that copies.
fn button(lapce: &mut Lapce) -> Option<String> {
    let outline = lapce.snapshot();
    nodes(&outline).find_map(|node| {
        let name = node.strip_prefix("Button \"")?;
        let name = name.split('"').next()?;
        let is_it = name.starts_with("Cop");
        is_it.then(|| name.to_string())
    })
}

pub fn write(lapce: &mut Lapce, side: Side, line: usize, text: &str) {
    put(lapce, DiffView::SideBySide, side, line);
    press(lapce, "c");
    assert!(is_open(lapce), "line {line}");
    lapce.type_text(text);
    press(lapce, "Escape");
}

/// On a file without changes.
fn write_alike(lapce: &mut Lapce, name: &str, line: usize, text: &str) {
    go_to(lapce, name, Some(line), true);
    wait_for_kind(lapce, name, false);
    press(lapce, "c");
    lapce.type_text(text);
    press(lapce, "Escape");
}

fn press_shift(lapce: &mut Lapce, key: &str) {
    lapce.press_key(key, &["shift"]);
    lapce.settle();
}

/// Without a moment between them.
pub fn press_together(lapce: &Lapce, letters: [char; 2]) {
    lapce.with_app(move |app| {
        let tab = app.active_window_tab().unwrap();
        for letter in letters {
            tab.key_down(&key_event(letter));
        }
    });
}

/// The side that the caret is on and its line, from 1.
pub fn caret(lapce: &Lapce) -> (Side, usize) {
    read_first_tab(lapce, |tab| match tab.main_split.active_diff() {
        Some(diff) => {
            let (side, line) = diff.line_of_caret();
            (side, line + 1)
        }
        None => {
            let editor = active(tab);
            let offset = editor.cursor().with_untracked(|cursor| cursor.offset());
            (Side::Right, editor.editor.line_of_offset(offset) + 1)
        }
    })
}

pub fn wait_for_numbers(lapce: &mut Lapce) {
    lapce.wait_until_app("the numbers", |lapce| {
        kept(lapce).iter().all(|of| of.number.is_some())
    });
    lapce.settle();
}

/// The button and the menu have only Copy then.
fn close_terminals(lapce: &mut Lapce) {
    with_first_tab(lapce, |tab| {
        let groups = tab.terminal.tab_info.with_untracked(|info| {
            info.tabs
                .iter()
                .map(|(_, of)| of.clone())
                .collect::<Vec<_>>()
        });
        for group in groups {
            for (_, terminal) in group.terminals.get_untracked() {
                tab.terminal.close_terminal(&terminal.term_id);
            }
        }
    });
    lapce.settle();
}

fn show(lapce: &mut Lapce, name: &str, is_diff: bool) {
    go_to(lapce, name, None, true);
    wait_for_kind(lapce, name, is_diff);
}

fn send(lapce: &mut Lapce, command: LapceWorkbenchCommand) {
    with_first_tab(lapce, move |tab| tab.common.workbench_command.send(command));
    lapce.settle();
}

fn wait_for_button(lapce: &mut Lapce, word: &str) {
    lapce.wait_for(word, |o| has_node(o, &format!("Button \"{word}\"")));
}

/// The button says only for a moment that it has copied.
fn wait_a_moment(lapce: &mut Lapce) {
    wait_for_button(lapce, "Copied");
    lapce.with_headless(|lapce| lapce.app.advance_clock(Duration::from_secs(3)));
    lapce.settle();
}

fn note(lapce: &Lapce) -> Option<Why> {
    read_first_tab(lapce, |tab| {
        tab.common.caret_note.get_untracked().map(|note| note.why)
    })
}

fn head(lapce: &Lapce) -> String {
    let folder = lapce.fixture.workspace().to_path_buf();
    git_in(&folder, &["rev-parse", "HEAD"])[..7].to_string()
}

pub fn the_list_tells_what_became_of_each_comment() {
    let mut lapce = in_review(files(&["a.txt", "b.txt"], &["same.txt"]));
    close_terminals(&mut lapce);
    assert_eq!(button(&mut lapce), None);
    show(&mut lapce, "b.txt", true);
    write(&mut lapce, Side::Right, 22, "on b");
    show(&mut lapce, "a.txt", true);
    write(&mut lapce, Side::Right, 150, "why new?\nand more");
    write(&mut lapce, Side::Left, 20, "was fine");
    write_alike(&mut lapce, "same.txt", 100, "alike");
    wait_for_numbers(&mut lapce);
    let new = [
        "3, was fine, a.txt line 20, not sent or copied yet",
        "2, why new?, a.txt line 150, not sent or copied yet",
        "1, on b, b.txt line 22, not sent or copied yet",
        "4, alike, same.txt line 100, not sent or copied yet",
    ];
    assert_eq!(rows(&mut lapce), new);
    assert_eq!(button(&mut lapce).as_deref(), Some("Copy"));
    assert_eq!(menu(&mut lapce), ["Copy 4 Comments"]);

    press_shift(&mut lapce, "Y");
    wait_a_moment(&mut lapce);
    assert_eq!(note(&lapce), Some(Why::Copied(4)));
    let since = head(&lapce);
    let text = format!(
        "Review comments on main, compared with the last commit ({since}).\n\
         Answer the questions, change the code where a comment asks for it, and name \
         the numbers in your reply.\n\n\
         3. a.txt (removed, line 20 in {since})\n\n   > a.txt 20\n\n   was fine\n\n\
         2. a.txt:150\n\n   > a.txt new 150\n\n   why new?\n   and more\n\n\
         1. b.txt:22\n\n   > b.txt 22\n\n   on b\n\n\
         4. same.txt:100\n\n   > same.txt 100\n\n   alike"
    );
    assert_eq!(clipboard(&lapce), text);
    let copied = new.map(|row| {
        row.replace("not sent or copied yet", "copied, its line is as it was")
    });
    assert_eq!(rows(&mut lapce), copied);
    wait_for_button(&mut lapce, "Copy Again");

    // One that is another now, and a new one.
    show(&mut lapce, "a.txt", true);
    put(&mut lapce, DiffView::SideBySide, Side::Right, 150);
    press(&mut lapce, "c");
    lapce.type_keys(" more");
    press(&mut lapce, "Escape");
    wait_for_button(&mut lapce, "Copy 1 New");
    assert_eq!(menu(&mut lapce), ["Copy 1 New", "Copy All 4"]);
    press_shift(&mut lapce, "Y");
    wait_a_moment(&mut lapce);
    let text = clipboard(&lapce);
    assert!(
        text.ends_with(
            "2. a.txt:150\n\n   > a.txt new 150\n\n   why new?\n   and more more"
        ),
        "{text}"
    );
    assert_eq!(text.matches("a.txt").count(), 2, "{text}");

    // All of them, though one alone is new.
    press(&mut lapce, "c");
    lapce.type_keys(" yet");
    press(&mut lapce, "Escape");
    wait_for_button(&mut lapce, "Copy 1 New");
    send(&mut lapce, LapceWorkbenchCommand::CopyAllComments);
    wait_a_moment(&mut lapce);
    let text = clipboard(&lapce);
    for part in [
        "3. a.txt",
        "2. a.txt:150",
        "more yet",
        "1. b.txt",
        "4. same.txt",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }

    // What an agent makes of the lines.
    let old = std::fs::read_to_string(path_of(&lapce, "a.txt")).unwrap();
    let new = old
        .replace("a.txt new 150\n", "a.txt newer 150\n")
        .replace("a.txt 1\n", "a.txt 1\nput in\n");
    std::fs::write(path_of(&lapce, "a.txt"), new).unwrap();
    let b = std::fs::read_to_string(path_of(&lapce, "b.txt")).unwrap();
    std::fs::write(path_of(&lapce, "b.txt"), b.replace("b.txt 22\n", "")).unwrap();
    lapce.wait_for("the signs", |o| {
        o.contains("2, why new?, a.txt line 151, its line has changed")
            && o.contains("1, on b, b.txt line 21, its line is gone")
    });
    assert_eq!(button(&mut lapce).as_deref(), Some("Copy Again"));
    // The base has b.txt again.
    git_in(
        &lapce.fixture.workspace().to_path_buf(),
        &["checkout", "b.txt"],
    );
    lapce.wait_for("no changes", |o| {
        o.contains("1, on b, b.txt line 22, its file has no changes any more")
    });
    let last = rows(&mut lapce);
    assert_eq!(
        last[2..].iter().map(|row| &row[..1]).collect::<Vec<_>>(),
        ["1", "4"]
    );
    send(&mut lapce, LapceWorkbenchCommand::CopyComments);
    let text = clipboard(&lapce);
    assert!(
        text.contains(
            "2. a.txt:151 (the line has changed since)\n\n   > a.txt new 150\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("1. b.txt:22 (the file has no changes now)\n"),
        "{text}"
    );

    // While git fails nobody knows whether it has some.
    std::fs::write(path_of(&lapce, ".git/index"), "broken").unwrap();
    lapce.wait_for("the error", |o| o.contains("git can't compare."));
    lapce.settle();
    let o = lapce.snapshot();
    assert!(!o.contains("has no changes any more"), "{o}");
    assert_eq!(rows(&mut lapce).len(), last.len());
    send(&mut lapce, LapceWorkbenchCommand::CopyAllComments);
    let text = clipboard(&lapce);
    assert!(text.contains("1. b.txt:22\n"), "{text}");
}

pub fn menu(lapce: &mut Lapce) -> Vec<String> {
    lapce.click_node("Button \"More Ways\"");
    lapce.settle();
    let items = lapce.with_headless(|lapce| {
        let window = lapce.app.windows()[0];
        let menu = lapce.app.context_menu(window).expect("a menu");
        let items = menu.items().into_iter().filter_map(|item| match item {
            MenuItemKind::MenuItem(item) => Some(item.text()),
            _ => None,
        });
        items.collect()
    });
    // The click has taken the keys to the panel.
    press(lapce, "Escape");
    with_first_tab(lapce, |tab| tab.common.focus.set(Focus::Workbench));
    lapce.settle();
    items
}

pub fn the_menu_counts_the_comments_as_they_come_and_go() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    close_terminals(&mut lapce);
    for line in [18, 20, 22] {
        write(&mut lapce, Side::Right, line, &format!("on {line}"));
    }
    wait_for_numbers(&mut lapce);
    assert_eq!(menu(&mut lapce), ["Copy 3 Comments"]);
    focus_list(&mut lapce);
    lapce.press_key("Delete", &[]);
    lapce.settle();
    assert_eq!(texts(&lapce), ["on 20", "on 22"]);
    assert_eq!(menu(&mut lapce), ["Copy 2 Comments"]);

    // One is deleted while the button says that it has copied.
    send(&mut lapce, LapceWorkbenchCommand::CopyComments);
    wait_for_button(&mut lapce, "Copied");
    focus_list(&mut lapce);
    lapce.press_key("Delete", &[]);
    lapce.settle();
    assert_eq!(texts(&lapce), ["on 22"]);
    wait_a_moment(&mut lapce);
    wait_for_button(&mut lapce, "Copy Again");
    assert_eq!(menu(&mut lapce), ["Copy Again"]);
    write(&mut lapce, Side::Right, 150, "on 150");
    wait_for_button(&mut lapce, "Copy 1 New");
    assert_eq!(menu(&mut lapce), ["Copy 1 New", "Copy All 2"]);
}

fn focus_list(lapce: &mut Lapce) {
    with_first_tab(lapce, |tab| {
        tab.common
            .focus
            .set(Focus::Panel(lapce_app::panel::kind::PanelKind::Review))
    });
    lapce.settle();
    for _ in 0..12 {
        let outline = lapce.snapshot();
        if find_node(&outline, LIST).is_some_and(|list| list.contains("focused")) {
            return;
        }
        lapce.press_key("Tab", &[]);
        lapce.settle();
    }
    panic!("Tab does not reach the list: {}", lapce.snapshot());
}

pub fn the_list_has_its_keys() {
    let mut lapce = in_review(files(&["a.txt", "b.txt"], &["same.txt"]));
    for line in [18, 20] {
        write(&mut lapce, Side::Right, line, &format!("on {line}"));
    }
    // The old line is over the new one.
    write(&mut lapce, Side::Left, 20, "gone");
    write_alike(&mut lapce, "same.txt", 100, "alike");
    wait_for_numbers(&mut lapce);
    focus_list(&mut lapce);

    // Down to the old line, and to its place.
    lapce.press_key("ArrowDown", &[]);
    lapce.press_key("Enter", &[]);
    wait_for_kind(&mut lapce, "a.txt", true);
    assert_eq!(caret(&lapce), (Side::Left, 20));
    assert_eq!(
        read_first_tab(&lapce, |tab| tab.common.focus.get_untracked()),
        Focus::Workbench
    );

    focus_list(&mut lapce);
    lapce.press_key("End", &[]);
    lapce.press_key("Enter", &[]);
    wait_for_kind(&mut lapce, "same.txt", false);
    assert_eq!(caret(&lapce), (Side::Right, 100));

    // Deleted, and back.
    focus_list(&mut lapce);
    lapce.press_key("Home", &[]);
    lapce.press_key("Delete", &[]);
    lapce.settle();
    assert_eq!(texts(&lapce), ["on 20", "gone", "alike"]);
    lapce.press_key("Backspace", &[]);
    lapce.settle();
    assert_eq!(texts(&lapce), ["on 20", "alike"]);
    lapce.press_key("u", &[]);
    lapce.press_key("u", &[]);
    lapce.settle();
    assert_eq!(texts(&lapce).len(), 4);

    // Left closes it, for another start of Lapce too.
    lapce.press_key("ArrowLeft", &[]);
    lapce.settle();
    assert_eq!(rows(&mut lapce), [""; 0]);
    assert!(has_node(&lapce.snapshot(), "Button \"4 comments\""));
    let mut lapce = restart(lapce);
    lapce.wait_for("the head", |o| has_node(o, "Button \"4 comments\""));
    assert_eq!(rows(&mut lapce), [""; 0]);
    lapce.click_node("Button \"4 comments\"");
    lapce.settle();
    assert_eq!(rows(&mut lapce).len(), 4);
}

/// A filled row is the open file, so the one that the keys are at has a bar.
pub fn a_bar_tells_the_row_that_the_keys_are_at() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    for line in [18, 20] {
        write(&mut lapce, Side::Right, line, "why");
    }
    let caret = read_first_tab(&lapce, |tab| {
        let config = tab.common.config.get_untracked();
        let color = config.color(LapceColor::EDITOR_CARET).to_rgba8();
        [color.r, color.g, color.b]
    });
    // At the bar, and beside it where the row has nothing.
    let look = |lapce: &mut Lapce| {
        let outline = lapce.snapshot();
        let (x, y, _, height) =
            find_node(&outline, LIST).and_then(bounds).expect(&outline);
        let shown = Screenshot::take(lapce);
        let row = height / 2.0;
        [0.5, 1.5].map(|at| [1.0, 6.0].map(|dx| shown.at(x + dx, y + at * row)))
    };
    let [[plain, _], _] = look(&mut lapce);
    assert_eq!(look(&mut lapce), [[plain; 2]; 2]);
    focus_list(&mut lapce);
    assert_eq!(look(&mut lapce), [[Some(caret), plain], [plain; 2]]);
    lapce.press_key("ArrowDown", &[]);
    lapce.settle();
    assert_eq!(look(&mut lapce), [[plain; 2], [Some(caret), plain]]);
    let list = node_id(find_node(&lapce.snapshot(), LIST).unwrap()).unwrap();
    assert!(!ring_shown(&mut lapce, list));
    with_first_tab(&mut lapce, |tab| tab.common.focus.set(Focus::Workbench));
    lapce.settle();
    assert_eq!(look(&mut lapce), [[plain; 2]; 2]);
}

pub fn shift_c_goes_through_all_comments() {
    let mut lapce = in_review(files(&["a.txt", "b.txt"], &["same.txt"]));
    press_shift(&mut lapce, "C");
    assert_eq!(note(&lapce), Some(Why::NoComments));
    press_shift(&mut lapce, "Y");
    assert_eq!(note(&lapce), Some(Why::NoComments));
    write(&mut lapce, Side::Right, 150, "two");
    write(&mut lapce, Side::Left, 20, "one");
    show(&mut lapce, "b.txt", true);
    write(&mut lapce, Side::Right, 20, "three");
    write_alike(&mut lapce, "same.txt", 7, "four");
    for _ in 0..2 {
        for (name, is_diff, side, line) in [
            ("a.txt", true, Side::Left, 20),
            ("a.txt", true, Side::Right, 150),
            ("b.txt", true, Side::Right, 20),
            ("same.txt", false, Side::Right, 7),
        ] {
            press_shift(&mut lapce, "C");
            wait_for_kind(&mut lapce, name, is_diff);
            assert_eq!(caret(&lapce), (side, line), "{name}");
        }
    }

    // The number at the row of a file goes through those of this one.
    for (side, line) in [(Side::Left, 20), (Side::Right, 150), (Side::Left, 20)] {
        lapce.click_node("Button \"2 comments, go to the next\"");
        lapce.settle();
        wait_for_kind(&mut lapce, "a.txt", true);
        assert_eq!(caret(&lapce), (side, line));
    }
    // One is gone with a file that is shown nowhere, and its number with it.
    lapce.click_node("Button \"1 comment, go to the next\"");
    wait_for_kind(&mut lapce, "b.txt", true);
    press(&mut lapce, "c");
    lapce.press_command_key("a", &[]);
    press(&mut lapce, "Backspace");
    press(&mut lapce, "Escape");
    assert!(!has_node(
        &lapce.snapshot(),
        "Button \"1 comment, go to the next\""
    ));
}

thread_local! {
    static RAN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn ran(lapce: &mut Lapce) -> Vec<String> {
    lapce.settle();
    let mut ran = lapce.with_app(|_| RAN.take());
    ran.sort();
    ran
}

/// A row runs again for its own comment, and a count for what it counts.
pub fn a_letter_runs_the_row_of_its_comment_alone() {
    let mut lapce = in_review(files(&["a.txt", "b.txt"], &[]));
    for (line, text) in [(18, "one"), (22, "two"), (150, "three")] {
        write(&mut lapce, Side::Right, line, text);
    }
    wait_for_numbers(&mut lapce);
    press_shift(&mut lapce, "Y");
    wait_a_moment(&mut lapce);
    put(&mut lapce, DiffView::SideBySide, Side::Right, 22);
    press(&mut lapce, "c");
    lapce.wait_until_app("they are found", |lapce| {
        read_first_tab(lapce, |tab| {
            Effect::untrack(|| tab.review.listed().unwrap().is_settled())
        })
    });
    read_first_tab(&lapce, |tab| {
        let shows = |name: String, show: Box<dyn Fn()>| {
            Scope::new().create_effect(move |_| {
                show();
                RAN.with_borrow_mut(|ran| ran.push(name.clone()));
            });
        };
        let listed = tab.review.listed().unwrap();
        let work = tab.common.commented;
        for of in listed.listed().get_untracked() {
            let name = work.with_text(&of.id, str::to_string);
            let (id, all) = (of.id.clone(), listed.clone());
            let place = Memo::new(move |_| all.one(&id));
            shows(format!("place of {name}"), Box::new(move || place.track()));
            let (id, all) = (of.id.clone(), listed.clone());
            let is_new = Memo::new(move |_| all.is_new(&id));
            shows(format!("dot of {name}"), Box::new(move || is_new.track()));
            let id = of.id;
            let text = Memo::new(move |_| work.with_text(&id, str::to_string));
            shows(format!("text of {name}"), Box::new(move || text.track()));
        }
        let all = listed.listed();
        shows("the list".to_string(), Box::new(move || all.track()));
        let (review, path) = (tab.review.clone(), tab.main_split.active_path());
        let count = Memo::new(move |_| review.comments_in(path.as_ref().unwrap()));
        shows("the number".to_string(), Box::new(move || count.track()));
        RAN.take();
    });
    lapce.type_keys("x");
    assert_eq!(ran(&mut lapce), ["dot of two", "text of two"]);
    lapce.type_keys("y");
    assert_eq!(ran(&mut lapce), ["text of two"]);
    press(&mut lapce, "Escape");
    lapce.with_app(|app| app.comments.flush());
    assert_eq!(ran(&mut lapce), [""; 0]);
    press_shift(&mut lapce, "Y");
    assert_eq!(ran(&mut lapce), ["dot of two"]);
    // The lines of one alone are changed. The others stay where they are.
    let path = path_of(&lapce, "a.txt");
    let old = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, old.replace("a.txt new 150\n", "a.txt newer\n")).unwrap();
    lapce.wait_for("the sign", |o| {
        o.contains("three, a.txt line 150, its line has")
    });
    assert_eq!(ran(&mut lapce), ["place of three", "the list"]);
}

/// Without the panel nothing of the list is there, and its commands work.
pub fn comments_are_copied_with_the_panel_out_of_sight() {
    let mut lapce = in_review(files(&["a.txt", "b.txt"], &[]));
    write(&mut lapce, Side::Right, 150, "on a");
    show(&mut lapce, "b.txt", true);
    write(&mut lapce, Side::Right, 22, "on b");
    wait_for_numbers(&mut lapce);
    while read_first_tab(&lapce, |tab| {
        Effect::untrack(|| tab.main_split.active_diff().is_some())
    }) {
        close_a_diff(&mut lapce);
    }
    let mut lapce = restart(lapce);
    // An agent has been at files that are not open since.
    let path = path_of(&lapce, "a.txt");
    let open: Vec<PathBuf> = read_first_tab(&lapce, |tab| {
        let docs = tab.main_split.docs;
        docs.with_untracked(|docs| docs.keys().cloned().collect())
    });
    assert!(!open.contains(&path), "{open:?}");
    let old = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, format!("above\n{old}")).unwrap();
    wait_for_the_work(&mut lapce);
    send(&mut lapce, LapceWorkbenchCommand::ToggleReviewVisual);
    let is_there = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            Effect::untrack(|| tab.review.listed().is_some())
        })
    };
    if is_there(&lapce) {
        send(&mut lapce, LapceWorkbenchCommand::ToggleReviewVisual);
    }
    assert!(!is_there(&lapce));
    set_clipboard(&lapce, "nothing");
    send(&mut lapce, LapceWorkbenchCommand::CopyAllComments);
    lapce.wait_until_app("the text", |lapce| clipboard(lapce) != "nothing");
    let text = clipboard(&lapce);
    assert!(
        text.contains("1. a.txt:151\n\n   > a.txt new 150\n"),
        "{text}"
    );
    assert!(text.contains("2. b.txt:22\n"), "{text}");
    assert!(!is_there(&lapce));
    lapce.settle();
    assert!(kept(&lapce).iter().all(|of| of.given() != Given::New));
}

/// The root is above the workspace. One file is renamed, one deleted, and one comment is on lines of
/// both sides.
pub fn the_text_names_files_from_the_root_of_the_repository() {
    let text = |name: &str| crate::review_files::text(name, false);
    let fixture = Fixture::new()
        .file("in/a.txt", &text("a"))
        .file("in/b.txt", &text("b"))
        .file("top.txt", &text("top"))
        .git("work", &[])
        .opens("in");
    let folder = fixture.workspace().to_path_buf();
    let root = match folder.ends_with("in") {
        true => folder.parent().unwrap().to_path_buf(),
        false => folder,
    };
    for name in ["a", "b"] {
        let changed = crate::review_files::text(name, true);
        std::fs::write(root.join(format!("in/{name}.txt")), changed).unwrap();
    }
    std::fs::write(root.join("top.txt"), crate::review_files::text("top", true))
        .unwrap();
    let mut lapce = crate::review_on::start(fixture);
    crate::review_on::turn_on(&mut lapce);
    crate::review_files::wait_for_the_answer(&mut lapce);
    wait_for_the_work(&mut lapce);
    for (name, line) in [("a.txt", 22), ("b.txt", 18), ("top.txt", 150)] {
        open_from_list(&mut lapce, name);
        write(&mut lapce, Side::Right, line, name);
    }
    // Both sides of line 20.
    open_from_list(&mut lapce, "a.txt");
    show_as(&mut lapce, DiffView::Unified);
    put_caret_on(&mut lapce, Side::Left, 20, 0);
    lapce.press_key("ArrowDown", &["shift"]);
    lapce.press_key("End", &["shift"]);
    lapce.settle();
    press(&mut lapce, "c");
    lapce.type_text("both");
    press(&mut lapce, "Escape");
    wait_for_numbers(&mut lapce);
    git_in(&root, &["mv", "in/a.txt", "in/moved.txt"]);
    std::fs::remove_file(root.join("in/b.txt")).unwrap();
    lapce.wait_for("the new name", |o| o.contains("moved.txt line 22"));
    lapce.wait_for("the old text", |o| o.contains("2, b.txt, b.txt line 18"));
    // Written under the new name, on a line that has the old one.
    show_as(&mut lapce, DiffView::SideBySide);
    open_from_list(&mut lapce, "moved.txt");
    write(&mut lapce, Side::Left, 150, "old");
    wait_for_numbers(&mut lapce);
    set_clipboard(&lapce, "nothing");
    send(&mut lapce, LapceWorkbenchCommand::CopyComments);
    lapce.wait_until_app("the text", |lapce| clipboard(lapce) != "nothing");
    let copied = clipboard(&lapce);
    let since = String::from_utf8(
        std::process::Command::new("git")
            .args(["-C", root.to_str().unwrap(), "rev-parse", "HEAD"])
            .start_for_output()
            .unwrap()
            .stdout,
    )
    .unwrap()[..7]
        .to_string();
    for part in [
        format!(
            "4. in/moved.txt:20 (and removed, line 20 in {since})\n\n   > - a 20\n   > + a new 20\n\n   both\n"
        ),
        "1. in/moved.txt:22\n\n   > a 22\n\n   a.txt".to_string(),
        format!(
            "2. in/b.txt (removed, line 18 in {since})\n\n   > b 18\n\n   b.txt\n"
        ),
        "3. top.txt:150\n\n   > top new 150\n\n   top.txt".to_string(),
        format!(
            "5. in/a.txt (removed, line 150 in {since})\n\n   > a 150\n\n   old"
        ),
    ] {
        assert!(copied.contains(&part), "{part}\nin\n{copied}");
    }
}

pub fn five_rows_and_a_half_are_in_sight() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    let heights = |lapce: &mut Lapce, count: usize| {
        let has = kept(lapce).len();
        with_first_tab(lapce, move |tab| {
            let comments = tab.review.comments().unwrap();
            let text = active_diff(tab).right.text().to_string();
            let text = comments.keep_text(&text);
            for n in has..count {
                let about = About {
                    side: CommentSide::New,
                    lines: n..n + 1,
                    path: "a.txt".to_string(),
                    base_path: Some("a.txt".to_string()),
                    text: text.clone(),
                };
                comments.add(Comment::new(format!("why {n}"), vec![about], true));
            }
        });
        wait_for_numbers(lapce);
        let outline = lapce.snapshot();
        let list = find_node(&outline, LIST).and_then(bounds);
        let row =
            read_first_tab(lapce, |tab| tab.common.ui_line_height.get_untracked());
        (list.map(|(.., height)| height / row), rows(lapce).len())
    };
    assert_eq!(heights(&mut lapce, 0), (None, 0));
    for (count, wanted) in [(1, 1.0), (5, 5.0), (6, 5.5), (200, 5.5)] {
        let (height, made) = heights(&mut lapce, count);
        let height = height.unwrap();
        assert!((height - wanted).abs() < 0.01, "{height} for {count}");
        assert!(made >= count.min(6) && made < 12, "{made} of {count}");
    }
    // The last one is reached.
    focus_list(&mut lapce);
    lapce.press_key("End", &[]);
    lapce.settle();
    let last = rows(&mut lapce).pop().unwrap();
    assert!(last.starts_with("200, why 199"), "{last}");
}

pub fn the_line_of_a_comment_is_whole_in_a_narrow_panel() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    write(&mut lapce, Side::Right, 18, "why");
    write(&mut lapce, Side::Right, 22, &"a long text ".repeat(20));
    wait_for_numbers(&mut lapce);
    let has = |lapce: &mut Lapce, text: &str| {
        let outline = lapce.snapshot();
        find_node(&outline, &format!("Label value=\"{text}\"")).is_some()
    };
    for (width, short, long) in [(400.0, "a.txt:18", ":22"), (110.0, ":18", ":22")] {
        set_panel_width(&mut lapce, width);
        assert!(has(&mut lapce, short), "{width}: {}", lapce.snapshot());
        assert!(has(&mut lapce, long), "{width}: {}", lapce.snapshot());
    }

    // What is said under the caret is within its editor.
    set_panel_width(&mut lapce, 300.0);
    resized_window_layout(&mut lapce, 780, 700);
    put(&mut lapce, DiffView::SideBySide, Side::Left, 18);
    press_shift(&mut lapce, "Y");
    let outline = lapce.snapshot();
    let told = find_node(&outline, "Label value=\"Copied 2 comments.");
    let (x, y, width, height) = told.and_then(bounds).expect(&outline);
    let around =
        read_first_tab(&lapce, |tab| tab.common.caret_note_rect.get_untracked());
    assert!(
        around.y0 < y && y + height < around.y1,
        "{y} {height}, {around}"
    );
    let end = read_first_tab(&lapce, |tab| {
        let left = &active_diff(tab).left;
        left.window_origin().get_untracked().x
            + left.viewport().get_untracked().width()
    });
    assert!(x + width <= end, "{x} {width}, {end}");
    // The rows are as high as those of what the panel says.
    let rows = height / (1.4 * 13.0);
    assert!(rows > 1.5 && (rows - rows.round()).abs() < 0.05, "{height}");
}

/// The widths are those of the font of the system: it goes by whether the words are whole.
pub fn the_number_of_comments_has_a_sign_where_its_words_do_not_fit() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    for line in [18, 19, 22] {
        write(&mut lapce, Side::Right, line, "why");
    }
    wait_for_numbers(&mut lapce);
    let (mut seen, mut widths) = (Vec::new(), Vec::new());
    for width in (90..=400).step_by(10) {
        set_panel_width(&mut lapce, width as f64);
        let outline = lapce.snapshot();
        let head = subtree(&outline, "Button \"3 comments\"").expect(&outline);
        let label = |text: &str| {
            let label = format!("Label value=\"{text}\"");
            head.iter().any(|node| node.contains(&label))
        };
        let (whole, short) = (label("3 comments"), label("3"));
        assert!(whole != short, "{width}: {head:?}");
        let images = head.iter().filter(|node| node.contains("Image")).count();
        assert_eq!(images, if short { 2 } else { 1 }, "{width}: {head:?}");
        let size = |text: &str| find_node(&outline, text).and_then(bounds);
        if let Some((_, _, wide, _)) = size("Label value=\"3 comments\"") {
            widths.push(wide);
        }
        seen.push(whole);
    }
    assert!(!seen[0] && seen[seen.len() - 1], "{seen:?}");
    assert!(seen.is_sorted(), "{seen:?}");
    let last = widths[widths.len() - 1];
    assert!(
        widths.iter().all(|of| (of - last).abs() < 0.5),
        "{widths:?}"
    );
}

/// The disk gives no number, and the window ends while the copy waits for it.
pub fn a_copy_without_numbers_says_so_and_ends_with_its_window() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    set_clipboard(&lapce, "nothing");
    let folder = lapce.with_app(|_| LapceDb::global().comments_folder());
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::write(&folder, "in its place").unwrap();
    write(&mut lapce, Side::Right, 18, "why");
    press_shift(&mut lapce, "Y");
    let wait = |lapce: &mut Lapce| {
        let seconds = Duration::from_secs(6);
        lapce.with_headless(move |lapce| lapce.app.advance_clock(seconds));
        lapce.settle();
    };
    wait(&mut lapce);
    assert_eq!(note(&lapce), Some(Why::NotSavedYet { sends: false }));
    assert_eq!(clipboard(&lapce), "nothing");
    press_shift(&mut lapce, "Y");
    lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        let window = windows.values().next().unwrap();
        window.run_window_command(WindowCommand::SetWorkspace {
            workspace: Default::default(),
        });
    });
    lapce.settle();
    wait(&mut lapce);
    assert_eq!(clipboard(&lapce), "nothing");
}

/// The difference is not known as it opens.
pub fn the_list_goes_to_a_line_of_a_file_that_is_not_open() {
    let mut lapce = in_review(files(&["a.txt", "b.txt"], &[]));
    let places = [(Side::Left, 150), (Side::Right, 151)];
    for (side, line) in places {
        write(&mut lapce, side, line, &format!("on {line}"));
    }
    for view in [DiffView::SideBySide, DiffView::Unified, DiffView::FullFile] {
        show_as(&mut lapce, view);
        for (at, line) in places.iter().enumerate() {
            while read_first_tab(&lapce, |tab| {
                Effect::untrack(|| tab.main_split.active_diff().is_some())
            }) {
                close_a_diff(&mut lapce);
            }
            focus_list(&mut lapce);
            lapce.press_key("Home", &[]);
            for _ in 0..at {
                lapce.press_key("ArrowDown", &[]);
            }
            lapce.press_key("Enter", &[]);
            wait_for_kind(&mut lapce, "a.txt", true);
            lapce.wait_until_app(&format!("{view:?} {line:?}"), |lapce| {
                caret(lapce) == *line
            });
            // It is in view with its box.
            lapce.wait_for("its box", |o| {
                nodes(o).any(|node| {
                    node.starts_with("Group \"Comment")
                        && node.contains(&format!("line {}\"", line.1))
                })
            });
        }
    }
}

/// With review off a file takes edits, and the panel is there.
pub fn the_list_goes_by_the_text_that_is_not_saved() {
    let mut lapce = in_review(files(&["a.txt"], &["same.txt"]));
    write_alike(&mut lapce, "same.txt", 100, "alike");
    wait_for_numbers(&mut lapce);
    send(&mut lapce, LapceWorkbenchCommand::ToggleReview);
    let is_shown = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            Effect::untrack(|| tab.review.listed().is_some())
        })
    };
    if !is_shown(&lapce) {
        send(&mut lapce, LapceWorkbenchCommand::ToggleReviewVisual);
    }
    wait_for_kind(&mut lapce, "same.txt", false);
    with_first_tab(&mut lapce, |tab| {
        let editor = active(tab);
        editor.cursor().update(|cursor| {
            cursor.set_insert(Selection::caret(0, CursorAffinity::Forward))
        });
        editor.receive_char("typed\n");
    });
    lapce.wait_for("the line", |o| o.contains("1, alike, same.txt line 101"));
}

/// Git does not know the file, so nothing is left to show.
pub fn a_comment_whose_file_is_gone_is_passed_over() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    write(&mut lapce, Side::Right, 20, "on a");
    let new = path_of(&lapce, "new.txt");
    std::fs::write(&new, "n1\nn2\nn3\nn4\n").unwrap();
    lapce.wait_for("the new file", |o| o.contains("new.txt"));
    open_from_list(&mut lapce, "new.txt");
    write(&mut lapce, Side::Right, 3, "on new");
    wait_for_numbers(&mut lapce);
    std::fs::remove_file(&new).unwrap();
    lapce.wait_for("the sign", |o| {
        o.contains("on new, new.txt line 3, its file is gone")
    });
    show(&mut lapce, "a.txt", true);
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    for _ in 0..2 {
        press_shift(&mut lapce, "C");
        assert_eq!(caret(&lapce), (Side::Right, 20));
    }
    assert!(!lapce.snapshot().contains("new.txt is gone."));
    focus_list(&mut lapce);
    lapce.press_key("End", &[]);
    lapce.press_key("Enter", &[]);
    lapce.settle();
    assert!(lapce.snapshot().contains("new.txt is gone."));

    set_clipboard(&lapce, "nothing");
    send(&mut lapce, LapceWorkbenchCommand::CopyComments);
    lapce.wait_until_app("the text", |lapce| clipboard(lapce) != "nothing");
    let text = clipboard(&lapce);
    let wanted = "2. new.txt (the file is gone, this was line 3)\n\n   > n3\n";
    assert!(text.contains(wanted), "{text}");
}

/// A comment on a removed line alone knows it too, once the base has no such file either.
pub fn a_comment_on_a_removed_line_of_a_gone_file_is_passed_over() {
    let mut lapce = in_review(files(&["a.txt", "b.txt"], &[]));
    write(&mut lapce, Side::Left, 20, "on old");
    show(&mut lapce, "b.txt", true);
    write(&mut lapce, Side::Right, 20, "on b");
    wait_for_numbers(&mut lapce);
    let folder = lapce.fixture.workspace().to_path_buf();
    std::fs::remove_file(folder.join("a.txt")).unwrap();
    git_in(&folder, &["commit", "-q", "-m", "gone", "a.txt"]);
    lapce.wait_for("the sign", |o| {
        o.contains("on old, a.txt line 20, its file is gone")
    });
    show(&mut lapce, "b.txt", true);
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    for _ in 0..2 {
        press_shift(&mut lapce, "C");
        assert_eq!(caret(&lapce), (Side::Right, 20));
    }
    set_clipboard(&lapce, "nothing");
    send(&mut lapce, LapceWorkbenchCommand::CopyComments);
    lapce.wait_until_app("the text", |lapce| clipboard(lapce) != "nothing");
    let text = clipboard(&lapce);
    let wanted = "a.txt (the file is gone, this was line 20)";
    assert!(text.contains(wanted), "{text}");
}

/// As when another base is chosen, or a file that was added is commented on by its old name.
pub fn a_removed_line_that_the_base_has_no_file_for_is_gone() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    write(&mut lapce, Side::Left, 20, "on old");
    wait_for_numbers(&mut lapce);
    let folder = lapce.fixture.workspace().to_path_buf();
    git_in(&folder, &["rm", "-q", "--cached", "a.txt"]);
    git_in(&folder, &["commit", "-q", "-m", "not of git"]);
    lapce.wait_for("the sign", |o| {
        o.contains("on old, a.txt line 1, its line is gone")
    });
}

/// The keys fall to the panel as the list goes with its last row.
pub fn the_only_comment_is_deleted_and_brought_back_in_the_panel() {
    let mut lapce = in_review(files(&["a.txt", "b.txt"], &[]));
    for line in [18, 20] {
        write(&mut lapce, Side::Right, line, &format!("on {line}"));
    }
    show(&mut lapce, "b.txt", true);
    wait_for_numbers(&mut lapce);
    focus_list(&mut lapce);
    for _ in 0..2 {
        lapce.press_key("Delete", &[]);
        lapce.settle();
    }
    assert_eq!(texts(&lapce), [""; 0]);
    // The one that was deleted last comes first.
    for back in [&["on 20"][..], &["on 18", "on 20"]] {
        lapce.press_key("u", &[]);
        lapce.settle();
        assert_eq!(texts(&lapce), back);
    }
}

/// In the list the bar is at it, and in the text the caret at its line.
pub fn u_goes_to_the_comment_that_it_brings_back() {
    let mut lapce = in_review(files(&["a.txt", "b.txt"], &[]));
    for line in [18, 20] {
        write(&mut lapce, Side::Right, line, &format!("on {line}"));
    }
    wait_for_numbers(&mut lapce);
    focus_list(&mut lapce);
    lapce.press_key("Home", &[]);
    lapce.press_key("Delete", &[]);
    lapce.settle();
    lapce.press_key("u", &[]);
    lapce.settle();
    // The keys are at the one that is back.
    lapce.press_key("Delete", &[]);
    lapce.settle();
    assert_eq!(texts(&lapce), ["on 20"]);

    show(&mut lapce, "b.txt", true);
    with_first_tab(&mut lapce, |tab| tab.common.focus.set(Focus::Workbench));
    lapce.settle();
    lapce.press_key("u", &[]);
    wait_for_kind(&mut lapce, "a.txt", true);
    lapce.wait_until_app("its line", |lapce| caret(lapce) == (Side::Right, 18));
    assert_eq!(texts(&lapce).len(), 2);
}

fn show_panel(lapce: &mut Lapce, is_shown: bool) {
    let is_there = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            Effect::untrack(|| tab.review.listed().is_some())
        })
    };
    if is_there(lapce) != is_shown {
        send(lapce, LapceWorkbenchCommand::ToggleReviewVisual);
    }
    assert_eq!(is_there(lapce), is_shown);
    with_first_tab(lapce, |tab| tab.common.focus.set(Focus::Workbench));
    lapce.settle();
}

fn delete_the_first(lapce: &mut Lapce) {
    focus_list(lapce);
    lapce.press_key("Home", &[]);
    lapce.press_key("Delete", &[]);
    lapce.settle();
}

/// By the text of now, with the panel in sight and without it.
pub fn u_goes_to_a_comment_whose_line_has_moved() {
    let mut lapce = in_review(files(&["a.txt", "b.txt"], &[]));
    for line in [18, 20] {
        write(&mut lapce, Side::Right, line, &format!("on {line}"));
    }
    wait_for_numbers(&mut lapce);
    for (above, panel) in [(1, false), (2, true)] {
        show_panel(&mut lapce, true);
        delete_the_first(&mut lapce);
        // It is at another line by now.
        let path = path_of(&lapce, "a.txt");
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("above\n{text}")).unwrap();
        let row = format!("on 20, a.txt line {}", 20 + above);
        lapce.wait_for("the new text", |o| o.contains(&row));
        show(&mut lapce, "b.txt", true);
        show_panel(&mut lapce, panel);
        lapce.press_key("u", &[]);
        wait_for_kind(&mut lapce, "a.txt", true);
        let at = (Side::Right, 18 + above);
        lapce.wait_until_app("its line", move |lapce| caret(lapce) == at);
        assert_eq!(texts(&lapce).len(), 2);
    }
}

/// Git tells later than the disk that the file is gone, with this many others to look at.
pub fn u_brings_a_comment_back_whose_file_is_gone() {
    let mut lapce = in_review(files(&["a.txt", "b.txt"], &[]));
    write(&mut lapce, Side::Right, 20, "on a");
    wait_for_numbers(&mut lapce);
    close_focused_editor(&mut lapce);
    delete_the_first(&mut lapce);
    let folder = lapce.fixture.workspace().to_path_buf();
    git_in(&folder, &["rm", "-q", "-f", "a.txt"]);
    git_in(&folder, &["commit", "-q", "-m", "gone"]);
    std::fs::create_dir(folder.join("many")).unwrap();
    for n in 0..400 {
        std::fs::write(folder.join(format!("many/{n}.txt")), "a\n".repeat(2_000))
            .unwrap();
    }
    lapce.wait_for("it has left the list", |o| {
        o.contains("\"0.txt\"") && !o.contains("ListBoxOption \"a.txt\"")
    });
    show(&mut lapce, "b.txt", true);
    with_first_tab(&mut lapce, |tab| tab.common.focus.set(Focus::Workbench));
    lapce.settle();
    lapce.press_key("u", &[]);
    lapce.wait_for("why not", |o| o.contains("a.txt is gone."));
    assert_eq!(texts(&lapce), ["on a"]);
    let o = lapce.snapshot();
    assert!(!o.contains("Tab \"a.txt"), "there is nothing to show: {o}");
    // Its text cannot be read before it is told that it is gone.
    let is_placed = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let listed = tab.review.listed().unwrap();
            let id = listed.listed().get_untracked()[0].id.clone();
            Effect::untrack(|| listed.is_placed(&id))
        })
    };
    show_panel(&mut lapce, true);
    assert!(is_placed(&lapce));
    with_first_tab(&mut lapce, |tab| {
        let (base, review) =
            Effect::untrack(|| (tab.review.base(), tab.review.review()));
        let review = review.unwrap().map(|review| (*review).clone());
        tab.review
            .receive(&base.unwrap(), &review, Default::default(), &[]);
    });
    assert!(!is_placed(&lapce));
}

/// The keys go to its row from the list of files, with the comments open again.
pub fn u_in_the_list_of_files_goes_to_the_row_of_a_comment() {
    let mut lapce = in_review(files(&["a.txt", "b.txt"], &[]));
    for line in [18, 20] {
        write(&mut lapce, Side::Right, line, &format!("on {line}"));
    }
    wait_for_numbers(&mut lapce);
    for left in [1, 0] {
        for _ in left..2 {
            focus_list(&mut lapce);
            lapce.press_key("End", &[]);
            lapce.press_key("Delete", &[]);
            lapce.settle();
        }
        assert_eq!(texts(&lapce).len(), left);
        with_first_tab(&mut lapce, |tab| tab.review.open_comment_list(false));
        lapce.click_node("ListBoxOption \"b.txt\"");
        lapce.settle();
        let list = "ListBox \"Changed files\" focused";
        assert!(has_node(&lapce.snapshot(), list));
        for back in left + 1..=2 {
            lapce.press_key("u", &[]);
            lapce.wait_for("the keys are at it", |o| {
                find_node(o, LIST).is_some_and(|list| list.contains("focused"))
            });
            lapce.settle();
            assert_eq!(texts(&lapce).len(), back);
        }
        lapce.press_key("Delete", &[]);
        lapce.settle();
        assert_eq!(texts(&lapce), ["on 18"], "{left}: the bar was at the other");
        lapce.press_key("u", &[]);
        lapce.settle();
    }
}

/// Without a moment between the key and the press. It is under the files in the panel, which
/// takes it, or in the text.
fn press_u_and_the_pointer(lapce: &mut Lapce, is_in_the_panel: bool) {
    let (x, y) = match is_in_the_panel {
        true => {
            let files = "ListBox \"Changed files\"";
            let (x, y, width, height) = lapce.node_bounds(files);
            (x + width / 2.0, y + height - 4.0)
        }
        false => (700.0, 300.0),
    };
    move_pointer(lapce, x, y);
    lapce.with_headless(move |lapce| {
        let tab = lapce.app_data.active_window_tab().unwrap();
        tab.key_down(&key_event('u'));
        let window = lapce.app.windows()[0];
        for state in [ElementState::Pressed, ElementState::Released] {
            let press = WindowEvent::PointerButton {
                device_id: None,
                state,
                position: (x, y).into(),
                primary: true,
                button: MouseButton::Left.into(),
                is_macos_activation_click: false,
            };
            lapce.app.send_window_event(window, press);
        }
    });
}

/// Where it is is told later than the key or the press that comes behind it.
pub fn an_act_behind_u_stays_where_it_is() {
    let mut lapce = in_review(files(&["a.txt", "b.txt"], &[]));
    write(&mut lapce, Side::Right, 18, "on 18");
    wait_for_numbers(&mut lapce);
    let both = [true, false];
    for (panel, by_key) in both
        .map(|panel| both.map(|by_key| (panel, by_key)))
        .concat()
    {
        show(&mut lapce, "a.txt", true);
        show_panel(&mut lapce, true);
        delete_the_first(&mut lapce);
        assert_eq!(texts(&lapce), [""; 0]);
        show(&mut lapce, "b.txt", true);
        show_panel(&mut lapce, panel);
        match by_key {
            true => press_together(&lapce, ['u', 'j']),
            false => press_u_and_the_pointer(&mut lapce, panel),
        }
        lapce.settle();
        show_panel(&mut lapce, true);
        assert_eq!(texts(&lapce), ["on 18"]);
        wait_for_kind(&mut lapce, "b.txt", true);
    }
}

/// They have no numbers then.
pub fn shift_c_goes_on_where_comments_cannot_be_saved() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    let folder = lapce.with_app(|_| LapceDb::global().comments_folder());
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::write(&folder, "in its place").unwrap();
    write(&mut lapce, Side::Right, 18, "why");
    put(&mut lapce, DiffView::SideBySide, Side::Right, 150);
    press_shift(&mut lapce, "C");
    lapce.wait_until_app("the way", |lapce| caret(lapce) == (Side::Right, 18));
}

/// The base is the last commit, and an agent commits what it has done.
pub fn a_removed_line_is_told_as_another_after_a_commit() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    write(&mut lapce, Side::Left, 20, "why?");
    wait_for_numbers(&mut lapce);
    git_in(
        &lapce.fixture.workspace().to_path_buf(),
        &["commit", "-q", "-a", "-m", "work"],
    );
    lapce.wait_for("the sign", |o| {
        o.contains("why?, a.txt line 20, its line has changed")
            || o.contains("why?, a.txt line 20, its file has no changes any more")
    });
    lapce.settle();
    set_clipboard(&lapce, "nothing");
    send(&mut lapce, LapceWorkbenchCommand::CopyAllComments);
    lapce.wait_until_app("the text", |lapce| clipboard(lapce) != "nothing");
    let (text, since) = (clipboard(&lapce), head(&lapce));
    let wanted = format!(
        "1. a.txt (line 20 in {since}, the line has changed since; \
         the file has no changes now)\n\n   > a.txt 20\n"
    );
    assert!(text.contains(&wanted), "{text}");
}
