//! Text that is wrapped to the width of its editor.

use floem::{
    kurbo::Vec2,
    reactive::{SignalGet, SignalUpdate, SignalWith},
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
        let caret = caret_x(editor);
        assert_eq!(view.x0, -1.0, "not scrolled");
        // The text begins a pixel right of the view's edge, and ends as far beyond the other.
        let is_in_view = caret > 0.0 && caret <= view.x1 + 1.01;
        assert!(is_in_view, "{caret} in {view:?}");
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
