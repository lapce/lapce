//! Text that is wrapped to the width of its editor.

use floem::{
    kurbo::Vec2,
    reactive::{SignalGet, SignalUpdate, SignalWith},
    views::editor::view::cursor_caret,
};
use lapce_app::{editor::EditorData, window_tab::WindowTabData};
use lapce_core::{buffer::rope_text::RopeText, cursor::CursorAffinity};

use crate::{
    driver::{Fixture, Lapce, bounds, nodes},
    tests::{open_confirmed, read_first_tab, resized_window_layout, turn_wheel},
};

const WRAPPED: &str = "[editor]\nwrap-style = \"editor-width\"\n";

fn in_editor<T: Send + 'static>(
    lapce: &Lapce,
    read: impl FnOnce(&EditorData) -> T + Send + 'static,
) -> T {
    read_first_tab(lapce, |tab: &WindowTabData| {
        read(&tab.main_split.active_editor.get_untracked().unwrap())
    })
}

pub fn wrapped_text_does_not_scroll_sideways() {
    let word = "word ".repeat(80);
    let text = format!("{word}\n{}\nshort\n", "x".repeat(400));
    let mut lapce =
        Lapce::start(Fixture::new().file("a.txt", &text).settings(WRAPPED));
    open_confirmed(&mut lapce, "a.txt");
    let left = |lapce: &Lapce| in_editor(lapce, |e| e.viewport().get_untracked().x0);
    for width in (900..960).step_by(7).chain([700, 1200]) {
        resized_window_layout(&mut lapce, width, 700);
        let before = left(&lapce);
        in_editor(&lapce, |editor| {
            editor.scroll_to().set(Some(Vec2::new(1000.0, 0.0)));
        });
        lapce.settle();
        assert_eq!(left(&lapce), before, "{width} wide");
    }
    // The spaces at a row's end hang past the edge, and the caret stays at it.
    lapce.focus_editor();
    lapce.press_key("End", &[]);
    lapce.type_text(&" ".repeat(200));
    lapce.settle();
    in_editor(&lapce, |editor| {
        let view = editor.viewport().get_untracked();
        assert_eq!(view.x0, -1.0, "not scrolled");
        let scroll = editor
            .editor
            .editor_view_id
            .get_untracked()
            .unwrap()
            .parent();
        let edge = view.x0 + scroll.unwrap().layout_rect_in_parent().width();
        let cursor = editor.cursor().get_untracked();
        let caret =
            cursor_caret(&editor.editor, cursor.offset(), false, cursor.affinity());
        let is_whole = caret.x >= view.x0 && caret.x + caret.width <= edge;
        assert!(
            is_whole,
            "{caret:?}, the view is from {} to {edge}",
            view.x0
        );
    });
}

fn caret_x(editor: &EditorData) -> f64 {
    let cursor = editor.cursor().get_untracked();
    let (above, _) = editor
        .editor
        .points_of_offset(cursor.offset(), cursor.affinity());
    above.x
}

/// The commit message's editor has a place of its own, with room around it.
pub fn a_wrapped_commit_message_stays_in_its_box() {
    let fixture = Fixture::new().file("a.txt", "alpha\n").settings(WRAPPED);
    let mut lapce = Lapce::start(fixture);
    lapce.open_source_control();
    lapce.settle();
    let the_box = |lapce: &mut Lapce| {
        let outline = lapce.snapshot();
        let of_message = |node: &&str| node.starts_with("MultilineTextInput");
        nodes(&outline).find(of_message).and_then(bounds).unwrap()
    };
    let (x, y, w, h) = the_box(&mut lapce);
    lapce.click_at(x + w / 2.0, y + h / 2.0);
    lapce.settle();
    // One long word fills its row to the last letter that has room.
    for letters in 1..90 {
        lapce.type_text("m");
        lapce.settle();
        let (caret, wraps_at, shown) = read_first_tab(&lapce, |tab| {
            let editor = &tab.source_control.editor;
            let view = editor.viewport().get_untracked();
            (caret_x(editor), view.width(), view.x0)
        });
        let (_, _, width, _) = the_box(&mut lapce);
        let what = format!(
            "{letters} letters: caret at {caret}, rows of {wraps_at}, {width} wide"
        );
        assert!((wraps_at - width).abs() < 1.0, "{what}");
        assert!(caret > 0.0 && caret <= width, "{what}");
        assert_eq!(shown, 0.0, "{what}, scrolled");
    }
    let rows = read_first_tab(&lapce, |tab| tab.source_control.editor.drawn_rows());
    assert!(rows > 2, "the message is wrapped");
}

/// The caret's row in the commit message's editor, and the part of the rows that is in view.
fn row_in_the_box(lapce: &Lapce) -> (f64, f64, f64, f64) {
    read_first_tab(lapce, |tab| {
        let editor = &tab.source_control.editor;
        let cursor = editor.cursor().get_untracked();
        let row = editor
            .editor
            .vline_of_offset(cursor.offset(), cursor.affinity());
        let config = editor.common.config.get_untracked();
        let line_height = config.editor.line_height() as f64;
        let view = editor.viewport().get_untracked();
        // The text begins 6 px down.
        let top = 6.0 + row.get() as f64 * line_height;
        (top, top + line_height, view.y0, view.y1)
    })
}

pub fn a_commit_message_higher_than_its_box_shows_its_caret() {
    let fixture = Fixture::new().file("a.txt", "alpha\n").settings(WRAPPED);
    let mut lapce = Lapce::start(fixture);
    lapce.open_source_control();
    lapce.settle();
    let outline = lapce.snapshot();
    let of_message = |node: &&str| node.starts_with("MultilineTextInput");
    let (x, y, w, h) = nodes(&outline).find(of_message).and_then(bounds).unwrap();
    lapce.click_at(x + w / 2.0, y + h / 2.0);
    lapce.settle();
    let mut out_of_sight = Vec::new();
    for (n, letter) in "some words of it ".repeat(24).chars().enumerate() {
        lapce.type_text(&letter.to_string());
        lapce.settle();
        let (top, bottom, y0, y1) = row_in_the_box(&lapce);
        if top < y0 - 0.5 || bottom > y1 + 0.5 {
            out_of_sight.push((n, top, y0));
        }
    }
    assert!(out_of_sight.is_empty(), "{out_of_sight:?}");
    let (_, bottom, ..) = row_in_the_box(&lapce);
    assert!(bottom > 120.0, "higher than the box");
}

/// A letter drops all layouts. What it costs is not to grow with the message.
pub fn a_letter_in_a_long_commit_message_lays_out_what_is_near_it() {
    const LINES: usize = 600;
    let fixture = Fixture::new().file("a.txt", "alpha\n").settings(WRAPPED);
    let mut lapce = Lapce::start(fixture);
    lapce.open_source_control();
    lapce.settle();
    let outline = lapce.snapshot();
    let of_message = |node: &&str| node.starts_with("MultilineTextInput");
    let (x, y, w, h) = nodes(&outline).find(of_message).and_then(bounds).unwrap();
    lapce.click_at(x + w / 2.0, y + h / 2.0);
    lapce.settle();
    let line = format!("{}\n", "some words of it ".repeat(12));
    read_first_tab(&lapce, move |tab| {
        let doc = tab.source_control.editor.doc();
        doc.reload(line.repeat(LINES).into(), true);
    });
    lapce.settle();
    for line in [LINES, 300, 0, LINES] {
        read_first_tab(&lapce, move |tab| {
            let editor = &tab.source_control.editor;
            let offset = editor
                .doc()
                .buffer
                .with_untracked(|b| b.offset_of_line(line));
            editor.cursor().update(|cursor| {
                cursor.set_offset(offset, CursorAffinity::Forward, false, false)
            });
        });
        lapce.settle();
        lapce.type_text("a");
        lapce.settle();
        let (top, bottom, y0, y1) = row_in_the_box(&lapce);
        assert!(
            top >= y0 - 0.5 && bottom <= y1 + 0.5,
            "line {line}: the caret is at {top}, the view from {y0} to {y1}"
        );
        // A line counts as one row till it is laid out, and has more than three then.
        let rows =
            read_first_tab(&lapce, |tab| tab.source_control.editor.drawn_rows());
        let more = rows - (LINES + 1);
        assert!(more > 0 && more < 60, "line {line}: {more} rows more");
    }
}

pub fn a_letter_in_a_scrolled_commit_message_leaves_its_place() {
    let fixture = Fixture::new().file("a.txt", "alpha\n").settings(WRAPPED);
    let mut lapce = Lapce::start(fixture);
    lapce.open_source_control();
    lapce.settle();
    let outline = lapce.snapshot();
    let of_message = |node: &&str| node.starts_with("MultilineTextInput");
    let (x, y, w, h) = nodes(&outline).find(of_message).and_then(bounds).unwrap();
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    lapce.click_at(x, y);
    lapce.settle();
    let line = format!("{}\n", "some words of it ".repeat(12));
    read_first_tab(&lapce, move |tab| {
        let editor = &tab.source_control.editor;
        editor.doc().reload(line.repeat(60).into(), true);
        let offset = editor.doc().buffer.with_untracked(|b| b.offset_of_line(30));
        editor.cursor().update(|cursor| {
            cursor.set_offset(offset, CursorAffinity::Forward, false, false)
        });
    });
    lapce.settle();
    let below_the_edge = |lapce: &Lapce| {
        let (top, _, y0, _) = row_in_the_box(lapce);
        top - y0
    };
    let before = below_the_edge(&lapce);
    turn_wheel(&lapce, x, y, 0.0, -1.0);
    lapce.settle();
    let turned = below_the_edge(&lapce);
    assert!(turned > 0.0 && turned < before, "{before}, then {turned}");
    lapce.type_text("a");
    lapce.settle();
    let after = below_the_edge(&lapce);
    assert!((after - turned).abs() < 1.5, "{turned}, then {after}");
}

/// How high the content is, and how high it is with the rows that are known.
fn heights(lapce: &Lapce) -> (f64, f64) {
    in_editor(lapce, |editor| {
        let line_height =
            editor.common.config.get_untracked().editor.line_height() as f64;
        let view = editor.editor.editor_view_id.get_untracked().unwrap();
        (
            view.layout_rect_in_parent().height(),
            editor.drawn_rows() as f64 * line_height,
        )
    })
}

fn long_wrapped() -> Lapce {
    let text: String = (0..400)
        .map(|n| format!("line {n} {}\n", "and more words ".repeat(n * 7 % 40)))
        .collect();
    let settings =
        format!("{WRAPPED}scroll-beyond-last-line = false\nsticky-header = false\n");
    let mut lapce =
        Lapce::start(Fixture::new().file("a.txt", &text).settings(&settings));
    resized_window_layout(&mut lapce, 1300, 800);
    open_confirmed(&mut lapce, "a.txt");
    lapce.settle();
    lapce
}

pub fn wrapped_text_is_as_high_as_the_rows_that_are_known() {
    let mut lapce = long_wrapped();
    let check = |lapce: &Lapce, what: &str| {
        let (height, rows) = heights(lapce);
        assert!((height - rows).abs() < 1.5, "{what}: {height}, rows {rows}");
    };
    check(&lapce, "opened");
    for turn in 0..5 {
        turn_wheel(&lapce, 600.0, 180.0, 0.0, -9.0);
        lapce.settle();
        check(&lapce, &format!("wheel {turn}"));
    }
    for line in [300, 100, 399, 200] {
        in_editor(&lapce, move |editor| {
            let doc = editor.doc();
            let offset = doc.buffer.with_untracked(|b| b.offset_of_line(line));
            editor.cursor().update(|cursor| {
                cursor.set_offset(offset, CursorAffinity::Forward, false, false)
            });
        });
        lapce.settle();
        check(&lapce, &format!("jump to {line}"));
        lapce.type_text("x");
        lapce.settle();
        check(&lapce, &format!("a letter on {line}"));
    }
    for (width, height) in [(900, 800), (1500, 600), (1500, 1100)] {
        resized_window_layout(&mut lapce, width, height);
        lapce.settle();
        check(&lapce, &format!("{width} by {height}"));
    }
}

/// Another width drops all rows, and the caret's line is laid out for the input method's place.
pub fn a_caret_line_below_the_view_counts_with_all_its_rows() {
    let line = |n| match n {
        45 => format!("line 45 {}\n", "and more words ".repeat(40)),
        n => format!("line {n}\n"),
    };
    let text: String = (0..300).map(line).collect();
    let settings = format!("{WRAPPED}scroll-beyond-last-line = false\n");
    let fixture = Fixture::new().file("a.txt", &text).settings(&settings);
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, 1300, 800);
    open_confirmed(&mut lapce, "a.txt");
    in_editor(&lapce, |editor| {
        let doc = editor.doc();
        let offset = doc.buffer.with_untracked(|b| b.offset_of_line(45));
        editor.cursor().update(|cursor| {
            cursor.set_offset(offset, CursorAffinity::Forward, false, false)
        });
    });
    lapce.settle();
    in_editor(&lapce, |editor| editor.scroll_to().set(Some(Vec2::ZERO)));
    lapce.settle();
    for width in [1200, 1000, 1400] {
        resized_window_layout(&mut lapce, width, 800);
        lapce.settle();
        let (height, rows) = heights(&lapce);
        assert!(
            (height - rows).abs() < 1.5,
            "{width}: {height}, rows {rows}"
        );
    }
}

pub fn a_scroll_through_rows_that_are_known_lays_nothing_out() {
    let mut lapce = long_wrapped();
    let mut layouts = |down: f32| {
        lapce.counts();
        turn_wheel(&lapce, 600.0, 180.0, 0.0, down);
        lapce.settle();
        lapce.counts()["layouts"].as_u64().unwrap()
    };
    // Less than the view's height each, so that every row is seen.
    let down: u64 = (0..6).map(|_| layouts(-3.0)).sum();
    assert!(down > 0, "rows are seen for the first time");
    assert_eq!(layouts(18.0), 0);
    assert_eq!(layouts(-18.0), 0);
}

/// With the setting on, the last line can stand at the top of the view.
pub fn the_end_of_the_scroll_goes_along_with_its_setting() {
    let mut lapce = long_wrapped();
    let settings = lapce.fixture.profile().join("config/settings.toml");
    let base = std::fs::read_to_string(&settings).unwrap();
    for beyond in [true, false, true] {
        let set = format!("scroll-beyond-last-line = {beyond}");
        let text = base.replace("scroll-beyond-last-line = false", &set);
        std::fs::write(&settings, text).unwrap();
        read_first_tab(&lapce, |tab| tab.reload_config());
        lapce.settle();
        let (height, rows) = heights(&lapce);
        let more = in_editor(&lapce, move |editor| {
            let config = editor.common.config.get_untracked();
            let view = editor.viewport().get_untracked();
            match beyond {
                true => view.height() - config.editor.line_height() as f64,
                false => 0.0,
            }
        });
        let expected = rows + more;
        assert!(
            (height - expected).abs() < 1.5,
            "{set}: {height}, {expected}"
        );
    }
}

/// How far the caret is out of the view, sideways and by its row.
fn caret_out_of_view(editor: &EditorData) -> (f64, f64) {
    let cursor = editor.cursor().get_untracked();
    let caret =
        cursor_caret(&editor.editor, cursor.offset(), false, cursor.affinity());
    let config = editor.common.config.get_untracked();
    let line_height = config.editor.line_height() as f64;
    let top = editor.drawn_row(caret.rvline).unwrap() as f64 * line_height;
    let view = editor.viewport().get_untracked();
    let out = |from: f64, to: f64, first: f64, last: f64| {
        (first - from).max(to - last).max(0.0)
    };
    (
        out(caret.x, caret.x + caret.width, view.x0, view.x1 + 1.0),
        out(top, top + line_height, view.y0, view.y1),
    )
}

/// Letters and breaks at the end and in the middle of prose, in three windows and with room below
/// the last line and without. The last is narrower than the text is wrapped at.
fn type_in_prose(wrap_style: &str) {
    let text: String = (0..300)
        .map(|n| format!("line {n} {}\n", "and more words ".repeat(n * 7 % 60)))
        .collect();
    let settings = format!(
        "[editor]\nwrap-style = \"{wrap_style}\"\nwrap-width = 600\nsticky-header = false\n"
    );
    let mut lapce =
        Lapce::start(Fixture::new().file("a.txt", &text).settings(&settings));
    open_confirmed(&mut lapce, "a.txt");
    let file = lapce.fixture.profile().join("config/settings.toml");
    let base = std::fs::read_to_string(&file).unwrap();
    let mut wrong = Vec::new();
    for beyond in [false, true] {
        let set = format!("[editor]\nscroll-beyond-last-line = {beyond}\n");
        std::fs::write(&file, base.replacen("[editor]\n", &set, 1)).unwrap();
        read_first_tab(&lapce, |tab| tab.reload_config());
        for (width, height) in [(1300, 1600), (1300, 800), (340, 700)] {
            resized_window_layout(&mut lapce, width, height);
            for place in ["end", "middle"] {
                in_editor(&lapce, move |editor| {
                    let doc = editor.doc();
                    let offset = doc.buffer.with_untracked(|buffer| match place {
                        "end" => buffer.len(),
                        _ => buffer.offset_of_line(155) - 1,
                    });
                    editor.cursor().update(|cursor| {
                        cursor.set_offset(
                            offset,
                            CursorAffinity::Forward,
                            false,
                            false,
                        )
                    });
                });
                lapce.focus_editor();
                lapce.settle();
                let mut told = Vec::new();
                for key in ["a", "b", "c", "Enter", "Enter", "d"] {
                    lapce.counts();
                    match key {
                        "Enter" => lapce.press_key(key, &[]),
                        letter => lapce.type_text(letter),
                    };
                    lapce.settle();
                    let layouts = lapce.counts()["layouts"].as_u64().unwrap();
                    let out = in_editor(&lapce, caret_out_of_view);
                    told.push((layouts, out.0.round(), out.1.round()));
                }
                let of =
                    format!("{wrap_style} beyond {beyond} {width}x{height} {place}");
                // The first letter drops the rows of the lines that the jump passed.
                let most = [7, 2, 2, 6, 5, 2];
                let is_right = |((layouts, x, y), most): (&(u64, f64, f64), u64)| {
                    *layouts <= most && *x == 0.0 && *y == 0.0
                };
                if !told.iter().zip(most).all(is_right) {
                    wrong.push(format!("{of}: {told:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

pub fn typing_in_prose_that_is_not_wrapped_is_laid_out_once() {
    type_in_prose("none");
}

pub fn typing_in_prose_wrapped_at_the_editor_is_laid_out_once() {
    type_in_prose("editor-width");
}

pub fn typing_in_prose_wrapped_at_a_width_is_laid_out_once() {
    type_in_prose("wrap-width");
}
