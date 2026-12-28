//! What a drag selects after a double or a triple click.

use floem::reactive::{SignalGet, SignalWith};
use lapce_app::editor::EditorData;
use lapce_core::{
    buffer::rope_text::RopeText,
    cursor::{CursorAffinity, CursorMode},
};

use crate::{
    driver::{Fixture, Lapce},
    tests::{move_pointer, open_confirmed, pass_time, read_first_tab},
};

const TEXT: &str = "one two three\nfour alpha beta gamma\nseven eight\n\nnine\n";

fn in_editor<T: Send + 'static>(
    lapce: &Lapce,
    read: impl FnOnce(&EditorData) -> T + Send + 'static,
) -> T {
    read_first_tab(lapce, |tab| {
        read(&tab.main_split.active_editor.get_untracked().unwrap())
    })
}

fn open(settings: &str) -> Lapce {
    open_with(TEXT, settings)
}

fn open_with(text: &str, settings: &str) -> Lapce {
    let mut lapce =
        Lapce::start(Fixture::new().file("a.txt", text).settings(settings));
    open_confirmed(&mut lapce, "a.txt");
    lapce.settle();
    lapce
}

/// The place in the window just within the letter that `of` begins with, `after` letters on.
fn place(lapce: &Lapce, of: &str, after: usize) -> (f64, f64) {
    let of = of.to_string();
    in_editor(lapce, move |editor| {
        let text = editor.doc().buffer.with_untracked(|b| b.to_string());
        let offset = text.find(&of).unwrap() + after;
        let (above, below) = editor
            .editor
            .points_of_offset(offset, CursorAffinity::Forward);
        let view = editor.viewport().get_untracked();
        let origin = editor.window_origin().get_untracked();
        (
            origin.x + above.x - view.x0 + 2.0,
            origin.y + (above.y + below.y) / 2.0 - view.y0,
        )
    })
}

/// What is selected, with a `|` at the end that the caret is at.
fn selected(lapce: &Lapce) -> Vec<String> {
    in_editor(lapce, |editor| {
        let rope = editor.editor.rope_text();
        let marked = |start: usize, end: usize, to: usize| {
            let (from, to) = (start.min(end), start.max(end).max(to));
            let text = rope.slice_to_cow(from..to);
            match start <= end {
                true => format!("{text}|"),
                false => format!("|{text}"),
            }
        };
        editor.cursor().with_untracked(|cursor| match &cursor.mode {
            CursorMode::Insert(selection) => {
                let regions = selection.regions().iter();
                regions.map(|r| marked(r.start, r.end, 0)).collect()
            }
            CursorMode::Visual { start, end, .. } => {
                vec![marked(*start, *end, start.max(end) + 1)]
            }
            CursorMode::Normal { .. } => Vec::new(),
        })
    })
}

/// Presses at `from` for the `clicks`th time in a row, and leaves the button down.
fn press(lapce: &mut Lapce, clicks: usize, from: (f64, f64)) {
    pass_time(lapce, 1000);
    for _ in 1..clicks {
        lapce.click_at(from.0, from.1);
    }
    lapce.pointer_down("primary", from.0, from.1);
    lapce.settle();
}

#[track_caller]
fn assert_drags(
    lapce: &mut Lapce,
    clicks: usize,
    from: (f64, f64),
    steps: &[((f64, f64), &str)],
) {
    press(lapce, clicks, from);
    let mut last = from;
    for (to, text) in steps {
        move_pointer(lapce, to.0, to.1);
        lapce.settle();
        assert_eq!(selected(lapce), [*text], "{clicks} clicks, to {to:?}");
        last = *to;
    }
    lapce.pointer_up("primary", last.0, last.1);
    lapce.settle();
    let kept = steps.last().unwrap().1;
    assert_eq!(selected(lapce), [kept], "{clicks} clicks, let go");
}

pub fn a_drag_after_a_double_click_goes_on_by_words() {
    let mut lapce = open("");
    let at = |of, after| place(&lapce, of, after);
    let from = at("alpha", 2);
    let steps = [
        ((from.0 + 1.0, from.1), "alpha|"),
        (at("beta", 1), "alpha beta|"),
        // The end edge of a word is not the next one.
        ((at("beta", 4).0 - 3.0, from.1), "alpha beta|"),
        (at("two", 1), "|two three\nfour alpha"),
        (at("eight", 1), "alpha beta gamma\nseven eight|"),
        (from, "alpha|"),
    ];
    assert_drags(&mut lapce, 2, from, &steps);
}

const SIGNS: &str = "(a) let b = c(2);\n/// d += ((e)); f\n";
const FAR_RIGHT: f64 = 100.0;

pub fn a_drag_by_words_takes_the_signs_up_to_the_pointer() {
    let mut lapce = open_with(SIGNS, "");
    let at = |of, after| place(&lapce, of, after);
    let end = at(";\n", 0);
    let from = at("let", 1);
    let steps = [
        ((end.0 + FAR_RIGHT, end.1), "let b = c(2);|"),
        (end, "let b = c(2)|"),
        (at("= c", 1), "let b =|"),
        (at("(a)", 0), "|(a) let"),
        (from, "let|"),
    ];
    assert_drags(&mut lapce, 2, from, &steps);
    let at = |of, after| place(&lapce, of, after);
    let from = at("d +=", 0);
    let steps = [
        (at("((e", 1), "d += (|"),
        (at("((e", 2), "d += ((|"),
        (at("((e", 3), "d += ((e|"),
        (at("));", 1), "d += ((e)|"),
        (at("));", 2), "d += ((e))|"),
        (at("///", 1), "|// d"),
        (at("///", 0), "|/// d"),
    ];
    assert_drags(&mut lapce, 2, from, &steps);
}

pub fn a_drag_by_words_in_visual_mode_takes_the_signs_up_to_the_pointer() {
    let mut lapce = open_with(SIGNS, "[core]\nmodal = true\n");
    let at = |of, after| place(&lapce, of, after);
    let end = at(";\n", 0);
    let from = at("let", 1);
    let steps = [
        (end, "let b = c(2);|"),
        // The line's break has a place of its own there, as in a drag after one click.
        ((end.0 + FAR_RIGHT, end.1), "let b = c(2);\n|"),
        (at("= c", 0), "let b =|"),
        (at("(a)", 0), "|(a) let"),
        (from, "let|"),
    ];
    assert_drags(&mut lapce, 2, from, &steps);
    lapce.press_key("Escape", &[]);
    let steps = [((end.0 + FAR_RIGHT, end.1), "et b = c(2);\n|")];
    assert_drags(&mut lapce, 1, from, &steps);
    lapce.press_key("Escape", &[]);
    let at = |of, after| place(&lapce, of, after);
    let from = at("d +=", 0);
    let steps = [
        (at("((e", 0), "d += (|"),
        (at("((e", 1), "d += ((|"),
        (at("));", 0), "d += ((e)|"),
        (at("));", 1), "d += ((e))|"),
        (at("///", 1), "|// d"),
    ];
    assert_drags(&mut lapce, 2, from, &steps);
}

pub fn a_drag_after_a_triple_click_goes_on_by_lines() {
    let mut lapce = open("");
    let at = |of, after| place(&lapce, of, after);
    let from = at("alpha", 2);
    let steps = [
        ((from.0 + 1.0, from.1), "four alpha beta gamma\n|"),
        (at("seven", 0), "four alpha beta gamma\nseven eight\n|"),
        (at("two", 1), "|one two three\nfour alpha beta gamma\n"),
        (
            at("nine", 1),
            "four alpha beta gamma\nseven eight\n\nnine\n|",
        ),
        (from, "four alpha beta gamma\n|"),
    ];
    assert_drags(&mut lapce, 3, from, &steps);
}

pub fn a_drag_after_one_click_goes_on_by_letters() {
    let mut lapce = open("");
    let from = place(&lapce, "alpha", 2);
    let to = place(&lapce, "beta", 2);
    assert_drags(&mut lapce, 2, from, &[(from, "alpha|")]);
    assert_drags(&mut lapce, 1, from, &[(to, "pha be|")]);
}

pub fn a_drag_in_visual_mode_goes_on_by_words_and_lines() {
    let mut lapce = open("[core]\nmodal = true\n");
    let at = |of, after| place(&lapce, of, after);
    let from = at("alpha", 2);
    let words = [
        ((from.0 + 1.0, from.1), "alpha|"),
        (at("beta", 1), "alpha beta|"),
        (at("two", 1), "|two three\nfour alpha"),
    ];
    let lines = [
        (at("seven", 0), "four alpha beta gamma\nseven eight\n|"),
        (at("two", 1), "|one two three\nfour alpha beta gamma\n"),
    ];
    assert_drags(&mut lapce, 2, from, &words);
    lapce.press_key("Escape", &[]);
    assert_drags(&mut lapce, 3, from, &lines);
}

pub fn a_drag_of_another_selection_leaves_the_first() {
    let mut lapce = open("");
    let one = place(&lapce, "one", 1);
    let alpha = place(&lapce, "alpha", 2);
    let beta = place(&lapce, "beta", 1);
    press(&mut lapce, 2, one);
    lapce.pointer_up("primary", one.0, one.1);
    pass_time(&mut lapce, 1000);
    lapce.click_at_holding("primary", &["alt"], alpha.0, alpha.1);
    hold_alt(&lapce, true);
    lapce.pointer_down("primary", alpha.0, alpha.1);
    lapce.settle();
    assert_eq!(selected(&lapce), ["one|", "alpha|"]);
    for (to, text) in [(beta, "alpha beta|"), (alpha, "alpha|")] {
        move_pointer(&lapce, to.0, to.1);
        lapce.settle();
        assert_eq!(selected(&lapce), ["one|", text]);
    }
    hold_alt(&lapce, false);
}

fn hold_alt(lapce: &Lapce, held: bool) {
    lapce.with_headless(move |lapce| {
        let window = lapce.app.windows()[0];
        let held = match held {
            true => winit::keyboard::ModifiersState::ALT,
            false => winit::keyboard::ModifiersState::empty(),
        };
        let event = winit::event::WindowEvent::ModifiersChanged(held.into());
        lapce.app.send_window_event(window, event);
    });
}
