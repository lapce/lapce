//! The changed files under their folders in the Review panel.

use std::path::Path;

use floem::reactive::{Effect, SignalGet};
use lapce_app::{
    command::LapceWorkbenchCommand,
    editor::{diff_rows::Side, unified::DiffView},
    review::file_tree::{FileRow, RowKey},
    window_tab::Focus,
};

use crate::{
    comment_box::{press, put},
    driver::{Fixture, Lapce, find_node, has_node, nodes},
    review_files::{files, go_to, path_of, text},
    review_on::{has_words, send, start},
    review_panel::{open_panel, set_panel_width},
    tests::{git_in, read_first_tab, restart},
};

const FILES: [&str; 5] = ["a/x.txt", "a/y.txt", "b/c/z.txt", "b/c/zz.txt", "m.txt"];

/// The rows, two spaces for each level, "-" before an open folder and "+" before a closed one, "*"
/// behind the file in front and "<" behind the row that the keys are at.
fn shown(lapce: &Lapce) -> Vec<String> {
    read_first_tab(lapce, |tab| {
        Effect::untrack(|| {
            let rows = tab.review.rows();
            let (keys, front) = (rows.with_keys(), tab.review.active_file().get());
            let row = |row: FileRow| {
                let (key, name) = match row {
                    FileRow::Folder(folder) => {
                        (RowKey::Folder(folder.path.clone()), folder.name.clone())
                    }
                    FileRow::File(file) => {
                        let path = file.diff.path().clone();
                        let name = path.file_name().unwrap().to_str().unwrap();
                        (RowKey::File(path.clone()), name.to_string())
                    }
                };
                let place = rows.place(&key).unwrap();
                let fold = place.is_open.map_or("", |is| if is { "-" } else { "+" });
                let is_front = matches!(&key, RowKey::File(path) if front.as_ref() == Some(path));
                format!(
                    "{}{fold}{name}{}{}",
                    "  ".repeat(place.level),
                    if is_front { "*" } else { "" },
                    if keys == Some(key) { "<" } else { "" },
                )
            };
            rows.range(0..usize::MAX).into_iter().map(row).collect()
        })
    })
}

/// The names of the rows that are drawn.
fn drawn(outline: &str) -> Vec<String> {
    let name = |node: &str| {
        let rest = node.strip_prefix("TreeItem \"")?;
        Some(rest.split('"').next()?.to_string())
    };
    nodes(outline).filter_map(name).collect()
}

#[track_caller]
fn wait_for(lapce: &mut Lapce, expected: &[&str]) {
    let at = std::panic::Location::caller().line();
    let what = format!("line {at}: {expected:?}");
    let begun = std::time::Instant::now();
    loop {
        lapce.settle();
        let now = shown(lapce);
        if now == expected {
            break;
        }
        assert!(begun.elapsed().as_secs() < 20, "{what}, not {now:?}");
    }
    let bare = |row: &&str| {
        row.trim_start_matches([' ', '+', '-'])
            .trim_end_matches(['<', '*'])
            .to_string()
    };
    let names: Vec<_> = expected.iter().map(bare).collect();
    lapce.wait_for(&what, |o| drawn(o) == names);
}

fn listed(fixture: Fixture) -> Lapce {
    let mut lapce = start(fixture.with_review_tree());
    open_panel(&mut lapce);
    let tree = "Tree \"Changed files\" focused";
    lapce.wait_for("the tree has the keys", |o| has_node(o, tree));
    lapce
}

fn in_a_tree() -> Lapce {
    let mut lapce = listed(files(&FILES, &[]));
    wait_for(
        &mut lapce,
        &[
            "-a<", "  x.txt", "  y.txt", "-b/c", "  z.txt", "  zz.txt", "m.txt",
        ],
    );
    lapce
}

/// What is said of a row.
fn said(outline: &str, name: &str) -> String {
    let row = find_node(outline, &format!("TreeItem \"{name}\"")).unwrap();
    let said = row.split_once(" description=\"");
    said.map_or("", |(_, rest)| rest.split('"').next().unwrap())
        .to_string()
}

fn focus(lapce: &Lapce) -> Focus {
    read_first_tab(lapce, |tab| tab.common.focus.get_untracked())
}

pub fn the_keys_go_through_the_folders_and_the_files() {
    let mut lapce = in_a_tree();
    press(&mut lapce, "ArrowUp");
    press(&mut lapce, "ArrowDown");
    let open = |rows: [&str; 7]| rows.map(str::to_string);
    let is = |lapce: &mut Lapce, rows: &[String]| {
        wait_for(lapce, &rows.iter().map(String::as_str).collect::<Vec<_>>());
    };
    let x = open([
        "-a",
        "  x.txt*<",
        "  y.txt",
        "-b/c",
        "  z.txt",
        "  zz.txt",
        "m.txt",
    ]);
    is(&mut lapce, &x);
    press(&mut lapce, "ArrowDown");
    press(&mut lapce, "ArrowDown");
    // A folder opens nothing.
    let bc = open([
        "-a", "  x.txt", "  y.txt*", "-b/c<", "  z.txt", "  zz.txt", "m.txt",
    ]);
    is(&mut lapce, &bc);
    press(&mut lapce, "ArrowLeft");
    let folded = ["-a", "  x.txt", "  y.txt*", "+b/c<", "m.txt"];
    wait_for(&mut lapce, &folded);
    // There is no folder around it.
    press(&mut lapce, "ArrowLeft");
    wait_for(&mut lapce, &folded);
    press(&mut lapce, "ArrowRight");
    is(&mut lapce, &bc);
    press(&mut lapce, "l");
    let z = open([
        "-a",
        "  x.txt",
        "  y.txt",
        "-b/c",
        "  z.txt*<",
        "  zz.txt",
        "m.txt",
    ]);
    is(&mut lapce, &z);
    press(&mut lapce, "ArrowRight");
    is(&mut lapce, &z);
    press(&mut lapce, "h");
    press(&mut lapce, "Enter");
    // The file in front has no row, and none is filled.
    wait_for(&mut lapce, &["-a", "  x.txt", "  y.txt", "+b/c<", "m.txt"]);
    press(&mut lapce, "Enter");
    press(&mut lapce, "End");
    let m = open([
        "-a", "  x.txt", "  y.txt", "-b/c", "  z.txt", "  zz.txt", "m.txt*<",
    ]);
    is(&mut lapce, &m);
    press(&mut lapce, "ArrowDown");
    is(&mut lapce, &m);
    press(&mut lapce, "Home");
    let a = open([
        "-a<", "  x.txt", "  y.txt", "-b/c", "  z.txt", "  zz.txt", "m.txt*",
    ]);
    is(&mut lapce, &a);
    press(&mut lapce, "ArrowUp");
    is(&mut lapce, &a);
    lapce.press_key("G", &["shift"]);
    lapce.settle();
    is(&mut lapce, &m);
    press(&mut lapce, "Enter");
    lapce.settle();
    assert_eq!(focus(&lapce), Focus::Workbench);
}

pub fn a_click_closes_a_folder_and_brings_the_keys_there() {
    let mut lapce = in_a_tree();
    lapce.click_node("TreeItem \"y.txt\"");
    let rows = [
        "-a",
        "  x.txt",
        "  y.txt*<",
        "-b/c",
        "  z.txt",
        "  zz.txt",
        "m.txt",
    ];
    wait_for(&mut lapce, &rows);
    lapce.click_node("TreeItem \"a\"");
    wait_for(&mut lapce, &["+a<", "-b/c", "  z.txt", "  zz.txt", "m.txt"]);
    let o = lapce.snapshot();
    let row = find_node(&o, "TreeItem \"a\"").unwrap();
    assert!(!row.contains(" selected"), "{row}");
    assert_eq!(said(&o, "a"), "2 files, 4 added, 4 removed");
    lapce.click_node("TreeItem \"a\"");
    let rows = [
        "-a<", "  x.txt", "  y.txt*", "-b/c", "  z.txt", "  zz.txt", "m.txt",
    ];
    wait_for(&mut lapce, &rows);
}

/// All files of a folder by one act, and only once the keys were brought there.
pub fn space_marks_a_folder() {
    let mut lapce = in_a_tree();
    let of = |lapce: &mut Lapce, a: &str, bc: &str, all: &str| {
        let what = format!("{a}, {bc}, {all}");
        let two = "2 files, 4 added, 4 removed";
        let [a, bc] = [a, bc].map(|is| format!("{two}{is}"));
        lapce.wait_for(&what, |o| {
            said(o, "a") == a
                && said(o, "b/c") == bc
                && has_node(o, &format!("CheckBox \"All files, {all}\""))
        });
    };
    press(&mut lapce, " ");
    crate::tests::pass_time(&mut lapce, 100);
    of(&mut lapce, "", "", "not reviewed");
    press(&mut lapce, "ArrowDown");
    press(&mut lapce, " ");
    of(&mut lapce, ", reviewed in part", "", "reviewed in part");
    press(&mut lapce, "ArrowLeft");
    press(&mut lapce, " ");
    of(&mut lapce, ", reviewed", "", "reviewed in part");
    press(&mut lapce, " ");
    of(&mut lapce, "", "", "not reviewed");
    // One act each: at last the file has its mark back that was there first.
    press(&mut lapce, "u");
    of(&mut lapce, ", reviewed", "", "reviewed in part");
    press(&mut lapce, "u");
    of(&mut lapce, ", reviewed in part", "", "reviewed in part");
    lapce.click_node("TreeItem \"b/c\"");
    press(&mut lapce, " ");
    of(
        &mut lapce,
        ", reviewed in part",
        ", reviewed",
        "reviewed in part",
    );
    press(&mut lapce, "Home");
    press(&mut lapce, " ");
    press(&mut lapce, "End");
    press(&mut lapce, " ");
    of(&mut lapce, ", reviewed", ", reviewed", "reviewed");
}

/// A path that was a file and is a folder now is both.
pub fn space_on_a_folder_leaves_the_file_that_had_its_name() {
    let fixture = files(&["m.txt"], &["a"]);
    let folder = fixture.workspace().to_path_buf();
    std::fs::remove_file(folder.join("a")).unwrap();
    std::fs::create_dir(folder.join("a")).unwrap();
    std::fs::write(folder.join("a/b.txt"), "new\n").unwrap();
    let mut lapce = listed(fixture);
    wait_for(&mut lapce, &["-a<", "  b.txt", "a", "m.txt"]);
    press(&mut lapce, "ArrowDown");
    press(&mut lapce, "ArrowUp");
    press(&mut lapce, " ");
    lapce.wait_for("one of three", |o| has_words(o, "1 of 3 reviewed"));
    assert_eq!(
        said(&lapce.snapshot(), "b.txt"),
        "added, 1 added, 0 removed, reviewed"
    );
}

/// By U, and as the first file that is not reviewed.
pub fn a_file_that_the_keys_are_brought_to_has_its_folder_open() {
    let mut lapce = in_a_tree();
    press(&mut lapce, "ArrowDown");
    press(&mut lapce, " ");
    lapce.wait_for("it is marked", |o| said(o, "x.txt").ends_with(", reviewed"));
    let close = |lapce: &mut Lapce| {
        lapce.click_node("TreeItem \"a\"");
        lapce.settle();
        lapce.click_node("TreeItem \"m.txt\"");
        let closed = ["+a", "-b/c", "  z.txt", "  zz.txt", "m.txt*<"];
        wait_for(lapce, &closed);
    };
    let rest = ["-b/c", "  z.txt", "  zz.txt", "m.txt"];
    let at = |a: [&'static str; 3]| [&a[..], &rest].concat();
    close(&mut lapce);
    read_first_tab(&lapce, |tab| tab.review.show_first_open());
    wait_for(&mut lapce, &at(["-a", "  x.txt", "  y.txt*<"]));
    close(&mut lapce);
    press(&mut lapce, "u");
    wait_for(&mut lapce, &at(["-a", "  x.txt*<", "  y.txt"]));
}

pub fn what_leads_into_a_closed_folder_opens_it() {
    use LapceWorkbenchCommand::*;
    let mut lapce = in_a_tree();
    send(&mut lapce, ToggleReview);
    lapce.settle();
    lapce.click_node("TreeItem \"z.txt\"");
    lapce.settle();
    put(&mut lapce, DiffView::SideBySide, Side::Right, 20);
    press(&mut lapce, "c");
    lapce.type_text("a comment");
    press(&mut lapce, "Escape");
    lapce.wait_for("it is told by its file", |o| {
        has_node(o, "Button \"1 comment")
    });
    let close = |lapce: &mut Lapce, folder: &str| {
        lapce.click_node(&format!("TreeItem \"{folder}\""));
        lapce.settle();
    };
    close(&mut lapce, "b/c");
    close(&mut lapce, "a");
    let closed = ["+a<", "+b/c", "m.txt"];
    wait_for(&mut lapce, &closed);
    assert_eq!(
        said(&lapce.snapshot(), "b/c"),
        "2 files, 4 added, 4 removed, 1 comment"
    );
    // Of the two folders only the one that it is in.
    lapce.click_node("Button \"1 comment, go to the next\"");
    // The file was in front already, and the keys had gone on from it.
    let rows = ["+a<", "-b/c", "  z.txt*", "  zz.txt", "m.txt"];
    wait_for(&mut lapce, &rows);
    let at_z = ["+a", "-b/c", "  z.txt*<", "  zz.txt", "m.txt"];
    close(&mut lapce, "b/c");
    lapce.click_node("TreeItem \"m.txt\"");
    wait_for(&mut lapce, &["+a", "+b/c", "m.txt*<"]);
    send(&mut lapce, ReviewPreviousFile);
    wait_for(
        &mut lapce,
        &["+a", "-b/c", "  z.txt", "  zz.txt*<", "m.txt"],
    );
    close(&mut lapce, "b/c");
    lapce.press_key("C", &["shift"]);
    wait_for(&mut lapce, &at_z);
    send(&mut lapce, ReviewPreviousFile);
    let at_y = [
        "-a",
        "  x.txt",
        "  y.txt*<",
        "-b/c",
        "  z.txt",
        "  zz.txt",
        "m.txt",
    ];
    wait_for(&mut lapce, &at_y);
    close(&mut lapce, "b/c");
    lapce.click_node("TreeItem \"y.txt\"");
    lapce.settle();
    send(&mut lapce, ReviewNextFile);
    let at_z = [
        "-a",
        "  x.txt",
        "  y.txt",
        "-b/c",
        "  z.txt*<",
        "  zz.txt",
        "m.txt",
    ];
    wait_for(&mut lapce, &at_z);
    // What marks goes on to the next file.
    lapce.click_node("TreeItem \"y.txt\"");
    lapce.settle();
    close(&mut lapce, "b/c");
    lapce.click_node("TreeItem \"y.txt\"");
    lapce.settle();
    press(&mut lapce, " ");
    lapce.wait_for("it is marked", |o| said(o, "y.txt").ends_with(", reviewed"));
    press(&mut lapce, "r");
    wait_for(&mut lapce, &at_z);
}

pub fn the_number_at_a_folder_goes_through_the_comments_in_it() {
    let mut lapce = in_a_tree();
    send(&mut lapce, LapceWorkbenchCommand::ToggleReview);
    lapce.settle();
    for (n, name) in ["x.txt", "z.txt", "zz.txt"].iter().enumerate() {
        lapce.click_node(&format!("TreeItem \"{name}\""));
        lapce.settle();
        put(&mut lapce, DiffView::SideBySide, Side::Right, 20);
        press(&mut lapce, "c");
        lapce.type_text(name);
        press(&mut lapce, "Escape");
        let all = format!("Button \"{} comment", n + 1);
        lapce.wait_for("it is listed", |o| has_node(o, &all));
    }
    lapce.click_node("TreeItem \"b/c\"");
    lapce.click_node("TreeItem \"m.txt\"");
    wait_for(&mut lapce, &["-a", "  x.txt", "  y.txt", "+b/c", "m.txt*<"]);
    for (z, zz) in [("  z.txt*<", "  zz.txt"), ("  z.txt", "  zz.txt*<")] {
        lapce.click_node("Button \"2 comments, go to the next\"");
        let rows = ["-a", "  x.txt", "  y.txt", "-b/c", z, zz, "m.txt"];
        wait_for(&mut lapce, &rows);
        lapce.click_node("TreeItem \"b/c\"");
        lapce.settle();
    }
}

/// Another file in front brings the keys along, to the closed folder that it is in, and opens
/// nothing.
pub fn a_tab_that_comes_to_the_front_brings_the_keys_and_opens_no_folder() {
    let mut lapce = listed(files(&FILES, &["same.txt"]));
    lapce.wait_until_app("the rows", |lapce| shown(lapce).len() == 7);
    send(&mut lapce, LapceWorkbenchCommand::ToggleReview);
    lapce.settle();
    lapce.click_node("TreeItem \"m.txt\"");
    lapce.click_node("TreeItem \"b/c\"");
    lapce.settle();
    press(&mut lapce, "Home");
    let before = ["-a<", "  x.txt", "  y.txt", "+b/c", "m.txt*"];
    wait_for(&mut lapce, &before);
    // Back from one that is not in the list.
    go_to(&mut lapce, "same.txt", None, true);
    wait_for(&mut lapce, &["-a<", "  x.txt", "  y.txt", "+b/c", "m.txt"]);
    go_to(&mut lapce, "m.txt", None, true);
    let back = ["-a", "  x.txt", "  y.txt", "+b/c", "m.txt*<"];
    wait_for(&mut lapce, &back);
    go_to(&mut lapce, "b/c/z.txt", None, true);
    wait_for(&mut lapce, &["-a", "  x.txt", "  y.txt", "+b/c<", "m.txt"]);
    // Space needs that a person has brought them to a folder.
    read_first_tab(&lapce, |tab| tab.review.mark_row());
    crate::tests::pass_time(&mut lapce, 100);
    assert!(has_node(
        &lapce.snapshot(),
        "CheckBox \"All files, not reviewed\""
    ));
}

/// An agent writes files and takes them away.
pub fn the_keys_stay_at_their_row_as_files_come_and_go() {
    let mut lapce = in_a_tree();
    press(&mut lapce, "ArrowDown");
    press(&mut lapce, "ArrowDown");
    let write = |lapce: &Lapce, name: &str| {
        let path = path_of(lapce, name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "new\n").unwrap();
    };
    write(&lapce, "a/b/new.txt");
    write(&lapce, "0/new.txt");
    let rows = [
        "-0",
        "  new.txt",
        "-a",
        "  -b",
        "    new.txt",
        "  x.txt",
        "  y.txt*<",
        "-b/c",
        "  z.txt",
        "  zz.txt",
        "m.txt",
    ];
    wait_for(&mut lapce, &rows);
    // On "a/b", whose folder goes.
    for _ in 0..3 {
        press(&mut lapce, "ArrowUp");
    }
    press(&mut lapce, "ArrowLeft");
    let rows = [
        "-0",
        "  new.txt",
        "-a",
        "  +b<",
        "  x.txt",
        "  y.txt",
        "-b/c",
        "  z.txt",
        "  zz.txt",
        "m.txt",
    ];
    wait_for(&mut lapce, &rows);
    std::fs::remove_dir_all(path_of(&lapce, "a/b")).unwrap();
    let rows = [
        "-0",
        "  new.txt",
        "-a",
        "  x.txt<",
        "  y.txt",
        "-b/c",
        "  z.txt",
        "  zz.txt",
        "m.txt",
    ];
    wait_for(&mut lapce, &rows);
    // It is closed again when it comes back, and as it shares a row.
    write(&lapce, "a/b/new.txt");
    let rows = [
        "-0",
        "  new.txt",
        "-a",
        "  +b",
        "  x.txt<",
        "  y.txt",
        "-b/c",
        "  z.txt",
        "  zz.txt",
        "m.txt",
    ];
    wait_for(&mut lapce, &rows);
    for name in ["x.txt", "y.txt"] {
        let name = format!("a/{name}");
        std::fs::write(path_of(&lapce, &name), text(&name, false)).unwrap();
    }
    lapce.settle();
    let front = [
        "-0",
        "  new.txt",
        "+a/b",
        "-b/c<",
        "  z.txt",
        "  zz.txt",
        "m.txt",
    ];
    wait_for(&mut lapce, &front);
}

/// Those of the folder, and those before it in the list.
pub fn a_folder_counts_the_files_that_come() {
    let mut lapce = in_a_tree();
    send(&mut lapce, LapceWorkbenchCommand::ToggleReview);
    lapce.settle();
    let says = |lapce: &mut Lapce, folder: &'static str, text: &'static str| {
        lapce.wait_for(text, move |o| said(o, folder) == text);
    };
    lapce.click_node("TreeItem \"z.txt\"");
    lapce.settle();
    put(&mut lapce, DiffView::SideBySide, Side::Right, 20);
    press(&mut lapce, "c");
    lapce.type_text("a comment");
    press(&mut lapce, "Escape");
    lapce.click_node("TreeItem \"b/c\"");
    press(&mut lapce, " ");
    let all = "2 files, 4 added, 4 removed, reviewed, 1 comment";
    says(&mut lapce, "b/c", all);
    let write = |lapce: &Lapce, name: &str, lines: usize| {
        std::fs::write(path_of(lapce, name), "new\n".repeat(lines)).unwrap();
    };
    for n in 1..5 {
        write(&lapce, &format!("a/a{n}.txt"), 10);
    }
    says(&mut lapce, "a", "6 files, 44 added, 4 removed");
    says(&mut lapce, "b/c", all);
    lapce.click_node("TreeItem \"m.txt\"");
    lapce.click_node("Button \"1 comment, go to the next\"");
    lapce.wait_until_app("the file with the comment", |lapce| {
        shown(lapce).contains(&"  z.txt*<".to_string())
    });
    write(&lapce, "b/c/new.txt", 100);
    let part = "3 files, 104 added, 4 removed, reviewed in part, 1 comment";
    says(&mut lapce, "b/c", part);
    std::fs::remove_file(path_of(&lapce, "b/c/new.txt")).unwrap();
    says(&mut lapce, "b/c", all);
}

/// The word of a file that it is in front comes later than the keys have gone on.
pub fn keys_that_are_held_are_not_brought_back() {
    let names: Vec<_> = (0..12)
        .map(|n| format!("d{:02}/f{n:02}.txt", n / 2))
        .collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    let mut lapce = listed(files(&names, &[]));
    lapce.wait_until_app("the rows", |lapce| shown(lapce).len() == 18);
    for n in 1..18 {
        lapce.press_key("ArrowDown", &[]);
        if n % 5 == 0 {
            std::fs::write(path_of(&lapce, &format!("new{n}")), "new\n").unwrap();
        }
        let at = shown(&lapce).iter().position(|row| row.ends_with('<'));
        assert_eq!(at, Some(n));
    }
    lapce.settle();
    lapce.wait_until_app("the new files", |lapce| shown(lapce).len() == 21);
    let rows = shown(&lapce);
    assert_eq!(rows[17], "  f11.txt*<", "{rows:?}");
}

/// Only a key, a click or another file in front scrolls it.
pub fn the_list_stays_scrolled_as_files_come() {
    let names: Vec<_> = (0..60).map(|n| format!("d/f{n:02}.txt")).collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    let mut lapce = listed(files(&names, &["e/kept"]));
    lapce.wait_until_app("the rows", |lapce| shown(lapce).len() == 61);
    press(&mut lapce, "ArrowDown");
    let (x, y, _, _) = lapce.node_bounds("TreeItem \"f00.txt\"");
    crate::tests::turn_wheel(&lapce, x + 20.0, y + 5.0, 0.0, -30.0);
    lapce.settle();
    let first = |lapce: &mut Lapce| drawn(&lapce.snapshot())[0].clone();
    let before = first(&mut lapce);
    assert_ne!(before, "d");
    std::fs::write(path_of(&lapce, "z.txt"), "new\n").unwrap();
    lapce.wait_until_app("the new file", |lapce| shown(lapce).len() == 62);
    lapce.settle();
    assert_eq!(first(&mut lapce), before);
    press(&mut lapce, "ArrowUp");
    assert_eq!(first(&mut lapce), "d");
}

pub fn the_view_and_the_closed_folders_are_there_after_a_restart() {
    let mut lapce = in_a_tree();
    lapce.click_node("TreeItem \"b/c\"");
    let rows = ["-a", "  x.txt", "  y.txt", "+b/c<", "m.txt"];
    wait_for(&mut lapce, &rows);
    let mut lapce = restart(lapce);
    let rows = ["-a<", "  x.txt", "  y.txt", "+b/c", "m.txt"];
    wait_for(&mut lapce, &rows);
    // A branch that is made from this one has them too, and goes on by itself.
    let folder = lapce.fixture.workspace().to_path_buf();
    git_in(&folder, &["checkout", "-q", "-b", "next"]);
    lapce.wait_until_app("the other branch", |lapce| {
        read_first_tab(lapce, |tab| {
            let work = Effect::untrack(|| tab.review.work());
            format!("{work:?}").contains("refs/heads/next")
        })
    });
    wait_for(&mut lapce, &rows);
    lapce.click_node("TreeItem \"b/c\"");
    lapce.settle();
    lapce.click_node("TreeItem \"a\"");
    wait_for(&mut lapce, &["+a<", "-b/c", "  z.txt", "  zz.txt", "m.txt"]);
    git_in(&folder, &["checkout", "-q", "main"]);
    wait_for(&mut lapce, &["-a<", "  x.txt", "  y.txt", "+b/c", "m.txt"]);
    lapce.click_node("TreeItem \"a\"");
    wait_for(&mut lapce, &["+a<", "+b/c", "m.txt"]);
    let button = "Button \"Show as Tree\"";
    lapce.click_node(button);
    lapce.wait_for("the files alone", |o| {
        has_node(o, "ListBox \"Changed files\"") && drawn(o).is_empty()
    });
    // The first file of the folder.
    let flat = ["x.txt<", "y.txt", "z.txt", "zz.txt", "m.txt"];
    assert_eq!(shown(&lapce), flat);
    let mut lapce = restart(lapce);
    lapce.wait_for("as it was left", |o| {
        has_node(o, "ListBox \"Changed files\"")
    });
    send(&mut lapce, LapceWorkbenchCommand::ReviewToggleTree);
    wait_for(&mut lapce, &["+a<", "+b/c", "m.txt"]);
}

pub fn a_folder_that_is_a_repository_has_the_keys_and_opens_nothing() {
    let fixture = files(&["m.txt"], &["kept"]);
    let folder = fixture.workspace().to_path_buf();
    let own = folder.join("sub/own");
    std::fs::create_dir_all(&own).unwrap();
    git_in(&own, &["init", "-q", "-b", "main"]);
    std::fs::write(own.join("a"), "a\n").unwrap();
    git_in(&own, &["add", "."]);
    let commit = |folder: &Path| {
        git_in(
            folder,
            &[
                "-c",
                "user.name=a",
                "-c",
                "user.email=a@b",
                "commit",
                "-q",
                "-m",
                "a",
            ],
        );
    };
    commit(&own);
    git_in(&folder, &["add", "sub/own"]);
    let mut lapce = listed(fixture);
    wait_for(&mut lapce, &["-sub<", "  own", "m.txt"]);
    press(&mut lapce, "ArrowDown");
    wait_for(&mut lapce, &["-sub", "  own<", "m.txt"]);
    press(&mut lapce, " ");
    lapce.wait_for("it is marked", |o| said(o, "own").ends_with(", reviewed"));
    press(&mut lapce, "ArrowDown");
    wait_for(&mut lapce, &["-sub", "  own", "m.txt*<"]);
}

pub fn the_parts_of_a_folder_stand_under_those_of_its_files() {
    use crate::driver::bounds;
    let mut lapce = in_a_tree();
    set_panel_width(&mut lapce, 420.0);
    lapce.click_node("TreeItem \"b/c\"");
    lapce.settle();
    let o = lapce.snapshot();
    let row = |name: &str| {
        let row = find_node(&o, &format!("TreeItem \"{name}\"")).unwrap();
        bounds(row).unwrap()
    };
    let labels = |name: &str| -> Vec<(String, f64, f64)> {
        let (_, y, _, height) = row(name);
        let nodes = nodes(&o).filter(|node| node.starts_with("Label value=\""));
        let labels = nodes.filter_map(|node| {
            let (x, top, width, _) = bounds(node)?;
            let text = node.split('"').nth(1)?.to_string();
            let is_in = top >= y && top < y + height && !text.is_empty();
            is_in.then_some((text, x, x + width))
        });
        labels.collect()
    };
    let (x, folder, open) = (labels("x.txt"), labels("b/c"), labels("a"));
    let texts = |of: &[(String, f64, f64)]| -> Vec<String> {
        of.iter().map(|of| of.0.clone()).collect()
    };
    assert_eq!(texts(&x), ["x.txt", "+2", "-2"]);
    assert_eq!(texts(&folder), ["b/c", "+4", "-4"]);
    assert_eq!(texts(&open), ["a"], "its files tell it");
    for part in 1..3 {
        assert!((x[part].2 - folder[part].2).abs() < 1.0, "{x:?} {folder:?}");
    }
    for width in [180.0, 250.0] {
        set_panel_width(&mut lapce, width);
        let o = lapce.snapshot();
        assert_eq!(has_words(&o, "+4"), width > 230.0, "{width}: {o}");
        assert_eq!(drawn(&o), ["a", "x.txt", "y.txt", "b/c", "m.txt"]);
    }
}

/// Left leads out of them one by one, and what goes to a file opens all that it is in.
pub fn folders_in_folders_are_left_and_opened() {
    use LapceWorkbenchCommand::*;
    let names = ["0/z.txt", "a/b/1.txt", "a/b/2.txt", "a/x.txt", "m.txt"];
    let mut lapce = listed(files(&names, &[]));
    let open = [
        "-0<",
        "  z.txt",
        "-a",
        "  -b",
        "    1.txt",
        "    2.txt",
        "  x.txt",
        "m.txt",
    ];
    wait_for(&mut lapce, &open);
    lapce.click_node("TreeItem \"b\"");
    let b = ["-0", "  z.txt", "-a", "  +b<", "  x.txt", "m.txt"];
    wait_for(&mut lapce, &b);
    press(&mut lapce, "ArrowLeft");
    let a = ["-0", "  z.txt", "-a<", "  +b", "  x.txt", "m.txt"];
    wait_for(&mut lapce, &a);
    press(&mut lapce, "ArrowLeft");
    wait_for(&mut lapce, &["-0", "  z.txt", "+a<", "m.txt"]);
    lapce.click_node("TreeItem \"z.txt\"");
    lapce.settle();
    send(&mut lapce, ReviewNextFile);
    let at_1 = [
        "-0",
        "  z.txt",
        "-a",
        "  -b",
        "    1.txt*<",
        "    2.txt",
        "  x.txt",
        "m.txt",
    ];
    wait_for(&mut lapce, &at_1);
}

pub fn the_button_changes_the_rows_and_leaves_the_keys() {
    const BUTTON: &str = "Button \"Show as Tree\"";
    let mut lapce = in_a_tree();
    lapce.click_node("TreeItem \"x.txt\"");
    lapce.settle();
    let in_tree = "modified, 2 added, 2 removed";
    assert_eq!(said(&lapce.snapshot(), "x.txt"), in_tree);
    lapce.click_node(BUTTON);
    let flat = "ListBoxOption \"x.txt\"";
    let with_folder = "description=\"modified, a, 2 added, 2 removed\"";
    lapce.wait_for("its folder is told", |o| {
        find_node(o, flat).is_some_and(|row| row.contains(with_folder))
            && has_node(o, "Label value=\"a\"")
    });
    press(&mut lapce, "ArrowDown");
    let rows = ["x.txt", "y.txt*<", "z.txt", "zz.txt", "m.txt"];
    lapce.wait_until_app("the next file", |lapce| shown(lapce) == rows);
    lapce.click_node(BUTTON);
    let rows = [
        "-a",
        "  x.txt",
        "  y.txt*<",
        "-b/c",
        "  z.txt",
        "  zz.txt",
        "m.txt",
    ];
    wait_for(&mut lapce, &rows);
    let o = lapce.snapshot();
    assert_eq!(said(&o, "x.txt"), in_tree);
    press(&mut lapce, "ArrowUp");
    let rows = [
        "-a",
        "  x.txt*<",
        "  y.txt",
        "-b/c",
        "  z.txt",
        "  zz.txt",
        "m.txt",
    ];
    wait_for(&mut lapce, &rows);
    for name in FILES {
        std::fs::write(path_of(&lapce, name), text(name, false)).unwrap();
    }
    lapce.wait_for("no files, no button", |o| {
        drawn(o).is_empty() && !has_node(o, BUTTON)
    });
}

/// One step right after another, before anything is drawn.
pub fn a_folder_after_a_file_keeps_the_keys() {
    let mut lapce = in_a_tree();
    let rows = [
        "-a", "  x.txt", "  y.txt*", "-b/c<", "  z.txt", "  zz.txt", "m.txt",
    ];
    for is_reviewing in [false, true] {
        if is_reviewing {
            send(&mut lapce, LapceWorkbenchCommand::ToggleReview);
        }
        lapce.click_node("TreeItem \"x.txt\"");
        lapce.settle();
        read_first_tab(&lapce, |tab| {
            for _ in 0..2 {
                tab.review.step_in_the_list(lapce_app::review::Step::Next);
            }
        });
        wait_for(&mut lapce, &rows);
    }
}
