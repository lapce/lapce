//! A diff's two sides, where lines are wrapped.

use std::{
    cell::RefCell,
    ops::Range,
    rc::{Rc, Weak},
    thread::sleep,
    time::Duration,
};

use floem::{
    kurbo::{Point, Rect, Vec2},
    reactive::{RwSignal, SignalGet, SignalUpdate, SignalWith},
    ui_events::keyboard::Modifiers,
    views::editor::{
        view::DiffSectionKind,
        visual_line::{RVLine, TextLayoutProvider},
    },
};
use floem_rope::{Interval, Rope, spans::SpansBuilder};
use lapce_app::{
    command::{CommandKind, InternalCommand, LapceCommand},
    doc::{Doc, DocContent, DocHistory},
    editor::{
        EditorData, EditorViewKind,
        diff::{DiffEditorData, Front},
        diff_rows::{DiffRows, Place, Side},
    },
    editor_tab::EditorTabChild,
    id::{DiffEditorId, EditorTabId},
    keypress::KeyPressFocus,
    main_split::SplitMoveDirection,
    test_support::lines_laid_out,
};
use lapce_core::{
    buffer::{Buffer, diff::DiffLines, rope_text::RopeText},
    command::{EditCommand, FocusCommand, MoveCommand, ScrollCommand},
    cursor::{Cursor, CursorAffinity, CursorMode},
    editor::EditType,
    mode::VisualMode,
    rope_text_pos::RopeTextPosition,
    selection::{SelRegion, Selection},
};
use lapce_rpc::plugin::VoltID;
use lsp_types::{InlayHint, InlayHintLabel};

use crate::{
    driver::{Fixture, Lapce, bounds, has_node, nodes},
    first_line::{Top, Wrong, top_of},
    tests::{
        drag, move_pointer, open_a_diff_editor, open_confirmed, read_first_tab,
        resized_window_layout, restart, turn_wheel, with_first_tab,
    },
};

/// What a side draws: each row's line, which of the line's rows it is, and its top.
type Drawn = Vec<(usize, usize, f64)>;

#[derive(Clone, Debug)]
struct Sides {
    drawn: [Drawn; 2],
    /// The lines that did not change and are shown, left and right.
    alike: Vec<(usize, usize)>,
    /// The part of each side that is in view, from the start of its text.
    view: [Rect; 2],
    /// Where each side's text starts in the window, scrolled away or not.
    origin: [Point; 2],
    line_height: f64,
}

fn diff_editor<T: Send + 'static>(
    lapce: &Lapce,
    read: impl FnOnce(&DiffEditorData) -> T + Send + 'static,
) -> T {
    read_first_tab(lapce, |tab| {
        let diffs = tab.main_split.diff_editors.get_untracked();
        read(diffs.values().next().expect("a diff editor"))
    })
}

fn sides(lapce: &Lapce) -> Sides {
    diff_editor(lapce, |diff| {
        let both = [&diff.left, &diff.right];
        let config = diff.right.common.config.get_untracked();
        let height = config.editor.line_height() as f64;
        let drawn = |editor: &EditorData| {
            let lines = editor.screen_lines().get_untracked();
            for info in lines.iter_line_info() {
                let index = info.vline_info.rvline.line_index as f64;
                let top = info.y + index * height;
                assert!((top - info.vline_y).abs() < 0.01, "a line's top");
            }
            lines
                .iter_line_info()
                .map(|info| {
                    let row = info.vline_info.rvline;
                    (row.line, row.line_index, info.vline_y)
                })
                .collect()
        };
        let EditorViewKind::Diff(info) = diff.right.kind.get_untracked() else {
            panic!("the changes have come");
        };
        let mut alike = Vec::new();
        for change in &info.changes.get_untracked() {
            let DiffLines::Both(both) = change else {
                continue;
            };
            let skip = both.skip.clone().unwrap_or(0..0);
            let shown = (0..both.left.len().min(both.right.len()))
                .filter(|n| !skip.contains(n));
            alike.extend(shown.map(|n| (both.left.start + n, both.right.start + n)));
        }
        Sides {
            drawn: both.map(drawn),
            alike,
            view: both.map(|editor| editor.viewport().get_untracked()),
            origin: both.map(|editor| editor.window_origin().get_untracked()),
            line_height: height,
        }
    })
}

/// Claims that both sides are scrolled to one height. Their offsets are of 32 bits, and can differ
/// by the last of them.
#[track_caller]
fn assert_at_one_height(sides: &Sides, when: &str) {
    let [left, right] = sides.view.map(|view| view.y0);
    assert!((left - right).abs() < 0.1, "{when}: {left} and {right}");
}

/// Claims that lines that did not change stand at one height on both sides, and that no two rows
/// of a side stand at one place.
#[track_caller]
fn assert_level(sides: &Sides, when: &str) {
    assert!(
        level_lines(sides, when) > 0,
        "{when}: some are drawn on both sides"
    );
}

/// Does so for the lines that are drawn on both sides, and tells how many they are.
#[track_caller]
fn level_lines(sides: &Sides, when: &str) -> usize {
    let first_row = |side: &Drawn, line: usize| {
        side.iter()
            .find(|row| (row.0, row.1) == (line, 0))
            .map(|row| row.2)
    };
    let mut seen = 0;
    for &(left, right) in &sides.alike {
        let y = [
            first_row(&sides.drawn[0], left),
            first_row(&sides.drawn[1], right),
        ];
        if let [Some(l), Some(r)] = y {
            seen += 1;
            assert!(
                (l - r).abs() < 0.1,
                "{when}: line {left} at {l} beside line {right} at {r}"
            );
        }
    }
    for (side, rows) in ["left", "right"].iter().zip(&sides.drawn) {
        for two in rows.windows(2) {
            assert!(
                two[0].2 + sides.line_height < two[1].2 + 0.1,
                "{when}: {side}, {two:?} of {} high rows",
                sides.line_height
            );
        }
    }
    seen
}

fn long(what: &str) -> String {
    format!("{what} {}\n", "words that go on and on ".repeat(6))
}

/// A file with lines that wrap: some that did not change, some that did, one of tabs, and one
/// whose indent is a row of its own.
fn wrapped_diff() -> Fixture {
    let mut before = String::new();
    let mut after = String::new();
    for n in 0..6 {
        let both = [
            long(&format!("both {n}")),
            format!("short {n}\n"),
            format!("\t\t\ttabs {n} {}\n", "of a line\t".repeat(8)),
            format!("{}indented{}\n", " ".repeat(20), "x".repeat(30)),
        ];
        before.extend(both.clone());
        after.extend(both);
        match n % 3 {
            0 => {
                before.push_str(&long("was so"));
                after.push_str("is so\n");
            }
            1 => after.push_str(&long("new").repeat(2)),
            _ => before.push_str(&long("gone")),
        }
    }
    before.push_str(&long("the last line"));
    after.push_str(&long("the last line"));
    Fixture::new()
        .file("changed.txt", &before)
        .git("main", &[("changed.txt", &after)])
}

fn open(fixture: Fixture, width: u32, height: u32) -> Lapce {
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, width, height);
    open_a_diff_editor(&mut lapce);
    lapce.wait_until_app("the changes come", |lapce| {
        diff_editor(lapce, |diff| !diff.right.kind.get_untracked().is_normal())
    });
    lapce.settle();
    lapce
}

pub fn a_diffs_sides_stand_level_where_lines_wrap() {
    let mut lapce = open(wrapped_diff(), 1500, 1800);
    for width in [1500, 1100, 900] {
        resized_window_layout(&mut lapce, width, 1800);
        assert_level(&sides(&lapce), &format!("{width} wide"));
    }
}

pub fn a_wrapped_diff_scrolls_to_its_last_row() {
    let mut lapce = open(wrapped_diff(), 1000, 700);
    let start = sides(&lapce);
    let Point { x, y } = start.origin[1];
    turn_wheel(&lapce, x + 100.0, y + 80.0, 0.0, -1000.0);
    lapce.settle();
    let end = sides(&lapce);
    // Both end with the empty line after the last line break.
    let last = *end.alike.last().unwrap();
    let last = [last.0, last.1];
    for side in 0..2 {
        let row = end.drawn[side].last().expect("rows in view");
        assert_eq!(row.0, last[side], "side {side} is at its last line");
        assert!(
            row.2 > end.view[side].y0 - 0.5 && row.2 < end.view[side].y1,
            "side {side}: {row:?} is in view, {:?}",
            end.view[side]
        );
    }
    assert_at_one_height(&end, "the sides scroll as one");
}

/// The right side's caret, as line and column.
fn caret(lapce: &Lapce) -> (usize, usize) {
    diff_editor(lapce, |diff| {
        let editor = &diff.right.editor;
        editor.offset_to_line_col(editor.cursor.get_untracked().offset())
    })
}

pub fn a_click_on_a_diffs_hatched_area_goes_to_the_line_above_it() {
    let mut lapce = open(wrapped_diff(), 1100, 1800);
    let sides = sides(&lapce);
    // "is so" on the right is one row, beside the rows of "was so".
    let rows = &sides.drawn[1];
    let is_so = rows.iter().find(|row| row.0 == 4).expect("line 4 is drawn");
    let Point { x, y } = sides.origin[1];
    lapce.click_at(x + 5.0, y + is_so.2 + sides.line_height * 1.5);
    lapce.settle();
    assert_eq!(caret(&lapce).0, 4, "the line above the hatched area");
}

pub fn a_letter_typed_into_a_wrapped_diff_leaves_its_sides_level() {
    let mut lapce = open(wrapped_diff(), 1100, 1800);
    let before = sides(&lapce);
    let Point { x, y } = before.origin[1];
    let first = before.drawn[1][0];
    lapce.click_at(x + 5.0, y + first.2 + 5.0);
    lapce.settle();
    lapce.type_text("a");
    lapce.settle();
    assert_level(&sides(&lapce), "after a letter");
}

/// 60 lines with a change in 10, 30 and 50, so that 0 to 6, 14 to 26, 34 to 46 and those from 54
/// on are hidden.
fn diff_with_bars() -> Fixture {
    let text = |changed: &str| -> String {
        let line = |n: usize| match n {
            10 | 30 | 50 => format!("{changed} {n} here\n"),
            n => format!("line {n} here\n"),
        };
        (0..60).map(line).collect()
    };
    Fixture::new()
        .file("changed.txt", &text("was"))
        .git("main", &[("changed.txt", &text("now"))])
}

/// The lines of a side, that is right or not, that the diff shows.
fn shown(lapce: &Lapce, right: bool) -> Vec<usize> {
    diff_editor(lapce, move |diff| {
        let editor = if right { &diff.right } else { &diff.left };
        let (rows, side) = editor.diff_rows().expect("the changes have come");
        let rows = rows.get_untracked();
        (0..=editor.editor.last_line())
            .filter(|line| rows.row_of_line(side, *line).is_some())
            .collect()
    })
}

fn put_caret(lapce: &mut Lapce, line: usize, col: usize) {
    put_caret_on(lapce, true, line, col);
}

fn put_caret_on(lapce: &mut Lapce, right: bool, line: usize, col: usize) {
    diff_editor(lapce, move |diff| {
        let editor = if right { &diff.right } else { &diff.left };
        let editor = &editor.editor;
        let offset = editor.offset_of_line_col(line, col);
        editor.cursor.update(|c| {
            c.set_offset(offset, CursorAffinity::Backward, false, false)
        });
    });
    lapce.settle();
}

/// Runs a command in the right side.
pub fn run(lapce: &mut Lapce, kind: CommandKind) {
    run_on(lapce, true, kind);
}

fn run_on(lapce: &mut Lapce, right: bool, kind: CommandKind) {
    diff_editor(lapce, move |diff| {
        let command = LapceCommand { kind, data: None };
        let side = if right { &diff.right } else { &diff.left };
        side.run_command(&command, None, Default::default());
    });
    lapce.settle();
}

/// Opens the diff with the keyboard on its right side.
fn open_with_bars() -> Lapce {
    let mut lapce = open(diff_with_bars(), 1500, 1800);
    let sides = sides(&lapce);
    let Point { x, y } = sides.origin[1];
    lapce.click_at(x + 5.0, y + sides.drawn[1][0].2 + 5.0);
    lapce.settle();
    lapce
}

pub fn a_diff_opens_with_the_caret_on_its_first_difference() {
    let lapce = open(diff_with_bars(), 1500, 1800);
    assert_eq!(caret(&lapce), (10, 0));
    assert_eq!(shown(&lapce, true)[..4], [7, 8, 9, 10]);
}

pub fn a_step_of_the_caret_goes_over_hidden_lines() {
    use CommandKind::{Move, Scroll};
    let mut lapce = open_with_bars();
    let before = shown(&lapce, true);
    let end = "line 13 here".len();
    for (from, command, to) in [
        ((13, 3), Move(MoveCommand::Down), (27, 3)),
        ((27, 3), Move(MoveCommand::Up), (13, 3)),
        ((13, end), Move(MoveCommand::Right), (27, 0)),
        ((27, 0), Move(MoveCommand::Left), (13, end)),
        ((13, 8), Move(MoveCommand::WordForward), (27, 0)),
        ((27, 0), Move(MoveCommand::WordBackward), (13, 8)),
        ((13, end), Move(MoveCommand::WordEndForward), (27, 4)),
        ((12, 3), Scroll(ScrollCommand::PageDown), (50, 3)),
        ((49, 3), Scroll(ScrollCommand::PageUp), (10, 3)),
        ((7, 3), Move(MoveCommand::Up), (7, 0)),
        ((7, 0), Move(MoveCommand::Left), (7, 0)),
        ((53, 3), Move(MoveCommand::Down), (53, end)),
        ((53, end), Move(MoveCommand::Right), (53, end)),
        ((30, 3), Move(MoveCommand::DocumentEnd), (53, end)),
        ((30, 3), Move(MoveCommand::DocumentStart), (7, 0)),
    ] {
        put_caret(&mut lapce, from.0, from.1);
        assert_eq!(caret(&lapce), from);
        run(&mut lapce, command.clone());
        let got = caret(&lapce);
        if matches!(command, Scroll(_)) {
            assert!(
                before.contains(&got.0),
                "{command:?} from {from:?}: {got:?}"
            );
            assert_ne!(got.0, from.0, "{command:?} from {from:?}");
        } else {
            assert_eq!(got, to, "{command:?} from {from:?}");
        }
        assert_eq!(shown(&lapce, true), before, "{command:?} shows no more");
    }
}

pub fn a_jump_into_hidden_lines_shows_them() {
    let mut lapce = open_with_bars();
    let before = shown(&lapce, true);
    put_caret(&mut lapce, 20, 2);
    assert_eq!(caret(&lapce), (20, 2));
    let mut expected = before.clone();
    expected.extend(17..=23);
    expected.sort();
    assert_eq!(shown(&lapce, true), expected);
    assert_eq!(shown(&lapce, false), expected);
    assert_level(&sides(&lapce), "after a jump");
}

/// The line jumped to is laid out while it is still hidden, above the first one in view.
pub fn a_jump_above_the_first_line_in_view_leaves_the_sides_level() {
    let [left, right] = ["was", "now"].map(|changed| {
        let line = |n: usize| match n {
            30 | 80 | 130 => format!("{changed} {n}\n"),
            n => long(&format!("line {n}")),
        };
        (0..150).map(line).collect::<String>()
    });
    let mut lapce = open_two_files(&left, &right, 1100, 1100);
    for (right, line) in [(true, 0), (true, 5), (false, 59), (false, 10), (true, 11)]
    {
        diff_editor(&lapce, move |diff| {
            let kind = CommandKind::Move(MoveCommand::GotoLineDefaultFirst);
            let command = LapceCommand { kind, data: None };
            let side = if right { &diff.right } else { &diff.left };
            side.run_command(&command, Some(line + 1), Default::default());
        });
        lapce.settle();
        let when = format!("line {line}, right {right}");
        assert_scrolled_as_told(&mut lapce, &when);
        assert_caret_in_view(&lapce, right, &when);
        assert_level(&sides(&lapce), &when);
    }
}

pub fn a_jump_into_hidden_lines_out_of_view_goes_there() {
    let mut lapce = open_with_bars();
    resized_window_layout(&mut lapce, 1500, 700);
    for line in [3, 57, 20] {
        put_caret(&mut lapce, line, 2);
        let sides = sides(&lapce);
        let row = sides.drawn[1].iter().find(|row| row.0 == line);
        let y = row.expect("the line is drawn").2;
        let view = sides.view[1];
        assert!(
            y > view.y0 - 0.5 && y + sides.line_height < view.y1 + 0.5,
            "line {line} at {y} is in view, {view:?}"
        );
        assert_at_one_height(&sides, "after a jump");
    }
}

pub fn what_a_diff_shows_stays_shown_over_an_edit() {
    let mut lapce = open_with_bars();
    put_caret(&mut lapce, 20, 0);
    let before = shown(&lapce, true);
    assert!(before.contains(&20));
    for (what, line) in [("in a shown section", 20), ("in a change", 30)] {
        put_caret(&mut lapce, line, 0);
        lapce.type_text("a");
        lapce.settle();
        assert_eq!(shown(&lapce, true), before, "a letter {what}");
        run(&mut lapce, CommandKind::Edit(EditCommand::Undo));
        assert_eq!(shown(&lapce, true), before, "undone {what}");
        assert_eq!(caret(&lapce).0, line);
    }
    // A line more: those after it have other numbers.
    put_caret(&mut lapce, 20, 0);
    lapce.press_key("Enter", &[]);
    lapce.settle();
    let after = |n: &usize| if *n >= 20 { n + 1 } else { *n };
    let mut expected: Vec<usize> = before.iter().map(after).collect();
    expected.push(20);
    expected.sort();
    assert_eq!(shown(&lapce, true), expected);
    assert_eq!(shown(&lapce, false), before);
    assert_level(&sides(&lapce), "after a new line");
}

#[track_caller]
fn assert_last_lines(
    before: &str,
    after: &str,
    left: Vec<usize>,
    right: Vec<usize>,
) {
    let text = |last: &str| format!("one\ntwo\nthree{last}");
    let fixture = Fixture::new()
        .file("changed.txt", &text(before))
        .git("main", &[("changed.txt", &text(after))]);
    let lapce = open(fixture, 1500, 900);
    assert_eq!(shown(&lapce, true), right);
    assert_eq!(shown(&lapce, false), left);
    assert_level(&sides(&lapce), "with an empty last line");
}

pub fn a_diff_has_a_row_for_the_empty_line_at_its_end() {
    assert_last_lines("\n", "\nfour\n", vec![0, 1, 2, 3], vec![0, 1, 2, 3, 4]);
}

pub fn a_diff_has_a_row_for_an_empty_last_line_on_the_left() {
    assert_last_lines("\n", "", vec![0, 1, 2, 3], vec![0, 1, 2]);
}

pub fn a_diff_has_a_row_for_an_empty_last_line_on_the_right() {
    assert_last_lines("", "\n", vec![0, 1, 2], vec![0, 1, 2, 3]);
}

pub fn a_drag_over_a_bar_selects_what_the_pointer_has_passed() {
    let mut lapce = open_with_bars();
    let sides = sides(&lapce);
    let Point { x, y } = sides.origin[1];
    let top = |line: usize| {
        let row = sides.drawn[1].iter().find(|row| row.0 == line);
        y + row.expect("the line is drawn").2
    };
    let bar = top(13) + sides.line_height * 1.5;
    for (from, to) in [(12, 13), (28, 27)] {
        lapce.pointer_down("primary", x + 5.0, top(from) + 5.0);
        move_pointer(&lapce, x + 5.0, bar);
        lapce.settle();
        assert_eq!(caret(&lapce).0, to, "from line {from} to the bar");
        lapce.pointer_up("primary", x + 5.0, bar);
        lapce.settle();
    }
}

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// The carets, with the earlier ones that an undo can go back to.
fn whole_cursors(lapce: &Lapce) -> String {
    diff_editor(lapce, |diff| {
        let cursors =
            [&diff.left, &diff.right].map(|side| side.editor.cursor.get_untracked());
        format!("{cursors:?}")
    })
}

#[track_caller]
fn assert_caret_in_view(lapce: &Lapce, right: bool, when: &str) {
    let (line, index) = caret_row(lapce, right);
    let sides = sides(lapce);
    let (rows, view) = (&sides.drawn[right as usize], sides.view[right as usize]);
    let row = rows.iter().find(|row| (row.0, row.1) == (line, index));
    let is_in_view =
        |y: f64| y > view.y0 - 0.5 && y + sides.line_height < view.y1 + 0.5;
    assert!(
        row.is_some_and(|row| is_in_view(row.2)),
        "{when}: the caret's row {row:?} is in view, {view:?}"
    );
}

fn is_at_the_end(lapce: &Lapce) -> bool {
    diff_editor(lapce, |diff| {
        let config = diff.right.common.config.get_untracked();
        let last_row = (diff.right.drawn_rows() - 1) * config.editor.line_height();
        diff.right.viewport().get_untracked().y0 > last_row as f64 - 1.0
    })
}

/// The text of the first line in view on each side, the right one first. A bar and a hatched area
/// are none.
fn first_lines_in_view(lapce: &Lapce) -> [Option<String>; 2] {
    diff_editor(lapce, |diff| {
        [&diff.right, &diff.left].map(|editor| {
            let (rows, side) = editor.diff_rows()?;
            let line_height =
                editor.common.config.get_untracked().editor.line_height();
            let top = editor.viewport().get_untracked().y0 + 0.5;
            let row = (top / line_height as f64) as usize;
            let Place::Line { line, .. } = rows.get_untracked().at(side, row) else {
                return None;
            };
            let rope = editor.editor.rope_text();
            Some(rope.line_content(line).to_string())
        })
    })
}

/// Edits a side without its caret: takes away the lines `out` and puts `text` there.
/// Both sides are drawn from the blocks of before, as they are until those of the edit are there.
fn edit_lines(lapce: &mut Lapce, right: bool, out: Range<usize>, text: String) {
    diff_editor(lapce, move |diff| {
        let edited = if right { &diff.right } else { &diff.left };
        let editor = &edited.editor;
        let rope = editor.rope_text();
        let start = rope.offset_of_line(out.start);
        let end = rope.offset_of_line(out.end);
        let region = Selection::region(start, end, CursorAffinity::Backward);
        edited
            .doc()
            .do_raw_edit(&[(region, text.as_str())], EditType::InsertChars);
        for side in [&diff.left, &diff.right] {
            assert!(side.screen_lines().get_untracked().lines.len() < 1000);
            side.drawn_rows();
        }
    });
    lapce.settle();
}

fn give_hints(lapce: &mut Lapce, right: bool, lines: Vec<usize>) {
    let label = ": a hint as long as can be ".repeat(3);
    give_hints_of(lapce, right, lines, label);
}

fn give_hints_of(lapce: &mut Lapce, right: bool, lines: Vec<usize>, label: String) {
    diff_editor(lapce, move |diff| {
        let doc = if right { &diff.right } else { &diff.left }.doc();
        let text = doc.buffer.get_untracked();
        let mut hints = SpansBuilder::new(text.len());
        for line in lines {
            let start = text.offset_of_line(line);
            let hint = InlayHint {
                position: text.offset_to_position(start),
                label: InlayHintLabel::String(label.clone()),
                kind: None,
                text_edits: None,
                tooltip: None,
                padding_left: None,
                padding_right: None,
                data: None,
            };
            let end = (start + 1).min(text.len());
            hints.add_span(Interval::new(start, end), hint);
        }
        doc.inlay_hints.set(Some(hints.build()));
        doc.clear_text_cache();
    });
    lapce.settle();
}

fn stays_level_over_any_change(seed: u64) {
    let mut random = Random(seed);
    let line = |n: usize| match n % 5 {
        0 => long(&format!("line {n}")),
        1 => format!("\t\ttabs {n} {}\n", "of a line\t".repeat(8)),
        2 => format!("{}indented{n}{}\n", " ".repeat(20), "x".repeat(30)),
        _ => format!("line {n}\n"),
    };
    let before: String = (0..120).map(line).collect();
    let after: String = (0..120)
        .map(|n| match n {
            20 | 21 => String::new(),
            50 | 90 => long(&format!("changed {n}")).repeat(2),
            _ => line(n),
        })
        .collect();
    let mut lapce = open_two_files(&before, &after, 1100, 700);
    let origin = sides(&lapce).origin[1];
    for step in 0..40 {
        let right = random.below(3) > 0;
        let last = diff_editor(&lapce, move |diff| {
            let side = if right { &diff.right } else { &diff.left };
            side.editor.last_line()
        });
        let first = first_lines_in_view(&lapce);
        let first = [0, 1]
            .into_iter()
            .find_map(|i| Some((i, first[i].clone()?)));
        // Two lines can be alike, and one of them go.
        let copies_before = first.clone().map_or(0, |(i, text)| {
            diff_editor(&lapce, move |diff| {
                let side = [&diff.right, &diff.left][i];
                let whole = side.editor.rope_text().text().to_string();
                whole.matches(&text).count()
            })
        });
        // A view that the end of the text holds short of its line goes back to that line.
        let was_at_the_end = is_at_the_end(&lapce);
        let caret_before = whole_cursors(&lapce);
        let row_before = [false, true].map(|right| caret_row(&lapce, right));
        let at = random.below(last);
        let new = |n: usize| match n {
            0 => long(&format!("new {step}")),
            _ => format!("new {step}\n"),
        };
        let mut scrolls = false;
        let what = match random.below(8) {
            0 => {
                let width = [1500, 1100, 900][random.below(3)];
                resized_window_layout(&mut lapce, width, 700);
                format!("{width} wide")
            }
            1 => {
                edit_lines(&mut lapce, right, at..at, new(random.below(2)));
                format!("a line into {at}, right {right}")
            }
            2 => {
                let end = (at + 1 + random.below(6)).min(last);
                edit_lines(&mut lapce, right, at..end, String::new());
                format!("lines {at} to {end} taken away, right {right}")
            }
            3 => {
                edit_lines(&mut lapce, right, at..at + 1, new(random.below(2)));
                format!("line {at} changed, right {right}")
            }
            4 => {
                let last = last.min(100);
                let mut lines: Vec<usize> =
                    (0..5).map(|_| random.below(last)).collect();
                lines.sort();
                lines.dedup();
                give_hints(&mut lapce, right, lines);
                format!("hints, right {right}")
            }
            5 => {
                scrolls = true;
                put_caret_on(&mut lapce, right, at, 0);
                format!("the caret in {at}, right {right}")
            }
            6 => {
                scrolls = true;
                run_on(&mut lapce, right, CommandKind::Edit(EditCommand::Undo));
                format!("undo, right {right}")
            }
            _ => {
                scrolls = true;
                let by = random.below(20) as f32 - 10.0;
                turn_wheel(&lapce, origin.x + 100.0, origin.y + 80.0, 0.0, by);
                lapce.settle();
                format!("the wheel by {by}")
            }
        };
        let when = format!("seed {seed}, step {step}, {what}");
        let sides = sides(&lapce);
        // One long block of changes can fill the view.
        level_lines(&sides, &when);
        assert_at_one_height(&sides, &when);
        assert_scrolled_as_told(&mut lapce, &when);
        let (fresh, caret_is_shown, still_there) = {
            let first = first.clone();
            diff_editor(&lapce, move |diff| {
                let EditorViewKind::Diff(info) = diff.right.kind.get_untracked()
                else {
                    panic!("a diff");
                };
                let changes = info.changes.get_untracked();
                let fresh = DiffRows::new(&changes, |side, line| {
                    let editor = match side {
                        Side::Left => &diff.left.editor,
                        Side::Right => &diff.right.editor,
                    };
                    // Kept nowhere: floem would not lay the line out itself any more.
                    let wrap = editor.lines().wrap();
                    editor.new_text_layout(line, 0, wrap).line_count()
                });
                let hides_caret = |editor: &EditorData, side: Side| {
                    let editor = &editor.editor;
                    let offset = editor.cursor.get_untracked().offset();
                    fresh.hides(side, editor.line_of_offset(offset))
                };
                let caret_is_hidden = hides_caret(&diff.left, Side::Left)
                    || hides_caret(&diff.right, Side::Right);
                let still_there = first.is_some_and(|(i, text)| {
                    let side = [&diff.right, &diff.left][i];
                    let whole = side.editor.rope_text().text().to_string();
                    whole.matches(&text).count() == copies_before
                });
                (
                    fresh == *info.rows.get_untracked(),
                    !caret_is_hidden,
                    still_there,
                )
            })
        };
        assert!(fresh, "{when}: the table is that of the lines");
        assert!(caret_is_shown, "{when}: the caret is in a shown line");
        let went = caret_row(&lapce, right) != row_before[right as usize];
        if went && (what.starts_with("the caret") || what.starts_with("undo")) {
            assert_caret_in_view(&lapce, right, &when);
        }
        // The view goes to a caret that has moved, in a diff as in any editor.
        scrolls |= whole_cursors(&lapce) != caret_before;
        if let Some((i, line)) = first
            && !scrolls
            && !was_at_the_end
            && still_there
        {
            let now = &first_lines_in_view(&lapce)[i];
            assert_eq!(now.as_ref(), Some(&line), "{when}");
        }
    }
}

pub fn a_diff_stays_level_over_any_change() {
    stays_level_over_any_change(0x2545_f491_4f6c_dd1d);
}

/// An undo on the left with its caret far from the view.
pub fn a_diff_stays_level_over_changes_and_a_far_undo() {
    stays_level_over_any_change(14_912_788_301_776_526_209);
}

/// Lines come into view above those that were there, and are laid out then.
pub fn a_diff_stays_level_over_lines_that_come_into_view() {
    stays_level_over_any_change(2_541_360_246_100_669_508);
}

pub fn a_diff_stays_level_over_other_changes() {
    stays_level_over_any_change(0x9e37_79b9_7f4a_7c15);
}

/// The window's height at which a row of a side is drawn, from its top.
fn row_y(sides: &Sides, right: bool, line: usize, index: usize) -> f64 {
    let rows = &sides.drawn[right as usize];
    let row = rows.iter().find(|row| (row.0, row.1) == (line, index));
    let row = row.unwrap_or_else(|| panic!("row {index} of line {line} is drawn"));
    sides.origin[right as usize].y + row.2
}

/// The row of the editor on one side that its caret is on.
fn caret_row(lapce: &Lapce, right: bool) -> (usize, usize) {
    diff_editor(lapce, move |diff| {
        let editor = if right { &diff.right } else { &diff.left };
        let editor = &editor.editor;
        let cursor = editor.cursor.get_untracked();
        let row = editor.rvline_of_offset(cursor.offset(), cursor.affinity());
        (row.line, row.line_index)
    })
}

pub fn a_click_on_a_row_of_a_wrapped_diff_goes_to_that_row() {
    let mut lapce = open(wrapped_diff(), 1100, 1800);
    let sides = sides(&lapce);
    for right in [false, true] {
        let rows = &sides.drawn[right as usize];
        assert!(rows.iter().any(|row| row.1 > 1), "rows of wrapped lines");
        for &(line, index, _) in rows.iter().take(24) {
            let x = sides.origin[right as usize].x + 5.0;
            let y = row_y(&sides, right, line, index) + 5.0;
            lapce.click_at(x, y);
            lapce.settle();
            assert_eq!(caret_row(&lapce, right), (line, index), "right: {right}");
        }
    }
}

pub fn up_and_down_go_through_every_row_of_a_wrapped_diff() {
    let mut lapce = open(wrapped_diff(), 1100, 1800);
    put_caret(&mut lapce, 0, 0);
    let rows = sides(&lapce).drawn[1].clone();
    let mut passed = vec![caret_row(&lapce, true)];
    for _ in 0..20 {
        run(&mut lapce, CommandKind::Move(MoveCommand::Down));
        passed.push(caret_row(&lapce, true));
    }
    let drawn: Vec<_> = rows.iter().map(|row| (row.0, row.1)).collect();
    assert_eq!(passed, drawn[..21]);
    for row in drawn[..20].iter().rev() {
        run(&mut lapce, CommandKind::Move(MoveCommand::Up));
        assert_eq!(caret_row(&lapce, true), *row);
    }
}

/// The runs of rows with a colour or a pattern, as the first row and how many there are.
fn sections(lapce: &Lapce, right: bool) -> Vec<(usize, usize, bool)> {
    diff_editor(lapce, move |diff| {
        let editor = if right { &diff.right } else { &diff.left };
        let lines = editor.screen_lines().get_untracked();
        let sections = lines.diff_sections.expect("a diff has them");
        let hatched =
            |kind: &DiffSectionKind| matches!(kind, DiffSectionKind::NoCode);
        sections
            .iter()
            .map(|section| (section.y_idx, section.height, hatched(&section.kind)))
            .collect()
    })
}

pub fn the_colour_of_a_changed_line_covers_all_its_rows() {
    let lapce = open(wrapped_diff(), 1100, 1800);
    let sides = sides(&lapce);
    let [left, right] = [false, true].map(|right| {
        let rows = &sides.drawn[right as usize];
        let of = rows.iter().filter(|row| row.0 == 4);
        let top = (of.clone().next().unwrap().2 / sides.line_height) as usize;
        (top, of.count())
    });
    // Line 4 "was so", with rows of its own, and "is so", with one.
    assert_eq!(left.0, right.0);
    assert!(left.1 > 1 && right.1 == 1, "{left:?} {right:?}");
    assert_eq!(sections(&lapce, false)[0], (left.0, left.1, false));
    assert_eq!(
        sections(&lapce, true)[..2],
        [(right.0, 1, false), (right.0 + 1, left.1 - 1, true)]
    );
}

pub fn a_bar_stands_under_the_last_row_of_a_wrapped_line() {
    let text = |first: &str| -> String {
        let line = |n: usize| match n {
            0 => format!("{first}\n"),
            3 => long("3 as"),
            n => format!("line {n}\n"),
        };
        (0..30).map(line).collect()
    };
    // Line 3 is the last one shown, and wraps on the left.
    let fixture = Fixture::new()
        .file("changed.txt", &text("was"))
        .git("main", &[("changed.txt", &text("is"))]);
    let mut lapce = open(fixture, 1100, 1800);
    give_hints(&mut lapce, false, vec![3]);
    let sides = sides(&lapce);
    let rows = |side: usize| sides.drawn[side].iter().filter(|r| r.0 == 3).count();
    assert!(
        rows(0) > rows(1) && rows(1) > 1,
        "the left side is the taller"
    );
    let (row, bar) = diff_editor(&lapce, |diff| {
        let (rows, side) = diff.left.diff_rows().unwrap();
        let rows = rows.get_untracked();
        (
            rows.row_of_line(side, 3).unwrap(),
            rows.bars().next().unwrap().0,
        )
    });
    assert_eq!(bar, row + rows(0));
    let label = lapce.node_bounds("Label value=\"27 Hidden Lines\"");
    let bar_y = sides.origin[0].y + bar as f64 * sides.line_height;
    assert!(
        label.1 >= bar_y - 1.0
            && label.1 + label.3 <= bar_y + sides.line_height + 1.0,
        "{label:?} is on the row at {bar_y}"
    );
}

pub fn a_diff_without_wrapped_lines_has_a_row_for_each() {
    let lapce = open(diff_with_bars(), 1500, 1800);
    let sides = sides(&lapce);
    // A bar, the lines around 10, a bar, those around 30, and so on. The view has room for all.
    let mut expected = Vec::new();
    for (first, last) in [(7, 13), (27, 33), (47, 53)] {
        expected.push(None);
        expected.extend((first..=last).map(Some));
    }
    expected.push(None);
    let y = |i: usize| i as f64 * sides.line_height;
    let expected: Drawn = (0..)
        .zip(expected)
        .filter_map(|(i, line)| Some((line?, 0, y(i))))
        .collect();
    assert_eq!(sides.drawn, [expected.clone(), expected]);
    assert_eq!(
        sections(&lapce, true),
        [(4, 1, false), (12, 1, false), (20, 1, false)]
    );
}

pub fn a_find_in_hidden_lines_shows_them() {
    let mut lapce = open_with_bars();
    resized_window_layout(&mut lapce, 1500, 700);
    put_caret(&mut lapce, 10, 0);
    diff_editor(&lapce, |diff| diff.right.common.find.set_find("line 20"));
    run(&mut lapce, CommandKind::Focus(FocusCommand::SearchForward));
    assert_eq!(caret(&lapce).0, 20);
    let sides = sides(&lapce);
    let y = row_y(&sides, true, 20, 0) - sides.origin[1].y;
    assert!(
        y > sides.view[1].y0 - 0.5 && y < sides.view[1].y1,
        "line 20 at {y}"
    );
    assert_level(&sides, "after a find");
}

pub fn a_selection_over_a_wrapped_diff_is_what_the_pointer_has_passed() {
    let mut lapce = open(wrapped_diff(), 1100, 1800);
    let sides = sides(&lapce);
    let x = sides.origin[1].x + 1.0;
    // From the second row of line 2, over the changed line 4, to line 7.
    lapce.pointer_down("primary", x, row_y(&sides, true, 2, 1) + 5.0);
    move_pointer(&lapce, x, row_y(&sides, true, 7, 0) + 5.0);
    lapce.settle();
    lapce.pointer_up("primary", x, row_y(&sides, true, 7, 0) + 5.0);
    lapce.settle();
    let (selected, expected) = diff_editor(&lapce, |diff| {
        let editor = &diff.right.editor;
        let row = editor.rvline_info(RVLine::new(2, 1));
        let start = row.interval.start;
        let end = editor.offset_of_line(7);
        let cursor = editor.cursor.get_untracked();
        ((cursor.start_offset(), cursor.offset()), (start, end))
    });
    assert_eq!(selected, expected);
}

/// `lines` lines of which those `at` are `changed`.
fn lines_with(changed: &str, at: &[usize], lines: usize) -> String {
    let line = |n: usize| match at.contains(&n) {
        true => format!("{changed} {n} here\n"),
        false => format!("line {n} here\n"),
    };
    (0..lines).map(line).collect()
}

/// a.txt with changes in 10, 30 and 50, and b.txt with changes in 25 and 70.
fn two_changed_files() -> Fixture {
    let text = |changed: &str| {
        [
            lines_with(changed, &[10, 30, 50], 60),
            lines_with(changed, &[25, 70], 90),
        ]
    };
    let ([a, b], [now_a, now_b]) = (text("was"), text("now"));
    Fixture::new()
        .file("a.txt", &a)
        .file("b.txt", &b)
        .git("main", &[("a.txt", &now_a), ("b.txt", &now_b)])
}

/// How many lines each bar stands for.
fn hidden_lines(lapce: &Lapce) -> Vec<usize> {
    diff_editor(lapce, |diff| {
        let Some((rows, _)) = diff.right.diff_rows() else {
            return Vec::new();
        };
        rows.with_untracked(|rows| rows.bars().map(|bar| bar.2).collect())
    })
}

#[track_caller]
fn assert_b_has_just_opened(lapce: &mut Lapce) {
    lapce.wait_until_app("b.txt's changes come", |lapce| {
        diff_editor(lapce, |diff| {
            let text = diff.right.editor.text().to_string();
            text.contains("now 70") && !diff.right.kind.get_untracked().is_normal()
        })
    });
    lapce.settle();
    assert_eq!(hidden_lines(lapce), [22, 38, 17]);
    assert_eq!(caret(lapce), (25, 0));
    let view = sides(lapce).view[1];
    assert_eq!(view.y0, 0.0, "the view is at the first difference");
}

pub fn a_second_file_in_a_diffs_tab_opens_as_the_first_did() {
    let mut lapce = Lapce::start(two_changed_files());
    resized_window_layout(&mut lapce, 1500, 1800);
    let name = |name: &str| format!("Label value=\"{name}\"");
    lapce.wait_for("the explorer lists a.txt", |o| has_node(o, &name("a.txt")));
    lapce.open_source_control();
    lapce.wait_for("Source Control lists b.txt", |o| {
        has_node(o, &name("b.txt"))
    });
    lapce.click_node(&name("a.txt"));
    lapce.wait_until_app("a.txt's changes come", |lapce| {
        read_first_tab(lapce, |tab| {
            let diffs = tab.main_split.diff_editors.get_untracked();
            diffs
                .values()
                .any(|diff| !diff.right.kind.get_untracked().is_normal())
        })
    });
    lapce.settle();
    assert_eq!(hidden_lines(&lapce).len(), 4);
    lapce.click_node(&name("b.txt"));
    lapce.settle();
    assert_b_has_just_opened(&mut lapce);
}

/// b.txt open in an editor, with its text there.
pub fn b_is_open() -> Lapce {
    let mut lapce = Lapce::start(two_changed_files());
    resized_window_layout(&mut lapce, 1500, 1800);
    let label = "Label value=\"b.txt\"";
    lapce.wait_for("the explorer lists b.txt", |o| has_node(o, label));
    lapce.click_node(label);
    lapce.wait_until_app("b.txt has its text", |lapce| {
        lapce
            .document_text("b.txt")
            .is_some_and(|text| !text.is_empty())
    });
    lapce.settle();
    lapce
}

pub fn open_changes(lapce: &mut Lapce, file: &str) {
    let path = lapce.fixture.workspace().join(file);
    read_first_tab(lapce, move |tab| {
        let command = InternalCommand::OpenFileChanges {
            old: path.clone(),
            version: "head".to_string(),
            path,
            is_left_out: false,
        };
        tab.common.internal_command.send(command);
    });
    lapce.settle();
}

pub fn the_changes_of_a_file_that_is_open_already_have_their_bars() {
    let mut lapce = b_is_open();
    open_changes(&mut lapce, "b.txt");
    assert_b_has_just_opened(&mut lapce);
}

pub fn the_changes_of_another_open_file_do_not_have_the_caret_of_the_first() {
    let mut lapce = b_is_open();
    open_changes(&mut lapce, "a.txt");
    lapce.wait_until_app("a.txt's changes come", |lapce| {
        !hidden_lines(lapce).is_empty()
    });
    put_caret_on(&mut lapce, false, 30, 3);
    put_caret(&mut lapce, 50, 3);
    open_changes(&mut lapce, "b.txt");
    assert_b_has_just_opened(&mut lapce);
    assert_eq!(caret_row(&lapce, false), (25, 0), "the head's caret");
}

/// a.txt with changes, and added.txt, which the head does not have, top.txt, whose first lines are
/// gone, and gone.txt, which is.
fn changed_added_and_gone() -> Fixture {
    let lines = |from: usize| -> String {
        let line = |n: usize| match n % 3 {
            0 => long(&format!("line {n}")),
            _ => format!("line {n}\n"),
        };
        (from..150).map(line).collect()
    };
    Fixture::new()
        .file("a.txt", &lines_with("was", &[10, 30, 50], 60))
        .file("top.txt", &lines(0))
        .file("gone.txt", &lines(0))
        .git(
            "main",
            &[
                ("a.txt", &lines_with("now", &[10, 30, 50], 60)),
                ("top.txt", &lines(60)),
                ("added.txt", &lines(0)),
            ],
        )
}

/// Opens the changes of `file`, by themselves or in the tab of those of a.txt.
fn open_after_a(file: &str, after_a: bool) -> Lapce {
    let mut lapce = Lapce::start(changed_added_and_gone());
    resized_window_layout(&mut lapce, 1100, 1100);
    std::fs::remove_file(lapce.fixture.workspace().join("gone.txt")).unwrap();
    let label = "Label value=\"a.txt\"";
    lapce.wait_for("the explorer lists a.txt", |o| has_node(o, label));
    let files = if after_a {
        vec!["a.txt", file]
    } else {
        vec![file]
    };
    for file in files {
        open_changes(&mut lapce, file);
        let name = file.to_string();
        lapce.wait_until_app("its changes come", move |lapce| {
            let name = name.clone();
            diff_editor(lapce, move |diff| {
                let path = diff.right.doc().content.get_untracked();
                let is_it = path.path().is_some_and(|path| path.ends_with(&name));
                is_it && !diff.right.kind.get_untracked().is_normal()
            })
        });
        lapce.settle();
    }
    lapce
}

#[track_caller]
fn assert_keeps_its_first_line(after_a: bool) {
    let mut lapce = open_after_a("added.txt", after_a);
    let origin = sides(&lapce).origin[1];
    turn_wheel(&lapce, origin.x + 50.0, origin.y + 60.0, 0.0, -20.0);
    lapce.settle();
    let first = first_lines_in_view(&lapce)[0].clone();
    assert!(first.is_some() && sides(&lapce).view[1].y0 > 0.0);
    for width in [1000, 900, 1100] {
        resized_window_layout(&mut lapce, width, 1100);
        assert_eq!(first_lines_in_view(&lapce)[0], first, "{width} wide");
    }
    edit_lines(&mut lapce, true, 2..2, "put in\n".repeat(8));
    assert_eq!(first_lines_in_view(&lapce)[0], first, "after an edit above");
    assert_scrolled_as_told(&mut lapce, "after an edit above");
}

pub fn a_file_that_the_head_does_not_have_keeps_its_first_line() {
    assert_keeps_its_first_line(false);
}

pub fn a_file_that_the_head_does_not_have_keeps_it_after_another_file() {
    assert_keeps_its_first_line(true);
}

/// The changes against no text yet and those against an empty one stand in the same rows.
pub fn a_file_that_the_head_does_not_have_keeps_it_when_that_is_told_late() {
    let mut lapce = open_after_a("added.txt", false);
    read_first_tab(&lapce, |tab| {
        let editors = tab.main_split.editors;
        let diffs = tab.main_split.diff_editors.get_untracked();
        let diff = diffs.values().next().expect("a diff editor");
        let content = diff.left.doc().content.get_untracked();
        let common = diff.left.common.clone();
        let left = Doc::new_history(diff.scope, content, editors, common);
        diff.left.update_doc(left.into());
    });
    lapce.settle();
    diff_editor(&lapce, |diff| diff.left.doc().init_content(Rope::from("")));
    lapce.settle();
    let origin = sides(&lapce).origin[1];
    turn_wheel(&lapce, origin.x + 50.0, origin.y + 60.0, 0.0, -20.0);
    lapce.settle();
    let first = first_lines_in_view(&lapce)[0].clone();
    assert!(first.is_some() && sides(&lapce).view[1].y0 > 0.0);
    resized_window_layout(&mut lapce, 900, 1100);
    assert_eq!(first_lines_in_view(&lapce)[0], first);
}

/// A line goes above the view and another comes below it, and each row has a line as before.
pub fn an_edit_that_leaves_the_rows_as_they_are_moves_the_first_line_too() {
    let text: String = (0..150).map(|n| format!("line {n}\n")).collect();
    let mut lapce = open_two_files("", &text, 1100, 1100);
    put_at_top(&mut lapce, 60, 0);
    let first = first_lines_in_view(&lapce)[0].clone();
    assert_eq!(first.as_deref(), Some("line 60\n"));
    diff_editor(&lapce, |diff| {
        let editor = &diff.right.editor;
        let at = |line| editor.offset_of_line(line);
        let region =
            |from, to| Selection::region(at(from), at(to), CursorAffinity::Backward);
        let edits = [(region(5, 6), ""), (region(120, 120), "one more\n")];
        diff.right.doc().do_raw_edit(&edits, EditType::InsertChars);
    });
    lapce.settle();
    assert_eq!(first_lines_in_view(&lapce)[0], first);
    assert_scrolled_as_told(&mut lapce, "after the edit");
}

pub fn a_file_whose_first_lines_are_gone_opens_at_the_top() {
    let mut lapce = open_after_a("top.txt", false);
    assert_scrolled_as_told(&mut lapce, "by itself");
    assert_eq!(sides(&lapce).view[1].y0, 0.0);
}

pub fn a_file_whose_first_lines_are_gone_opens_at_the_top_after_another() {
    let mut lapce = open_after_a("top.txt", true);
    assert_scrolled_as_told(&mut lapce, "after a.txt");
    assert_eq!(sides(&lapce).view[1].y0, 0.0);
}

pub fn a_deleted_file_opens_at_the_top_after_another() {
    let mut lapce = open_after_a("gone.txt", true);
    assert_scrolled_as_told(&mut lapce, "after a.txt");
    assert_eq!(sides(&lapce).view[1].y0, 0.0);
}

pub fn the_last_rows_are_reached_after_a_change_of_the_windows_height() {
    let text: String = (0..100).map(|n| format!("line {n}\n")).collect();
    let mut lapce = Lapce::start(Fixture::new().file("b.txt", &text));
    resized_window_layout(&mut lapce, 1100, 1100);
    let label = "Label value=\"b.txt\"";
    lapce.wait_for("the explorer lists b.txt", |o| has_node(o, label));
    lapce.click_node(label);
    lapce.wait_until_app("b.txt has its text", |lapce| {
        lapce.document_text("b.txt").is_some_and(|t| !t.is_empty())
    });
    lapce.settle();
    for height in [700, 1500, 1100, 600] {
        resized_window_layout(&mut lapce, 1100, height);
        let read = |lapce: &Lapce| {
            read_first_tab(lapce, |tab| {
                let editor = tab.main_split.active_editor.get_untracked().unwrap();
                let origin = editor.window_origin().get_untracked();
                let rows = editor.editor.last_vline().get() as f64;
                let line_height = editor.editor.line_height(0) as f64;
                let top = editor.viewport().get_untracked().y0;
                (origin, top, rows * line_height)
            })
        };
        let (origin, ..) = read(&lapce);
        let (x, y) = (origin.x + 30.0, origin.y + 40.0);
        turn_wheel(&lapce, x, y, 0.0, -1000.0);
        lapce.settle();
        let (_, top, last_row) = read(&lapce);
        assert!(
            (top - last_row).abs() < 1.0,
            "{height} high: the last row, at {last_row}, is at the top, {top}"
        );
        turn_wheel(&lapce, x, y, 0.0, 1000.0);
        lapce.settle();
    }
}

/// Near the end, with room to scroll beyond the last line.
pub fn a_higher_window_keeps_an_editors_first_line() {
    let text: String = (0..100).map(|n| format!("line {n}\n")).collect();
    let mut lapce = Lapce::start(Fixture::new().file("b.txt", &text));
    resized_window_layout(&mut lapce, 1100, 700);
    open_confirmed(&mut lapce, "b.txt");
    lapce.wait_until_app("b.txt has its text", |lapce| {
        lapce.document_text("b.txt").is_some_and(|t| !t.is_empty())
    });
    lapce.settle();
    let top = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            let line_height = editor.editor.line_height(0) as f64;
            editor.viewport().get_untracked().y0 / line_height
        })
    };
    read_first_tab(&lapce, |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        let line_height = editor.editor.line_height(0) as f64;
        editor
            .scroll_to()
            .set(Some(Vec2::new(-1.0, 90.0 * line_height)));
    });
    lapce.settle();
    assert_eq!(top(&lapce), 90.0);
    for (width, height) in [(1100, 1500), (1500, 700), (1100, 900), (1500, 1500)] {
        resized_window_layout(&mut lapce, width, height);
        assert_eq!(top(&lapce), 90.0, "{width} x {height}");
    }
}

/// The bottom panel is as high as the text without its last row, so that the view gets as high as
/// its content was.
pub fn an_editor_scrolls_to_its_end_after_the_bottom_panel_goes() {
    let text: String = (0..15).map(|n| format!("line {n}\n")).collect();
    let mut lapce = Lapce::start(Fixture::new().file("b.txt", &text));
    resized_window_layout(&mut lapce, 1100, 800);
    open_confirmed(&mut lapce, "b.txt");
    lapce.wait_until_app("b.txt has its text", |lapce| {
        lapce.document_text("b.txt").is_some_and(|t| !t.is_empty())
    });
    lapce.settle();
    let view = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            let origin = editor.window_origin().get_untracked();
            (editor.viewport().get_untracked(), origin)
        })
    };
    for height in [700, 800, 910, 1000] {
        resized_window_layout(&mut lapce, 1100, height);
        let low = view(&lapce).0.height();
        lapce.run_command("Toggle Bottom Panel");
        lapce.settle();
        let (shown, origin) = view(&lapce);
        assert_eq!((shown.height() - low).round(), 300.0);
        turn_wheel(&lapce, origin.x + 50.0, origin.y + 60.0, 0.0, -1000.0);
        lapce.settle();
        assert_eq!(view(&lapce).0.y0, 300.0, "{height} high");
        lapce.run_command("Toggle Bottom Panel");
        lapce.settle();
    }
}

/// The rows stay as they are, so nothing tells the diff of the change.
pub fn a_higher_window_keeps_the_first_line_of_a_diff_that_wraps_at_a_width() {
    let [left, right] = ["was", "now"].map(long_and_short);
    let settings = "[editor]\nwrap-style = \"wrap-width\"\nwrap-width = 400\n";
    let mut lapce = open_two_files_with(settings, &left, &right, 1100, 700);
    put_at_top(&mut lapce, 147, 0);
    assert_eq!(into_line(&lapce, 147, 0), 0.0);
    resized_window_layout(&mut lapce, 1500, 1500);
    assert_eq!(into_line(&lapce, 147, 0), 0.0);
    assert_scrolled_as_told(&mut lapce, "in a higher window");
}

/// The head's text comes after the changes against none have been made.
pub fn a_diff_has_its_bars_when_the_heads_text_comes_late() {
    let mut lapce = b_is_open();
    let path = lapce.fixture.workspace().join("b.txt");
    let diffs = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let diffs = tab.main_split.diff_editors.get_untracked();
            diffs.keys().copied().collect::<Vec<_>>()
        })
    };
    assert!(diffs(&lapce).is_empty());
    read_first_tab(&lapce, move |tab| {
        let main_split = &tab.main_split;
        let common = main_split.common.clone();
        let (right, _) = main_split.get_doc(path.clone(), None);
        assert!(right.loaded());
        let history = DocContent::History(DocHistory {
            path,
            version: "head".to_string(),
        });
        let cx = main_split.scope;
        let left = Doc::new_history(cx, history, main_split.editors, common.clone());
        let id = DiffEditorId::next();
        let tab_id = EditorTabId::next();
        let editors = main_split.editors;
        let diff =
            DiffEditorData::new(cx, id, tab_id, left.into(), right, editors, common);
        main_split
            .diff_editors
            .update(|diffs| drop(diffs.insert(id, diff)));
    });
    lapce.wait_until_app("the changes against no text come", |lapce| {
        diff_editor(lapce, |diff| !diff.right.kind.get_untracked().is_normal())
    });
    lapce.settle();
    diff_editor(&lapce, |diff| {
        let text = lines_with("was", &[25, 70], 90);
        diff.left.doc().init_content(Rope::from(text));
    });
    lapce.settle();
    lapce.wait_until_app("the changes come", |lapce| {
        diff_editor(lapce, |diff| {
            let (rows, side) = diff.left.diff_rows().unwrap();
            rows.with_untracked(|rows| rows.row_of_line(side, 25).is_some())
        })
    });
    lapce.settle();
    assert_eq!(hidden_lines(&lapce), [22, 38, 17]);
    assert_eq!(caret(&lapce), (25, 0));
}

/// A diff of two files, so that both sides can be edited.
fn open_two_files(left: &str, right: &str, width: u32, height: u32) -> Lapce {
    open_two_files_with("", left, right, width, height)
}

fn open_two_files_with(
    settings: &str,
    left: &str,
    right: &str,
    width: u32,
    height: u32,
) -> Lapce {
    let fixture = Fixture::new().file("a.txt", left).file("b.txt", right);
    let fixture = fixture.settings(settings);
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, width, height);
    let label = "Label value=\"b.txt\"";
    lapce.wait_for("the explorer lists b.txt", |o| has_node(o, label));
    let root = lapce.fixture.workspace();
    let (left_path, right_path) = (root.join("a.txt"), root.join("b.txt"));
    read_first_tab(&lapce, move |tab| {
        let command = InternalCommand::OpenDiffFiles {
            left_path,
            right_path,
        };
        tab.common.internal_command.send(command);
    });
    lapce.wait_until_app("the changes come", |lapce| {
        read_first_tab(lapce, |tab| {
            let diffs = tab.main_split.diff_editors.get_untracked();
            diffs
                .values()
                .any(|diff| !diff.right.kind.get_untracked().is_normal())
        })
    });
    lapce.settle();
    lapce
}

pub fn a_bar_expands_after_an_edit_on_the_left_side_alone() {
    let [left, right] =
        ["was", "now"].map(|text| lines_with(text, &[10, 30, 50], 60));
    let mut lapce = open_two_files(&left, &right, 1500, 1800);
    let before = hidden_lines(&lapce);
    assert_eq!(before.len(), 4);
    diff_editor(&lapce, |diff| {
        let editor = &diff.left.editor;
        let start = editor.offset_of_line(10);
        let caret = Selection::region(start, start, CursorAffinity::Backward);
        let doc = diff.left.doc();
        doc.do_raw_edit(&[(caret, "one more\n")], EditType::InsertChars);
    });
    lapce.settle();
    assert_eq!(hidden_lines(&lapce), before);
    expand_the_last_bar(&mut lapce);
    assert_eq!(hidden_lines(&lapce), before[..3], "the last bar has gone");
}

/// By a click on its button.
fn expand_the_last_bar(lapce: &mut Lapce) {
    let outline = lapce.snapshot();
    let expand = "Label value=\"Expand All\"";
    let buttons = outline.lines().filter(|line| line.contains(expand));
    let last = buttons
        .filter_map(bounds)
        .max_by(|a, b| a.1.total_cmp(&b.1));
    let (x, y, width, height) = last.expect("a bar with bounds");
    lapce.click_at(x + width / 2.0, y + height / 2.0);
    lapce.settle();
}

/// Claims that each side's text stands where its editor takes it to be, and both at one height.
/// The editor's own viewport can be wrong, so this asks the views.
#[track_caller]
fn assert_scrolled_as_told(lapce: &mut Lapce, when: &str) {
    let sides = sides(lapce);
    let outline = lapce.snapshot();
    let texts = outline
        .lines()
        .filter(|line| line.contains("MultilineTextInput"));
    // The commit message is one too, to the left of both.
    let tops: Vec<f64> = texts
        .filter_map(bounds)
        .filter(|text| text.0 + text.2 > sides.origin[0].x)
        .map(|text| text.1)
        .collect();
    // A new or a deleted file has one column.
    let shown = match diff_editor(lapce, |diff| diff.front()) {
        Front::One(side) => vec![side as usize],
        _ => vec![0, 1],
    };
    assert_eq!(tops.len(), shown.len(), "{when}: its texts");
    assert!(
        tops.iter().all(|top| (top - tops[0]).abs() < 0.1),
        "{when}: the sides are scrolled as one, {tops:?}"
    );
    for (i, top) in shown.into_iter().zip(&tops) {
        let scrolled = sides.origin[i].y - top;
        assert!(
            (scrolled - sides.view[i].y0).abs() < 1.5,
            "{when}: side {i} is scrolled by {scrolled}, {:?}",
            sides.view[i]
        );
    }
}

pub fn up_at_a_bar_with_wrapped_lines_above_scrolls_nothing() {
    let text = |changed: &str| -> String {
        let line = |n: usize| match n {
            30 => long(changed),
            n => long(&format!("line {n}")),
        };
        (0..60).map(line).collect()
    };
    let fixture = Fixture::new()
        .file("changed.txt", &text("was"))
        .git("main", &[("changed.txt", &text("now"))]);
    let mut lapce = open(fixture, 1100, 900);
    assert_scrolled_as_told(&mut lapce, "just open");
    put_caret(&mut lapce, 27, 0);
    for command in [
        CommandKind::Move(MoveCommand::Up),
        CommandKind::Move(MoveCommand::Left),
        CommandKind::Move(MoveCommand::WordBackward),
        CommandKind::Scroll(ScrollCommand::PageUp),
    ] {
        for at in [At::Insert((27, 0), (27, 0)), At::Normal((27, 0))] {
            put_cursor(&mut lapce, at);
            run(&mut lapce, command.clone());
            assert_eq!(caret(&lapce), (27, 0), "{command:?}");
            let when = format!("{command:?} from {at:?}");
            assert_scrolled_as_told(&mut lapce, &when);
        }
    }
}

/// An undo moves the caret, and the view goes there. Only without a caret that has moved does it
/// hold its first line.
fn undo_far_away(right: bool) {
    let text = |changed: &str| -> String {
        let line = |n: usize| match n % 12 {
            3 => long(&format!("{changed} {n}")),
            n => long(&format!("line {n}")),
        };
        (0..150).map(line).collect()
    };
    let mut lapce = open_two_files(&text("was"), &text("now"), 1100, 700);
    let lines = "one more\n".repeat(8);
    put_caret_on(&mut lapce, right, 15, 0);
    edit_lines(&mut lapce, right, 4..4, lines);
    let origin = sides(&lapce).origin[1];
    for down in [-20.0, -1000.0] {
        turn_wheel(&lapce, origin.x + 100.0, origin.y + 80.0, 0.0, down);
        lapce.settle();
        run_on(&mut lapce, right, CommandKind::Edit(EditCommand::Undo));
        assert_scrolled_as_told(&mut lapce, &format!("undone, right {right}"));
        assert_caret_in_view(&lapce, right, "undone");
        run_on(&mut lapce, right, CommandKind::Edit(EditCommand::Redo));
        assert_scrolled_as_told(&mut lapce, &format!("redone, right {right}"));
        assert_caret_in_view(&lapce, right, "redone");
    }
}

pub fn an_undo_far_away_takes_both_sides_to_its_caret() {
    undo_far_away(true);
}

pub fn an_undo_far_away_on_the_left_takes_both_sides_to_its_caret() {
    undo_far_away(false);
}

/// 150 lines, many of them wrapped, with changes in between.
fn long_and_short(changed: &str) -> String {
    let line = |n: usize| match n {
        n if n % 5 == 3 => format!("{changed} {n}\n"),
        n if n % 2 == 0 => long(&format!("line {n}")),
        n => format!("line {n}\n"),
    };
    (0..150).map(line).collect()
}

pub fn an_edit_above_the_view_leaves_its_first_line() {
    let [left, right] = ["was", "now"].map(long_and_short);
    let mut lapce = open_two_files(&left, &right, 1100, 1100);
    let origin = sides(&lapce).origin[1];
    turn_wheel(&lapce, origin.x + 50.0, origin.y + 60.0, 0.0, -80.0);
    lapce.settle();
    let cursors = whole_cursors(&lapce);
    let first = first_lines_in_view(&lapce);
    let i = first
        .iter()
        .position(Option::is_some)
        .expect("a line there");
    for (right, out, text) in [
        (true, 20..20, "put in\n".to_string()),
        (false, 20..20, "put in\n".repeat(5)),
        (true, 10..16, String::new()),
        (true, 20..20, long("put in")),
    ] {
        let when = format!("{out:?} gives way to {text:?}, right {right}");
        edit_lines(&mut lapce, right, out, text);
        assert_eq!(whole_cursors(&lapce), cursors, "{when}: no caret has moved");
        assert_eq!(first_lines_in_view(&lapce)[i], first[i], "{when}");
        assert_scrolled_as_told(&mut lapce, &when);
    }
}

/// A caret or a selection, from and to a line and a column.
#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    Insert((usize, usize), (usize, usize)),
    Normal((usize, usize)),
    Visual((usize, usize), (usize, usize)),
}

fn put_cursor(lapce: &mut Lapce, at: At) {
    diff_editor(lapce, move |diff| {
        let editor = &diff.right.editor;
        let offset = |(line, col)| editor.offset_of_line_col(line, col);
        let affinity = CursorAffinity::Backward;
        let mode = match at {
            At::Insert(from, to) => CursorMode::Insert(Selection::region(
                offset(from),
                offset(to),
                affinity,
            )),
            At::Normal(at) => CursorMode::Normal {
                offset: offset(at),
                affinity,
            },
            At::Visual(from, to) => CursorMode::Visual {
                start: offset(from),
                end: offset(to),
                mode: VisualMode::Normal,
                affinity,
            },
        };
        editor.cursor.set(Cursor::new(mode, None, None));
    });
    lapce.settle();
}

fn cursor_at(lapce: &Lapce) -> At {
    diff_editor(lapce, |diff| {
        let editor = &diff.right.editor;
        let at = |offset| editor.offset_to_line_col(offset);
        match editor.cursor.get_untracked().mode {
            CursorMode::Insert(selection) => {
                assert_eq!(selection.regions().len(), 1);
                let region = selection.regions()[0];
                At::Insert(at(region.start), at(region.end))
            }
            CursorMode::Normal { offset, .. } => At::Normal(at(offset)),
            CursorMode::Visual { start, end, .. } => At::Visual(at(start), at(end)),
        }
    })
}

pub fn a_step_over_hidden_lines_moves_the_whole_cursor() {
    use At::{Insert, Normal, Visual};
    use MoveCommand::{DocumentEnd, Down, Left, Up, WordBackward, WordForward};
    let mut lapce = open_with_bars();
    let before = shown(&lapce, true);
    let end = "line 13 here".len();
    let caret = |at| Insert(at, at);
    for (from, command, count, shift, to) in [
        (caret((13, 3)), Down, 1, false, caret((27, 3))),
        (caret((13, 3)), Down, 1, true, Insert((13, 3), (27, 3))),
        (
            Insert((12, 1), (13, 3)),
            Down,
            1,
            true,
            Insert((12, 1), (27, 3)),
        ),
        (caret((27, 0)), Left, 1, true, Insert((27, 0), (13, end))),
        (caret((12, 3)), Down, 3, false, caret((28, 3))),
        (caret((28, 3)), Up, 3, false, caret((12, 3))),
        (caret((13, 0)), WordForward, 4, false, caret((27, 5))),
        (Normal((13, 3)), Down, 1, false, Normal((27, 3))),
        (Normal((12, 3)), Down, 3, false, Normal((28, 3))),
        (Normal((27, 0)), WordBackward, 1, false, Normal((13, 8))),
        (
            Normal((30, 0)),
            DocumentEnd,
            1,
            false,
            Normal((53, end - 1)),
        ),
        (Normal((53, 3)), Down, 1, false, Normal((53, end - 1))),
        (
            Visual((12, 1), (13, 3)),
            Down,
            1,
            false,
            Visual((12, 1), (27, 3)),
        ),
        (
            Visual((28, 1), (27, 3)),
            Up,
            2,
            false,
            Visual((28, 1), (12, 3)),
        ),
    ] {
        put_cursor(&mut lapce, from);
        let mods = if shift {
            Modifiers::SHIFT
        } else {
            Modifiers::empty()
        };
        let kind = CommandKind::Move(command.clone());
        diff_editor(&lapce, move |diff| {
            let command = LapceCommand { kind, data: None };
            diff.right.run_command(&command, Some(count), mods);
        });
        lapce.settle();
        let what = format!("{count} times {command:?} from {from:?}, shift {shift}");
        assert_eq!(cursor_at(&lapce), to, "{what}");
        assert_eq!(shown(&lapce, true), before, "{what} shows no more");
    }
}

pub fn up_over_a_bar_goes_to_the_last_row_of_a_wrapped_line() {
    let text = |changed: &str| -> String {
        let line = |n: usize| match n {
            10 | 30 => format!("{changed} {n}\n"),
            n => long(&format!("line {n}")),
        };
        (0..40).map(line).collect()
    };
    let fixture = Fixture::new()
        .file("changed.txt", &text("was"))
        .git("main", &[("changed.txt", &text("now"))]);
    let mut lapce = open(fixture, 1100, 1800);
    let rows = sides(&lapce).drawn[1].clone();
    let last = rows
        .iter()
        .rev()
        .find(|row| row.0 == 13)
        .expect("line 13")
        .1;
    assert!(last > 0, "line 13 is wrapped");
    put_caret(&mut lapce, 27, 2);
    run(&mut lapce, CommandKind::Move(MoveCommand::Up));
    assert_eq!(caret_row(&lapce, true), (13, last));
    run(&mut lapce, CommandKind::Move(MoveCommand::Down));
    assert_eq!(caret_row(&lapce, true), (27, 0));
}

/// Lines 10 to 89 are gone on the right, where line 90 is line 10.
fn mostly_gone() -> Lapce {
    let line = |n: usize| format!("line {n} here\n");
    let left: String = (0..100).map(line).collect();
    let right: String = (0..10).chain(90..100).map(line).collect();
    open_two_files(&left, &right, 1500, 900)
}

pub fn a_click_far_down_a_hatched_area_goes_to_the_line_above_it() {
    let mut lapce = mostly_gone();
    let origin = sides(&lapce).origin[1];
    let (x, y) = (origin.x + 5.0, origin.y + 100.0);
    turn_wheel(&lapce, x, y, 0.0, -10.0);
    lapce.settle();
    let now = sides(&lapce);
    assert!(
        now.drawn[1].is_empty(),
        "nothing but the hatched area is there"
    );
    for clicks in 1..=3 {
        put_caret(&mut lapce, 15, 3);
        turn_wheel(&lapce, x, y, 0.0, 1000.0);
        lapce.settle();
        turn_wheel(&lapce, x, y, 0.0, -10.0);
        lapce.settle();
        for _ in 0..clicks {
            lapce.pointer_down("primary", x, y);
            lapce.pointer_up("primary", x, y);
        }
        lapce.settle();
        let At::Insert(from, to) = cursor_at(&lapce) else {
            panic!("no insert mode");
        };
        assert_eq!(from.0, 9, "{clicks} clicks, from {from:?} to {to:?}");
        // Three clicks take the line with its end.
        assert!([9, 10].contains(&to.0), "{clicks} clicks, to {to:?}");
        assert_eq!(from == to, clicks == 1, "{clicks} clicks select");
    }
}

pub fn a_click_below_the_last_row_goes_to_the_last_shown_line() {
    let mut lapce = open_with_bars();
    let sides = sides(&lapce);
    // The last row is a bar, over which the lines from 54 on are hidden.
    let y = row_y(&sides, true, 53, 0) + 5.5 * sides.line_height;
    lapce.click_at(sides.origin[1].x + 5.0, y);
    lapce.settle();
    assert_eq!(caret_row(&lapce, true), (53, 0));
}

pub fn a_caret_far_down_a_wrapped_line_comes_into_view() {
    let text = |changed: &str| {
        format!(
            "a\n{changed} {}\nb\n",
            "words that go on and on ".repeat(300)
        )
    };
    let mut lapce = open_two_files(&text("was"), &text("now"), 1100, 700);
    put_caret(&mut lapce, 1, 7000);
    let (line, index) = caret_row(&lapce, true);
    assert!(line == 1 && index > 60, "far down the line: {index}");
    let sides = sides(&lapce);
    let rows = &sides.drawn[1];
    let row = rows.iter().find(|row| (row.0, row.1) == (line, index));
    let y = row.expect("the caret's row is drawn").2;
    assert!(
        y > sides.view[1].y0 - 0.5 && y + sides.line_height < sides.view[1].y1 + 0.5
    );
    let in_view = (sides.view[1].height() / sides.line_height) as usize;
    assert!(
        rows.len() <= in_view + 3,
        "{} rows of {in_view}",
        rows.len()
    );
}

pub fn a_letter_in_a_diff_lays_out_no_line_far_away() {
    let [left, right] = ["was", "now"].map(long_and_short);
    let mut lapce = open_two_files(&left, &right, 1100, 700);
    let far_is_laid_out = |lapce: &Lapce| {
        diff_editor(lapce, |diff| {
            [&diff.left, &diff.right].map(|side| {
                let editor = &side.editor;
                let rev = side.doc().cache_rev.get_untracked();
                let lines = editor.lines();
                let config = editor.config_id();
                lines.try_get_text_layout(rev, config, 128).is_some()
            })
        })
    };
    put_caret(&mut lapce, 3, 0);
    lapce.type_text("a");
    lapce.settle();
    assert!(!far_is_laid_out(&lapce)[1], "after a letter");
    resized_window_layout(&mut lapce, 1000, 700);
    assert_eq!(far_is_laid_out(&lapce), [false; 2], "at another width");
    assert_level(&sides(&lapce), "at another width");
}

/// Opens a diff of 1,000 lines on each side, all changed, of which 30 take more than one row.
/// Gives how many lines are laid out for it.
fn open_a_long_diff() -> (Lapce, usize) {
    let text = |changed: &str| {
        let line = |n: usize| match n % 100 {
            50..53 => long(&format!("{changed} {n}")),
            _ => format!("    {changed}(line, {n});\n"),
        };
        (0..1000).map(line).collect::<String>()
    };
    let before = lines_laid_out();
    let lapce = open_two_files(&text("was"), &text("now"), 1100, 700);
    (lapce, lines_laid_out() - before)
}

pub fn a_diff_opens_without_a_layout_of_each_line() {
    let (_lapce, laid_out) = open_a_long_diff();
    // Some 120, and more on a busy machine.
    assert!(laid_out < 400, "{laid_out} lines of 2,000");
}

pub fn a_diff_in_a_tab_behind_another_is_not_laid_out_after_a_restart() {
    let (mut lapce, _) = open_a_long_diff();
    diff_editor(&lapce, |diff| diff.confirmed.set(true));
    open_confirmed(&mut lapce, "a.txt");
    let before = lines_laid_out();
    let mut lapce = restart(lapce);
    lapce.wait_until_app("the changes come", |lapce| {
        diff_editor(lapce, |diff| !diff.right.kind.get_untracked().is_normal())
    });
    lapce.settle();
    let of_a_line = lines_laid_out() - before;
    assert!(of_a_line < 100, "{of_a_line} lines, with a.txt in front");
}

/// Lines 10 changed, 40 to 42 gone on the right, 80 to 109 new there, and 160 changed.
fn diff_of_four_blocks() -> Fixture {
    let line = |n: usize| format!("line {n}\n");
    let before: String = (0..200).map(line).collect();
    let mut after: String = (0..80)
        .filter(|n| !(40..43).contains(n))
        .map(line)
        .collect();
    after.extend((0..30).map(|n| format!("new {n}\n")));
    after.extend((80..200).map(line));
    let after = after.replace("line 10\n", "now 10\n");
    let after = after.replace("line 160\n", "now 160\n");
    Fixture::new()
        .file("changed.txt", &before)
        .git("main", &[("changed.txt", &after)])
}

pub fn the_next_and_the_previous_difference_go_from_block_to_block() {
    use FocusCommand::{NextDiff, PreviousDiff};
    let mut lapce = open(diff_of_four_blocks(), 1500, 700);
    let origin = sides(&lapce).origin[1];
    lapce.click_at(origin.x + 5.0, origin.y + 5.0);
    lapce.settle();
    let mut go =
        |command: &FocusCommand, from: usize, to: usize, rows: (usize, usize)| {
            put_caret(&mut lapce, from, 2);
            run(&mut lapce, CommandKind::Focus(command.clone()));
            assert_eq!(caret(&lapce).0, to, "{command:?} from {from}");
            let (top, bottom, view) = diff_editor(&lapce, move |diff| {
                let (table, side) = diff.right.diff_rows().unwrap();
                let table = table.get_untracked();
                let row = |line| table.row_of_line(side, line).unwrap() as f64;
                let height = diff
                    .right
                    .common
                    .config
                    .get_untracked()
                    .editor
                    .line_height();
                let height = height as f64;
                let view = diff.right.viewport().get_untracked();
                (row(rows.0) * height, (row(rows.1) + 1.0) * height, view)
            });
            assert!(
                top > view.y0 - 0.5 && bottom < view.y1 + 0.5,
                "{command:?} from {from}: {top} to {bottom} in {view:?}"
            );
        };
    // On the right the gone lines are between 39 and 40, the new ones are 77 to 106, and 160 is
    // 187.
    go(&NextDiff, 0, 10, (10, 10));
    go(&NextDiff, 10, 39, (39, 40));
    go(&NextDiff, 39, 77, (77, 77));
    go(&NextDiff, 90, 187, (187, 187));
    go(&NextDiff, 187, 187, (187, 187));
    go(&NextDiff, 190, 190, (190, 190));
    go(&PreviousDiff, 190, 187, (187, 187));
    go(&PreviousDiff, 187, 77, (77, 77));
    go(&PreviousDiff, 90, 39, (39, 40));
    go(&PreviousDiff, 40, 39, (39, 40));
    go(&PreviousDiff, 39, 10, (10, 10));
    go(&PreviousDiff, 10, 10, (10, 10));
}

pub fn a_difference_that_fits_is_in_view_whole() {
    let mut lapce = open(diff_of_four_blocks(), 1500, 1100);
    let origin = sides(&lapce).origin[1];
    lapce.click_at(origin.x + 5.0, origin.y + 5.0);
    lapce.settle();
    put_caret(&mut lapce, 39, 0);
    run(&mut lapce, CommandKind::Focus(FocusCommand::NextDiff));
    let sides = sides(&lapce);
    let view = sides.view[1];
    assert!(view.height() > 31.0 * sides.line_height, "the block fits");
    let last = row_y(&sides, true, 106, 0) - sides.origin[1].y;
    assert!(
        last + sides.line_height < view.y1 + 0.5,
        "{last} in {view:?}"
    );
}

/// Goes to the next or the previous difference from `line` on the right.
fn go_from(lapce: &mut Lapce, line: usize, command: FocusCommand) {
    put_caret(lapce, line, 0);
    run(lapce, CommandKind::Focus(command));
}

/// The row of the right side's `line`.
fn row_of(lapce: &Lapce, line: usize) -> usize {
    diff_editor(lapce, move |diff| {
        let (rows, side) = diff.right.diff_rows().unwrap();
        rows.with_untracked(|rows| rows.row_of_line(side, line).unwrap())
    })
}

#[track_caller]
fn assert_first_row(lapce: &Lapce, row: usize, when: &str) {
    let sides = sides(lapce);
    assert_at_one_height(&sides, when);
    let first = sides.view[1].y0 / sides.line_height;
    assert_eq!(first, row as f64, "{when}: the first row in view");
}

/// The view has 20 rows or so.
pub fn a_difference_out_of_view_has_three_rows_above_it() {
    use FocusCommand::{NextDiff, PreviousDiff};
    let mut lapce = open(diff_of_four_blocks(), 1500, 600);
    go_from(&mut lapce, 77, NextDiff);
    assert_eq!(caret(&lapce).0, 187);
    let row = row_of(&lapce, 187);
    assert_first_row(&lapce, row - 3, "further down");
    go_from(&mut lapce, 77, PreviousDiff);
    assert_eq!(caret(&lapce).0, 39);
    go_from(&mut lapce, 187, NextDiff);
    go_from(&mut lapce, 39, PreviousDiff);
    assert_eq!(caret(&lapce).0, 10);
    let row = row_of(&lapce, 10);
    assert_first_row(&lapce, row - 3, "further up");
}

pub fn a_difference_that_does_not_fit_begins_at_the_top() {
    let mut lapce = open(diff_of_four_blocks(), 1500, 600);
    let row = row_of(&lapce, 77);
    for (from, command) in [
        (39, FocusCommand::NextDiff),
        (187, FocusCommand::PreviousDiff),
    ] {
        go_from(&mut lapce, from, command);
        assert_eq!(caret(&lapce).0, 77);
        assert_first_row(&lapce, row, "new lines");
    }
}

/// On the right the caret goes to the line above the lines that are gone, which is the first then.
pub fn a_gap_that_does_not_fit_begins_under_the_line_above_it() {
    let line = |n: usize| format!("line {n}\n");
    let left: String = (0..100).map(line).collect();
    let right: String = (0..100)
        .filter(|n| !(30..80).contains(n))
        .map(line)
        .collect();
    let mut lapce = open_two_files(&left, &right, 1500, 600);
    go_from(&mut lapce, 0, FocusCommand::NextDiff);
    assert_eq!(caret(&lapce).0, 29);
    let row = row_of(&lapce, 29);
    assert_first_row(&lapce, row, "gone lines");
}

pub fn a_difference_in_view_leaves_the_view() {
    let mut lapce = open(diff_of_four_blocks(), 1500, 600);
    put_at_top(&mut lapce, 187, 0);
    let first = row_of(&lapce, 187) - 6;
    diff_editor(&lapce, move |diff| {
        let config = diff.right.common.config.get_untracked();
        let top = first * config.editor.line_height();
        diff.right
            .scroll_to()
            .set(Some(Vec2::new(-1.0, top as f64)));
    });
    lapce.settle();
    assert_first_row(&lapce, first, "before");
    go_from(&mut lapce, 186, FocusCommand::NextDiff);
    assert_eq!(caret(&lapce).0, 187);
    assert_first_row(&lapce, first, "after");
}

pub fn a_difference_of_lines_gone_from_the_top_is_gone_to() {
    let line = |n: usize| format!("line {n}\n");
    let left: String = (0..60).map(line).collect();
    let right: String = (4..60).map(line).collect();
    let right = right.replace("line 40\n", "now 40\n");
    let mut lapce = open_two_files(&left, &right, 1500, 1100);
    go_from(&mut lapce, 36, FocusCommand::PreviousDiff);
    assert_eq!(caret(&lapce).0, 0);
    assert_first_row(&lapce, 0, "gone from the top");
}

/// As when Shift and the key of the next difference go to the previous one.
pub fn a_key_with_shift_goes_to_a_difference_and_selects_nothing() {
    let mut lapce = open(diff_of_four_blocks(), 1500, 1100);
    put_caret(&mut lapce, 90, 0);
    for (command, to) in [
        (FocusCommand::PreviousDiff, 39),
        (FocusCommand::NextDiff, 77),
    ] {
        diff_editor(&lapce, move |diff| {
            let kind = CommandKind::Focus(command);
            let command = LapceCommand { kind, data: None };
            diff.right.run_command(&command, None, Modifiers::SHIFT);
        });
        lapce.settle();
        let (start, end) = diff_editor(&lapce, |diff| {
            let editor = &diff.right.editor;
            let cursor = editor.cursor.get_untracked();
            [cursor.start_offset(), cursor.offset()]
                .map(|offset| editor.line_of_offset(offset))
                .into()
        });
        assert_eq!((start, end), (to, to));
    }
}

/// Sets the offset by hand that a view can have where its text ends, since layouts are of 32 bits.
pub fn a_view_a_hair_off_a_rows_top_keeps_its_first_line() {
    let [left, right] = ["was", "now"].map(long_and_short);
    let mut lapce = open_two_files(&left, &right, 1100, 1100);
    let mut row = 60;
    for offs in [[0.0; 2], [0.0002; 2], [-0.0002; 2], [0.0, -0.0002]] {
        // To a row that both sides have a line's first row at.
        let (line, top) = diff_editor(&lapce, move |diff| {
            let (rows, side) = diff.right.diff_rows().unwrap();
            let rows = rows.get_untracked();
            let first = |row: &usize| {
                Side::BOTH.iter().all(|side| {
                    matches!(rows.at(*side, *row), Place::Line { index: 0, .. })
                })
            };
            let row = (row..).find(first).unwrap();
            let Place::Line { line, .. } = rows.at(side, row) else {
                unreachable!()
            };
            let height = diff.right.editor.line_height(0) as f64;
            for side in [&diff.left, &diff.right] {
                let to = Vec2::new(-1.0, row as f64 * height);
                side.scroll_to().set(Some(to));
            }
            (line, row as f64 * height)
        });
        lapce.settle();
        diff_editor(&lapce, move |diff| {
            for (side, off) in [&diff.left, &diff.right].into_iter().zip(offs) {
                side.viewport().update(|view| {
                    assert_eq!(view.y0, top);
                    *view = *view + Vec2::new(0.0, off);
                });
            }
        });
        let first = first_lines_in_view(&lapce)[0].clone();
        assert!(first.is_some());
        let when = format!("{offs:?} off, three lines put in before {line}");
        edit_lines(&mut lapce, true, line..line, "put in\n".repeat(3));
        assert_eq!(first_lines_in_view(&lapce)[0], first, "{when}");
        assert_scrolled_as_told(&mut lapce, &when);
        row += 20;
    }
}

/// How far the view's top is from the top of row `index` of the right side's `line`.
fn into_line(lapce: &Lapce, line: usize, index: usize) -> f64 {
    diff_editor(lapce, move |diff| {
        let (rows, side) = diff.right.diff_rows().unwrap();
        let row = rows
            .with_untracked(|rows| rows.row_of_line(side, line))
            .unwrap();
        let config = diff.right.common.config.get_untracked();
        let top = (row + index) * config.editor.line_height();
        diff.right.viewport().get_untracked().y0 - top as f64
    })
}

fn put_at_top(lapce: &mut Lapce, line: usize, index: usize) {
    let off = into_line(lapce, line, index);
    diff_editor(lapce, move |diff| {
        let at = diff.right.viewport().get_untracked().origin().to_vec2();
        let to = Vec2::new(at.x, at.y - off);
        diff.right.scroll_to().set(Some(to));
    });
    lapce.settle();
}

/// With rows of 21 at this zoom few of them begin on a pixel of the screen, and the scroll view
/// takes the pixel nearest to where it is sent.
fn zoomed() -> Lapce {
    let [left, right] = ["was", "now"].map(long_and_short);
    let settings = "[ui]\nscale = 1.2\n[editor]\nfont-size = 14\n";
    open_two_files_with(settings, &left, &right, 1300, 1100)
}

pub fn a_zoomed_diff_keeps_its_first_line_at_another_width() {
    let mut lapce = zoomed();
    for line in 60..100 {
        put_at_top(&mut lapce, line, 0);
        let before = into_line(&lapce, line, 0);
        assert!(before.abs() <= 0.5, "line {line} is at the top, {before}");
        for width in [1000, 1300] {
            resized_window_layout(&mut lapce, width, 1100);
            let off = into_line(&lapce, line, 0);
            assert!(off.abs() < 1.0, "line {line}, {width} wide: {off} px off");
        }
    }
}

pub fn a_zoomed_diff_does_not_drift_over_many_widths() {
    let mut lapce = zoomed();
    for (line, index) in [(61, 0), (74, 0), (88, 0), (74, 2)] {
        resized_window_layout(&mut lapce, 1300, 1100);
        put_at_top(&mut lapce, line, index);
        let there_and_back = (0..10).chain((0..10).rev());
        for step in there_and_back.cycle().take(40) {
            let width = 1300 - 31 * step;
            resized_window_layout(&mut lapce, width, 1100);
            // A line has as many rows or more in a narrower window.
            let off = into_line(&lapce, line, index);
            assert!(off.abs() < 1.0, "line {line}, {width} wide: {off} px off");
        }
        assert_scrolled_as_told(&mut lapce, "after many widths");
    }
}

/// The view is within a line that has fewer rows for a while.
pub fn a_diff_goes_back_to_the_row_it_was_at_within_a_line() {
    let [left, right] = ["was", "now"].map(long_and_short);
    let mut lapce = open_two_files(&left, &right, 900, 1100);
    put_at_top(&mut lapce, 74, 4);
    assert_eq!(into_line(&lapce, 74, 4), 0.0);
    resized_window_layout(&mut lapce, 1500, 1100);
    let first = first_lines_in_view(&lapce)[0].clone();
    assert!(first.is_some_and(|line| line.starts_with("line 74 ")));
    resized_window_layout(&mut lapce, 900, 1100);
    assert_eq!(into_line(&lapce, 74, 4), 0.0);
}

/// The first line in view on the right, which is one.
#[track_caller]
fn first_line(lapce: &Lapce) -> String {
    let [first, _] = first_lines_in_view(lapce);
    first.expect("a line of the right side at the top")
}

const NO_ROOM_BELOW: &str = "[editor]\nscroll-beyond-last-line = false\n";

/// A diff in a wide window, whose view was at the end in a narrow one. There are fewer rows,
/// and the view cannot go as far down as the line that was at its top.
fn held_short_by_the_end() -> (Lapce, String) {
    let [left, right] = ["was", "now"].map(long_and_short);
    let mut lapce = open_two_files_with(NO_ROOM_BELOW, &left, &right, 900, 1100);
    turn_the_wheel(&mut lapce, -1000.0);
    let narrow = first_line(&lapce);
    resized_window_layout(&mut lapce, 1500, 1100);
    assert_ne!(first_line(&lapce), narrow, "the end holds it short");
    (lapce, narrow)
}

fn turn_the_wheel(lapce: &mut Lapce, down: f32) {
    let origin =
        diff_editor(lapce, |diff| diff.right.window_origin().get_untracked());
    turn_wheel(lapce, origin.x + 50.0, origin.y + 60.0, 0.0, down);
    lapce.settle();
}

pub fn a_view_that_the_end_holds_short_keeps_the_line_it_got() {
    let (mut lapce, _) = held_short_by_the_end();
    let first = first_line(&lapce);
    for n in 0..4 {
        edit_lines(&mut lapce, true, 140..140, "put in\n".to_string());
        assert_eq!(first_line(&lapce), first, "{n} lines put in before");
        assert_scrolled_as_told(&mut lapce, "a line put in");
    }
}

/// The first line in view on the right, and which of its rows is at the top.
fn first_row(lapce: &Lapce) -> (String, usize) {
    let index = diff_editor(lapce, |diff| {
        let (rows, side) = diff.right.diff_rows().unwrap();
        let config = diff.right.common.config.get_untracked();
        let top = diff.right.viewport().get_untracked().y0 + 0.5;
        let row = (top / config.editor.line_height() as f64) as usize;
        match rows.get_untracked().at(side, row) {
            Place::Line { index, .. } => index,
            place => panic!("{place:?} at the top"),
        }
    });
    (first_line(lapce), index)
}

/// The rows change once before the changes of the edit have come, and the end is nearer then.
pub fn a_view_at_the_end_stays_as_lines_above_go() {
    let line = |n: usize| match n % 2 {
        0 => long(&format!("line {n}")),
        _ => format!("line {n}\n"),
    };
    let left: String = (0..150).map(line).collect();
    let right = |n: usize| match n % 5 {
        3 => format!("now {n}\n"),
        _ => line(n),
    };
    let right: String = (0..150).map(right).collect();
    let mut lapce = open_two_files_with(NO_ROOM_BELOW, &left, &right, 1500, 1100);
    turn_the_wheel(&mut lapce, -1000.0);
    let first = first_row(&lapce);
    for (right, out) in
        [(false, 5..7), (true, 21..27), (false, 30..31), (true, 5..7)]
    {
        let when = format!("{out:?} gone, right {right}");
        edit_lines(&mut lapce, right, out, String::new());
        assert_eq!(first_row(&lapce), first, "{when}");
        assert_scrolled_as_told(&mut lapce, &when);
    }
}

pub fn a_view_back_at_the_end_keeps_the_line_it_got() {
    let (mut lapce, _) = held_short_by_the_end();
    let first = first_line(&lapce);
    turn_the_wheel(&mut lapce, 10.0);
    assert_ne!(first_line(&lapce), first);
    turn_the_wheel(&mut lapce, -1000.0);
    assert_eq!(first_line(&lapce), first, "at the end again");
    resized_window_layout(&mut lapce, 900, 1100);
    assert_eq!(first_line(&lapce), first, "narrow again");
}

/// As a panel that opens and closes makes it.
pub fn a_view_held_short_goes_back_with_the_width() {
    let (mut lapce, narrow) = held_short_by_the_end();
    resized_window_layout(&mut lapce, 900, 1100);
    assert_eq!(first_line(&lapce), narrow);
}

pub fn a_view_held_short_stays_as_a_bar_opens() {
    let changed: Vec<usize> = (0..18).map(|n| 10 + n * 20).collect();
    let [left, right] = ["was", "now"].map(|to| {
        let lines = lines_with(to, &changed, 370);
        lines.replace("here", &"words that go on ".repeat(5))
    });
    let mut lapce = open_two_files_with(NO_ROOM_BELOW, &left, &right, 900, 1100);
    turn_the_wheel(&mut lapce, -1000.0);
    let narrow = first_line(&lapce);
    resized_window_layout(&mut lapce, 1500, 1100);
    let (first, top) = (first_line(&lapce), sides(&lapce).view[1].y0);
    assert_ne!(first, narrow, "the end holds it short");
    let bars = hidden_lines(&lapce).len();
    expand_the_last_bar(&mut lapce);
    assert_eq!(hidden_lines(&lapce).len(), bars - 1);
    assert_eq!(first_line(&lapce), first);
    let off = sides(&lapce).view[1].y0 - top;
    assert!(off.abs() < 1.0, "{off} px off");
}

pub fn a_view_within_a_row_stays_within_it() {
    let [left, right] = ["was", "now"].map(long_and_short);
    let mut lapce = open_two_files(&left, &right, 1100, 1100);
    diff_editor(&lapce, |diff| {
        let (rows, side) = diff.right.diff_rows().unwrap();
        let row = rows.with_untracked(|rows| rows.row_of_line(side, 74).unwrap());
        let config = diff.right.common.config.get_untracked();
        let top = row * config.editor.line_height() + 7;
        diff.right
            .scroll_to()
            .set(Some(Vec2::new(-1.0, top as f64)));
    });
    lapce.settle();
    assert_eq!(into_line(&lapce, 74, 0), 7.0);
    edit_lines(&mut lapce, true, 20..20, "put in\n".repeat(3));
    assert_eq!(into_line(&lapce, 77, 0), 7.0);
    resized_window_layout(&mut lapce, 900, 1100);
    assert_eq!(into_line(&lapce, 77, 0), 7.0);
}

/// Two carets, of which the one in view leaves the view where it is, and the other shows hidden
/// lines above it.
pub fn hidden_lines_shown_above_the_view_give_it_another_first_line() {
    let changed: Vec<usize> = (0..18).map(|n| 10 + n * 20).collect();
    let [left, right] =
        ["was", "now"].map(|changed_to| lines_with(changed_to, &changed, 370));
    let mut lapce = open_two_files(&left, &right, 1100, 700);
    put_at_top(&mut lapce, 150, 0);
    edit_lines(&mut lapce, true, 12..12, "put in\n".to_string());
    assert_eq!(into_line(&lapce, 151, 0), 0.0);
    let top = sides(&lapce).view[1].y0;
    diff_editor(&lapce, |diff| {
        let editor = &diff.right.editor;
        let mut carets = Selection::new();
        for line in [41, 153] {
            let offset = editor.offset_of_line(line);
            carets.add_region(SelRegion::caret(offset, CursorAffinity::Backward));
        }
        editor
            .cursor
            .set(Cursor::new(CursorMode::Insert(carets), None, None));
    });
    lapce.settle();
    assert_eq!(sides(&lapce).view[1].y0, top, "the view is where it was");
    let first = first_line(&lapce);
    assert_ne!(first, "line 150 here\n");
    edit_lines(&mut lapce, true, 154..154, "put in\n".to_string());
    assert_eq!(first_line(&lapce), first);
}

/// Two texts whose first difference is under lines that fill a view more than once.
fn first_difference_far_down() -> [String; 2] {
    ["was", "now"].map(|changed| {
        let line = |n: usize| match n {
            3 => format!("{changed}\n"),
            n => format!("line {n} {}\n", "of many words ".repeat(200)),
        };
        (0..20).map(line).collect()
    })
}

#[track_caller]
fn assert_three_rows_above_the_first_difference(lapce: &Lapce) {
    assert_eq!(caret(lapce), (3, 0));
    let sides = sides(lapce);
    let row = diff_editor(lapce, |diff| {
        let (rows, _) = diff.right.diff_rows().unwrap();
        rows.with_untracked(|rows| rows.changes().next().unwrap().start)
    });
    let height = sides.line_height;
    assert!(row as f64 * height > sides.view[1].height());
    for view in sides.view {
        assert_eq!(view.y0, (row - 3) as f64 * height);
    }
}

pub fn a_diff_opens_three_rows_above_a_difference_that_is_far_down() {
    let [left, right] = first_difference_far_down();
    let lapce = open_two_files(&left, &right, 1100, 700);
    assert_three_rows_above_the_first_difference(&lapce);
}

/// Two texts with their first difference under lines that wrap onto more rows as soon as the line
/// numbers have a digit more, whatever the font: a row of them has a digit less then.
fn first_difference_under_digits(digits: usize) -> [String; 2] {
    ["was", "now"].map(|changed| {
        let line = |n: usize| match n {
            0..3 => "1".repeat(digits) + "\n",
            3 => format!("{changed}\n"),
            n => format!("line {n}\n"),
        };
        (0..60).map(line).collect()
    })
}

/// Opens a diff of two files whose texts have come before. `when_open` is called with its right side
/// before the changes come.
fn open_loaded_files(
    lapce: &mut Lapce,
    names: [&str; 2],
    when_open: fn(&EditorData),
) {
    let root = lapce.fixture.workspace();
    let paths = names.map(|name| root.join(name));
    let [left_path, right_path] = paths.clone();
    let to_load = paths.clone();
    read_first_tab(lapce, move |tab| {
        for path in to_load {
            tab.main_split.get_doc(path, None);
        }
    });
    lapce.wait_until_app("the texts come", |lapce| {
        let paths = paths.clone();
        read_first_tab(lapce, move |tab| {
            let docs = tab.main_split.docs.get_untracked();
            paths.iter().all(|path| docs[path].loaded())
        })
    });
    lapce.settle();
    read_first_tab(lapce, move |tab| {
        let command = InternalCommand::OpenDiffFiles {
            left_path,
            right_path,
        };
        tab.common.internal_command.send(command);
        let diffs = tab.main_split.diff_editors.get_untracked();
        when_open(&diffs.values().next().expect("a diff editor").right);
    });
    lapce.wait_until_app("the changes come", |lapce| {
        diff_editor(lapce, |diff| !diff.right.kind.get_untracked().is_normal())
    });
    lapce.settle();
}

/// Holds the app up till the changes are there, for them to come next.
fn wait_for_changes(_: &EditorData) {
    sleep(Duration::from_millis(500));
}

/// A diff of long rows in the views of one of short texts, whose line numbers have room for one
/// digit when the changes come.
fn assert_opens_at_the_difference(when_open: fn(&EditorData)) {
    let [left, right] = first_difference_under_digits(6000);
    let fixture = Fixture::new().file("a.txt", "was\n").file("b.txt", "now\n");
    let fixture = fixture.file("c.txt", &left).file("d.txt", &right);
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, 1100, 700);
    open_loaded_files(&mut lapce, ["a.txt", "b.txt"], |_| {});
    open_loaded_files(&mut lapce, ["c.txt", "d.txt"], when_open);
    assert_three_rows_above_the_first_difference(&lapce);
}

pub fn a_diff_whose_rows_change_as_it_opens_shows_three_rows_above_the_difference() {
    assert_opens_at_the_difference(wait_for_changes);
}

/// The text is laid out anew, as when its colours come, and the view is about to go to its first
/// line when the changes come.
pub fn a_diff_whose_view_goes_to_its_first_line_opens_at_the_difference() {
    assert_opens_at_the_difference(|editor| {
        editor.note_first_line();
        editor.doc().cache_rev.update(|rev| *rev += 1);
        wait_for_changes(editor);
    });
}

/// The texts of the second diff put the caret at the start, out of the view of the first one, and
/// the view still follows it there when the changes come.
pub fn a_diff_after_another_one_opens_at_the_difference() {
    let [a, b] = first_difference_under_digits(6000);
    let [c, d] = first_difference_under_digits(1500);
    let fixture = Fixture::new().file("a.txt", &a).file("b.txt", &b);
    let mut lapce = Lapce::start(fixture.file("c.txt", &c).file("d.txt", &d));
    resized_window_layout(&mut lapce, 1100, 700);
    open_loaded_files(&mut lapce, ["a.txt", "b.txt"], |_| {});
    assert_three_rows_above_the_first_difference(&lapce);
    open_loaded_files(&mut lapce, ["c.txt", "d.txt"], |_| {});
    assert_three_rows_above_the_first_difference(&lapce);
}

/// The view is on its way to the caret when the changes come, in rows that are not laid out yet.
pub fn a_caret_put_before_the_changes_come_is_in_view_after_them() {
    let [left, right] = first_difference_under_digits(1500);
    let fixture = Fixture::new().file("a.txt", "was\n").file("b.txt", "now\n");
    let fixture = fixture.file("c.txt", &left).file("d.txt", &right);
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, 1100, 700);
    open_loaded_files(&mut lapce, ["a.txt", "b.txt"], |_| {});
    open_loaded_files(&mut lapce, ["c.txt", "d.txt"], |editor| {
        let offset = editor.editor.offset_of_line(50);
        let mut cursor = editor.cursor().get_untracked();
        cursor.set_offset(offset, CursorAffinity::Backward, false, false);
        editor.cursor().set(cursor);
        wait_for_changes(editor);
    });
    assert_eq!(caret(&lapce).0, 50);
    assert_caret_in_view(&lapce, true, "after the changes");
}

/// The changes come while another tab is in front, and the diff has no views yet.
pub fn a_diff_first_seen_after_its_changes_came_opens_at_the_difference() {
    let [left, right] = first_difference_far_down();
    let fixture = Fixture::new().file("a.txt", &left).file("b.txt", &right);
    let mut lapce = Lapce::start(fixture.file("c.txt", "in front\n"));
    resized_window_layout(&mut lapce, 1100, 700);
    open_confirmed(&mut lapce, "c.txt");
    lapce.settle();
    let root = lapce.fixture.workspace();
    let [left_path, right_path] = ["a.txt", "b.txt"].map(|name| root.join(name));
    read_first_tab(&lapce, move |tab| {
        let send = |command| tab.common.internal_command.send(command);
        send(InternalCommand::OpenDiffFiles {
            left_path,
            right_path,
        });
        let groups = tab.main_split.editor_tabs.get_untracked();
        let group = groups.values().next().unwrap();
        group.update(|group| {
            assert_eq!((group.children.len(), group.active), (2, 1));
            group.active = 0;
        });
    });
    lapce.wait_until_app("the changes come", |lapce| {
        diff_editor(lapce, |diff| !diff.right.kind.get_untracked().is_normal())
    });
    lapce.settle();
    let height = diff_editor(&lapce, |diff| {
        diff.right.viewport().get_untracked().height()
    });
    assert_eq!(height, 0.0, "the diff has not been in view");
    let outline = lapce.snapshot();
    let tab = nodes(&outline)
        .find(|node| node.starts_with("Tab \"") && !node.contains("c.txt"));
    let (x, y, width, height) = tab.and_then(bounds).expect("the diff's tab");
    lapce.click_at(x + width / 2.0, y + height / 2.0);
    lapce.settle();
    assert_three_rows_above_the_first_difference(&lapce);
}

pub fn a_caret_put_before_the_changes_come_is_left_there() {
    let mut lapce = b_is_open();
    let root = lapce.fixture.workspace();
    let [left_path, right_path] = ["a.txt", "b.txt"].map(|name| root.join(name));
    read_first_tab(&lapce, |tab| {
        let send = |command| tab.common.internal_command.send(command);
        send(InternalCommand::OpenDiffFiles {
            left_path,
            right_path,
        });
        let diffs = tab.main_split.diff_editors.get_untracked();
        let diff = diffs.values().next().expect("a diff editor");
        assert!(diff.right.kind.get_untracked().is_normal());
        let editor = &diff.right.editor;
        let offset = editor.offset_of_line_col(40, 3);
        editor.cursor.update(|c| {
            c.set_offset(offset, CursorAffinity::Backward, false, false)
        });
    });
    lapce
        .wait_until_app("the changes come", |lapce| !hidden_lines(lapce).is_empty());
    lapce.settle();
    assert_eq!(caret(&lapce), (40, 3));
    assert_caret_in_view(&lapce, true, "after the changes came");
}

thread_local! {
    /// The head's documents that were seen, on the app's thread, with a signal of each: a signal
    /// lives as long as its scope, whoever holds the document.
    static HEADS: RefCell<Vec<(Weak<Doc>, RwSignal<Buffer>)>> =
        const { RefCell::new(Vec::new()) };
}

/// Notes the head's documents of the diffs that are open.
fn note_heads(lapce: &Lapce) {
    read_first_tab(lapce, |tab| {
        for diff in tab.main_split.diff_editors.get_untracked().values() {
            let doc = diff.left.doc();
            let head = Rc::downgrade(&doc);
            HEADS.with_borrow_mut(|heads| {
                if !heads.iter().any(|(known, _)| known.ptr_eq(&head)) {
                    heads.push((head, doc.buffer));
                }
            });
        }
    })
}

/// Which of the noted ones are there, or their text.
fn heads_alive(lapce: &Lapce) -> Vec<bool> {
    read_first_tab(lapce, |_| {
        let alive = |(head, text): &(Weak<Doc>, RwSignal<Buffer>)| {
            head.upgrade().is_some() || text.try_get_untracked().is_some()
        };
        HEADS.with_borrow(|heads| heads.iter().map(alive).collect())
    })
}

/// Closes one of the diffs that are open.
/// Gives up what is not saved.
pub fn close_a_diff(lapce: &mut Lapce) {
    diff_editor(lapce, |diff| {
        let close = InternalCommand::EditorTabChildClose {
            editor_tab_id: diff.editor_tab_id.get_untracked(),
            child: EditorTabChild::DiffEditor(diff.id),
        };
        diff.left.common.internal_command.send(close);
    });
    lapce.settle();
    if has_node(&lapce.snapshot(), "AlertDialog") {
        lapce.click_node("Label value=\"Don't Save\"");
        lapce.settle();
    }
}

/// a.txt's changes, opened and noted.
fn a_is_noted() -> Lapce {
    let mut lapce = b_is_open();
    open_changes(&mut lapce, "a.txt");
    lapce.wait_until_app("a.txt's changes come", |lapce| {
        !hidden_lines(lapce).is_empty()
    });
    lapce.settle();
    note_heads(&lapce);
    assert_eq!(heads_alive(&lapce), [true]);
    lapce
}

pub fn a_closed_diff_lets_go_of_the_heads_text() {
    let mut lapce = a_is_noted();
    close_a_diff(&mut lapce);
    assert_eq!(heads_alive(&lapce), [false]);
}

pub fn another_file_in_a_diffs_tab_lets_go_of_the_firsts_head() {
    let mut lapce = a_is_noted();
    open_changes(&mut lapce, "b.txt");
    assert_b_has_just_opened(&mut lapce);
    note_heads(&lapce);
    assert_eq!(heads_alive(&lapce), [false, true]);
    close_a_diff(&mut lapce);
    assert_eq!(heads_alive(&lapce), [false, false]);
}

/// Asked for once more, the diff that is open stays.
pub fn a_diff_asked_for_again_keeps_its_head() {
    let mut lapce = a_is_noted();
    let text = |lapce: &Lapce| {
        diff_editor(lapce, |diff| diff.left.editor.text().to_string())
    };
    let before = text(&lapce);
    open_changes(&mut lapce, "a.txt");
    assert_eq!(heads_alive(&lapce), [true]);
    assert_eq!(text(&lapce), before);
    assert_level(&sides(&lapce), "asked for again");
}

pub fn a_split_diff_keeps_the_head_until_both_are_closed() {
    let mut lapce = a_is_noted();
    run(&mut lapce, CommandKind::Focus(FocusCommand::SplitVertical));
    let texts = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let diffs = tab.main_split.diff_editors.get_untracked();
            let text = |diff: &DiffEditorData| diff.left.editor.text().to_string();
            diffs.values().map(text).collect::<Vec<_>>()
        })
    };
    let two = texts(&lapce);
    assert!(two.len() == 2 && two[0].contains("was 50") && two[0] == two[1]);
    close_a_diff(&mut lapce);
    assert_eq!(heads_alive(&lapce), [true]);
    assert_eq!(texts(&lapce), two[1..], "one is left");
    resized_window_layout(&mut lapce, 1200, 1800);
    assert_level(&sides(&lapce), "the one that is left");
    close_a_diff(&mut lapce);
    assert_eq!(heads_alive(&lapce), [false]);
}

pub fn a_heads_text_that_comes_after_the_close_finds_nobody() {
    let mut lapce = b_is_open();
    let path = lapce.fixture.workspace().join("a.txt");
    read_first_tab(&lapce, |tab| {
        let send = |command| tab.common.internal_command.send(command);
        send(InternalCommand::OpenFileChanges {
            old: path.clone(),
            version: "head".to_string(),
            path,
            is_left_out: false,
        });
        let diffs = tab.main_split.diff_editors.get_untracked();
        let diff = diffs.values().next().expect("a diff editor");
        let head = diff.left.doc();
        assert!(!head.loaded(), "its text has not come yet");
        HEADS.with_borrow_mut(|heads| {
            heads.push((Rc::downgrade(&head), head.buffer));
        });
        send(InternalCommand::EditorTabChildClose {
            editor_tab_id: diff.editor_tab_id.get_untracked(),
            child: EditorTabChild::DiffEditor(diff.id),
        });
    });
    lapce.settle();
    std::thread::sleep(std::time::Duration::from_millis(300));
    lapce.settle();
    assert_eq!(heads_alive(&lapce), [false]);
}

/// Its view in the first group goes, and another is made in the new one.
pub fn a_diff_moved_to_another_group_stays_whole() {
    let mut lapce = a_is_noted();
    read_first_tab(&lapce, |tab| {
        let main_split = &tab.main_split;
        let diffs = main_split.diff_editors.get_untracked();
        let diff = diffs.values().next().expect("a diff editor");
        let group = diff.editor_tab_id.get_untracked();
        main_split.move_editor_tab_child_to_new_split(
            &EditorTabChild::DiffEditor(diff.id),
            group,
            group,
            SplitMoveDirection::Right,
        );
    });
    lapce.settle();
    assert_eq!(heads_alive(&lapce), [true]);
    put_caret(&mut lapce, 30, 0);
    let shown_before = shown(&lapce, true);
    edit_lines(&mut lapce, true, 30..30, "one more\n".to_string());
    assert_eq!(shown(&lapce, true).len(), shown_before.len() + 1);
    resized_window_layout(&mut lapce, 1200, 1800);
    assert_level(&sides(&lapce), "in its new group");
    close_a_diff(&mut lapce);
    assert_eq!(heads_alive(&lapce), [false]);
}

/// Claims that a.txt's diff takes an edit and another width, and closes with its head.
#[track_caller]
fn assert_a_works_and_closes(lapce: &mut Lapce, when: &str) {
    assert_eq!(heads_alive(lapce), [true], "{when}");
    let before = shown(lapce, true).len();
    edit_lines(lapce, true, 30..30, "one more\n".to_string());
    assert_eq!(shown(lapce, true).len(), before + 1, "{when}: a line more");
    resized_window_layout(lapce, 1200, 1800);
    level_lines(&sides(lapce), when);
    close_a_diff(lapce);
    assert_eq!(heads_alive(lapce), [false], "{when}: closed");
}

/// b.txt and beside its tab that of a.txt's changes, which are noted.
fn a_beside_b() -> Lapce {
    let mut lapce = Lapce::start(two_changed_files());
    resized_window_layout(&mut lapce, 1500, 1800);
    open_confirmed(&mut lapce, "b.txt");
    lapce.settle();
    open_changes(&mut lapce, "a.txt");
    lapce.wait_until_app("a.txt's changes come", |lapce| {
        read_first_tab(lapce, |tab| {
            let diffs = tab.main_split.diff_editors.get_untracked();
            diffs
                .values()
                .any(|diff| !diff.right.kind.get_untracked().is_normal())
        })
    });
    lapce.settle();
    note_heads(&lapce);
    lapce
}

/// How many groups of tabs there are.
fn groups(lapce: &Lapce) -> usize {
    read_first_tab(lapce, |tab| {
        tab.main_split.editor_tabs.with_untracked(|tabs| tabs.len())
    })
}

/// Drags the tab `name` onto the node whose bounds these are, `part` of its width in.
fn drag_tab(lapce: &mut Lapce, name: &str, to: (f64, f64, f64, f64), part: f64) {
    let from = lapce.node_bounds(&format!("Tab {name:?}"));
    drag(lapce, from, to, part);
}

fn right_text(lapce: &Lapce) -> (f64, f64, f64, f64) {
    let sides = sides(lapce);
    let Point { x, y } = sides.origin[1];
    (x, y, sides.view[1].width(), 200.0)
}

pub fn a_diffs_tab_dropped_at_the_edge_makes_a_group_of_it() {
    let mut lapce = a_beside_b();
    let text = right_text(&lapce);
    drag_tab(&mut lapce, "a.txt (Diff)", text, 0.95);
    assert_eq!(groups(&lapce), 2);
    assert_a_works_and_closes(&mut lapce, "dropped at the right edge");
}

pub fn a_diffs_tab_dropped_in_another_group_goes_there() {
    let mut lapce = a_beside_b();
    let text = right_text(&lapce);
    drag_tab(&mut lapce, "b.txt", text, 0.95);
    assert_eq!(groups(&lapce), 2);
    let to = lapce.node_bounds("Tab \"b.txt\"");
    drag_tab(&mut lapce, "a.txt (Diff)", to, 0.75);
    assert_eq!(groups(&lapce), 1, "the first group is empty and goes");
    assert_a_works_and_closes(&mut lapce, "dropped beside b.txt");
}

/// b.txt | (a.txt's diff over c.txt): with c.txt closed the diff's group takes the place of the
/// split it is in.
pub fn a_diff_whose_split_goes_moves_up_with_its_group() {
    let mut lapce = a_beside_b();
    let text = right_text(&lapce);
    drag_tab(&mut lapce, "a.txt (Diff)", text, 0.95);
    run(
        &mut lapce,
        CommandKind::Focus(FocusCommand::SplitHorizontal),
    );
    assert_eq!(groups(&lapce), 3);
    close_a_diff(&mut lapce);
    assert_eq!(groups(&lapce), 2);
    assert_a_works_and_closes(&mut lapce, "moved up");
}

/// The other tabs that are no editors: each is moved to a group of its own and drawn there.
pub fn a_tab_of_another_kind_moves_to_a_new_group() {
    let mut lapce = Lapce::start(two_changed_files());
    resized_window_layout(&mut lapce, 1500, 1800);
    open_confirmed(&mut lapce, "b.txt");
    for (command, name) in [
        ("Open Settings", "Settings"),
        ("Open Theme Color Settings", "Theme Colors"),
        ("Open Keyboard Shortcuts", "Keyboard Shortcuts"),
    ] {
        lapce.run_command(command);
        lapce.settle();
        let (x, y, width, _) = lapce.node_bounds(&format!("Group {name:?}"));
        drag_tab(&mut lapce, name, (x, y + 100.0, width, 200.0), 0.95);
        assert_eq!(groups(&lapce), 2, "{name}");
        lapce.node_bounds(&format!("Group {name:?}"));
        resized_window_layout(&mut lapce, 1400, 1700);
        resized_window_layout(&mut lapce, 1500, 1800);
        with_first_tab(&mut lapce, |tab| {
            tab.main_split.editor_tab_child_close_active();
        });
        assert_eq!(groups(&lapce), 1, "{name} is closed");
    }
}

pub fn a_plugins_page_moves_to_a_new_group() {
    let volt = "name = \"volt\"\nversion = \"0.1.0\"\nauthor = \"test\"\n\
                display-name = \"Volt\"\ndescription = \"\"\n";
    let fixture =
        two_changed_files().plugin("test.volt", &[("volt.toml", volt.as_bytes())]);
    let mut lapce = Lapce::start(fixture.with_plugins());
    resized_window_layout(&mut lapce, 1500, 1800);
    open_confirmed(&mut lapce, "b.txt");
    lapce.settle();
    read_first_tab(&lapce, |tab| {
        let volt_id = VoltID {
            author: "test".to_string(),
            name: "volt".to_string(),
        };
        let open = InternalCommand::OpenVoltView { volt_id };
        tab.common.internal_command.send(open);
    });
    lapce.settle();
    let (x, y, width, _) = lapce.node_bounds("Group \"volt\"");
    let outline = lapce.snapshot();
    let tab = outline
        .lines()
        .rfind(|line| line.trim_start().starts_with("Tab "));
    let from = tab.and_then(bounds).expect("the page's tab");
    drag(&mut lapce, from, (x, y + 100.0, width, 200.0), 0.95);
    assert_eq!(groups(&lapce), 2);
    lapce.node_bounds("Group \"volt\"");
    resized_window_layout(&mut lapce, 1400, 1700);
}

/// Settings that change the height of a row and leave each line the rows it had.
fn keeps_its_first_line_at_other_line_heights(right: bool) {
    let line = |n: usize| format!("line {n}\n");
    let before: String = (0..600).map(line).collect();
    let after: String = (0..600).filter(|n| n % 7 != 3).map(line).collect();
    let mut lapce = open_two_files_with("", &before, &after, 1500, 950);
    put_caret_on(&mut lapce, right, 400, 0);
    // Further into a row than the least height is.
    diff_editor(&lapce, |diff| {
        let to = 340.8
            * diff
                .right
                .common
                .config
                .get_untracked()
                .editor
                .line_height() as f64;
        diff.right.scroll_to().set(Some(Vec2::new(0.0, to)));
    });
    lapce.settle();
    let first = first_lines_in_view(&lapce);
    let settings = lapce.fixture.profile().join("config/settings.toml");
    let base = std::fs::read_to_string(&settings).unwrap_or_default();
    for height in ["1.0", "3.0", "1.3", "20.0", "1.8"] {
        let text = format!("{base}\n[editor]\nline-height = {height}\n");
        std::fs::write(&settings, text).unwrap();
        read_first_tab(&lapce, |tab| tab.reload_config());
        lapce.settle();
        let when = format!("a line height of {height}");
        assert_eq!(first_lines_in_view(&lapce), first, "{when}");
        assert_scrolled_as_told(&mut lapce, &when);
    }
}

pub fn a_diff_keeps_its_first_line_at_other_line_heights() {
    keeps_its_first_line_at_other_line_heights(true);
}

pub fn a_diff_with_its_left_side_in_front_keeps_its_first_line_at_other_line_heights()
 {
    keeps_its_first_line_at_other_line_heights(false);
}

/// How many rows the right side's `line` is drawn on.
fn rows_drawn(sides: &Sides, line: usize) -> usize {
    sides.drawn[1].iter().filter(|row| row.0 == line).count()
}

/// The layout breaks a line at these for all that it does not wrap.
pub fn a_diff_that_does_not_wrap_has_the_rows_of_line_separators() {
    let text = |changed: &str| {
        let line = |n: usize| match n {
            2 => "two\u{2028}rows\n".to_string(),
            4 => "three\u{2029}rows\u{2028}here\n".to_string(),
            6 => format!("{changed}\n"),
            n => format!("line {n} {}\n", "that is long ".repeat(20)),
        };
        (0..9).map(line).collect::<String>()
    };
    let settings = "[editor]\nwrap-style = \"none\"\n";
    let [left, right] = ["was", "now"].map(text);
    let mut lapce = open_two_files_with(settings, &left, &right, 1100, 1800);
    put_caret(&mut lapce, 0, 0);
    let drawn = sides(&lapce);
    assert_level(&drawn, "with separators");
    assert_eq!([2, 3, 4].map(|line| rows_drawn(&drawn, line)), [2, 1, 3]);
    give_hints_of(&mut lapce, true, vec![3], ": of\ntwo rows".to_string());
    let drawn = sides(&lapce);
    assert_level(&drawn, "with a hint of two rows");
    assert_eq!([2, 3, 4].map(|line| rows_drawn(&drawn, line)), [2, 2, 3]);
}

/// How far each side is scrolled sideways, from the start of its text.
fn across(lapce: &Lapce) -> [f64; 2] {
    sides(lapce).view.map(|view| view.x0)
}

/// A diff whose lines do not wrap and are wider than its sides, scrolled to the right by `turns` of
/// the wheel.
fn scrolled_across(turns: f32) -> Lapce {
    let text = |changed: &str| -> String {
        let line = |n: usize| {
            let what = if n % 5 == 2 { changed } else { "line" };
            format!("{what} {n} {}\n", "that is long ".repeat(30))
        };
        (0..100).map(line).collect()
    };
    let settings = "[editor]\nwrap-style = \"none\"\n";
    let mut lapce =
        open_two_files_with(settings, &text("was"), &text("now"), 900, 700);
    let Point { x, y } = sides(&lapce).origin[1];
    turn_wheel(&lapce, x + 100.0, y + 80.0, turns, 0.0);
    lapce.settle();
    lapce
}

pub fn a_diff_scrolled_sideways_stays_there_as_it_goes_up_and_down() {
    let mut lapce = scrolled_across(-1.0);
    let before = across(&lapce);
    assert!(before[1] > 20.0, "{before:?}");
    assert_eq!(before[0], before[1]);
    let origin = sides(&lapce).origin[1];
    let (x, y) = (origin.x + before[1] + 100.0, origin.y + 80.0);
    for (n, down) in [-1.0, -1.0, -1.0, -1.0, 1.0, 1.0, 1.0, 1.0]
        .into_iter()
        .enumerate()
    {
        let top = sides(&lapce).view[1].y0;
        turn_wheel(&lapce, x, y, 0.0, down);
        lapce.settle();
        assert_ne!(sides(&lapce).view[1].y0, top, "turn {n} scrolls");
        assert_eq!(across(&lapce), before, "after turn {n}");
    }
}

/// Goes to a place in the middle of a diff on one of its sides, and starts Lapce again.
fn restarts_at_a_place(right: bool, confirmed: bool, behind: bool) {
    let mut lapce = scrolled_across(0.0);
    diff_editor(&lapce, move |diff| diff.confirmed.set(confirmed));
    let Point { x, y } = sides(&lapce).origin[usize::from(right)];
    turn_wheel(&lapce, x + 100.0, y + 80.0, 0.0, -10.0);
    lapce.settle();
    lapce.click_at(x + 60.0, y + 110.0);
    lapce.settle();
    turn_wheel(&lapce, x + 100.0, y + 80.0, -1.0, 0.0);
    lapce.settle();
    let kept = |lapce: &Lapce| {
        let shown = diffs_show(lapce)[0].clone();
        let is_confirmed = diff_editor(lapce, |diff| diff.confirmed.get_untracked());
        // The caret of the side behind goes beside this one as one steps there.
        let caret = shown.carets[usize::from(shown.right_in_front)];
        (
            (shown.right_in_front, is_confirmed),
            shown.tops,
            caret,
            across(lapce),
        )
    };
    let before = kept(&lapce);
    assert_eq!(before.0, (right, confirmed));
    assert!(before.2 > 2000 && before.3[1] > 20.0, "{before:?}");
    assert!(sides(&lapce).view[1].y0 > 100.0);
    let mut lapce = match behind {
        true => {
            open_confirmed(&mut lapce, "a.txt");
            let mut lapce = restart(restart(lapce));
            lapce.run_command("Previous Editor Tab");
            lapce
        }
        false => restart(lapce),
    };
    lapce.wait_until_app("the changes come", |lapce| {
        diff_editor(lapce, |diff| !diff.right.kind.get_untracked().is_normal())
    });
    lapce.settle();
    assert_eq!(kept(&lapce), before);
}

pub fn a_diff_behind_is_where_it_was_after_two_restarts() {
    restarts_at_a_place(true, true, true);
}

pub fn a_diff_is_where_it_was_after_a_restart() {
    restarts_at_a_place(true, true, false);
}

pub fn a_diff_is_where_it_was_on_its_old_side_after_a_restart() {
    restarts_at_a_place(false, false, false);
}

pub fn a_diff_stored_before_it_is_compared_opens_at_its_first_difference() {
    let text = |changed: &str| {
        let line = |n: usize| match n {
            60 => format!("{changed}\n"),
            _ => format!("line {n}\n"),
        };
        (0..100).map(line).collect::<String>()
    };
    let fixture = Fixture::new()
        .file("a.txt", &text("was"))
        .file("b.txt", &text("now"));
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, 900, 700);
    let root = lapce.fixture.workspace();
    let [left_path, right_path] = ["a.txt", "b.txt"].map(|name| root.join(name));
    read_first_tab(&lapce, move |tab| {
        let command = InternalCommand::OpenDiffFiles {
            left_path,
            right_path,
        };
        tab.common.internal_command.send(command);
        // What a session that is stored now has of it, which opens as a second one.
        let main_split = tab.main_split.clone();
        let diffs = main_split.diff_editors.get_untracked();
        let diff = diffs.values().next().unwrap();
        assert!(diff.is_to_be_compared());
        let tab_id = diff.editor_tab_id.get_untracked();
        diff.diff_editor_info().to_data(main_split, tab_id);
    });
    let carets = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let diffs = tab.main_split.diff_editors.get_untracked();
            let caret = |diff: &DiffEditorData| {
                let editor = &diff.right.editor;
                editor.offset_to_line_col(editor.cursor.get_untracked().offset())
            };
            diffs.values().map(caret).collect::<Vec<_>>()
        })
    };
    lapce.wait_until_app("both open at line 60", |lapce| {
        carets(lapce) == [(60, 0); 2]
    });
}

pub fn a_diff_scrolled_sideways_is_split_there() {
    let mut lapce = scrolled_across(-1.0);
    let before = across(&lapce);
    assert!(before[1] > 20.0, "{before:?}");
    diff_editor(&lapce, |diff| diff.confirmed.set(true));
    run(
        &mut lapce,
        CommandKind::Focus(FocusCommand::SplitHorizontal),
    );
    let all = read_first_tab(&lapce, |tab| {
        let diffs = tab.main_split.diff_editors.get_untracked();
        let across = |side: &EditorData| side.viewport().get_untracked().x0;
        diffs
            .values()
            .map(|diff| [across(&diff.left), across(&diff.right)])
            .collect::<Vec<_>>()
    });
    assert_eq!(all, [before; 2]);
}

/// Two diffs of files that are open, the second in the tab of the first, which is scrolled sideways.
fn the_next_diff_of_a_tab_starts_at_the_left(is_behind: bool, restarts: bool) {
    let text = |n: usize| format!("line {n} {}\n", "that is long ".repeat(30));
    let text: String = (0..100).map(text).collect();
    let mut fixture = Fixture::new().settings("[editor]\nwrap-style = \"none\"\n");
    let names = ["a.txt", "b.txt", "c.txt", "d.txt"];
    for (n, name) in names.iter().enumerate() {
        let changed = format!("line {}2 ", n + 1);
        fixture = fixture.file(name, &text.replace(&changed, "changed "));
    }
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, 900, 700);
    for name in ["a.txt", "c.txt", "d.txt"] {
        open_confirmed(&mut lapce, name);
    }
    let open = |lapce: &mut Lapce, right: &'static str| {
        let root = lapce.fixture.workspace();
        let [left_path, right_path] = ["a.txt", right].map(|name| root.join(name));
        read_first_tab(lapce, move |tab| {
            tab.common
                .internal_command
                .send(InternalCommand::OpenDiffFiles {
                    left_path,
                    right_path,
                });
        });
        lapce.wait_until_app("the changes come", move |lapce| {
            diff_editor(lapce, move |diff| {
                let content = diff.right.doc().content.get_untracked();
                content.path().is_some_and(|path| path.ends_with(right))
                    && !diff.right.kind.get_untracked().is_normal()
            })
        });
        lapce.settle();
    };
    open(&mut lapce, "b.txt");
    let start = across(&lapce);
    let Point { x, y } = sides(&lapce).origin[1];
    turn_wheel(&lapce, x + 100.0, y + 80.0, -1.0, 0.0);
    lapce.settle();
    assert!(across(&lapce)[1] > 20.0);
    if is_behind {
        lapce.run_command("Previous Editor Tab");
        lapce.settle();
    }
    if restarts {
        lapce = restart(lapce);
    }
    open(&mut lapce, "c.txt");
    assert_eq!(across(&lapce), start, "{is_behind} {restarts}");
}

pub fn the_next_diff_of_a_tab_in_front_starts_at_the_left() {
    the_next_diff_of_a_tab_starts_at_the_left(false, false);
}

pub fn the_next_diff_of_a_tab_behind_starts_at_the_left() {
    the_next_diff_of_a_tab_starts_at_the_left(true, false);
}

pub fn the_next_diff_of_a_tab_in_front_starts_at_the_left_after_a_restart() {
    the_next_diff_of_a_tab_starts_at_the_left(false, true);
}

pub fn the_next_diff_of_a_tab_behind_starts_at_the_left_after_a_restart() {
    the_next_diff_of_a_tab_starts_at_the_left(true, true);
}

pub fn the_sides_of_a_diff_are_level_at_the_right_in_a_wider_view() {
    let text = |changed: &str| {
        let line = |n: usize| match n % 5 {
            2 => format!("{changed}\n"),
            _ => format!("line {n}\n"),
        };
        (0..100).map(line).collect::<String>()
    };
    let settings = "[editor]\nwrap-style = \"none\"\n";
    let left = text(&"and more words ".repeat(20));
    let right = text(&"and more words ".repeat(23));
    let mut lapce = open_two_files_with(settings, &left, &right, 1500, 900);
    diff_editor(&lapce, |diff| diff.confirmed.set(true));
    open_confirmed(&mut lapce, "a.txt");
    lapce.run_command("Previous Editor Tab");
    lapce.settle();
    let name = "a.txt - b.txt (Diff)";
    let to = right_text(&lapce);
    drag_tab(&mut lapce, name, to, 0.95);
    assert_eq!(groups(&lapce), 2);
    let Point { x, y } = sides(&lapce).origin[1];
    for _ in 0..12 {
        turn_wheel(&lapce, x + 100.0, y + 80.0, -5.0, 0.0);
        lapce.settle();
    }
    let narrow = across(&lapce);
    assert!((narrow[0] - narrow[1]).abs() < 1.0, "{narrow:?}");
    let to = lapce.node_bounds("Tab \"a.txt\"");
    drag_tab(&mut lapce, name, to, 0.75);
    assert_eq!(groups(&lapce), 1);
    let wide = across(&lapce);
    assert!(wide[0] > 100.0 && wide[0] < narrow[0], "{wide:?}");
    assert!((wide[0] - wide[1]).abs() < 1.0, "{wide:?}");
}

pub fn a_diff_goes_a_pixel_sideways() {
    let mut lapce = scrolled_across(0.0);
    let start = across(&lapce);
    for n in 1..4 {
        lapce.with_headless(|lapce| {
            let window = lapce.app.windows()[0];
            let one_right = winit::dpi::PhysicalPosition::new(-1.0, 0.0);
            lapce.app.send_window_event(
                window,
                winit::event::WindowEvent::MouseWheel {
                    device_id: None,
                    delta: winit::event::MouseScrollDelta::PixelDelta(one_right),
                    phase: winit::event::TouchPhase::Moved,
                    source: winit::event::ScrollSource::Unknown,
                },
            );
            lapce.app.advance_clock(Duration::from_secs(1));
        });
        lapce.settle();
        assert_eq!(across(&lapce), start.map(|x| x + n as f64), "{n} pixels");
    }
}

pub fn a_diff_that_wraps_at_a_fixed_width_stands_level() {
    let settings = "[editor]\nwrap-style = \"wrap-width\"\nwrap-width = 300\n";
    let [left, right] = ["was", "now"].map(long_and_short);
    let mut lapce = open_two_files_with(settings, &left, &right, 1500, 1800);
    let before = sides(&lapce);
    assert_level(&before, "1500 wide");
    let line = before.drawn[1]
        .iter()
        .find(|row| row.1 > 1)
        .expect("wrapped")
        .0;
    let rows = rows_drawn(&before, line);
    lapce.type_text("a");
    lapce.settle();
    resized_window_layout(&mut lapce, 900, 1800);
    let after = sides(&lapce);
    assert_level(&after, "900 wide");
    assert_eq!(rows_drawn(&after, line), rows, "the width is the setting's");
}

/// What a diff shows: the first line in view of each side, which lines are hidden, where the
/// carets are and which side is in front.
#[derive(Clone, Debug, PartialEq)]
struct Shows {
    tops: [Top; 2],
    /// The first line of each bar on both sides, and how many it stands for.
    bars: Vec<([usize; 2], usize)>,
    carets: [usize; 2],
    right_in_front: bool,
}

/// What each diff shows, from left to right and from top to bottom.
fn diffs_show(lapce: &Lapce) -> Vec<Shows> {
    read_first_tab(lapce, |tab| {
        let mut diffs: Vec<_> = tab
            .main_split
            .diff_editors
            .with_untracked(|diffs| diffs.values().cloned().collect());
        let place = |diff: &DiffEditorData| {
            let Point { x, y } = diff.left.window_origin().get_untracked();
            (x as i64, y as i64)
        };
        diffs.sort_by_key(place);
        let shows = |diff: &DiffEditorData| {
            let sides = [&diff.left, &diff.right];
            let [left, right] = sides.map(|side| side.viewport().get_untracked().y0);
            assert!((left - right).abs() < 0.1, "{left} and {right}");
            let caret = |side: &EditorData| {
                side.cursor().with_untracked(|cursor| cursor.offset())
            };
            let (rows, _) = diff.right.diff_rows().expect("the changes have come");
            let rows = rows.get_untracked();
            Shows {
                tops: sides.map(top_of),
                bars: rows.bars().map(|bar| (bar.1, bar.2)).collect(),
                carets: sides.map(caret),
                right_in_front: diff.focus_right.get_untracked(),
            }
        };
        diffs.iter().map(shows).collect()
    })
}

fn keeps_its_place_in_new_views(wrapped: bool, right_in_front: bool) {
    let text = |changed: &str| {
        let text = lines_with(changed, &[20, 60, 100, 140, 180], 200);
        match wrapped {
            true => text.replace("here", &"and so on ".repeat(12)),
            false => text,
        }
    };
    let mut lapce = open_two_files(&text("was"), &text("now"), 1500, 900);
    diff_editor(&lapce, move |diff| {
        diff.confirmed.set(true);
        diff.focus_right.set(right_in_front);
    });
    lapce.settle();
    turn_the_wheel(&mut lapce, -5000.0);
    expand_the_last_bar(&mut lapce);
    turn_the_wheel(&mut lapce, 210.0);
    let before = diffs_show(&lapce)[0].clone();
    assert_eq!(before.right_in_front, right_in_front);
    let mut wrong = Wrong::default();
    let mut check = |lapce: &Lapce, count: usize, what: &str| {
        let now = diffs_show(lapce);
        // A line has other rows in a view of another width.
        let is_as_before = |now: &Shows| {
            let lines = |shows: &Shows| shows.tops.clone().map(|top| top.line);
            let tops = match wrapped {
                true => before.tops.clone(),
                false => now.tops.clone(),
            };
            let now_with = Shows {
                tops,
                ..now.clone()
            };
            now_with == before && lines(now) == lines(&before)
        };
        if now.len() != count || !now.iter().all(is_as_before) {
            wrong.0.push(format!("{what}: {now:#?}\nfor {before:#?}"));
        }
    };
    let name = "a.txt - b.txt (Diff)";
    for split in [FocusCommand::SplitVertical, FocusCommand::SplitHorizontal] {
        let what = format!("{split:?}");
        run_on(&mut lapce, right_in_front, CommandKind::Focus(split));
        check(&lapce, 2, &what);
        close_a_diff(&mut lapce);
        check(&lapce, 1, &format!("{what} closed"));
    }
    open_confirmed(&mut lapce, "a.txt");
    lapce.run_command("Previous Editor Tab");
    lapce.settle();
    check(&lapce, 1, "back in front");
    let to = right_text(&lapce);
    drag_tab(&mut lapce, name, to, 0.95);
    assert_eq!(groups(&lapce), 2);
    check(&lapce, 1, "dropped at the edge");
    let to = lapce.node_bounds("Tab \"a.txt\"");
    drag_tab(&mut lapce, name, to, 0.75);
    assert_eq!(groups(&lapce), 1);
    check(&lapce, 1, "dropped in another group");
    wrong.assert_none();
}

/// As a click on a search result does for a file that is open already.
pub fn a_diff_goes_to_a_caret_put_somewhere_while_it_was_not_in_front() {
    let text = |changed: &str| lines_with(changed, &[20, 60, 100, 140, 180], 200);
    let mut lapce = open_two_files(&text("was"), &text("now"), 1500, 900);
    diff_editor(&lapce, |diff| diff.confirmed.set(true));
    turn_the_wheel(&mut lapce, 210.0);
    open_confirmed(&mut lapce, "a.txt");
    put_caret_on(&mut lapce, true, 181, 0);
    lapce.run_command("Previous Editor Tab");
    lapce.settle();
    assert_caret_in_view(&lapce, true, "back in front");
    let sides = sides(&lapce);
    assert_eq!(sides.view[0].y0, sides.view[1].y0);
}

pub fn a_diff_keeps_its_place_in_new_views() {
    keeps_its_place_in_new_views(false, true);
}

pub fn a_diff_with_its_left_side_in_front_keeps_its_place_in_new_views() {
    keeps_its_place_in_new_views(false, false);
}

pub fn a_wrapped_diff_keeps_its_place_in_new_views() {
    keeps_its_place_in_new_views(true, true);
}
