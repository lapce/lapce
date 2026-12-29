//! Text that is wrapped to the width of its editor.

use floem::{
    kurbo::Vec2,
    reactive::{SignalGet, SignalUpdate, SignalWith},
    views::editor::view::cursor_caret,
};
use lapce_app::{editor::EditorData, window_tab::WindowTabData};
use lapce_core::{buffer::rope_text::RopeText, cursor::CursorAffinity};

use crate::{
    driver::{Fixture, Lapce},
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

pub fn wrapped_text_ends_before_the_scroll_bar() {
    let text = format!("{}\n{}\n", "x".repeat(400), "wide words ".repeat(60));
    let mut lapce =
        Lapce::start(Fixture::new().file("a.txt", &text).settings(WRAPPED));
    open_confirmed(&mut lapce, "a.txt");
    for width in (900..930).step_by(3) {
        resized_window_layout(&mut lapce, width, 700);
        in_editor(&lapce, move |editor| {
            let view = editor.editor.editor_view_id.get_untracked().unwrap();
            let shown = view.parent().unwrap().layout_rect_in_parent().width();
            let bar = shown - 10.0 - view.layout_rect_in_parent().x0;
            let rope = editor.editor.rope_text();
            let right = (0..rope.len())
                .map(|offset| {
                    let affinity = CursorAffinity::Backward;
                    editor.editor.points_of_offset(offset, affinity).0.x
                })
                .fold(0.0, f64::max);
            assert!(right <= bar, "{width} wide: to {right}, the bar at {bar}");
            assert!(right > bar - 30.0, "{width} wide: only to {right}");
        });
    }
}

/// In the narrow windows the view is narrower than any text is wrapped at, and scrolls sideways.
pub fn the_caret_at_a_rows_end_is_beside_the_scroll_bar() {
    let text = format!("{}\n{}\n", "i".repeat(30), "some words ".repeat(3));
    let mut lapce = Lapce::start(
        Fixture::new()
            .file("a.txt", &text)
            .settings("[editor]\nwrap-width = 120\n"),
    );
    open_confirmed(&mut lapce, "a.txt");
    let file = lapce.fixture.profile().join("config/settings.toml");
    let base = std::fs::read_to_string(&file).unwrap();
    let mut wrong = Vec::new();
    for style in ["editor-width", "wrap-width", "none"] {
        let set = format!("[editor]\nwrap-style = \"{style}\"\n");
        std::fs::write(&file, base.replacen("[editor]\n", &set, 1)).unwrap();
        read_first_tab(&lapce, |tab| tab.reload_config());
        for width in [340, 700] {
            resized_window_layout(&mut lapce, width, 700);
            lapce.settle();
            for offset in 0..text.len() {
                in_editor(&lapce, move |editor| {
                    editor.cursor().update(|cursor| {
                        let affinity = CursorAffinity::Backward;
                        cursor.set_offset(offset, affinity, false, false)
                    });
                });
                lapce.settle();
                let (x, _) = in_editor(&lapce, caret_out_of_view);
                // A scroll goes by whole pixels.
                if x > 0.5 {
                    wrong.push((style, width, offset, x));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} out of view: {wrong:?}", wrong.len());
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

/// Where the caret's row begins, from the top of the view.
fn caret_from_the_top(lapce: &mut Lapce, line: usize) -> f64 {
    in_editor(lapce, move |editor| {
        let buffer = editor.doc().buffer;
        let offset = buffer.with_untracked(|b| b.offset_of_line(line));
        editor.cursor().update(|cursor| {
            cursor.set_offset(offset, CursorAffinity::Forward, false, false)
        });
    });
    lapce.settle();
    in_editor(lapce, move |editor| {
        line as f64 * 20.0 - editor.viewport().get_untracked().y0
    })
}

pub fn a_far_jump_puts_the_carets_row_at_the_middle_and_a_near_one_leaves_the_lines()
{
    let text: String = (0..400).map(|n| format!("line {n}\n")).collect();
    let settings = "[editor]\ncursor-surrounding-lines = 5\n";
    let mut lapce =
        Lapce::start(Fixture::new().file("a.txt", &text).settings(settings));
    open_confirmed(&mut lapce, "a.txt");
    for window in [900, 1100, 1111] {
        resized_window_layout(&mut lapce, 1300, window);
        lapce.settle();
        let height =
            in_editor(&lapce, |editor| editor.viewport().get_untracked().height());
        assert!(height > 300.0, "{height}");
        // The row begins at the middle. A scroll goes by whole pixels.
        for line in [200, 60, 300] {
            let top = caret_from_the_top(&mut lapce, line);
            assert!((top - height / 2.0).abs() < 1.0, "{line}: {top}, {height}");
        }
        let first = 300 - (height / 40.0) as usize;
        let above = caret_from_the_top(&mut lapce, first + 1);
        assert!((above - 100.0).abs() < 1.0, "{above} above");
        let last = first + 1 + (height / 20.0) as usize - 6;
        let below = height - caret_from_the_top(&mut lapce, last) - 20.0;
        assert!((below - 100.0).abs() < 1.0, "{below} below");
    }
}

/// The lines asked for around the caret are more than the view is high.
pub fn the_caret_is_in_a_view_lower_than_the_lines_around_it() {
    let text: String = (0..150)
        .map(|n| match n % 10 {
            0 => format!("fn line_{n}() {{\n"),
            9 => "}\n".to_string(),
            _ => format!("    {n} {}\n", "word ".repeat(n * 37 % 40)),
        })
        .collect();
    let settings = "[editor]\ncursor-surrounding-lines = 5\n";
    let mut lapce =
        Lapce::start(Fixture::new().file("a.txt", &text).settings(settings));
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    let file = lapce.fixture.profile().join("config/settings.toml");
    let base = std::fs::read_to_string(&file).unwrap();
    let mut wrong = Vec::new();
    for wrap in ["none", "editor-width"] {
        let set = format!("[editor]\nwrap-style = \"{wrap}\"\n");
        std::fs::write(&file, base.replacen("[editor]\n", &set, 1)).unwrap();
        read_first_tab(&lapce, |tab| tab.reload_config());
        for window in [520, 480, 440] {
            resized_window_layout(&mut lapce, 900, window);
            let height = in_editor(&lapce, |editor| {
                editor.viewport().get_untracked().height()
            });
            if height < 20.0 {
                continue;
            }
            let lines = [1, 2, 9, 8, 30, 31, 28, 149, 0];
            for (line, header) in lines.map(|n| (n, 0.0)).into_iter().chain(
                // No grammar is there that gives plain text a header.
                lines.map(|n| (n, 40.0)),
            ) {
                in_editor(&lapce, move |editor| {
                    editor.sticky_header_height.set(header);
                    let buffer = editor.doc().buffer;
                    let offset = buffer.with_untracked(|b| b.offset_of_line(line));
                    editor.cursor().update(|cursor| {
                        cursor.set_offset(
                            offset,
                            CursorAffinity::Forward,
                            false,
                            false,
                        )
                    });
                });
                lapce.settle();
                let (_, out) = in_editor(&lapce, caret_out_of_view);
                let covered = in_editor(&lapce, move |editor| {
                    let cursor = editor.cursor().get_untracked();
                    let row = editor
                        .editor
                        .vline_of_offset(cursor.offset(), cursor.affinity());
                    let view = editor.viewport().get_untracked();
                    let top = row.get() as f64 * 20.0;
                    let is_free = view.y0 == 0.0 || height < header + 20.0;
                    if is_free { 0.0 } else { view.y0 + header - top }
                });
                // A scroll goes by whole pixels, and the view has a part of one.
                if out > 0.5 || covered > 0.5 {
                    let told = format!("{out} out, {covered} under {header}");
                    wrong.push(format!("{wrap}, {height} high, {line}: {told}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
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
