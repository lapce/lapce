//! Writing a comment in its box, under the line it is about.

use floem::reactive::{Effect, SignalGet, SignalWith};
use lapce_app::{
    editor::{diff_rows::Side, unified::DiffView},
    review::comment::Comment,
};

use crate::{
    comment_rows::boxes,
    driver::{Fixture, Lapce},
    review_files::{
        files, go_to, line_height, turn_off, wait_for_kind, wait_for_the_answer,
    },
    review_on::{active, start, turn_on},
    tests::{read_first_tab, resized_window_layout},
    unified::{active_diff, put_caret, put_caret_on, seat, show_as},
};

const VIEWS: [DiffView; 3] =
    [DiffView::SideBySide, DiffView::Unified, DiffView::FullFile];

const MODAL: &str = "[core]\nmodal = true\n";

fn in_review(fixture: Fixture) -> Lapce {
    let mut lapce = start(fixture);
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    go_to(&mut lapce, "a.txt", None, true);
    wait_for_kind(&mut lapce, "a.txt", true);
    wait_for_the_work(&mut lapce);
    lapce
}

fn wait_for_the_work(lapce: &mut Lapce) {
    lapce.wait_until_app("the work", |lapce| {
        read_first_tab(lapce, |tab| {
            let comments = tab.review.comments();
            comments.is_some_and(|all| all.all().with_untracked(Option::is_some))
        })
    });
}

fn put(lapce: &mut Lapce, view: DiffView, side: Side, line: usize) {
    match view {
        DiffView::SideBySide => put_caret(lapce, side, line, 0),
        _ => put_caret_on(lapce, side, line, 0),
    }
}

/// Those that are not deleted.
fn kept(lapce: &Lapce) -> Vec<Comment> {
    read_first_tab(lapce, |tab| {
        let all = tab.review.comments().unwrap().all().get_untracked();
        let all = all.unwrap().into_iter();
        all.filter(|of| !of.is_deleted).collect()
    })
}

fn texts(lapce: &Lapce) -> Vec<String> {
    kept(lapce).into_iter().map(|of| of.text).collect()
}

fn is_open(lapce: &Lapce) -> bool {
    read_first_tab(lapce, |tab| {
        Effect::untrack(|| tab.common.commented.open().is_some())
    })
}

fn file(lapce: &Lapce) -> String {
    read_first_tab(lapce, |tab| active_diff(tab).right.text().to_string())
}

fn press(lapce: &mut Lapce, key: &str) {
    lapce.press_key(key, &[]);
    lapce.settle();
}

/// Every key of a letter types, whatever it does in Review or in vim's style.
fn a_box_is_written_in(fixture: Fixture) {
    let mut lapce = in_review(fixture);
    let before = file(&lapce);
    for (i, view) in VIEWS.into_iter().enumerate() {
        show_as(&mut lapce, view);
        put(&mut lapce, view, Side::Right, 20 + i);
        let caret = seat(&lapce);
        press(&mut lapce, "c");
        assert!(is_open(&lapce), "{view:?}");
        lapce.type_keys("c");
        lapce.press_key("J", &["shift"]);
        lapce.type_keys("s u:/ dd");
        press(&mut lapce, "Tab");
        press(&mut lapce, "Enter");
        lapce.type_keys("x");
        lapce.settle();
        let now = texts(&lapce);
        assert_eq!(now.len(), i + 1, "{view:?}: {now:?}");
        assert!(now[i].starts_with("cJs u:/ dd"), "{view:?}: {now:?}");
        assert!(now[i].ends_with("\nx"), "{view:?}: {now:?}");
        press(&mut lapce, "Escape");
        assert!(!is_open(&lapce), "{view:?}");
        assert_eq!(seat(&lapce), caret, "{view:?}");
        press(&mut lapce, "j");
        assert_eq!(seat(&lapce).line, caret.line + 1, "{view:?}: keys are back");
        press(&mut lapce, "k");

        press(&mut lapce, "c");
        lapce.type_keys("!");
        lapce.settle();
        let now = texts(&lapce);
        assert_eq!(now.len(), i + 1, "{view:?}: it is the same one");
        assert!(now[i].contains('!'), "{view:?}: {now:?}");
        lapce.press_command_key("Enter", &[]);
        lapce.settle();
        assert!(!is_open(&lapce), "{view:?}");
    }
    assert_eq!(file(&lapce), before);
    lapce.wait_until_app("the numbers", |lapce| {
        let numbers: Vec<_> = kept(lapce).iter().map(|of| of.number).collect();
        numbers == [Some(1), Some(2), Some(3)]
    });
}

pub fn a_box_types_each_key() {
    a_box_is_written_in(files(&["a.txt"], &[]));
}

pub fn a_box_types_each_key_in_vims_style() {
    a_box_is_written_in(files(&["a.txt"], &[]).settings(MODAL));
}

fn text_of_a(lapce: &Lapce) -> String {
    read_first_tab(lapce, |tab| active(tab).text().to_string())
}

/// The height in the view of the row that the caret is in, and its line.
fn caret(lapce: &Lapce) -> (usize, f64) {
    read_first_tab(lapce, |tab| {
        let editor = active(tab);
        let (offset, affinity) = editor
            .cursor()
            .with_untracked(|cursor| (cursor.offset(), cursor.affinity()));
        let row = editor.editor.rvline_of_offset(offset, affinity);
        let y = editor.drawn_row(row).unwrap() as f64 * line_height(&editor);
        (row.line + 1, y - editor.viewport().get_untracked().y0)
    })
}

fn rows_of_boxes(lapce: &Lapce) -> Vec<(usize, usize)> {
    read_first_tab(lapce, |tab| {
        let editor = active(tab);
        editor.diff_rows().map_or(Vec::new(), |_| boxes(&editor))
    })
}

/// It differs from the file by its boxes alone, and with review off it has none.
pub fn a_file_without_changes_takes_comments_in_review() {
    let mut lapce = start(files(&["a.txt"], &["same.txt", "other.txt"]));
    resized_window_layout(&mut lapce, 1200, 900);
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    wait_for_the_work(&mut lapce);
    go_to(&mut lapce, "same.txt", Some(100), true);
    lapce.settle();
    let before = caret(&lapce);
    press(&mut lapce, "c");
    assert!(is_open(&lapce));
    lapce.type_keys("why");
    lapce.settle();
    press(&mut lapce, "Escape");
    assert_eq!(texts(&lapce), ["why"]);
    assert_eq!(caret(&lapce), before);
    assert_eq!(rows_of_boxes(&lapce), [(100, 2)]);
    let is_normal = read_first_tab(&lapce, |tab| {
        let kind = active(tab).kind;
        kind.with_untracked(|kind| kind.is_normal())
    });
    assert!(is_normal, "no colours, and the numbers of a file");
    press(&mut lapce, "j");
    let below = caret(&lapce);
    let line = read_first_tab(&lapce, |tab| line_height(&active(tab)));
    assert_eq!(below, (101, before.1 + 3.0 * line));
    assert!(text_of_a(&lapce).starts_with("same.txt 1\n"));

    // With review off there is none, and the caret keeps its height.
    turn_off(&mut lapce);
    lapce.settle();
    assert_eq!(rows_of_boxes(&lapce), []);
    assert_eq!(caret(&lapce), below);
    turn_on(&mut lapce);
    lapce.wait_until_app("the box", |lapce| !rows_of_boxes(lapce).is_empty());
    lapce.settle();
    assert_eq!(caret(&lapce), below);

    // Another file in the same tab begins at a place of its own.
    go_to(&mut lapce, "other.txt", Some(150), false);
    lapce.settle();
    let of_other = caret(&lapce);
    assert_eq!(of_other.0, 150);
    assert_eq!(rows_of_boxes(&lapce), []);
    go_to(&mut lapce, "same.txt", Some(100), false);
    lapce.wait_until_app("the box", |lapce| !rows_of_boxes(lapce).is_empty());
    lapce.settle();
    assert_eq!(caret(&lapce).0, 100);
}
