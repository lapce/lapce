//! While review is on, a file that differs from the base is shown as its difference with it.

use std::path::PathBuf;

use floem::{
    kurbo::Vec2,
    reactive::{Effect, SignalGet, SignalUpdate, SignalWith},
    views::editor::{core::cursor::CursorAffinity, visual_line::VLine},
};
use lapce_app::{
    command::{InternalCommand, LapceWorkbenchCommand},
    doc::{DocContent, DocHistory},
    editor::{
        EditorData,
        diff_rows::{Place, Side},
        location::{EditorLocation, EditorPosition},
    },
    editor_tab::EditorTabChild,
    keypress::KeyPressFocus,
    panel::kind::PanelKind,
    review::{Step, UNCOMMITTED, mark::Reviewed, reviewed::Whole},
    window_tab::WindowTabData,
};
use lapce_rpc::source_control::{HEAD, ReviewBase};

use crate::{
    driver::{Fixture, Lapce},
    review_on::{active, is_on, press_the_button, start, turn_on},
    tests::{
        active_editor_text, git_in, read_first_tab, resized_window_layout, restart,
        with_first_tab, write_from_outside,
    },
    unified::{active_diff, seat},
};

/// 200 lines, with other ones at 20 and 150 if it `is_changed`.
pub fn text(name: &str, is_changed: bool) -> String {
    let line = |n: usize| match n {
        20 | 150 if is_changed => format!("{name} new {n}\n"),
        _ => format!("{name} {n}\n"),
    };
    (1..=200).map(line).collect()
}

pub fn files(changed: &[&str], alike: &[&str]) -> Fixture {
    let mut fixture = Fixture::new();
    for name in changed.iter().chain(alike) {
        fixture = fixture.file(name, &text(name, false));
    }
    let texts: Vec<_> = changed.iter().map(|name| text(name, true)).collect();
    let changed: Vec<_> = changed
        .iter()
        .zip(&texts)
        .map(|(name, text)| (*name, text.as_str()))
        .collect();
    fixture.git("main", &changed)
}

/// The active tab.
#[derive(Clone, Debug, PartialEq)]
struct Shown {
    name: String,
    is_diff: bool,
    /// Those of the file, from 1: the caret's, and the first one in view.
    line: usize,
    first: Option<usize>,
}

fn is(name: &str, is_diff: bool, line: usize, first: usize) -> Shown {
    let name = name.to_string();
    let first = Some(first);
    Shown {
        name,
        is_diff,
        line,
        first,
    }
}

pub fn line_height(editor: &EditorData) -> f64 {
    let config = editor.common.config.get_untracked();
    config.editor.line_height() as f64
}

pub fn first_line(editor: &EditorData) -> Option<usize> {
    let top = editor.viewport().get_untracked().y0;
    let row = ((top + 1.0) / line_height(editor)) as usize;
    match editor.diff_rows() {
        None => {
            let offset = editor.editor.offset_of_vline(VLine(row));
            Some(editor.editor.line_of_offset(offset) + 1)
        }
        Some((rows, _)) => match rows.get_untracked().at(Side::Right, row) {
            Place::Line { line, .. } => Some(line + 1),
            _ => None,
        },
    }
}

fn shown_of(tab: &WindowTabData) -> Option<Shown> {
    let diff = tab.main_split.active_diff();
    let editor = tab.main_split.active_editor.get_untracked()?;
    if diff.is_some() && editor.diff_rows().is_none() {
        return None;
    }
    let offset = editor.cursor().with_untracked(|cursor| cursor.offset());
    let path = tab.main_split.active_path()?;
    Some(Shown {
        name: path.file_name()?.to_str()?.to_string(),
        is_diff: diff.is_some(),
        line: editor.editor.line_of_offset(offset) + 1,
        first: first_line(&editor),
    })
}

fn wait_for(lapce: &mut Lapce, wanted: Shown) {
    wait_for_kind(lapce, &wanted.name, wanted.is_diff);
    assert_eq!(read_first_tab(lapce, shown_of), Some(wanted));
}

/// Until `name` is there, alone or as its difference.
pub fn wait_for_kind(lapce: &mut Lapce, name: &str, is_diff: bool) {
    lapce.wait_until_app(&format!("{name}, diff {is_diff}"), |lapce| {
        read_first_tab(lapce, shown_of)
            .is_some_and(|shown| shown.name == name && shown.is_diff == is_diff)
    });
    lapce.settle();
}

pub fn path_of(lapce: &Lapce, name: &str) -> PathBuf {
    lapce.fixture.workspace().join(name)
}

pub fn send(
    lapce: &mut Lapce,
    command: impl FnOnce() -> InternalCommand + Send + 'static,
) {
    with_first_tab(lapce, move |tab| {
        tab.common.internal_command.send(command())
    });
    lapce.settle();
}

pub fn go_to(lapce: &mut Lapce, name: &str, line: Option<usize>, in_own_tab: bool) {
    let location = EditorLocation {
        path: path_of(lapce, name),
        position: line.map(|line| EditorPosition::Line(line - 1)),
        scroll_offset: None,
        ignore_unconfirmed: in_own_tab,
        same_editor_tab: false,
    };
    send(lapce, || InternalCommand::JumpToLocation { location });
}

/// Opens a file in a tab of its own, with the caret in line 100 and line 95 at the top.
fn open(lapce: &mut Lapce, name: &str) {
    go_to(lapce, name, Some(100), true);
    wait_for_kind(lapce, name, false);
    with_first_tab(lapce, |tab| {
        let editor = active(tab);
        let y = 94.0 * line_height(&editor);
        editor.scroll_to().set(Some(Vec2::new(0.0, y)));
        editor.confirmed.set(true);
    });
    lapce.settle();
    wait_for(lapce, is(name, false, 100, 95));
}

pub fn show_tab(lapce: &mut Lapce, at: usize) {
    with_first_tab(lapce, move |tab| {
        let id = tab.main_split.active_editor_tab.get_untracked().unwrap();
        let tabs = tab.main_split.editor_tabs.get_untracked();
        tabs[&id].update(|tab| tab.active = at);
    });
    lapce.settle();
}

/// Whether each tab is a diff.
pub fn kinds(lapce: &Lapce) -> Vec<bool> {
    read_first_tab(lapce, |tab| {
        let id = tab.main_split.active_editor_tab.get_untracked().unwrap();
        let tabs = tab.main_split.editor_tabs.get_untracked();
        tabs[&id].with_untracked(|tab| {
            let is_diff = |child: &EditorTabChild| {
                matches!(child, EditorTabChild::DiffEditor(_))
            };
            tab.children.iter().map(|(_, _, c)| is_diff(c)).collect()
        })
    })
}

pub fn open_changes(lapce: &mut Lapce, name: &str) {
    let path = path_of(lapce, name);
    send(lapce, || InternalCommand::OpenFileChanges {
        old: path.clone(),
        version: HEAD.to_string(),
        path,
        is_left_out: false,
    });
}

/// With the list there.
pub fn wait_for_the_answer(lapce: &mut Lapce) {
    lapce.wait_until_app("the files", |lapce| {
        read_first_tab(lapce, |tab| matches!(tab.review.review(), Some(Ok(_))))
    });
    lapce.settle();
}

pub fn files_turn_in_their_tabs_and_back_on_their_lines() {
    let changed = ["changed.txt", "unsaved.txt", "gone.txt"];
    let fixture = files(&changed, &["same.txt", "old.txt"]);
    let folder = fixture.workspace().to_path_buf();
    std::fs::rename(folder.join("old.txt"), folder.join("moved.txt")).unwrap();
    std::fs::write(folder.join("new.txt"), text("new", false)).unwrap();
    git_in(&folder, &["add", "-A"]);
    let mut lapce = start(fixture);
    let names = [
        "changed.txt",
        "same.txt",
        "new.txt",
        "gone.txt",
        "moved.txt",
        "unsaved.txt",
    ];
    for name in names {
        open(&mut lapce, name);
    }
    with_first_tab(&mut lapce, |tab| {
        let editor = active(tab);
        editor.receive_char("typed ");
    });
    lapce.settle();
    let unsaved = active_editor_text(&lapce);
    assert!(unsaved.contains("typed "));
    std::fs::remove_file(folder.join("gone.txt")).unwrap();
    lapce.wait_until_app("the file is gone", |lapce| {
        read_first_tab(lapce, |tab| {
            let docs = tab.main_split.docs.get_untracked();
            let gone = docs.iter().find(|(path, _)| path.ends_with("gone.txt"));
            gone.is_some_and(|(_, doc)| doc.deleted.get_untracked())
        })
    });

    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    for (at, name) in names.iter().enumerate() {
        show_tab(&mut lapce, at);
        wait_for(&mut lapce, is(name, *name != "same.txt", 100, 95));
    }
    assert_eq!(active_editor_text(&lapce), unsaved);
    assert_eq!(kinds(&lapce), [true, false, true, true, true, true]);

    turn_off(&mut lapce);
    for (at, name) in names.iter().enumerate() {
        show_tab(&mut lapce, at);
        wait_for(&mut lapce, is(name, *name == "gone.txt", 100, 95));
        let is_confirmed =
            |tab: &WindowTabData| active(tab).confirmed.get_untracked();
        assert!(read_first_tab(&lapce, is_confirmed), "{name}");
    }
    assert_eq!(active_editor_text(&lapce), unsaved);
    assert_eq!(kinds(&lapce), [false, false, false, true, false, false]);
}

/// By the key, which leaves the panel in front.
pub fn turn_off(lapce: &mut Lapce) {
    crate::review_on::press_the_key(lapce);
    assert!(!is_on(lapce));
}

pub fn a_file_opens_in_its_difference_at_the_line_asked_for() {
    let mut lapce = start(files(&["a.txt", "b.txt"], &["same.txt"]));
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    // In hidden lines, in one that changed, and in the first line.
    for (name, line) in [("a.txt", 100), ("b.txt", 150), ("a.txt", 1)] {
        go_to(&mut lapce, name, Some(line), true);
        wait_for_kind(&mut lapce, name, true);
        assert_eq!(line_in_view(&lapce), Some(line), "{name}");
    }
    // It goes on in the tab that there is.
    assert_eq!(kinds(&lapce), [true, true]);
    go_to(&mut lapce, "a.txt", None, false);
    assert_eq!(line_in_view(&lapce), Some(1));

    go_to(&mut lapce, "same.txt", Some(100), true);
    wait_for_kind(&mut lapce, "same.txt", false);

    // Without a line it opens where the list opens it.
    write_from_outside(&mut lapce, "c.txt", &text("c.txt", false));
    lapce.wait_until_app("another file", |lapce| {
        read_first_tab(lapce, |tab| {
            let review = tab.review.review().and_then(Result::ok);
            review.is_some_and(|review| review.files.len() == 3)
        })
    });
    go_to(&mut lapce, "b.txt", None, true);
    wait_for_kind(&mut lapce, "b.txt", true);
    assert_eq!(line_in_view(&lapce), Some(150));
}

/// The file is there before its old text, and stands beside an empty one till then.
pub fn a_line_asked_for_is_in_view_once_the_old_text_is_there() {
    let mut lapce = start(files(&["a.txt"], &[]));
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    // An answer to another version than the one there is now is dropped.
    let path = path_of(&lapce, "a.txt");
    let held = read_first_tab(&lapce, move |tab| {
        let location = EditorLocation {
            path,
            position: Some(EditorPosition::Line(99)),
            scroll_offset: None,
            ignore_unconfirmed: true,
            same_editor_tab: false,
        };
        tab.main_split.go_to_location(location, None);
        let old = tab.main_split.active_diff().unwrap().left.doc();
        assert!(!old.loaded());
        let DocContent::History(held) = old.content.get_untracked() else {
            panic!("no old text")
        };
        let another = DocHistory {
            path: held.path.clone(),
            version: "another".to_string(),
        };
        old.content.set(DocContent::History(another));
        (held.path, held.version)
    });
    wait_for_kind(&mut lapce, "a.txt", true);
    let rows = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let (rows, _) = active(tab).diff_rows()?;
            Some(rows.get_untracked().height())
        })
    };
    assert_eq!(line_in_view(&lapce), Some(100));
    let before = rows(&lapce).unwrap();
    assert!(before >= 200, "{before}");
    read_first_tab(&lapce, move |tab| {
        let old = tab.main_split.active_diff().unwrap().left.doc();
        let (path, version) = held;
        old.show_version(DocHistory { path, version });
    });
    lapce.wait_until_app("fewer rows", |lapce| {
        rows(lapce).is_some_and(|rows| rows < 100)
    });
    lapce.settle();
    assert_eq!(line_in_view(&lapce), Some(100));
}

pub fn a_file_does_not_turn_by_an_answer_of_the_review_before() {
    let mut lapce = start(files(&["a.txt"], &[]));
    open(&mut lapce, "a.txt");
    turn_on(&mut lapce);
    wait_for(&mut lapce, is("a.txt", true, 100, 95));
    // The panel goes too, so nothing is compared.
    press_the_button(&mut lapce);
    write_from_outside(&mut lapce, "a.txt", &text("a.txt", false));
    lapce.focus_editor();
    turn_on(&mut lapce);
    lapce.wait_until_app("another answer", |lapce| {
        read_first_tab(lapce, |tab| {
            let review = tab.main_split.reviewed.get_untracked();
            review.is_some_and(|review| review.files.is_empty())
        })
    });
    lapce.settle();
    assert_eq!(kinds(&lapce), [false]);
}

pub fn a_file_turns_once_it_differs_and_stays_a_difference() {
    let mut lapce = start(files(&[], &["a.txt"]));
    open(&mut lapce, "a.txt");
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    wait_for(&mut lapce, is("a.txt", false, 100, 95));

    write_from_outside(&mut lapce, "a.txt", &text("a.txt", true));
    wait_for(&mut lapce, is("a.txt", true, 100, 95));

    write_from_outside(&mut lapce, "a.txt", &text("a.txt", false));
    lapce.wait_until_app("nothing differs", |lapce| {
        read_first_tab(lapce, |tab| {
            let review = tab.review.review().and_then(Result::ok);
            review.is_some_and(|review| review.files.is_empty())
        })
    });
    lapce.settle();
    assert_eq!(kinds(&lapce), [true]);
    turn_off(&mut lapce);
    assert_eq!(kinds(&lapce), [false]);
}

pub fn a_file_is_shown_as_itself_until_there_is_a_base() {
    let mut lapce = start(files(&["a.txt"], &[]));
    open(&mut lapce, "a.txt");
    choose(&mut lapce, "gone");
    turn_on(&mut lapce);
    lapce.wait_until_app("there is no such base", |lapce| {
        read_first_tab(lapce, |tab| matches!(tab.review.review(), Some(Err(_))))
    });
    wait_for(&mut lapce, is("a.txt", false, 100, 95));
    choose(&mut lapce, UNCOMMITTED);
    wait_for(&mut lapce, is("a.txt", true, 100, 95));
}

/// On the branch `work`, with changes in a commit and more that are in none.
fn a_branch_with_more() -> Fixture {
    let fixture = files(&["a.txt", "b.txt"], &[]);
    let folder = fixture.workspace().to_path_buf();
    git_in(&folder, &["checkout", "-qb", "work"]);
    git_in(&folder, &["commit", "-qam", "both"]);
    for name in ["a.txt", "b.txt"] {
        let again = text(name, true).replace(&format!("{name} 60\n"), "sixty\n");
        std::fs::write(folder.join(name), again).unwrap();
    }
    fixture
}

/// What the active diff is since: [`HEAD`], or the id of a commit.
fn version(lapce: &Lapce) -> Option<String> {
    read_first_tab(lapce, |tab| {
        let old = tab.main_split.active_diff()?.left.doc();
        old.content.with_untracked(|content| match content {
            DocContent::History(old) => Some(old.version.clone()),
            _ => None,
        })
    })
}

fn is_since_head(lapce: &Lapce) -> bool {
    version(lapce).as_deref() == Some(HEAD)
}

fn choose(lapce: &mut Lapce, base: &str) {
    let base = ReviewBase::Named(base.to_string());
    with_first_tab(lapce, move |tab| tab.review.choose(base));
}

pub fn a_difference_goes_along_to_another_base() {
    let mut lapce = start(a_branch_with_more());
    open_changes(&mut lapce, "b.txt");
    wait_for_kind(&mut lapce, "b.txt", true);
    with_first_tab(&mut lapce, |tab| {
        tab.main_split.active_diff().unwrap().confirmed.set(true);
    });
    open(&mut lapce, "a.txt");
    choose(&mut lapce, UNCOMMITTED);
    turn_on(&mut lapce);
    wait_for_kind(&mut lapce, "a.txt", true);
    for base in ["main", UNCOMMITTED] {
        choose(&mut lapce, base);
        let folder = lapce.fixture.workspace().to_path_buf();
        let commit = git_in(&folder, &["rev-parse", base]).trim().to_string();
        lapce.wait_until_app(base, |lapce| version(lapce).as_ref() == Some(&commit));
        wait_for(&mut lapce, is("a.txt", true, 100, 95));
        // What was open before review stays what it is.
        show_tab(&mut lapce, 0);
        assert!(is_since_head(&lapce));
        show_tab(&mut lapce, 1);
    }
}

pub fn a_file_closed_as_its_difference_opens_where_it_was() {
    let mut lapce = start(files(&["a.txt"], &[]));
    open(&mut lapce, "a.txt");
    turn_on(&mut lapce);
    wait_for(&mut lapce, is("a.txt", true, 100, 95));
    lapce.press_command_key("w", &[]);
    lapce.settle();
    press_the_button(&mut lapce);
    go_to(&mut lapce, "a.txt", None, false);
    wait_for_kind(&mut lapce, "a.txt", false);
    wait_for(&mut lapce, is("a.txt", false, 100, 95));
}

pub fn a_click_in_source_control_opens_the_difference_with_the_base() {
    let fixture = a_branch_with_more();
    let mut lapce = start(fixture);
    open_changes(&mut lapce, "a.txt");
    wait_for_kind(&mut lapce, "a.txt", true);
    with_first_tab(&mut lapce, |tab| {
        tab.review.choose(ReviewBase::Named("main".to_string()));
        tab.main_split.active_diff().unwrap().confirmed.set(true);
    });
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    assert!(is_since_head(&lapce), "it was open");
    for name in ["a.txt", "b.txt"] {
        open_changes(&mut lapce, name);
        wait_for_kind(&mut lapce, name, true);
        assert!(!is_since_head(&lapce), "{name}");
    }
    show_tab(&mut lapce, 0);
    assert!(is_since_head(&lapce));
    let diffs = kinds(&lapce).len();
    turn_off(&mut lapce);
    let mut left = vec![false; diffs];
    left[0] = true;
    assert_eq!(kinds(&lapce), left);
}

pub fn a_difference_from_the_list_stays_while_the_list_is_there() {
    from_the_list(false, false);
}

pub fn a_difference_from_the_list_goes_with_the_list() {
    from_the_list(true, false);
}

pub fn a_difference_from_the_list_is_known_after_a_restart() {
    from_the_list(false, true);
}

fn from_the_list(leaves_list: bool, restarts: bool) {
    let mut lapce = start(files(&["a.txt", "b.txt"], &[]));
    open(&mut lapce, "a.txt");
    // The panel before is none, or another one.
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    wait_for(&mut lapce, is("a.txt", true, 100, 95));
    with_first_tab(&mut lapce, |tab| tab.review.step(Step::Next));
    wait_for_kind(&mut lapce, "b.txt", true);
    assert_eq!(kinds(&lapce), [true, true]);
    if restarts {
        lapce = restart(lapce);
        wait_for_the_answer(&mut lapce);
        assert!(is_on(&lapce));
        assert_eq!(kinds(&lapce), [true, true]);
    }
    if leaves_list {
        press_the_button(&mut lapce);
    } else {
        lapce.focus_editor();
        turn_off(&mut lapce);
    }
    let is_there =
        read_first_tab(&lapce, |tab| tab.panel.is_panel_visible(&PanelKind::Review));
    assert_eq!(is_there, !leaves_list);
    assert_eq!(kinds(&lapce), [false, !leaves_list], "{restarts}");
    wait_for_kind(&mut lapce, "b.txt", !leaves_list);
}

/// The rows of a file in half the width are others, and other lines are in view above the caret's.
pub fn a_wrapped_file_turns_with_the_caret_at_its_height() {
    let long =
        |text: String| text.replace('\n', &format!("{}\n", " words".repeat(60)));
    let [before, after] = [false, true].map(|is| long(text("a.txt", is)));
    let fixture = Fixture::new()
        .settings("[editor]\nwrap-style = \"editor-width\"\n")
        .file("a.txt", &before)
        .git("main", &[("a.txt", &after)]);
    let mut lapce = start(fixture);
    go_to(&mut lapce, "a.txt", Some(100), true);
    wait_for_kind(&mut lapce, "a.txt", false);
    let before = read_first_tab(&lapce, shown_of).unwrap();
    assert_eq!(before.line, 100);
    let height = caret_height(&lapce);
    assert!(height > 100.0, "{height}");
    turn_on(&mut lapce);
    wait_for_kind(&mut lapce, "a.txt", true);
    assert_eq!(line_in_view(&lapce), Some(100));
    assert_near(caret_height(&lapce), height);
    turn_off(&mut lapce);
    wait_for(&mut lapce, before);

    // Without the caret in view the first line stays.
    with_first_tab(&mut lapce, |tab| {
        let editor = active(tab);
        let row = editor.editor.vline_of_line(29).get();
        let y = row as f64 * line_height(&editor);
        editor.scroll_to().set(Some(Vec2::new(0.0, y)));
    });
    lapce.settle();
    wait_for(&mut lapce, is("a.txt", false, 100, 30));
    turn_on(&mut lapce);
    wait_for(&mut lapce, is("a.txt", true, 100, 30));
    turn_off(&mut lapce);
    wait_for(&mut lapce, is("a.txt", false, 100, 30));
}

/// A line is added above, so that the two sides count differently.
pub fn a_caret_in_the_old_text_goes_to_the_line_beside_it() {
    let fixture = files(&["a.txt"], &[]);
    let path = fixture.workspace().join("a.txt");
    let added = format!("added\n{}", text("a.txt", true));
    std::fs::write(&path, added).unwrap();
    let mut lapce = start(fixture);
    open(&mut lapce, "a.txt");
    turn_on(&mut lapce);
    wait_for(&mut lapce, is("a.txt", true, 100, 95));
    lapce.press_key("Tab", &[]);
    lapce.settle();
    wait_for(&mut lapce, is("a.txt", true, 99, 95));
    lapce.press_key("ArrowDown", &[]);
    lapce.settle();
    wait_for(&mut lapce, is("a.txt", true, 100, 95));
    turn_off(&mut lapce);
    wait_for(&mut lapce, is("a.txt", false, 101, 95));
}

pub fn a_jump_back_goes_to_the_line_of_a_file_that_has_turned() {
    let mut lapce = start(files(&["a.txt"], &["b.txt"]));
    open(&mut lapce, "a.txt");
    turn_on(&mut lapce);
    wait_for(&mut lapce, is("a.txt", true, 100, 95));
    open(&mut lapce, "b.txt");
    let back = |lapce: &mut Lapce| {
        crate::review_on::send(lapce, LapceWorkbenchCommand::JumpLocationBackward);
        lapce.settle();
    };
    back(&mut lapce);
    wait_for_kind(&mut lapce, "a.txt", true);
    assert_eq!(line_in_view(&lapce), Some(100));
    assert_eq!(kinds(&lapce), [true, false]);

    // Its place in the difference says nothing of the file's rows.
    go_to(&mut lapce, "b.txt", None, false);
    turn_off(&mut lapce);
    with_first_tab(&mut lapce, |tab| {
        let id = tab.main_split.active_editor_tab.get_untracked().unwrap();
        let tabs = tab.main_split.editor_tabs.get_untracked();
        let (_, _, a) = tabs[&id].with_untracked(|tab| tab.children[0].clone());
        tab.main_split.editor_tab_child_close(id, a, &[]);
    });
    lapce.settle();
    assert_eq!(kinds(&lapce), [false]);
    back(&mut lapce);
    wait_for_kind(&mut lapce, "a.txt", false);
    assert_eq!(line_in_view(&lapce), Some(100));
}

/// The caret's line, if it is in view.
fn line_in_view(lapce: &Lapce) -> Option<usize> {
    read_first_tab(lapce, |tab| {
        let editor = active(tab);
        let offset = editor.cursor().with_untracked(|c| c.offset());
        let line = editor.editor.line_of_offset(offset);
        let row = match editor.diff_rows() {
            Some((rows, side)) => rows.get_untracked().row_of_line(side, line)?,
            None => line,
        };
        let top = row as f64 * line_height(&editor);
        let view = editor.viewport().get_untracked();
        let is_in_view = top >= view.y0 - 1.0 && top < view.y1;
        is_in_view.then_some(line + 1)
    })
}

pub fn git_is_asked_for_the_files_in_sight_alone() {
    let names: Vec<_> = (0..10).map(|n| format!("f{n}.txt")).collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    let mut lapce = start(files(&names, &[]));
    for name in &names {
        go_to(&mut lapce, name, Some(100), true);
    }
    let count = |lapce: &Lapce| {
        let kinds = kinds(lapce);
        assert_eq!(kinds.len(), 10);
        kinds.into_iter().filter(|is_diff| *is_diff).count()
    };
    turn_on(&mut lapce);
    wait_for_kind(&mut lapce, "f9.txt", true);
    assert_eq!(count(&lapce), 1);
    show_tab(&mut lapce, 7);
    wait_for_kind(&mut lapce, "f7.txt", true);
    assert_eq!(count(&lapce), 2);
    turn_off(&mut lapce);
    assert_eq!(count(&lapce), 0);
}

/// How far down in the view the caret's row is.
fn caret_height(lapce: &Lapce) -> f64 {
    read_first_tab(lapce, |tab| {
        let editor = active(tab);
        let caret = editor.cursor().with_untracked(|c| c.offset());
        let affinity = editor.cursor().with_untracked(|c| c.affinity());
        let row = editor.editor.rvline_of_offset(caret, affinity);
        let row = editor.drawn_row(row).unwrap();
        row as f64 * line_height(&editor) - editor.viewport().get_untracked().y0
    })
}

pub fn a_caret_in_view_keeps_its_height_where_lines_are_hidden() {
    let old: String = (1..=2000).map(|n| format!("{n}\n")).collect();
    let new = old
        .replace("\n20\n", "\ntwenty\n")
        .replace("\n1500\n", "\nfifteen\n");
    let fixture = Fixture::new()
        .file("a.txt", &old)
        .file("same.txt", &text("same.txt", false))
        .git("main", &[("a.txt", &new)]);
    let mut lapce = start(fixture);
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    go_to(&mut lapce, "a.txt", None, true);
    wait_for_kind(&mut lapce, "a.txt", true);
    lapce.press_key("J", &["shift"]);
    lapce.settle();
    assert_eq!(line_in_view(&lapce), Some(1500));
    let height = caret_height(&lapce);
    assert!(height > 100.0, "{height}");

    turn_off(&mut lapce);
    wait_for_kind(&mut lapce, "a.txt", false);
    assert_eq!(line_in_view(&lapce), Some(1500));
    assert_near(caret_height(&lapce), height);
    turn_on(&mut lapce);
    wait_for_kind(&mut lapce, "a.txt", true);
    assert_eq!(line_in_view(&lapce), Some(1500));
    assert_near(caret_height(&lapce), height);

    // In a tab that is not in sight as review ends.
    go_to(&mut lapce, "same.txt", None, true);
    wait_for_kind(&mut lapce, "same.txt", false);
    turn_off(&mut lapce);
    show_tab(&mut lapce, 0);
    wait_for_kind(&mut lapce, "a.txt", false);
    assert_eq!(line_in_view(&lapce), Some(1500));
    assert_near(caret_height(&lapce), height);
}

/// More of them than are in view at once: each hundredth of 1,000 lines.
pub fn many_changes() -> Fixture {
    let text = |is_changed: bool| -> String {
        let line = |n: usize| match n % 100 {
            0 if is_changed => format!("new {n}\n"),
            _ => format!("line {n}\n"),
        };
        (1..=1000).map(line).collect()
    };
    Fixture::new()
        .file("a.txt", &text(false))
        .git("main", &[("a.txt", &text(true))])
}

/// The view begins with the bar over them, and the line below it is the first one shown.
pub fn the_line_below_hidden_ones_is_the_first_of_the_file() {
    let mut lapce = start(many_changes());
    go_to(&mut lapce, "a.txt", Some(900), true);
    wait_for_kind(&mut lapce, "a.txt", false);
    for (bar, first) in [(0, 97), (1, 197)] {
        turn_on(&mut lapce);
        wait_for_kind(&mut lapce, "a.txt", true);
        with_first_tab(&mut lapce, move |tab| {
            let editor = active(tab);
            let (rows, _) = editor.diff_rows().unwrap();
            let row = rows.with_untracked(|rows| rows.bars().nth(bar).unwrap().0);
            let y = row as f64 * line_height(&editor);
            editor.scroll_to().set(Some(Vec2::new(0.0, y)));
        });
        lapce.settle();
        turn_off(&mut lapce);
        wait_for(&mut lapce, is("a.txt", false, 900, first));
    }
}

/// The row it is in begins at another letter in half the width.
pub fn a_caret_far_into_a_wrapped_line_keeps_its_height_at_each_turn() {
    let long =
        |text: String| text.replace('\n', &format!("{}\n", " words".repeat(60)));
    let [before, after] = [false, true].map(|is| long(text("a.txt", is)));
    let fixture = Fixture::new()
        .settings("[editor]\nwrap-style = \"editor-width\"\n")
        .file("a.txt", &before)
        .git("main", &[("a.txt", &after)]);
    let mut lapce = start(fixture);
    resized_window_layout(&mut lapce, 1200, 900);
    go_to(&mut lapce, "a.txt", Some(100), true);
    wait_for_kind(&mut lapce, "a.txt", false);
    let put_caret = |lapce: &mut Lapce, offset: usize, affinity: CursorAffinity| {
        with_first_tab(lapce, move |tab| {
            active(tab)
                .cursor()
                .update(|cursor| cursor.set_offset(offset, affinity, false, false));
        });
        lapce.settle();
    };
    let offset = read_first_tab(&lapce, |tab| active(tab).editor.offset_of_line(99));
    let affinities = [CursorAffinity::Backward, CursorAffinity::Forward];
    // The rows end at other letters in the file and in its difference.
    for is_on in [false, true] {
        if is_on {
            turn_on(&mut lapce);
            wait_for_kind(&mut lapce, "a.txt", true);
        }
        put_caret(&mut lapce, offset + 320, CursorAffinity::Backward);
        let inside = offset + 320;
        lapce.press_key("End", &[]);
        lapce.settle();
        let end = read_first_tab(&lapce, |tab| {
            active(tab).cursor().with_untracked(|c| c.offset())
        });
        assert!(end > inside && end < offset + 360, "{end}");
        let at_the_end = affinities.map(|affinity| (end, affinity));
        let places = [(inside, CursorAffinity::Backward)];
        for (offset, affinity) in places.into_iter().chain(at_the_end) {
            put_caret(&mut lapce, offset, affinity);
            let height = caret_height(&lapce);
            for turn in 0..4 {
                let is_on = is_on == (turn % 2 == 1);
                match is_on {
                    true => turn_on(&mut lapce),
                    false => turn_off(&mut lapce),
                }
                wait_for_kind(&mut lapce, "a.txt", is_on);
                assert_near(caret_height(&lapce), height);
            }
        }
    }
}

/// Its lines fit half the window, and wrap in a quarter of it.
pub fn a_caret_keeps_its_height_when_a_file_opens_in_front_of_its_difference() {
    let text = |changed: &[usize]| -> String {
        let line = |n| match changed.contains(&n) {
            true => format!("{n} others words here\n"),
            false => format!("{n} some words here\n"),
        };
        (1..=300).map(line).collect()
    };
    let fixture = Fixture::new()
        .file("a.txt", &text(&[]))
        .file("b.txt", &text(&[]))
        .git(
            "main",
            &[("a.txt", &text(&[20, 43, 150])), ("b.txt", &text(&[80]))],
        );
    let mut lapce = start(fixture);
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    go_to(&mut lapce, "a.txt", None, true);
    wait_for_kind(&mut lapce, "a.txt", true);
    lapce.press_key("J", &["shift"]);
    lapce.settle();
    assert_eq!(line_in_view(&lapce), Some(43));
    let height = caret_height(&lapce);
    with_first_tab(&mut lapce, |tab| {
        tab.main_split.active_diff().unwrap().confirmed.set(true)
    });
    go_to(&mut lapce, "b.txt", None, false);
    wait_for_kind(&mut lapce, "b.txt", true);
    turn_off(&mut lapce);
    show_tab(&mut lapce, 0);
    wait_for_kind(&mut lapce, "a.txt", false);
    assert_eq!(line_in_view(&lapce), Some(43));
    assert_near(caret_height(&lapce), height);
}

fn assert_near(a: f64, b: f64) {
    assert!((a - b).abs() < 1.5, "{a} and {b}");
}

/// Has a file that is open as itself, in a tab that is not in sight, turn into its difference
/// without the old text, which `show_old` has come.
fn turn_without_the_old_text(lapce: &mut Lapce, name: &str) -> DocHistory {
    let path = path_of(lapce, name);
    let held = read_first_tab(lapce, move |tab| {
        let location = EditorLocation {
            path,
            position: None,
            scroll_offset: None,
            ignore_unconfirmed: false,
            same_editor_tab: false,
        };
        assert!(tab.main_split.go_to_location_in_review(&location));
        let old = tab.main_split.active_diff().unwrap().left.doc();
        assert!(!old.loaded());
        let DocContent::History(held) = old.content.get_untracked() else {
            panic!("no old text")
        };
        // An answer to another version than the one there is now is dropped.
        let another = DocHistory {
            path: held.path.clone(),
            version: "another".to_string(),
        };
        old.content.set(DocContent::History(another));
        held
    });
    lapce.settle();
    held
}

fn show_old(lapce: &mut Lapce, held: DocHistory) {
    read_first_tab(lapce, move |tab| {
        let old = tab.main_split.active_diff().unwrap().left.doc();
        old.show_version(held);
    });
    wait_till_compared(lapce);
}

fn wait_till_compared(lapce: &mut Lapce) {
    lapce.wait_until_app("the differences", |lapce| {
        read_first_tab(lapce, |tab| {
            let diff = tab.main_split.active_diff();
            diff.is_some_and(|diff| !diff.is_to_be_compared())
        })
    });
    lapce.settle();
}

pub fn what_is_read_before_the_old_text_is_there_stays() {
    let mut lapce = start(files(&["a.txt"], &["same.txt"]));
    for how in ["not at all", "page_down", "wheel"] {
        go_to(&mut lapce, "a.txt", Some(100), true);
        with_first_tab(&mut lapce, |tab| {
            let editor = active(tab);
            let y = 94.0 * line_height(&editor);
            editor.scroll_to().set(Some(Vec2::new(0.0, y)));
        });
        lapce.settle();
        wait_for(&mut lapce, is("a.txt", false, 100, 95));
        go_to(&mut lapce, "same.txt", None, true);
        turn_on(&mut lapce);
        wait_for_the_answer(&mut lapce);
        let held = turn_without_the_old_text(&mut lapce, "a.txt");
        wait_for(&mut lapce, is("a.txt", true, 100, 95));
        match how {
            "page_down" => {
                for _ in 0..2 {
                    lapce.press_key("PageDown", &[]);
                }
            }
            "wheel" => with_first_tab(&mut lapce, |tab| {
                let editor = active(tab);
                let y = 134.0 * line_height(&editor);
                editor.scroll_to().set(Some(Vec2::new(0.0, y)));
            }),
            _ => {}
        }
        lapce.settle();
        let before = read_first_tab(&lapce, shown_of).unwrap();
        assert_eq!(before.first != Some(95), how != "not at all");
        show_old(&mut lapce, held);
        let after = read_first_tab(&lapce, shown_of).unwrap();
        assert_eq!(after, before, "{how}");
        turn_off(&mut lapce);
    }
}

pub fn the_next_file_in_a_preview_opens_at_its_own_place() {
    let mut lapce = start(files(&["a.txt", "b.txt"], &["same.txt"]));
    go_to(&mut lapce, "a.txt", Some(100), false);
    go_to(&mut lapce, "same.txt", None, true);
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    turn_without_the_old_text(&mut lapce, "a.txt");
    go_to(&mut lapce, "b.txt", None, false);
    wait_for_kind(&mut lapce, "b.txt", true);
    wait_till_compared(&mut lapce);
    assert_eq!(kinds(&lapce), [true, false]);
    assert_eq!(line_in_view(&lapce), Some(20));
    let top =
        read_first_tab(&lapce, |tab| active(tab).viewport().get_untracked().y0);
    assert_eq!(top, 0.0);
}

pub fn the_files_open_in_review_are_as_they_were_after_a_restart() {
    let names = ["a.txt", "b.txt"];
    let mut lapce = start(files(&["a.txt", "b.txt", "c.txt"], &[]));
    for name in names {
        open(&mut lapce, name);
    }
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    for (at, name) in names.into_iter().enumerate() {
        show_tab(&mut lapce, at);
        wait_for(&mut lapce, is(name, true, 100, 95));
    }
    let mut lapce = restart(lapce);
    wait_for_the_answer(&mut lapce);
    for (at, name) in names.into_iter().enumerate() {
        show_tab(&mut lapce, at);
        wait_till_compared(&mut lapce);
        wait_for(&mut lapce, is(name, true, 100, 95));
    }
    go_to(&mut lapce, "c.txt", None, false);
    assert_eq!(kinds(&lapce), [true, true, true]);
    turn_off(&mut lapce);
    show_tab(&mut lapce, 0);
    wait_for(&mut lapce, is("a.txt", false, 100, 95));
}

pub fn a_preview_that_has_turned_opens_where_it_was_left() {
    let mut lapce = start(files(&["a.txt", "b.txt"], &[]));
    go_to(&mut lapce, "a.txt", Some(100), false);
    wait_for_kind(&mut lapce, "a.txt", false);
    turn_on(&mut lapce);
    wait_for_kind(&mut lapce, "a.txt", true);
    for _ in 0..2 {
        lapce.press_key("ArrowUp", &[]);
    }
    lapce.settle();
    assert_eq!(line_in_view(&lapce), Some(98));
    go_to(&mut lapce, "b.txt", None, false);
    wait_for_kind(&mut lapce, "b.txt", true);
    turn_off(&mut lapce);
    go_to(&mut lapce, "a.txt", None, false);
    wait_for_kind(&mut lapce, "a.txt", false);
    assert_eq!(line_in_view(&lapce), Some(98));
}

pub fn a_file_without_its_text_comes_to_the_front_and_turns_later() {
    let mut lapce = start(files(&["a.txt", "b.txt"], &["same.txt"]));
    open(&mut lapce, "a.txt");
    go_to(&mut lapce, "same.txt", None, true);
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    let set_loaded = |lapce: &Lapce, is_loaded: bool| {
        let path = path_of(lapce, "a.txt");
        read_first_tab(lapce, move |tab| {
            let docs = tab.main_split.docs.get_untracked();
            docs[&path].loaded.set(is_loaded);
        });
    };
    set_loaded(&lapce, false);
    open_changes(&mut lapce, "a.txt");
    let name = read_first_tab(&lapce, |tab| tab.main_split.active_path());
    assert_eq!(name, Some(path_of(&lapce, "a.txt")));
    assert_eq!(kinds(&lapce), [false, false]);
    set_loaded(&lapce, true);
    wait_for(&mut lapce, is("a.txt", true, 100, 95));
}

pub fn the_first_lines_in_view_are_the_same_each_time_review_is_on() {
    let mut lapce = start(files(&["a.txt"], &["same.txt"]));
    open(&mut lapce, "a.txt");
    for is_in_sight in [true, true, false, false] {
        turn_on(&mut lapce);
        wait_for_the_answer(&mut lapce);
        wait_for(&mut lapce, is("a.txt", true, 100, 95));
        if !is_in_sight {
            go_to(&mut lapce, "same.txt", None, true);
        }
        turn_off(&mut lapce);
        if !is_in_sight {
            show_tab(&mut lapce, 0);
        }
        wait_for(&mut lapce, is("a.txt", false, 100, 95));
    }
}

pub fn a_turn_shows_no_more_of_the_hidden_lines() {
    let mut lapce = start(files(&["a.txt"], &[]));
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    go_to(&mut lapce, "a.txt", None, true);
    wait_for_kind(&mut lapce, "a.txt", true);
    let hidden = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let (rows, _) = active(tab).diff_rows().unwrap();
            let bars = rows.get_untracked();
            bars.bars().map(|(_, _, lines)| lines).collect::<Vec<_>>()
        })
    };
    let mut before = hidden(&lapce);
    for line in [19, 23, 152] {
        go_to(&mut lapce, "a.txt", Some(line), true);
        for turn in 0..3 {
            turn_off(&mut lapce);
            wait_for_kind(&mut lapce, "a.txt", false);
            turn_on(&mut lapce);
            wait_for_kind(&mut lapce, "a.txt", true);
            lapce.settle();
            let now = hidden(&lapce);
            // The file by itself has begun among the lines between the changes.
            if (line, turn) == (152, 0) {
                assert_eq!(now.len(), 4);
                before = now.clone();
            }
            assert_eq!(now, before, "the caret is in line {line}");
        }
    }
}

/// With each row between two bars at the top of the view.
pub fn a_turn_leaves_the_bars_whatever_is_at_the_top() {
    let text = |changed: &str| -> String {
        let line = |n: usize| match n % 40 {
            20 => format!("{changed} {n}\n"),
            _ => format!("line {n}\n"),
        };
        (1..=2000).map(line).collect()
    };
    let fixture = Fixture::new()
        .file("a.txt", &text("old"))
        .git("main", &[("a.txt", &text("new"))]);
    let mut lapce = start(fixture);
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    go_to(&mut lapce, "a.txt", Some(220), true);
    wait_for_kind(&mut lapce, "a.txt", true);
    lapce.settle();
    let bars = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let (rows, _) = active(tab).diff_rows().unwrap();
            rows.with_untracked(|rows| rows.bars().collect::<Vec<_>>())
        })
    };
    let is_below = |(_, [_, right], _): &(usize, [usize; 2], usize)| *right >= 220;
    let has_bars = |lapce: &Lapce| bars(lapce).iter().any(is_below);
    lapce.wait_until_app("a bar below line 220", has_bars);
    let before = bars(&lapce);
    let at = before.iter().position(is_below).unwrap();
    let rows = before[at - 1].0 + 1..before[at].0;
    assert!(rows.len() >= 7, "{rows:?}");
    for row in rows {
        with_first_tab(&mut lapce, move |tab| {
            let editor = active(tab);
            let y = row as f64 * line_height(&editor);
            editor.scroll_to().set(Some(Vec2::new(0.0, y)));
        });
        lapce.settle();
        turn_off(&mut lapce);
        wait_for_kind(&mut lapce, "a.txt", false);
        turn_on(&mut lapce);
        wait_for_kind(&mut lapce, "a.txt", true);
        lapce.wait_until_app("a bar below line 220", has_bars);
        assert_eq!(bars(&lapce), before, "row {row} at the top");
    }
}

/// The view goes by its first line once it is there, as after a scroll.
pub fn what_is_expanded_after_a_turn_is_in_view() {
    let old: String = (1..=2000).map(|n| format!("{n}\n")).collect();
    let new = old
        .replace("\n20\n", "\ntwenty\n")
        .replace("\n1500\n", "\nfifteen\n");
    let fixture = Fixture::new()
        .file("a.txt", &old)
        .git("main", &[("a.txt", &new)]);
    let mut lapce = start(fixture);
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    go_to(&mut lapce, "a.txt", None, true);
    wait_for_kind(&mut lapce, "a.txt", true);
    lapce.press_key("J", &["shift"]);
    lapce.settle();
    turn_off(&mut lapce);
    wait_for_kind(&mut lapce, "a.txt", false);
    turn_on(&mut lapce);
    wait_for_kind(&mut lapce, "a.txt", true);
    // The first row in view stands for the lines from 24 on.
    let first = read_first_tab(&lapce, shown_of).unwrap().first;
    assert_eq!(first, None);
    lapce.click_node("Label value=\"Expand All\"");
    lapce.settle();
    let first = read_first_tab(&lapce, shown_of).unwrap().first;
    assert_eq!(first, Some(24));
}

/// The split that is active, from the left, and the files of each, with a star for a difference.
fn splits(lapce: &Lapce) -> (usize, Vec<Vec<String>>) {
    read_first_tab(lapce, |tab| {
        let main_split = &tab.main_split;
        let tabs = main_split.editor_tabs_in_layout_order();
        let active = main_split.active_editor_tab.get_untracked().unwrap();
        let active = tabs.iter().position(|(id, _)| *id == active).unwrap();
        let name = |child: &EditorTabChild| {
            let diffs = main_split.diff_editors.get_untracked();
            let (doc, star) = match child {
                EditorTabChild::DiffEditor(id) => (diffs[id].right.doc(), "*"),
                EditorTabChild::Editor(id) => {
                    let editor = main_split.editors.editor_untracked(*id);
                    (editor.unwrap().doc(), "")
                }
                _ => panic!("another tab"),
            };
            let path = doc.file_path().unwrap();
            format!("{}{star}", path.file_name().unwrap().to_str().unwrap())
        };
        let files = tabs.iter().map(|(_, tab)| {
            tab.with_untracked(|tab| {
                tab.children.iter().map(|(_, _, c)| name(c)).collect()
            })
        });
        (active, files.collect())
    })
}

fn show_split(lapce: &mut Lapce, at: usize) {
    with_first_tab(lapce, move |tab| {
        let tabs = tab.main_split.editor_tabs_in_layout_order();
        tab.main_split.active_editor_tab.set(Some(tabs[at].0));
    });
    lapce.settle();
}

pub fn a_file_opens_in_review_in_the_split_it_would_open_in_without() {
    let editors = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let main_split = &tab.main_split;
            (
                main_split.editors.with_editors_untracked(|all| all.len()),
                main_split.diff_editors.with_untracked(|all| all.len()),
            )
        })
    };
    let mut lapce = start(files(&["a.txt", "b.txt", "c.txt"], &[]));
    open(&mut lapce, "a.txt");
    lapce.run_command("Split Vertical");
    show_split(&mut lapce, 1);
    go_to(&mut lapce, "b.txt", None, true);
    wait_for_kind(&mut lapce, "b.txt", false);
    let has = |active: usize, files: [&[&str]; 2]| {
        let owned = |files: &&[&str]| files.iter().map(|f| f.to_string()).collect();
        (
            active,
            files.iter().map(owned).collect::<Vec<Vec<String>>>(),
        )
    };
    assert_eq!(splits(&lapce), has(1, [&["a.txt"], &["a.txt", "b.txt"]]));
    let before = editors(&lapce);
    assert_eq!(before.1, 0);

    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    wait_for_kind(&mut lapce, "b.txt", true);
    assert_eq!(splits(&lapce), has(1, [&["a.txt*"], &["a.txt", "b.txt*"]]));
    // Of two that have it, the active one.
    go_to(&mut lapce, "a.txt", None, false);
    wait_for_kind(&mut lapce, "a.txt", true);
    let all = [&["a.txt*"][..], &["a.txt*", "b.txt*"]];
    assert_eq!(splits(&lapce), has(1, all));

    show_split(&mut lapce, 0);
    // One that another split has opens there, and there it is active,
    go_to(&mut lapce, "b.txt", None, false);
    wait_for_kind(&mut lapce, "b.txt", true);
    assert_eq!(splits(&lapce), has(1, all));

    turn_off(&mut lapce);
    let all = [&["a.txt"][..], &["a.txt", "b.txt"]];
    assert_eq!(splits(&lapce), has(1, all));
    assert_eq!(editors(&lapce), before, "none is left over");

    // but not for who asks for it in this one.
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    show_split(&mut lapce, 0);
    go_to(&mut lapce, "b.txt", None, true);
    wait_for_kind(&mut lapce, "b.txt", true);
    let (active, files) = splits(&lapce);
    assert_eq!(
        (active, files[0].join(" ")),
        (0, "a.txt* b.txt*".to_string())
    );
}

/// The work stands on another branch, which goes on, is made anew, is merged and is deleted.
pub fn a_text_and_its_marks_stay_while_the_branch_below_changes() {
    let with = |lines: &[usize]| {
        let line = |n: usize| match lines.contains(&n) {
            true => format!("a.txt new {n}\n"),
            false => format!("a.txt {n}\n"),
        };
        (1..=200).map(line).collect::<String>()
    };
    let fixture = Fixture::new().file("a.txt", &with(&[])).git("main", &[]);
    let folder = fixture.workspace().to_path_buf();
    for (branch, lines) in [("low", &[20][..]), ("high", &[20, 150])] {
        git_in(&folder, &["checkout", "-q", "-b", branch]);
        std::fs::write(folder.join("a.txt"), with(lines)).unwrap();
        git_in(&folder, &["commit", "-q", "-a", "-m", branch]);
    }
    let git = |args: &[&str]| git_in(&folder, args).trim().to_string();
    // As it is done in another worktree.
    let set = |branch: &str, tree: &str, parents: &[&str]| {
        let mut args = vec!["commit-tree", tree, "-m", "more"];
        parents.iter().for_each(|of| args.extend(["-p", of]));
        let commit = git(&args);
        git(&["branch", "-q", "-f", branch, &commit]);
    };
    let mut lapce = start(fixture);
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    go_to(&mut lapce, "a.txt", Some(150), true);
    wait_for_kind(&mut lapce, "a.txt", true);
    let first = seat(&lapce);
    lapce.wait_until_app("its marks", |lapce| {
        read_first_tab(lapce, |tab| {
            let marks = Effect::untrack(|| active_diff(tab).marks());
            marks.is_some_and(|marks| Effect::untrack(|| marks.is_known()))
        })
    });
    read_first_tab(&lapce, |tab| tab.main_split.turn_file(Whole::Mark));
    let mut step = |what: &'static str, base: &'static str, changes: usize| {
        // The review that has it is of after the step.
        std::fs::write(folder.join(what), "").unwrap();
        lapce.wait_until_app(what, move |lapce| {
            read_first_tab(lapce, move |tab| {
                let Some(Ok(review)) = Effect::untrack(|| tab.review.review())
                else {
                    return false;
                };
                let has_it =
                    review.files.iter().any(|f| f.diff.path().ends_with(what));
                let (rows, _) = active(tab).diff_rows().unwrap();
                let count = rows.with_untracked(|rows| rows.changes().count());
                has_it && review.base == base && count == changes
            })
        });
        // The change of line 20 is the first of two, and nobody has marked it.
        let wanted = &[Reviewed::None, Reviewed::All][2 - changes..];
        lapce.wait_until_app(&format!("the marks: {what}"), move |lapce| {
            read_first_tab(lapce, move |tab| {
                let marks = Effect::untrack(|| active_diff(tab).marks());
                let reviewed = Effect::untrack(|| marks.unwrap().reviewed());
                reviewed.to_vec() == wanted
            })
        });
        lapce.settle();
        let now = seat(&lapce);
        assert_eq!((now.side, now.line), (first.side, first.line), "{what}");
        if changes == 1 {
            assert!((now.y - first.y).abs() < 1.5, "{what}: {now:?} {first:?}");
        }
    };
    step("begun", "low", 1);
    set("low", "low^{tree}", &["low"]);
    step("goes on", "low", 1);
    git(&["branch", "-q", "-f", "low", "high~1"]);
    set("low", "low^{tree}", &["main"]);
    step("made anew", "low", 1);
    git(&["branch", "-q", "-f", "low", "high~1"]);
    set("main", "low^{tree}", &["main", "low"]);
    step("merged", "main", 1);
    git(&["branch", "-q", "-D", "low"]);
    step("deleted", "main", 1);
    // It was not merged after all.
    git(&["branch", "-q", "-f", "main", "main~1"]);
    step("taken back", "main", 2);
}
