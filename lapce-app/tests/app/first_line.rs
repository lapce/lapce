//! The first line in view stays the first, over an edit above it, another width, and a view that is
//! made anew.

use std::time::Duration;

use floem::{
    kurbo::Vec2,
    reactive::{SignalGet, SignalUpdate, SignalWith},
    views::editor::view::LineInfo,
};
use lapce_app::{
    command::{CommandKind, LapceCommand},
    editor::{
        EditorData,
        location::{EditorLocation, EditorPosition},
        view::after_layout,
    },
    keypress::KeyPressFocus,
    window_tab::{Focus, WindowTabData},
};
use lapce_core::{
    buffer::rope_text::RopeText, command::MoveCommand, cursor::CursorAffinity,
    editor::EditType, selection::Selection,
};

use winit::{
    dpi::PhysicalPosition,
    event::{MouseScrollDelta, ScrollSource, TouchPhase, WindowEvent},
};

use crate::{
    driver::{Fixture, Lapce, bounds, find_node},
    tests::{
        drag, move_pointer, open_confirmed, read_first_tab, resized_window_layout,
        restart, save, turn_wheel, with_first_tab, write_from_outside,
    },
};

/// 200 lines, each other of them wrapped.
fn text() -> String {
    let line = |n: usize| match n % 2 {
        0 => format!("line {n} {}\n", "and more words ".repeat(12)),
        _ => format!("line {n}\n"),
    };
    (0..200).map(line).collect()
}

fn start(wrapped: bool) -> Lapce {
    let style = if wrapped { "editor-width" } else { "none" };
    let settings = format!("[editor]\nwrap-style = \"{style}\"\n");
    let fixture = Fixture::new().file("a.txt", &text()).settings(&settings);
    let mut lapce = Lapce::start(fixture.file("b.txt", &text()));
    resized_window_layout(&mut lapce, 1300, 800);
    open_confirmed(&mut lapce, "a.txt");
    lapce.settle();
    lapce
}

/// The editors of a.txt in the groups, from left to right.
fn editors(tab: &WindowTabData) -> Vec<EditorData> {
    let mut editors: Vec<_> = tab.main_split.editors.with_editors_untracked(|all| {
        let is_of_a = |editor: &&EditorData| {
            let doc = editor.doc();
            editor.editor_tab_id.get_untracked().is_some()
                && doc.content.with_untracked(|content| {
                    content.path().is_some_and(|path| path.ends_with("a.txt"))
                })
        };
        all.values().filter(is_of_a).cloned().collect()
    });
    editors.sort_by(|a, b| {
        let x = |editor: &EditorData| editor.window_origin().get_untracked().x;
        x(a).total_cmp(&x(b))
    });
    editors
}

/// The first line in view of each editor, which byte of it the first row starts with, and how much
/// of that row is above the view.
#[derive(Clone, Debug, PartialEq)]
pub struct Top {
    pub line: String,
    row_starts_at: usize,
    into_row: i64,
}

pub fn top_of(editor: &EditorData) -> Top {
    let y = editor.viewport().get_untracked().y0;
    let config = editor.common.config.get_untracked();
    let height = config.editor.line_height() as f64;
    let lines = editor.screen_lines().get_untracked();
    let row = lines
        .iter_line_info()
        .find(|row| row.vline_y + height > y + 0.5);
    let Some(row) = row else {
        let rows: Vec<_> = lines.iter_line_info().map(|row| row.vline_y).collect();
        panic!(
            "no row at the top: {y} in {:?}, rows {rows:?}",
            editor.viewport().get_untracked()
        );
    };
    let line = row.vline_info.rvline.line;
    let text = editor.editor.rope_text();
    let start = text.offset_of_line(line);
    Top {
        line: text.line_content(line).chars().take(10).collect(),
        row_starts_at: row.vline_info.interval.start - start,
        into_row: (y - row.vline_y).round() as i64,
    }
}

fn tops(lapce: &Lapce) -> Vec<Top> {
    read_first_tab(lapce, |tab| editors(tab).iter().map(top_of).collect())
}

/// Collects what does not stand as it did.
#[derive(Default)]
pub struct Wrong(pub Vec<String>);

impl Wrong {
    /// Each editor shows what the first one showed.
    fn check(&mut self, lapce: &Lapce, before: &Top, count: usize, what: &str) {
        let now = tops(lapce);
        if now != vec![before.clone(); count] {
            self.0.push(format!("{what}: {now:?} for {before:?}"));
        }
    }

    /// The same, for views of another width: a line has its rows elsewhere.
    fn check_line(&mut self, lapce: &Lapce, before: &Top, count: usize, what: &str) {
        let now = tops(lapce);
        let lines: Vec<_> = now.iter().map(|top| &top.line).collect();
        if lines != vec![&before.line; count] {
            self.0.push(format!("{what}: {now:?} for {before:?}"));
        }
    }

    pub fn assert_none(self) {
        assert!(self.0.is_empty(), "{}", self.0.join("\n"));
    }
}

fn top(lapce: &Lapce) -> Top {
    tops(lapce)[0].clone()
}

/// Turns the wheel over the first editor, by steps that lay out each line that is passed.
fn scroll_down(lapce: &mut Lapce) {
    let origin =
        read_first_tab(lapce, |tab| editors(tab)[0].window_origin().get_untracked());
    for _ in 0..12 {
        turn_wheel(lapce, origin.x + 60.0, origin.y + 60.0, 0.0, -2.1);
        lapce.settle();
    }
}

fn edit(lapce: &mut Lapce, at_line: usize, text: &'static str) {
    read_first_tab(lapce, move |tab| {
        let doc = editors(tab)[0].doc();
        let offset = doc.buffer.with_untracked(|b| b.offset_of_line(at_line));
        let at = Selection::caret(offset, CursorAffinity::Backward);
        doc.do_raw_edit(&[(at, text)], EditType::InsertChars);
    });
    lapce.settle();
}

fn over_each_change(wrapped: bool) {
    let mut wrong = Wrong::default();
    let mut lapce = start(wrapped);
    scroll_down(&mut lapce);
    let before = top(&lapce);
    edit(&mut lapce, 3, "one\ntwo\n");
    wrong.check(&lapce, &before, 1, "lines put in above");
    edit(&mut lapce, 3, "x");
    wrong.check(&lapce, &before, 1, "a letter above");
    save(&mut lapce);
    wrong.check(&lapce, &before, 1, "saved");
    let changed =
        read_first_tab(&lapce, |tab| editors(tab)[0].editor.text().to_string());
    write_from_outside(
        &mut lapce,
        "a.txt",
        &format!("first\nsecond\n{changed}last\n"),
    );
    lapce.settle();
    wrong.check(&lapce, &before, 1, "another program's lines above");
    for width in [1000, 1130, 900, 1300] {
        resized_window_layout(&mut lapce, width, 800);
        wrong.check_line(&lapce, &before, 1, &format!("{width} wide"));
    }
    wrong.check(&lapce, &before, 1, "as wide as before");
    wrong.assert_none();
}

pub fn the_first_line_stays_over_a_change_above_it() {
    over_each_change(false);
}

pub fn the_first_line_stays_over_a_change_above_it_where_lines_wrap() {
    over_each_change(true);
}

fn over_new_views(wrapped: bool) {
    let mut wrong = Wrong::default();
    let mut lapce = start(wrapped);
    scroll_down(&mut lapce);
    let before = top(&lapce);
    for direction in ["Vertical", "Horizontal"] {
        lapce.run_command(&format!("Split {direction}"));
        lapce.settle();
        wrong.check_line(&lapce, &before, 2, &format!("split {direction}"));
        lapce.run_command("Split Close");
        lapce.settle();
        wrong.check(&lapce, &before, 1, &format!("closed {direction}"));
    }
    open_confirmed(&mut lapce, "b.txt");
    lapce.run_command("Previous Editor Tab");
    lapce.settle();
    wrong.check(&lapce, &before, 1, "back in front");
    open_confirmed(&mut lapce, "b.txt");
    read_first_tab(&lapce, |tab| {
        editors(tab)[0].cursor().update(|cursor| {
            cursor.set_offset(0, CursorAffinity::Forward, false, false)
        });
    });
    lapce.settle();
    lapce.run_command("Previous Editor Tab");
    lapce.settle();
    if top(&lapce).line != "line 0 and" {
        let now = top(&lapce);
        wrong
            .0
            .push(format!("a caret put at the start meanwhile: {now:?}"));
    }
    scroll_down(&mut lapce);
    let before = top(&lapce);
    let text = lapce.node_bounds("MultilineTextInput");
    for part in [0.95, 0.05] {
        let tab = lapce.node_bounds("Tab \"a.txt\"");
        drag(&mut lapce, tab, text, part);
        wrong.check_line(&lapce, &before, 1, &format!("dropped at {part}"));
    }
    wrong.assert_none();
}

pub fn the_first_line_stays_in_a_view_made_anew() {
    over_new_views(false);
}

pub fn the_first_line_stays_in_a_view_made_anew_where_lines_wrap() {
    over_new_views(true);
}

/// Letters typed in view leave the view, and one typed out of view takes it to the caret.
fn over_letters(wrapped: bool) {
    let mut wrong = Wrong::default();
    let mut lapce = start(wrapped);
    scroll_down(&mut lapce);
    let put_caret = |lapce: &mut Lapce, below_top: usize| {
        read_first_tab(lapce, move |tab| {
            let editor = &editors(tab)[0];
            let lines = editor.screen_lines().get_untracked();
            let row = lines.iter_line_info().nth(below_top).expect("a row");
            let at = row.vline_info.interval.start + 2;
            editor.cursor().update(|cursor| {
                cursor.set_offset(at, CursorAffinity::Forward, false, false)
            });
        });
        lapce.settle();
    };
    lapce.focus_editor();
    scroll_down(&mut lapce);
    put_caret(&mut lapce, 8);
    let before = top(&lapce);
    for typed in ["x", " ", "y", "\n"] {
        lapce.type_text(typed);
        lapce.settle();
        wrong.check(&lapce, &before, 1, &format!("typed {typed:?}"));
    }
    scroll_down(&mut lapce);
    scroll_down(&mut lapce);
    lapce.type_text("z");
    lapce.settle();
    let (view, caret) = read_first_tab(&lapce, |tab| {
        let editor = &editors(tab)[0];
        let offset = editor.cursor().with_untracked(|c| c.offset());
        let row = editor
            .editor
            .vline_of_offset(offset, CursorAffinity::Forward);
        let height = editor.common.config.get_untracked().editor.line_height();
        (
            editor.viewport().get_untracked(),
            (row.get() * height) as f64,
        )
    });
    if caret < view.y0 || caret > view.y1 {
        wrong
            .0
            .push(format!("typed out of view: {caret} not in {view:?}"));
    }
    wrong.assert_none();
}

pub fn the_first_line_stays_over_letters_typed_in_view() {
    over_letters(false);
}

pub fn the_first_line_stays_over_letters_typed_in_view_where_lines_wrap() {
    over_letters(true);
}

/// 300 lines of prose, of 1 to 12 rows each.
fn prose() -> String {
    let line = |n: usize| {
        let words = "words of a long line of prose ".repeat(1 + n * 7 % 12 * 5);
        format!("line {n} {words}\n")
    };
    (0..300).map(line).collect()
}

/// How far the caret's row is out of the view of `editor`.
fn caret_out_of_view(editor: &EditorData) -> f64 {
    let view = editor.viewport().get_untracked();
    let (offset, affinity) = editor
        .cursor()
        .with_untracked(|c| (c.offset(), c.affinity()));
    let height = editor.common.config.get_untracked().editor.line_height();
    let row = editor.editor.vline_of_offset(offset, affinity).get();
    let (y0, y1) = ((row * height) as f64, ((row + 1) * height) as f64);
    (view.y0 - y0).max(y1 - view.y1).max(0.0)
}

fn jump(lapce: &Lapce, line: usize, col: usize) {
    read_first_tab(lapce, move |tab| {
        let editor = &editors(tab)[0];
        let offset = editor.editor.offset_of_line_col(line, col);
        editor.cursor().update(|cursor| {
            cursor.set_offset(offset, CursorAffinity::Forward, false, false)
        });
    });
}

pub fn a_caret_that_jumps_in_wrapped_prose_is_in_view() {
    jump_about(1300, 800);
}

pub fn a_caret_that_jumps_in_wrapped_prose_is_in_a_narrow_and_high_view() {
    jump_about(700, 1600);
}

fn jump_to_line_150(lapce: &mut Lapce, scroll_offset: Option<Vec2>) {
    let path = lapce.fixture.workspace().join("a.txt");
    with_first_tab(lapce, move |tab| {
        let location = EditorLocation {
            path,
            position: Some(EditorPosition::Line(149)),
            scroll_offset,
            ignore_unconfirmed: false,
            same_editor_tab: true,
        };
        tab.main_split.jump_to_location(location, None);
    });
}

fn check_line_150_is_shown(lapce: &mut Lapce) {
    lapce.wait_until_app("the text", |lapce| {
        read_first_tab(lapce, |tab| {
            editors(tab)
                .first()
                .is_some_and(|editor| editor.doc().loaded())
        })
    });
    lapce.settle();
    let (out, line) = read_first_tab(lapce, |tab| {
        let editor = editors(tab).pop().unwrap();
        let offset = editor.cursor().with_untracked(|c| c.offset());
        (
            caret_out_of_view(&editor),
            editor.editor.line_of_offset(offset),
        )
    });
    assert_eq!((out, line), (0.0, 149));
}

fn with_prose(wrap_style: &str) -> Lapce {
    let settings = format!("[editor]\nwrap-style = \"{wrap_style}\"\n");
    let fixture = Fixture::new().file("a.txt", &prose()).settings(&settings);
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, 1300, 800);
    lapce
}

/// The caret is shown before the editor has a width.
pub fn a_file_of_wrapped_prose_opened_at_a_line_shows_it() {
    let mut lapce = with_prose("editor-width");
    jump_to_line_150(&mut lapce, None);
    check_line_150_is_shown(&mut lapce);
}

/// The text of `a.txt` is there, and no editor has it.
fn loaded_prose(wrap_style: &str) -> Lapce {
    let mut lapce = with_prose(wrap_style);
    let path = lapce.fixture.workspace().join("a.txt");
    let its_path = path.clone();
    with_first_tab(&mut lapce, move |tab| {
        tab.main_split.get_doc(path, None);
    });
    lapce.wait_until_app("the text", move |lapce| {
        let path = its_path.clone();
        read_first_tab(lapce, move |tab| {
            tab.main_split.get_doc(path, None).0.loaded()
        })
    });
    lapce
}

/// The caret is at its line before the editor has a view.
pub fn a_file_that_is_loaded_and_opened_at_a_line_shows_it() {
    let mut lapce = loaded_prose("editor-width");
    jump_to_line_150(&mut lapce, None);
    check_line_150_is_shown(&mut lapce);
}

pub fn a_file_opened_at_a_place_of_the_scroll_goes_there() {
    let mut lapce = loaded_prose("none");
    jump_to_line_150(&mut lapce, Some(Vec2::new(0.0, 400.0)));
    lapce.settle();
    let shown =
        read_first_tab(&lapce, |tab| editors(tab)[0].viewport().get_untracked().y0);
    assert_eq!(shown, 400.0);
}

/// The place is of when the rows above it were known, and is another line's now.
pub fn a_jump_back_in_wrapped_text_shows_its_caret() {
    let mut lapce = loaded_prose("editor-width");
    jump_to_line_150(&mut lapce, Some(Vec2::new(0.0, 5000.0)));
    check_line_150_is_shown(&mut lapce);
}

pub fn a_file_shown_beside_and_opened_at_a_line_shows_it() {
    let settings = "[editor]\nwrap-style = \"editor-width\"\n";
    let fixture = Fixture::new()
        .file("a.txt", &prose())
        .file("b.txt", "beside\n")
        .settings(settings);
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, 1500, 800);
    for name in ["a.txt", "b.txt"] {
        open_confirmed(&mut lapce, name);
        lapce.settle();
    }
    lapce.press_command_key("\\", &[]);
    lapce.settle();
    with_first_tab(&mut lapce, |tab| {
        let tab_of_a = editors(tab)[0].editor_tab_id.get_untracked().unwrap();
        let tabs = tab.main_split.editor_tabs.get_untracked();
        tabs[&tab_of_a].update(|tab| tab.active = 0);
        let beside = tabs.keys().find(|id| **id != tab_of_a).copied();
        tab.main_split.active_editor_tab.set(beside);
    });
    lapce.settle();
    jump_to_line_150(&mut lapce, None);
    lapce.settle();
    let views = read_first_tab(&lapce, |tab| {
        let y0 = |editor: &EditorData| editor.viewport().get_untracked().y0;
        editors(tab).iter().map(y0).collect::<Vec<_>>()
    });
    assert_eq!((views.len(), views[0]), (2, 0.0), "the one beside stays");
    check_line_150_is_shown(&mut lapce);
}

/// Where the caret is out of view after each `step` in prose, with a settle between them.
fn out_after(
    text: &str,
    (width, height): (u32, u32),
    count: usize,
    step: impl Fn(&mut Lapce, usize),
) -> Vec<String> {
    let settings = "[editor]\nwrap-style = \"editor-width\"\n";
    let fixture = Fixture::new().file("a.txt", text).settings(settings);
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, width, height);
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    lapce.settle();
    let mut wrong = Vec::new();
    for n in 0..count {
        step(&mut lapce, n);
        lapce.settle();
        let out = read_first_tab(&lapce, |tab| caret_out_of_view(&editors(tab)[0]));
        if out > 0.5 {
            wrong.push(format!("step {n}: {out}"));
        }
    }
    wrong
}

/// The lines above the caret's own are in view with it, though its own is higher than they leave
/// room for.
pub fn a_caret_that_jumps_into_a_long_line_is_in_a_high_view() {
    let line = |n: usize| format!("line {n} {}\n", "and more words ".repeat(500));
    let text: String = (0..300).map(line).collect();
    let wrong = out_after(&text, (1300, 1600), 12, |lapce, n| {
        jump(lapce, n * 53 % 300, [0, 3, 150, 900][n % 4]);
    });
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn pages_through_prose(height: u32) {
    let wrong = out_after(&prose(), (1300, height), 7 * 11, |lapce, n| {
        let lines = [150, 60, 250, 90, 200, 299, 120];
        match n % 11 {
            0 => jump(lapce, lines[n / 11], 0),
            1..=5 => lapce.press_key("PageUp", &[]),
            _ => lapce.press_key("PageDown", &[]),
        }
    });
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

pub fn a_caret_that_goes_by_pages_in_wrapped_prose_is_in_view() {
    pages_through_prose(800);
}

pub fn a_caret_that_goes_by_pages_in_wrapped_prose_is_in_a_high_view() {
    pages_through_prose(1300);
}

fn jump_about(width: u32, height: u32) {
    let settings = "[editor]\nwrap-style = \"editor-width\"\n";
    let fixture = Fixture::new().file("a.txt", &prose()).settings(settings);
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, width, height);
    open_confirmed(&mut lapce, "a.txt");
    lapce.settle();
    let mut wrong = Vec::new();
    for (line, col) in [
        (150, 0),
        (20, 9),
        (280, 1),
        (5, 0),
        (90, 700),
        (299, 0),
        (200, 0),
        (47, 3),
        (190, 900),
        (120, 0),
        (0, 0),
        (299, 9),
    ] {
        jump(&lapce, line, col);
        lapce.settle();
        let (out, y0) = read_first_tab(&lapce, |tab| {
            let editor = &editors(tab)[0];
            (
                caret_out_of_view(editor),
                editor.viewport().get_untracked().y0,
            )
        });
        if out > 0.5 {
            wrong.push(format!("line {line}: {out} out of the view at {y0}"));
        }
        // Nothing goes on moving it.
        lapce.settle();
        let later = read_first_tab(&lapce, |tab| {
            editors(tab)[0].viewport().get_untracked().y0
        });
        if later != y0 {
            wrong.push(format!("line {line}: from {y0} on to {later}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The scroll after the one letter is not yet told when the lines are laid out for it.
pub fn the_first_line_stays_over_each_letter_above_it_at_many_places() {
    let line = |n: usize| match n % 3 {
        0 => format!("line {n}\n"),
        _ => format!("line {n} {}\n", "and more words ".repeat(12 + n % 7 * 8)),
    };
    let text: String = (0..200).map(line).collect();
    let settings =
        "[editor]\nwrap-style = \"editor-width\"\nsticky-header = false\n";
    let fixture = Fixture::new().file("a.txt", &text).settings(settings);
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, 1300, 800);
    open_confirmed(&mut lapce, "a.txt");
    lapce.settle();
    let origin = read_first_tab(&lapce, |tab| {
        editors(tab)[0].window_origin().get_untracked()
    });
    let mut wrong = Wrong::default();
    for step in 0..80 {
        let by = if step % 4 == 3 { 2.3 } else { -1.7 };
        turn_wheel(&lapce, origin.x + 60.0, origin.y + 60.0, 0.0, by);
        lapce.settle();
        let before = top(&lapce);
        for n in 0..2 {
            edit(&mut lapce, 0, "x");
            wrong.check(&lapce, &before, 1, &format!("step {step}, letter {n}"));
        }
    }
    wrong.assert_none();
}

/// The text is wrapped behind another tab as it was in front.
pub fn a_wrapped_file_keeps_its_rows_behind_another_tab() {
    let mut lapce = start(true);
    let place = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let editor = editors(tab).remove(0);
            for line in 0..200 {
                editor.editor.text_layout(line);
            }
            let width = editor.viewport().get_untracked().width();
            (editor.drawn_rows(), width)
        })
    };
    let before = place(&lapce);
    assert!(before.0 > 250, "{before:?}");
    for n in 0..5 {
        open_confirmed(&mut lapce, "b.txt");
        assert_eq!(place(&lapce), before, "behind, {n}");
        open_confirmed(&mut lapce, "a.txt");
        assert_eq!(place(&lapce), before, "in front, {n}");
    }
}

/// All lines are laid out anew, and once more while the view goes back to its line.
pub fn the_first_line_stays_when_all_lines_are_laid_out_anew_twice() {
    let line = |n: usize| match n % 3 {
        0 => format!("line {n}\n"),
        _ => format!("line {n} {}\n", "and more words ".repeat(12 + n % 7 * 8)),
    };
    let text: String = (0..200).map(line).collect();
    let settings =
        "[editor]\nwrap-style = \"editor-width\"\nsticky-header = false\n";
    let fixture = Fixture::new().file("a.txt", &text).settings(settings);
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, 1300, 800);
    open_confirmed(&mut lapce, "a.txt");
    lapce.settle();
    let origin = read_first_tab(&lapce, |tab| {
        editors(tab)[0].window_origin().get_untracked()
    });
    let mut wrong = Wrong::default();
    for step in 0..56 {
        let by = if step % 4 == 3 { 2.3 } else { -1.7 };
        turn_wheel(&lapce, origin.x + 60.0, origin.y + 60.0, 0.0, by);
        lapce.settle();
        let before = top(&lapce);
        let count = step % 7;
        for count in [count, 1] {
            read_first_tab(&lapce, move |tab| {
                let editor = editors(tab).remove(0);
                after_layouts(editor, count, |editor| {
                    editor.doc().init_diagnostics()
                });
            });
        }
        lapce.settle();
        wrong.check(&lapce, &before, 1, &format!("step {step}, after {count}"));
    }
    wrong.assert_none();
}

/// Runs `f` after so many layouts, or looks at what is laid out.
fn after_layouts(
    editor: EditorData,
    count: usize,
    f: impl FnOnce(&EditorData) + 'static,
) {
    let of = editor.clone();
    after_layout(&editor, move || match count {
        0 => f(&of),
        _ => after_layouts(of, count - 1, f),
    });
}

/// Something lays a wrapped line above the view out, or has all lines laid out anew, at any time
/// while the view goes back to its line after an edit.
pub fn the_first_line_stays_whenever_the_rows_above_it_change() {
    let mut wrong = Wrong::default();
    let mut lapce = start(true);
    scroll_down(&mut lapce);
    let before = top(&lapce);
    for lays_out in [true, false] {
        for count in 0..12 {
            read_first_tab(&lapce, move |tab| {
                let editor = editors(tab).remove(0);
                let doc = editor.doc();
                let offset = doc.buffer.with_untracked(|b| b.offset_of_line(3));
                let at = Selection::caret(offset, CursorAffinity::Backward);
                doc.do_raw_edit(&[(at, "x")], EditType::InsertChars);
                after_layouts(editor, count, move |editor| {
                    if lays_out {
                        let first = editor.screen_lines().get_untracked().lines[0];
                        for line in first.line - 4..first.line {
                            editor.editor.text_layout(line);
                        }
                    } else {
                        editor.doc().init_diagnostics();
                    }
                });
            });
            lapce.settle();
            let what = if lays_out { "laid out" } else { "all anew" };
            wrong.check(&lapce, &before, 1, &format!("{what} after {count}"));
        }
    }
    wrong.assert_none();
}

/// As the sticky header does, for the lines it paints.
pub fn the_first_line_stays_when_a_line_right_above_it_is_laid_out() {
    let line = |n: usize| match n % 3 {
        0 => format!("line {n}\n"),
        _ => format!("line {n} {}\n", "and more words ".repeat(60)),
    };
    let text: String = (0..200).map(line).collect();
    let settings =
        "[editor]\nwrap-style = \"editor-width\"\nsticky-header = false\n";
    let fixture = Fixture::new().file("a.txt", &text).settings(settings);
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, 1300, 800);
    open_confirmed(&mut lapce, "a.txt");
    lapce.settle();
    let mut wrong = Wrong::default();
    let origin = read_first_tab(&lapce, |tab| {
        editors(tab)[0].window_origin().get_untracked()
    });
    for step in 0..48 {
        let above = 1 + step % 4;
        turn_wheel(&lapce, origin.x + 60.0, origin.y + 60.0, 0.0, -1.3);
        lapce.settle();
        // The layouts go, so that all lines above are of one row again.
        edit(&mut lapce, 3, "x");
        let before = top(&lapce);
        read_first_tab(&lapce, move |tab| {
            let editor = &editors(tab)[0];
            let first = editor.screen_lines().get_untracked().lines[0].line;
            editor.editor.text_layout(first.saturating_sub(above));
        });
        lapce.settle();
        wrong.check(&lapce, &before, 1, &format!("{above} above, step {step}"));
    }
    wrong.assert_none();
}

/// How far the rows in view that were there before have gone down since.
fn moved(before: &[(usize, usize, f64)], now: &[(usize, usize, f64)]) -> Vec<f64> {
    let is_same =
        |a: &(usize, usize, f64), b: &(usize, usize, f64)| (a.0, a.1) == (b.0, b.1);
    let mut moves: Vec<_> = before
        .iter()
        .filter_map(|a| Some(now.iter().find(|b| is_same(a, b))?.2 - a.2))
        .map(|by| by.round())
        .collect();
    moves.dedup();
    moves
}

#[derive(Clone, Copy)]
enum Turn {
    /// One of a mouse's wheel.
    Notch,
    /// So many pixels on a touchpad.
    Swipe(f64),
}

/// Turns the wheel up from the end of a file of long lines, one time after the other, and claims
/// that what is in view goes down by what the wheel says. `answers` is what comes after each.
fn wheel_up_from_the_end(name: &str, turn: Turn, answers: fn(&EditorData)) {
    let settings = "[editor]\nwrap-style = \"editor-width\"\n";
    let fixture = Fixture::new().file(name, &long_code()).settings(settings);
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, 1000, 800);
    open_confirmed(&mut lapce, name);
    lapce.settle();
    let editor =
        |tab: &WindowTabData| tab.main_split.active_editor.get_untracked().unwrap();
    read_first_tab(&lapce, move |tab| {
        let command = LapceCommand {
            kind: CommandKind::Move(MoveCommand::DocumentEnd),
            data: None,
        };
        editor(tab).run_command(&command, None, Default::default());
    });
    lapce.settle();
    let rows = |lapce: &Lapce| {
        read_first_tab(lapce, move |tab| {
            let editor = editor(tab);
            let view = editor.viewport().get_untracked();
            let lines = editor.screen_lines().get_untracked();
            let row = |info: LineInfo| {
                let row = info.vline_info.rvline;
                (row.line, row.line_index, info.vline_y - view.y0)
            };
            lines.iter_line_info().map(row).collect::<Vec<_>>()
        })
    };
    let origin = read_first_tab(&lapce, move |tab| {
        editor(tab).window_origin().get_untracked()
    });
    let (delta, source, expected) = match turn {
        Turn::Notch => (
            MouseScrollDelta::LineDelta(0.0, 1.0),
            ScrollSource::Wheel,
            None,
        ),
        Turn::Swipe(by) => {
            let up = MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, by));
            (up, ScrollSource::Unknown, Some(by))
        }
    };
    let mut wrong = Vec::new();
    let mut way = expected;
    for turn in 0..60 {
        let before = rows(&lapce);
        move_pointer(&lapce, origin.x + 100.0, origin.y + 100.0);
        lapce.with_headless(move |lapce| {
            let window = lapce.app.windows()[0];
            lapce.app.send_window_event(
                window,
                WindowEvent::MouseWheel {
                    device_id: None,
                    delta,
                    phase: TouchPhase::Moved,
                    source,
                },
            );
            for _ in 0..60 {
                lapce.app.advance_clock(Duration::from_millis(16));
            }
        });
        lapce.settle();
        for when in ["turned", "answered"] {
            let by = moved(&before, &rows(&lapce));
            // The first notch goes through lines that are laid out.
            let way = *way.get_or_insert_with(|| by[0]);
            if by != [way] {
                wrong.push(format!("{when} {turn}: {by:?} for {way}"));
            }
            read_first_tab(&lapce, move |tab| answers(&editor(tab)));
            lapce.settle();
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    assert!(way.is_some_and(|way| way > 10.0), "{way:?}");
}

fn long_code() -> String {
    let line = |n: usize| match n % 12 {
        0 => format!("fn number_{n}() {{\n"),
        11 => "}\n".to_string(),
        _ => format!("    let v{n} = {};\n", "some_name + ".repeat(30) + "1"),
    };
    (0..240).map(line).collect()
}

pub fn a_touchpad_goes_up_through_wrapped_lines() {
    wheel_up_from_the_end("a.txt", Turn::Swipe(20.0), |_| ());
}

/// Each step comes to several lines that were not laid out.
pub fn a_long_swipe_goes_up_through_wrapped_lines() {
    wheel_up_from_the_end("a.txt", Turn::Swipe(150.0), |_| ());
}

pub fn a_wheel_goes_up_through_wrapped_lines() {
    wheel_up_from_the_end("a.txt", Turn::Notch, |_| ());
}

/// All lines are laid out anew after each turn, as with what a language server answers.
pub fn a_touchpad_goes_up_through_wrapped_code_that_gets_its_colours() {
    wheel_up_from_the_end("a.rs", Turn::Swipe(20.0), |editor| {
        editor.doc().init_diagnostics()
    });
}

/// A click on another file has the editor show that one, from its start, and hold its lines.
pub fn another_file_in_an_editor_holds_its_own_first_line() {
    let text = |name: &str| text().replace("line", name);
    let fixture = Fixture::new()
        .file("a.txt", &text("a"))
        .file("b.txt", &text("b"));
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, 1300, 800);
    let active = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            (editor.id(), top_of(&editor).line)
        })
    };
    let go_down = |lapce: &mut Lapce| {
        read_first_tab(lapce, |tab| {
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            editor.scroll_to().set(Some(Vec2::new(0.0, 1000.0)));
        });
        lapce.settle();
        active(lapce).1
    };
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    go_down(&mut lapce);
    let editor = active(&lapce).0;
    lapce.click_node("Label value=\"b.txt\"");
    lapce.settle();
    assert_eq!(active(&lapce), (editor, "b 0 and mo".to_string()));
    let first = go_down(&mut lapce);
    let changed = format!("first\nsecond\n{}", text("b"));
    write_from_outside(&mut lapce, "b.txt", &changed);
    lapce.settle();
    assert_eq!(active(&lapce).1, first);
}

/// The caret is in view all the time, but not while a new view still gets its size.
pub fn a_view_at_the_top_stays_there_when_it_is_split() {
    let mut lapce = start(false);
    read_first_tab(&lapce, |tab| {
        let editor = &editors(tab)[0];
        let offset = editor
            .doc()
            .buffer
            .with_untracked(|buffer| buffer.offset_of_line(4));
        editor.cursor().update(|cursor| {
            cursor.set_offset(offset, CursorAffinity::Forward, false, false)
        });
    });
    lapce.settle();
    let first = top(&lapce);
    assert_eq!(first.line, "line 0 and");
    let mut wrong = Wrong::default();
    for height in [800, 700, 600, 500] {
        resized_window_layout(&mut lapce, 1300, height);
        wrong.check(&lapce, &first, 1, &format!("{height} high"));
        for direction in ["Horizontal", "Vertical"] {
            lapce.run_command(&format!("Split {direction}"));
            lapce.settle();
            let what = format!("{height} high, split {direction}");
            wrong.check(&lapce, &first, 2, &what);
            lapce.run_command("Split Close");
            lapce.settle();
            wrong.check(&lapce, &first, 1, &format!("{what} and closed"));
        }
    }
    wrong.assert_none();
}

/// Such a letter took the layouts, the view then began inside of a wrapped line, and the line after
/// that one got its layout while the window was being laid out, where no view can be made.
pub fn letters_go_in_at_the_end_of_a_text_whose_lines_wrap() {
    let line = |n: usize| format!("line {n} {}\n", "and more words ".repeat(24));
    let text: String = (0..100).map(line).collect();
    let settings = "[editor]\nwrap-style = \"editor-width\"\n";
    let fixture = Fixture::new().file("a.txt", &text).settings(settings);
    let mut lapce = Lapce::start(fixture);
    for (width, height) in [(1300, 800), (900, 700), (1100, 700)] {
        resized_window_layout(&mut lapce, width, height);
        open_confirmed(&mut lapce, "a.txt");
        read_first_tab(&lapce, |tab| {
            let editor = &editors(tab)[0];
            let end = editor.doc().buffer.with_untracked(|buffer| buffer.len());
            editor.cursor().update(|cursor| {
                cursor.set_offset(end, CursorAffinity::Backward, false, false)
            });
        });
        lapce.settle();
        for _ in 0..5 {
            lapce.type_text("a");
            lapce.settle();
        }
    }
    let typed =
        read_first_tab(&lapce, |tab| editors(tab)[0].editor.text().to_string());
    assert_eq!(typed, format!("{text}{}", "a".repeat(15)));
}

/// How far each editor of a.txt is scrolled sideways, from the start of its text.
fn across(lapce: &Lapce) -> Vec<f64> {
    read_first_tab(lapce, |tab| {
        let x = |editor: &EditorData| editor.viewport().get_untracked().x0;
        editors(tab).iter().map(x).collect()
    })
}

/// Puts the caret 20 letters into a line, so that a view need not begin at the text's start to show
/// it.
fn put_caret_into_line(lapce: &mut Lapce, line: usize) {
    read_first_tab(lapce, move |tab| {
        let editor = &editors(tab)[0];
        let offset = editor.editor.offset_of_line_col(line, 20);
        editor.cursor().update(|cursor| {
            cursor.set_offset(offset, CursorAffinity::Forward, false, false)
        });
    });
    lapce.settle();
}

pub fn a_view_scrolled_sideways_stays_there_over_an_edit_above_it() {
    let mut lapce = start(false);
    resized_window_layout(&mut lapce, 900, 800);
    put_caret_into_line(&mut lapce, 40);
    turn_wheel(&lapce, 600.0, 180.0, -1.0, 0.0);
    lapce.settle();
    let before = across(&lapce);
    assert!(before[0] > 20.0, "{before:?}");
    let first = top(&lapce);
    read_first_tab(&lapce, |tab| {
        let caret = Selection::region(0, 0, CursorAffinity::Backward);
        let doc = editors(tab)[0].doc();
        doc.do_raw_edit(&[(caret, "one more\n")], EditType::InsertChars);
    });
    lapce.settle();
    assert_eq!(top(&lapce), first);
    assert_eq!(across(&lapce), before);
}

/// Closes a.txt, whose tab is behind another then if `behind`, and opens it again.
fn open_again(lapce: &mut Lapce, behind: bool) {
    if behind {
        lapce.click_node("Label value=\"b.txt\"");
        lapce.settle();
    }
    let (x, y, w, h) = lapce.node_bounds("Tab \"a.txt\"");
    lapce.click_at_with("middle", x + w / 2.0, y + h / 2.0);
    lapce.settle();
    assert!(across(lapce).is_empty(), "a.txt is closed");
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
}

/// A tab that is behind has no place in view, and none is known at its close.
pub fn a_file_closed_behind_another_tab_opens_at_its_start() {
    let mut lapce = start(false);
    resized_window_layout(&mut lapce, 900, 800);
    put_caret_into_line(&mut lapce, 0);
    let before = across(&lapce);
    open_again(&mut lapce, true);
    assert_eq!(across(&lapce), before);
}

pub fn an_editor_scrolled_sideways_is_split_there() {
    let mut lapce = start(false);
    resized_window_layout(&mut lapce, 1200, 800);
    put_caret_into_line(&mut lapce, 0);
    turn_wheel(&lapce, 600.0, 180.0, -1.0, 0.0);
    lapce.settle();
    let before = across(&lapce);
    assert!(before[0] > 20.0, "{before:?}");
    lapce.run_command("Split Vertical");
    lapce.settle();
    assert_eq!(across(&lapce), [before[0]; 2]);
}

pub fn a_file_closed_while_scrolled_sideways_opens_there() {
    let mut lapce = start(false);
    resized_window_layout(&mut lapce, 900, 800);
    put_caret_into_line(&mut lapce, 0);
    turn_wheel(&lapce, 600.0, 180.0, -1.0, 0.0);
    lapce.settle();
    let before = across(&lapce);
    assert!(before[0] > 20.0, "{before:?}");
    open_again(&mut lapce, false);
    assert_eq!(across(&lapce), before);
}

/// The first line is far down, where the view goes only once it is laid out.
pub fn a_view_far_down_scrolled_sideways_is_split_there() {
    let mut lapce = start(false);
    resized_window_layout(&mut lapce, 1200, 800);
    put_caret_into_line(&mut lapce, 40);
    turn_wheel(&lapce, 600.0, 180.0, -1.0, 0.0);
    lapce.settle();
    let before = across(&lapce);
    assert!(before[0] > 20.0, "{before:?}");
    let first = top(&lapce);
    for direction in ["Vertical", "Horizontal"] {
        lapce.run_command(&format!("Split {direction}"));
        lapce.settle();
        let now = across(&lapce);
        assert!(now.iter().all(|x| *x == before[0]), "{now:?}, {before:?}");
        assert_eq!(top(&lapce), first, "{direction}");
    }
}

pub fn a_file_closed_far_down_and_scrolled_sideways_opens_there() {
    let mut lapce = start(false);
    resized_window_layout(&mut lapce, 900, 800);
    put_caret_into_line(&mut lapce, 40);
    turn_wheel(&lapce, 600.0, 180.0, -1.0, 0.0);
    lapce.settle();
    let before = across(&lapce);
    assert!(before[0] > 20.0, "{before:?}");
    let first = top(&lapce);
    open_again(&mut lapce, false);
    assert_eq!(top(&lapce), first);
    assert_eq!(across(&lapce), before);
}

/// Shows a.txt far down and to the side, in a tab that takes the next file from the explorer.
fn far_down_and_beside_in_a_tab_for_the_next() -> Lapce {
    let settings = "[editor]\nwrap-style = \"none\"\n";
    let fixture = Fixture::new().file("a.txt", &text()).settings(settings);
    let mut lapce = Lapce::start(fixture.file("b.txt", &text()));
    resized_window_layout(&mut lapce, 900, 800);
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    put_caret_into_line(&mut lapce, 40);
    turn_wheel(&lapce, 600.0, 180.0, -1.0, 0.0);
    lapce.settle();
    let before = across(&lapce);
    assert!(before[0] > 20.0, "{before:?}");
    lapce
}

pub fn a_file_that_comes_back_into_its_tab_is_scrolled_sideways_there() {
    let mut lapce = far_down_and_beside_in_a_tab_for_the_next();
    let (before, first) = (across(&lapce), top(&lapce));
    lapce.click_node("Label value=\"b.txt\"");
    lapce.settle();
    assert!(across(&lapce).is_empty(), "b.txt has the tab");
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    assert_eq!((across(&lapce), top(&lapce)), (before, first));
}

pub fn a_jump_back_into_another_files_tab_is_scrolled_sideways_there() {
    let mut lapce = far_down_and_beside_in_a_tab_for_the_next();
    let (before, first) = (across(&lapce), top(&lapce));
    lapce.click_node("Label value=\"b.txt\"");
    lapce.settle();
    read_first_tab(&lapce, |tab| tab.main_split.jump_location_backward(false));
    lapce.settle();
    assert_eq!((across(&lapce), top(&lapce)), (before, first));
}

pub fn a_file_scrolled_sideways_far_down_is_there_after_a_restart() {
    let mut lapce = far_down_and_beside_in_a_tab_for_the_next();
    let (before, first) = (across(&lapce), top(&lapce));
    lapce.close_the_last_window_by_request();
    let lapce = restart(lapce);
    assert_eq!((across(&lapce), top(&lapce)), (before, first));
}

/// It is no first line of a view that is new.
pub fn a_view_that_jumped_sideways_does_not_go_back_at_the_next_edit() {
    let mut lapce = far_down_and_beside_in_a_tab_for_the_next();
    lapce.click_node("Label value=\"b.txt\"");
    lapce.settle();
    read_first_tab(&lapce, |tab| tab.main_split.jump_location_backward(false));
    lapce.settle();
    let first = top(&lapce);
    read_first_tab(&lapce, |tab| {
        let editor = &editors(tab)[0];
        editor.go_to_position(
            EditorPosition::Line(41),
            Some(Vec2::new(30.0, editor.viewport().get_untracked().y0)),
            None,
        );
    });
    lapce.settle();
    turn_wheel(&lapce, 600.0, 180.0, 1.0, 0.0);
    lapce.settle();
    let before = across(&lapce);
    assert_ne!(before[0], 30.0);
    edit(&mut lapce, 0, "one more\n");
    assert_eq!((across(&lapce), top(&lapce)), (before, first));
}

/// Nor is it one of a view that was scrolled since its file was read.
pub fn a_view_that_was_scrolled_and_jumped_does_not_go_back_at_the_next_edit() {
    let mut lapce = start(false);
    resized_window_layout(&mut lapce, 900, 800);
    put_caret_into_line(&mut lapce, 40);
    turn_wheel(&lapce, 600.0, 180.0, -2.0, 0.0);
    lapce.settle();
    let first = top(&lapce);
    read_first_tab(&lapce, |tab| {
        let editor = &editors(tab)[0];
        editor.go_to_position(
            EditorPosition::Line(41),
            Some(Vec2::new(30.0, editor.viewport().get_untracked().y0)),
            None,
        );
    });
    lapce.settle();
    turn_wheel(&lapce, 600.0, 180.0, 1.0, 0.0);
    lapce.settle();
    let before = across(&lapce);
    assert_ne!(before[0], 30.0);
    edit(&mut lapce, 0, "one more\n");
    assert_eq!((across(&lapce), top(&lapce)), (before, first));
}

/// The lines a new view shows can be laid out for the first time while the window is laid out, and
/// their rows then change what is in view.
pub fn a_view_at_the_end_of_wrapped_text_is_split() {
    let mut lapce = start(true);
    turn_wheel(&lapce, 600.0, 180.0, 0.0, -400.0);
    lapce.settle();
    for panes in 2..6 {
        lapce.press_command_key("\\", &[]);
        lapce.settle();
        let shown = read_first_tab(&lapce, |tab| editors(tab).len());
        assert_eq!(shown, panes);
    }
}

/// The last line stood first with room below it, and there is none now: the view ends with it.
pub fn an_edit_above_the_end_of_wrapped_text_leaves_the_view() {
    let settings = "[editor]\nwrap-style = \"editor-width\"\nsticky-header = false\nscroll-beyond-last-line = true\n";
    let fixture = Fixture::new().file("a.txt", &prose()).settings(settings);
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, 700, 800);
    open_confirmed(&mut lapce, "a.txt");
    lapce.settle();
    for _ in 0..200 {
        turn_wheel(&lapce, 500.0, 200.0, 0.0, -50.0);
        lapce.settle();
    }
    let file = lapce.fixture.profile().join("config/settings.toml");
    let set = std::fs::read_to_string(&file).unwrap();
    let set = set.replace("last-line = true", "last-line = false");
    std::fs::write(&file, set).unwrap();
    read_first_tab(&lapce, |tab| tab.reload_config());
    lapce.settle();
    let shown = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let editor = &editors(tab)[0];
            let y0 = editor.viewport().get_untracked().y0;
            let lines = editor.screen_lines().get_untracked();
            let row = lines.iter_line_info().find(|row| row.vline_y >= y0);
            let row = row.unwrap().vline_info.rvline;
            (editor.editor.last_line() - row.line, row.line_index)
        })
    };
    let before = shown(&lapce);
    assert!(
        before.0 > 0,
        "the last line is not the first one: {before:?}"
    );
    for _ in 0..3 {
        read_first_tab(&lapce, |tab| {
            let doc = editors(tab)[0].doc();
            let edit = (Selection::caret(0, CursorAffinity::Backward), "new\n");
            doc.do_raw_edit(&[edit], EditType::Other);
        });
        lapce.settle();
        assert_eq!(shown(&lapce), before);
    }
}

/// Rows of the lines above the view are not known in a new view, and it lays out some on its way.
pub fn a_view_deep_in_wrapped_text_is_split_at_its_first_line() {
    let line = |n: usize| {
        format!(
            "u{n:06} {}\n",
            "words that go on and on ".repeat(1 + n * 7 % 16)
        )
    };
    let text: String = (0..1200).map(line).collect();
    let settings = "[editor]\nwrap-style = \"wrap-width\"\nwrap-width = 339\nfont-size = 21\nsticky-header = false\n";
    let fixture = Fixture::new().file("a.txt", &text).settings(settings);
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, 1500, 950);
    open_confirmed(&mut lapce, "a.txt");
    lapce.settle();
    let mut wrong = Wrong::default();
    for line in [428, 1110, 60, 777, 1105] {
        jump(&lapce, line, 3);
        lapce.settle();
        for wheel in [-3.0, 2.0] {
            turn_wheel(&lapce, 600.0, 180.0, 0.0, wheel);
            lapce.settle();
            let before = top(&lapce);
            lapce.press_command_key("\\", &[]);
            lapce.settle();
            wrong.check(&lapce, &before, 2, &format!("{line} {wheel}"));
            lapce.press_command_key("w", &[]);
            lapce.settle();
        }
    }
    wrong.assert_none();
}

/// The caret and the view's place of each editor of `a.txt`, from the left.
fn places(lapce: &Lapce) -> Vec<(usize, f64)> {
    read_first_tab(lapce, |tab| {
        let place = |editor: &EditorData| {
            let caret = editor.cursor().with_untracked(|c| c.offset());
            (caret, editor.viewport().get_untracked().y0)
        };
        editors(tab).iter().map(place).collect()
    })
}

/// The place kept from when a file was closed is for an editor that is made anew.
pub fn a_file_that_is_open_and_is_opened_again_keeps_its_place() {
    let mut lapce = start(false);
    // The list of open editors has the name as well.
    let click = |lapce: &mut Lapce| {
        let outline = lapce.snapshot();
        let item = find_node(&outline, "TreeItem \"a.txt\"").and_then(bounds);
        let (x, y, _, height) = item.unwrap();
        lapce.click_at(x + 80.0, y + height / 2.0);
        lapce.settle();
    };
    jump(&lapce, 20, 0);
    lapce.settle();
    let kept = places(&lapce);
    lapce.press_command_key("w", &[]);
    lapce.settle();
    assert_eq!(places(&lapce), []);
    click(&mut lapce);
    assert_eq!(places(&lapce), kept, "opened anew");

    jump(&lapce, 150, 3);
    lapce.settle();
    let place = places(&lapce);
    assert!(place[0].1 > kept[0].1 + 1000.0, "{place:?}, {kept:?}");
    click(&mut lapce);
    assert_eq!(places(&lapce), place, "from the explorer");
    lapce.run_command("Go To File");
    lapce.type_text("a.txt");
    lapce.wait_for("the file", |o| o.contains("a.txt"));
    lapce.settle();
    lapce.press_key("Enter", &[]);
    lapce.settle();
    assert_eq!(places(&lapce), place, "from the palette");
    let is_focused = read_first_tab(&lapce, |tab| {
        tab.common.focus.get_untracked() == Focus::Workbench
    });
    assert!(is_focused, "the editor has the focus");
}

/// The view is deep in a line that is higher than it, and little text is below.
pub fn an_edit_above_the_view_in_a_line_higher_than_it_leaves_the_view() {
    let line = |(n, count)| format!("line {n} {}", "and more words ".repeat(count));
    let counts = [290, 112, 83, 61, 1, 67].into_iter().enumerate();
    let text = counts.map(line).collect::<Vec<_>>().join("\n");
    let settings = "[editor]\nwrap-style = \"editor-width\"\n\
                    scroll-beyond-last-line = false\nsticky-header = false\n";
    let fixture = Fixture::new().file("a.txt", &text);
    let mut lapce = Lapce::start(fixture.settings(settings));
    resized_window_layout(&mut lapce, 1300, 600);
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    let origin = read_first_tab(&lapce, |tab| {
        editors(tab)[0].window_origin().get_untracked()
    });
    turn_wheel(&lapce, origin.x + 60.0, origin.y + 60.0, 0.0, -17.7);
    lapce.settle();
    let view_top = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| editors(tab)[0].viewport().get_untracked().y0)
    };
    let before = view_top(&lapce);
    assert!(before > 600.0, "deep in the first line, not at {before}");
    read_first_tab(&lapce, |tab| {
        let at = Selection::caret(1678, CursorAffinity::Backward);
        editors(tab)[0]
            .doc()
            .do_raw_edit(&[(at, "y\n")], EditType::Other);
    });
    lapce.settle();
    let moved = (view_top(&lapce) - before).abs();
    // The rows after the break can be one more or one less.
    assert!(moved < 40.0, "from {before} to {}", view_top(&lapce));
}
