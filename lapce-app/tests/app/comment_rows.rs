//! What an editor of a difference does at the rows of a comment.

use std::ops::Range;

use floem::{
    kurbo::Vec2,
    reactive::{SignalGet, SignalUpdate, SignalWith},
};
use lapce_app::{
    editor::{
        EditorData,
        diff_rows::{Place, Side},
        unified::DiffView,
    },
    review::comment::{About, Comment, CommentSide},
    window_tab::WindowTabData,
};
use lapce_core::buffer::rope_text::RopeText;

use crate::{
    driver::Lapce,
    review_files::{files, go_to, line_height, wait_for_kind, wait_for_the_answer},
    review_on::{active, start, turn_on},
    tests::{read_first_tab, with_first_tab},
    unified::{active_diff, put_caret, put_caret_on, seat, show_as},
};

const VIEWS: [DiffView; 3] =
    [DiffView::SideBySide, DiffView::Unified, DiffView::FullFile];

/// A comment on lines of a side of a.txt.
#[derive(Clone)]
pub struct On {
    pub side: Side,
    pub lines: Range<usize>,
    pub text: String,
}

/// One on a line, whose box has `height` rows.
fn commented(side: Side, line: usize, height: usize) -> On {
    On {
        side,
        lines: line - 1..line,
        text: vec!["why"; height - 1].join("\n"),
    }
}

fn in_review() -> Lapce {
    let mut lapce = start(files(&["a.txt"], &[]));
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    go_to(&mut lapce, "a.txt", None, true);
    wait_for_kind(&mut lapce, "a.txt", true);
    lapce
}

/// Shows the difference as `view` does, with comments.
fn with_comments(lapce: &mut Lapce, view: DiffView, comments: Vec<On>) {
    show_as(lapce, view);
    set(lapce, comments);
}

/// Has these comments alone, and waits for their boxes.
pub fn set(lapce: &mut Lapce, comments: Vec<On>) {
    let count = comments.len();
    lapce.wait_until_app("the work", |lapce| {
        read_first_tab(lapce, |tab| {
            let comments = tab.review.comments();
            comments.is_some_and(|all| all.all().with_untracked(Option::is_some))
        })
    });
    with_first_tab(lapce, move |tab| {
        let kept = tab.review.comments().unwrap();
        let diff = active_diff(tab);
        let new = comments.into_iter().map(|of| {
            let (editor, side) = match of.side {
                Side::Left => (&diff.left, CommentSide::Old),
                Side::Right => (&diff.right, CommentSide::New),
            };
            let about = About {
                side,
                lines: of.lines,
                path: "a.txt".to_string(),
                base_path: Some("a.txt".to_string()),
                text: kept.keep_text(&editor.text().to_string()),
            };
            Comment::new(of.text, vec![about], true)
        });
        let new: Vec<_> = new.collect();
        for id in kept.all().inner().keys() {
            kept.change(&id, |comment| {
                comment.delete();
                comment.end_way_back();
            });
        }
        for comment in new {
            kept.add(comment);
        }
    });
    lapce.wait_until_app("the boxes", move |lapce| {
        read_first_tab(lapce, |tab| boxes(&active(tab)).len()) == count
    });
    lapce.settle();
}

fn put(lapce: &mut Lapce, view: DiffView, side: Side, line: usize) {
    match view {
        DiffView::SideBySide => put_caret(lapce, side, line, 0),
        _ => put_caret_on(lapce, side, line, 0),
    }
}

/// The rows of each box, from the top.
pub fn boxes(editor: &EditorData) -> Vec<(usize, usize)> {
    let (rows, _) = editor.diff_rows().unwrap();
    rows.with_untracked(|rows| rows.boxes().map(|at| (at.top, at.height)).collect())
}

/// Where a row begins in the window.
fn y_of(tab: &WindowTabData, row: usize) -> f64 {
    let editor = active(tab);
    let view = editor.viewport().get_untracked();
    let origin = editor.window_origin().get_untracked();
    origin.y + row as f64 * line_height(&editor) - view.y0
}

pub fn a_box_is_passed_by_the_caret_and_takes_no_click() {
    let mut lapce = in_review();
    // Not where the last click was, for a double click.
    for (view, right) in VIEWS.into_iter().zip([30.0, 60.0, 90.0]) {
        with_comments(&mut lapce, view, vec![commented(Side::Right, 22, 3)]);
        put(&mut lapce, view, Side::Right, 22);
        let above = seat(&lapce);
        lapce.press_key("ArrowDown", &[]);
        let below = seat(&lapce);
        assert_eq!(below.line, 23, "{view:?}");
        let rows = read_first_tab(&lapce, |tab| line_height(&active(tab)));
        assert_eq!(below.y - above.y, 4.0 * rows, "{view:?}");
        lapce.press_key("ArrowUp", &[]);
        assert_eq!(seat(&lapce), above, "{view:?}");
        lapce.press_key("j", &[]);
        lapce.settle();

        let (x, y) = read_first_tab(&lapce, move |tab| {
            let editor = active(tab);
            let (top, _) = boxes(&editor)[0];
            let origin = editor.window_origin().get_untracked();
            (origin.x + right, y_of(tab, top + 1) + 5.0)
        });
        let before = seat(&lapce);
        assert_eq!(before.line, 23, "{view:?}");
        lapce.click_at(x, y);
        lapce.settle();
        assert_eq!(seat(&lapce), before, "{view:?}: a click in the box");
    }
}

pub fn pages_go_past_a_box_that_is_higher_than_the_view() {
    let mut lapce = in_review();
    for view in VIEWS {
        let boxes = vec![commented(Side::Right, 19, 10); 6];
        with_comments(&mut lapce, view, boxes);
        put(&mut lapce, view, Side::Right, 19);
        let mut lines = vec![19];
        for _ in 0..12 {
            lapce.press_key("PageDown", &[]);
            lapce.settle();
            lines.push(seat(&lapce).line);
        }
        assert!(lines.is_sorted(), "{view:?}: {lines:?}");
        assert!(lines[12] > 140, "{view:?}: {lines:?}");
        for _ in 0..12 {
            lapce.press_key("PageUp", &[]);
            lapce.settle();
        }
        assert!(seat(&lapce).line < 20, "{view:?}");
    }
}

/// One of the old side in two columns is beside a line of the new one, which has more rows.
pub fn a_change_with_a_box_in_it_is_one_change() {
    let mut lapce = in_review();
    for view in VIEWS {
        let comments =
            vec![commented(Side::Left, 20, 2), commented(Side::Right, 20, 4)];
        with_comments(&mut lapce, view, comments);
        let (changes, coloured) = read_first_tab(&lapce, |tab| {
            let editor = active(tab);
            let (rows, side) = editor.diff_rows().unwrap();
            let rows = rows.get_untracked();
            let changes = rows.changes().count();
            let lines = editor.screen_lines().get_untracked();
            let sections = lines.diff_sections.clone().unwrap();
            let is_of_a_line =
                |row| matches!(rows.at(side, row), Place::Line { .. });
            let coloured = sections
                .iter()
                .flat_map(|of| of.y_idx..of.y_idx + of.height)
                .all(is_of_a_line);
            (changes, coloured)
        });
        assert_eq!(changes, 2, "{view:?}");
        assert!(coloured, "{view:?}: a box has the colour of a change");
        put(&mut lapce, view, Side::Right, 1);
        for line in [20, 150] {
            lapce.press_key("J", &["shift"]);
            lapce.settle();
            assert_eq!(seat(&lapce).line, line, "{view:?}");
        }
    }
}

pub fn a_line_with_a_comment_is_shown_with_those_around_it() {
    let mut lapce = in_review();
    // Those of the first are shown in the second, too.
    for (view, line, start) in [
        (DiffView::SideBySide, 84, "a.txt 8"),
        (DiffView::Unified, 104, "a.txt 10"),
    ] {
        with_comments(&mut lapce, view, Vec::new());
        let shown = |lapce: &Lapce| {
            read_first_tab(lapce, move |tab| {
                let editor = active(tab);
                let (rows, side) = editor.diff_rows().unwrap();
                let rows = rows.get_untracked();
                let text = editor.rope_text();
                let lines =
                    (0..rows.height()).filter_map(|row| match rows.at(side, row) {
                        Place::Line { line, .. } => {
                            Some(text.line_content(line).trim().to_string())
                        }
                        _ => None,
                    });
                lines.filter(|text| text.starts_with(start)).count()
            })
        };
        assert_eq!(shown(&lapce), 0, "{view:?}");
        let mut of = commented(Side::Right, line, 3);
        of.lines = line - 1..line + 1;
        set(&mut lapce, vec![of]);
        assert_eq!(shown(&lapce), 8, "{view:?}: three on each side");
        // They stay when the comment goes.
        set(&mut lapce, Vec::new());
        assert_eq!(shown(&lapce), 8, "{view:?}");
    }
}

/// Another box comes in above, and the view stays where it is in the one it begins in.
pub fn a_view_that_begins_in_a_box_stays_there() {
    let mut lapce = in_review();
    for view in VIEWS {
        let below = commented(Side::Right, 151, 11);
        with_comments(&mut lapce, view, vec![below.clone()]);
        let place = |lapce: &Lapce| {
            read_first_tab(lapce, |tab| {
                let editor = active(tab);
                let (top, _) = *boxes(&editor).last().unwrap();
                y_of(tab, top) - editor.window_origin().get_untracked().y
            })
        };
        with_first_tab(&mut lapce, |tab| {
            let editor = active(tab);
            let (top, _) = *boxes(&editor).last().unwrap();
            let y = (top + 5) as f64 * line_height(&editor) + 7.0;
            editor.scroll_to().set(Some(Vec2::new(0.0, y)));
        });
        lapce.settle();
        let before = place(&lapce);
        assert!(before < -100.0, "{view:?}: {before}");
        set(&mut lapce, vec![commented(Side::Right, 20, 9), below]);
        let now = place(&lapce);
        assert!((now - before).abs() < 1.5, "{view:?}: {now}, not {before}");
    }
}
