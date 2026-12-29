//! Breakpoints by the mouse, beside the line numbers.

use floem::{
    kurbo::Vec2,
    reactive::{SignalGet, SignalUpdate, SignalWith},
};

use lapce_app::code_action::CodeActionStatus;
use lapce_core::{buffer::rope_text::RopeText, cursor::CursorAffinity};
use lapce_rpc::plugin::PluginId;

use crate::{
    driver::{Fixture, Lapce, bounds, count_nodes, find_node, nodes},
    language_server::Script,
    tests::{
        a_folded_diff, move_pointer, open_confirmed, read_first_tab, turn_wheel,
    },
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

/// The row at the top of the editor, with the part of it that is out of view.
fn first_row(lapce: &Lapce) -> f64 {
    read_first_tab(lapce, |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor.viewport().get_untracked().y0 / LINE
    })
}

pub fn a_click_beside_a_scrolled_line_is_for_that_line() {
    let text: String = (0..300).map(|line| format!("{line}\n")).collect();
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", &text));
    open_confirmed(&mut lapce, "a.txt");
    lapce.settle();
    let (left, top) = texts(&mut lapce)[0];
    turn_wheel(&lapce, left + 100.0, top + 80.0, 0.0, -10.0);
    lapce.settle();
    let first = first_row(&lapce);
    assert!(first >= 5.0, "scrolled to {first}");
    let y = top + 3.5 * LINE;
    let x = left + beside_numbers_of(3);
    click(&mut lapce, x, y);
    assert_eq!(breakpoints(&lapce), [(first + 3.5) as usize]);
    click(&mut lapce, x, y);
    // A part of a row more, and a click low in a row.
    read_first_tab(&lapce, move |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        let place = Vec2::new(0.0, (first.floor() + 0.8) * LINE);
        editor.editor.scroll_to.set(Some(place));
    });
    lapce.settle();
    assert_eq!(first_row(&lapce), first.floor() + 0.8);
    click(&mut lapce, x, top + 3.1 * LINE);
    assert_eq!(breakpoints(&lapce), [first as usize + 3]);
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
    // The mark of a row shows while the pointer is there.
    let mut images = |x| {
        move_pointer(&lapce, x, y + LINE);
        lapce.settle();
        count_nodes(&lapce.snapshot(), "Image ")
    };
    let in_the_text = images(old + 100.0);
    assert_eq!(
        images(old + beside_numbers_of(3)),
        in_the_text,
        "the old side"
    );
    assert_eq!(images(new + beside_numbers_of(3)), in_the_text + 1);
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

/// Two lines are other ones, 20 and 150, so that the file's lines are not those of the column.
pub fn a_breakpoint_is_on_the_files_line_in_one_column() {
    use crate::{
        review_files::files,
        review_on::active,
        unified::{open_as, put_caret_on, scroll_to_row, seat, show_as},
    };
    use lapce_app::editor::{diff_rows::Side, unified::DiffView};

    let fixture = files(&["a.txt"], &[]);
    let mut lapce = open_as(fixture, "a.txt", DiffView::Unified);
    let mark = "Image \"Breakpoint\"";
    let (left, _) = texts(&mut lapce)[0];
    let origin =
        read_first_tab(&lapce, |tab| active(tab).window_origin().get_untracked().y);
    for view in [DiffView::Unified, DiffView::FullFile] {
        show_as(&mut lapce, view);
        // On an added line, an equal one below it, and a removed one.
        for (side, line, wanted) in [
            (Side::Right, 150, vec![149]),
            (Side::Right, 152, vec![151]),
            (Side::Left, 150, vec![]),
        ] {
            put_caret_on(&mut lapce, side, line, 0);
            let y = origin + seat(&lapce).y + 0.5 * LINE;
            // The mark's own place, the lens's one, and the old numbers.
            for x in [15.0, 38.0, 60.0] {
                let x = left - gutter(&lapce) + x;
                for wanted in [&wanted, &vec![]] {
                    click(&mut lapce, x, y);
                    assert_eq!(breakpoints(&lapce), *wanted, "{side:?} {line} {x}");
                    let outline = lapce.snapshot();
                    let marks: Vec<_> = nodes(&outline)
                        .filter(|node| node.starts_with(mark))
                        .filter_map(bounds)
                        .collect();
                    assert_eq!(marks.len(), wanted.len());
                    for (_, top, _, height) in marks {
                        assert!((top + height / 2.0 - y).abs() < 2.0, "{top}, {y}");
                    }
                }
            }
            for wanted in [&wanted, &vec![]] {
                lapce.run_command("Toggle Breakpoint");
                lapce.settle();
                assert_eq!(breakpoints(&lapce), *wanted, "{side:?} {line}");
            }
        }
    }

    // Line 90 is hidden once the view is another.
    put_caret_on(&mut lapce, Side::Right, 20, 0);
    scroll_to_row(&mut lapce, 80);
    let x = left - gutter(&lapce) + 15.0;
    // The removed line is one more above it.
    click(&mut lapce, x, origin + 10.5 * LINE);
    show_as(&mut lapce, DiffView::Unified);
    lapce.settle();
    assert_eq!(breakpoints(&lapce), [89]);
    assert_eq!(count_nodes(&lapce.snapshot(), mark), 0);
    // Beside the bar.
    let y = read_first_tab(&lapce, |tab| {
        let editor = active(tab);
        let (rows, _) = editor.diff_rows().unwrap();
        let bar = rows.with_untracked(|rows| rows.bars().next().unwrap().0);
        bar as f64 * LINE - editor.viewport().get_untracked().y0
    });
    click(&mut lapce, x, origin + y + 0.5 * LINE);
    assert_eq!(breakpoints(&lapce), [89]);
}

/// How wide the part is left of the text.
fn gutter(lapce: &Lapce) -> f64 {
    read_first_tab(lapce, |tab| {
        let editor = crate::review_on::active(tab);
        editor.window_origin().get_untracked().x
    }) - 250.0
}

/// How many actions the list has that is open, if one is.
fn listed(lapce: &Lapce) -> Option<usize> {
    read_first_tab(lapce, |tab| {
        let list = tab.code_action.get_untracked();
        let is_active = list.status.get_untracked() == CodeActionStatus::Active;
        is_active.then(|| list.items.len())
    })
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
    let (x, y) = (left + beside_numbers_of(1), top + 0.5 * LINE);
    click(&mut lapce, x, y);
    assert_eq!((listed(&lapce), breakpoints(&lapce)), (None, vec![0]));
    click(&mut lapce, x + 22.0, y);
    assert_eq!((listed(&lapce), breakpoints(&lapce)), (Some(1), vec![0]));
}

pub fn toggle_breakpoint_is_a_command_for_the_carets_line() {
    let fixture = Fixture::new().file("a.txt", "a\nb\nin a line\nd\n");
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    lapce.settle();
    let (left, top) = texts(&mut lapce)[0];
    let row = |row: usize| top + (row as f64 + 0.5) * LINE;
    click(&mut lapce, left + beside_numbers_of(1), row(0));
    click(&mut lapce, left + 40.0, row(2));
    let offsets = |lapce: &Lapce| -> Vec<usize> {
        read_first_tab(lapce, |tab| {
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            let caret = editor.cursor().with_untracked(|c| c.offset());
            assert!(caret > 4, "{caret}: the caret is inside its line");
            let all = tab.common.breakpoints.get_untracked();
            let all = all.values().flat_map(|of| of.values());
            all.map(|breakpoint| breakpoint.offset).collect()
        })
    };
    for (expected, starts) in [(vec![0, 2], vec![0, 4]), (vec![0], vec![0])] {
        lapce.run_command("Toggle Breakpoint");
        lapce.settle();
        assert_eq!(breakpoints(&lapce), expected);
        assert_eq!(offsets(&lapce), starts);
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

pub fn a_click_on_the_light_bulb_beside_a_line_number_lists_its_actions() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    open_confirmed(&mut lapce, "a.txt");
    lapce.settle();
    read_first_tab(&lapce, |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        let offset = editor.cursor().with_untracked(|c| c.offset());
        let command = lsp_types::Command::default();
        let action = lsp_types::CodeActionOrCommand::Command(command);
        let actions = (PluginId(0), vec![action].into());
        let all = editor.doc().code_actions();
        all.update(|all| drop(all.insert(offset, actions)));
    });
    lapce.settle();
    let (left, top) = texts(&mut lapce)[0];
    // The caret is in the second line.
    click(&mut lapce, left - 13.0, top + 1.5 * LINE);
    assert_eq!((listed(&lapce), breakpoints(&lapce)), (Some(1), Vec::new()));
}

pub fn the_light_bulb_stays_at_its_row_as_lines_above_are_wrapped() {
    let long = "some words ".repeat(40);
    let text: String = (0..300).map(|line| format!("{line} {long}\n")).collect();
    let set = "[editor]\nwrap-style = \"editor-width\"\n";
    let mut lapce = Lapce::start(Fixture::new().settings(set).file("a.txt", &text));
    open_confirmed(&mut lapce, "a.txt");
    lapce.settle();
    let (left, top) = texts(&mut lapce)[0];
    read_first_tab(&lapce, |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        let doc = editor.doc();
        let offset = doc.buffer.with_untracked(|b| b.offset_of_line(200));
        editor.cursor().update(|c| {
            c.set_offset(offset, CursorAffinity::Backward, false, false)
        });
        let command = lsp_types::Command::default();
        let action = lsp_types::CodeActionOrCommand::Command(command);
        let actions = (PluginId(0), vec![action].into());
        doc.code_actions()
            .update(|all| drop(all.insert(offset, actions)));
    });
    lapce.settle();
    // More rows above are known as their lines are laid out, and the view stays at its text.
    for from in [200, 150] {
        read_first_tab(&lapce, move |tab| {
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            for line in from..200 {
                assert!(editor.editor.text_layout(line).line_count() > 1);
            }
        });
        lapce.settle();
        let row = read_first_tab(&lapce, |tab| {
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            let lines = editor.screen_lines().get_untracked();
            let row = lines.info_for_line(200).expect("the caret is in view");
            row.vline_y - editor.viewport().get_untracked().y0
        });
        click(&mut lapce, left - 13.0, top + row + 0.5 * LINE);
        assert_eq!(listed(&lapce), Some(1), "laid out from {from}");
        lapce.press_key("Escape", &[]);
        lapce.settle();
        assert_eq!(listed(&lapce), None);
    }
}
