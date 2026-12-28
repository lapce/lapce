//! Breakpoints by the mouse, beside the line numbers.

use floem::reactive::{SignalGet, SignalWith};

use lapce_app::code_action::CodeActionStatus;

use crate::{
    driver::{Fixture, Lapce, bounds, count_nodes, find_node, nodes},
    language_server::Script,
    tests::{a_folded_diff, open_confirmed, read_first_tab, turn_wheel},
};

const LINE: f64 = 20.0;

/// The lines with a breakpoint, of all files.
fn breakpoints(lapce: &Lapce) -> Vec<usize> {
    read_first_tab(lapce, |tab| {
        tab.common.breakpoints.with_untracked(|all| {
            all.values().flat_map(|of| of.keys().copied()).collect()
        })
    })
}

/// The left edges and tops of the editors' texts, from left to right.
fn texts(lapce: &mut Lapce) -> Vec<(f64, f64)> {
    let outline = lapce.snapshot();
    let editors = nodes(&outline).filter(|n| n.starts_with("MultilineTextInput"));
    let mut texts: Vec<_> = editors
        .filter_map(bounds)
        .filter(|(_, _, _, height)| *height > 100.0)
        .map(|(left, top, _, _)| (left, top))
        .collect();
    texts.sort_by(|a, b| a.0.total_cmp(&b.0));
    texts
}

/// The middle of the place for a mark, from the left edge of the text.
fn beside_numbers_of(digits: usize) -> f64 {
    -(68.0 + 8.0 * digits as f64)
}

fn click(lapce: &mut Lapce, x: f64, y: f64) {
    lapce.click_at(x, y);
    lapce.settle();
}

pub fn a_click_beside_a_line_number_sets_a_breakpoint_and_takes_it_away() {
    let fixture = Fixture::new().file("a.txt", "a\nb\nc\nd\n");
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    lapce.settle();
    let (left, top) = texts(&mut lapce)[0];
    let x = left + beside_numbers_of(1);
    let row = |row: usize| top + (row as f64 + 0.5) * LINE;
    click(&mut lapce, x, row(2));
    assert_eq!(breakpoints(&lapce), [2]);
    click(&mut lapce, x, row(0));
    assert_eq!(breakpoints(&lapce), [0, 2]);
    click(&mut lapce, x, row(2));
    assert_eq!(breakpoints(&lapce), [0], "a second click");
    click(&mut lapce, left - 38.0, row(1));
    assert_eq!(breakpoints(&lapce), [0], "a click on the number");
}

pub fn a_click_beside_a_scrolled_line_is_for_that_line() {
    let text: String = (0..300).map(|line| format!("{line}\n")).collect();
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", &text));
    open_confirmed(&mut lapce, "a.txt");
    lapce.settle();
    let (left, top) = texts(&mut lapce)[0];
    turn_wheel(&lapce, left + 100.0, top + 80.0, 0.0, -10.0);
    lapce.settle();
    let first = read_first_tab(&lapce, |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor.viewport().get_untracked().y0 / LINE
    });
    assert!(first >= 5.0, "scrolled to {first}");
    let y = top + 3.5 * LINE;
    click(&mut lapce, left + beside_numbers_of(3), y);
    assert_eq!(breakpoints(&lapce), [(first + 3.5) as usize]);
}

pub fn a_click_beside_a_line_of_a_folded_diff_is_for_that_line() {
    let (mut lapce, expand) = a_folded_diff();
    let sides = texts(&mut lapce);
    // Source Control's box for the message is left of them.
    let [.., (old, _), (new, _)] = sides[..] else {
        panic!("{sides:?}");
    };
    // Below the folded lines.
    let y = expand.y0 + 3.5 * expand.height();
    let line = read_first_tab(&lapce, move |tab| {
        let diffs = tab.main_split.diff_editors.get_untracked();
        let editor = diffs.values().next().unwrap().right.clone();
        let top = editor.window_origin().get_untracked().y;
        let y = y - top + editor.viewport().get_untracked().y0;
        let lines = editor.screen_lines().get_untracked();
        let at = lines
            .iter_line_info()
            .find(|info| info.vline_y <= y && y < info.vline_y + LINE);
        at.unwrap().vline_info.rvline.line
    });
    click(&mut lapce, new + beside_numbers_of(3), y);
    assert_eq!(breakpoints(&lapce), [line]);
    click(&mut lapce, old + beside_numbers_of(3), y);
    assert_eq!(breakpoints(&lapce), [line], "the old side has none");
}

pub fn a_breakpoint_out_of_view_has_no_mark_at_the_first_line() {
    let text: String = (0..300).map(|line| format!("{line}\n")).collect();
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", &text));
    open_confirmed(&mut lapce, "a.txt");
    lapce.settle();
    let (left, top) = texts(&mut lapce)[0];
    let (x, y) = (left + beside_numbers_of(3), top + 0.5 * LINE);
    let mark = "Image \"Breakpoint\"";
    click(&mut lapce, x, y);
    let outline = lapce.snapshot();
    let (_, mark_top, _, height) =
        find_node(&outline, mark).and_then(bounds).unwrap();
    assert!(
        (mark_top + height / 2.0 - y).abs() < 2.0,
        "{mark_top}, {height}"
    );
    click(&mut lapce, x, y);
    turn_wheel(&lapce, left + 100.0, top + 80.0, 0.0, -100.0);
    lapce.settle();
    click(&mut lapce, x, y);
    assert_eq!(count_nodes(&lapce.snapshot(), mark), 1);
    turn_wheel(&lapce, left + 100.0, top + 80.0, 0.0, 100.0);
    lapce.settle();
    assert!(breakpoints(&lapce)[0] > 100);
    assert_eq!(count_nodes(&lapce.snapshot(), mark), 0, "at the top");
}

pub fn a_click_on_a_code_lens_beside_a_line_number_lists_its_commands() {
    let fixture = Fixture::new().file("a.txt", "alpha\n");
    let mut lapce =
        Lapce::start(fixture.language_server(Script::new().marks("Run it")));
    open_confirmed(&mut lapce, "a.txt");
    lapce.wait_until_app("the code lens", |lapce| {
        read_first_tab(lapce, |tab| {
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            !editor.doc().code_lens.get_untracked().is_empty()
        })
    });
    lapce.settle();
    let (left, top) = texts(&mut lapce)[0];
    let listed = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let list = tab.code_action.get_untracked();
            let is_active = list.status.get_untracked() == CodeActionStatus::Active;
            is_active.then(|| list.items.len())
        })
    };
    let (x, y) = (left + beside_numbers_of(1), top + 0.5 * LINE);
    click(&mut lapce, x, y);
    assert_eq!((listed(&lapce), breakpoints(&lapce)), (None, vec![0]));
    click(&mut lapce, x + 22.0, y);
    assert_eq!((listed(&lapce), breakpoints(&lapce)), (Some(1), vec![0]));
}

pub fn toggle_breakpoint_is_a_command_for_the_carets_line() {
    let fixture = Fixture::new().file("a.txt", "a\nb\nc\nd\n");
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    lapce.settle();
    let (left, top) = texts(&mut lapce)[0];
    let row = |row: usize| top + (row as f64 + 0.5) * LINE;
    click(&mut lapce, left + beside_numbers_of(1), row(0));
    click(&mut lapce, left + 2.0, row(2));
    for expected in [vec![0, 2], vec![0]] {
        lapce.run_command("Toggle Breakpoint");
        lapce.settle();
        assert_eq!(breakpoints(&lapce), expected);
    }
}

pub fn toggle_breakpoint_does_nothing_on_the_old_side_of_a_diff() {
    let (mut lapce, _) = a_folded_diff();
    let sides = texts(&mut lapce);
    let [.., (old, top), (new, _)] = sides[..] else {
        panic!("{sides:?}");
    };
    for (left, count) in [(old, 0), (new, 1)] {
        click(&mut lapce, left + 30.0, top + 3.5 * LINE);
        lapce.run_command("Toggle Breakpoint");
        lapce.settle();
        assert_eq!(breakpoints(&lapce).len(), count);
    }
}
