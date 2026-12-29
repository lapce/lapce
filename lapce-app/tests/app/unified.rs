//! The two texts of a difference in one column, and the switch between its views.

use floem::{
    kurbo::Vec2,
    reactive::{Effect, SignalGet, SignalUpdate, SignalWith},
    views::editor::view::DiffSectionKind,
};
use floem_rope::Rope;
use lapce_app::{
    caret_note::ReadOnly,
    command::{CommandKind, LapceWorkbenchCommand, OnText},
    doc::{Doc, DocContent},
    editor::{
        EditorData,
        diff::{DiffEditorData, Front},
        diff_rows::{Place, Side},
        location::{EditorLocation, EditorPosition},
        unified::DiffView,
    },
    editor_tab::EditorTabChild,
    main_split::SplitMoveDirection,
    palette::PaletteStatus,
    review::Step,
    window_tab::WindowTabData,
};
use lapce_core::{
    buffer::rope_text::RopeText,
    command::FocusCommand,
    cursor::{Cursor, CursorAffinity, CursorMode},
    editor::EditType,
    language::LapceLanguage,
    selection::{SelRegion, Selection},
    syntax::{Syntax, SyntaxLayers, highlight::HighlightConfiguration},
};

use lapce_rpc::source_control::ReviewFile;

use crate::{
    diff::open_changes,
    driver::{Fixture, Lapce, bounds, count_nodes, find_node, has_node, nodes},
    language_server::{Script, diagnostic},
    review_files::{
        files, go_to, kinds, line_height, many_changes, path_of, show_tab, text,
        turn_off, wait_for_kind, wait_for_the_answer,
    },
    review_keys::set_modal,
    review_on::{
        active, commands, cursors, has_words, left_out, note, press_the_button,
        run_on, send, start, turn_on,
    },
    tests::{
        active_editor_text, close_focused_editor, git_in, give_answer, move_pointer,
        on_disk, pass_time, read_first_tab, resized_window_layout, restart, save,
        with_first_tab, write_from_outside,
    },
};

/// Where the caret is: the line of a side, from 1, the column, and how far down in the view.
#[derive(Clone, Debug, PartialEq)]
pub struct Seat {
    pub side: Side,
    pub line: usize,
    pub col: usize,
    pub y: f64,
}

fn seat_of(tab: &WindowTabData) -> Seat {
    seat_in(&active(tab))
}

fn seat_in(editor: &EditorData) -> Seat {
    let (offset, affinity) = editor
        .cursor()
        .with_untracked(|cursor| (cursor.offset(), cursor.affinity()));
    let (line, col) = editor.editor.offset_to_line_col(offset);
    let row = editor.editor.rvline_of_offset(offset, affinity);
    let row = editor.drawn_row(row).expect("a shown line");
    let view = editor.viewport().get_untracked();
    let y = row as f64 * line_height(editor) - view.y0;
    assert!(y > -1.0 && y < view.height(), "{y} is out of {view:?}");
    let (side, line) = match editor.doc().both() {
        Some(both) => both.table.place(line).unwrap(),
        None => (editor.diff_rows().unwrap().1, line),
    };
    let line = line + 1;
    Seat { side, line, col, y }
}

pub fn seat(lapce: &Lapce) -> Seat {
    read_first_tab(lapce, seat_of)
}

fn assert_near(seat: &Seat, wanted: &Seat, of: &str) {
    let is_near = (seat.y - wanted.y).abs() < 1.5;
    let y = if is_near { wanted.y } else { seat.y };
    assert_eq!(Seat { y, ..seat.clone() }, *wanted, "{of}");
}

pub fn active_diff(tab: &WindowTabData) -> DiffEditorData {
    tab.main_split.active_diff().expect("a difference")
}

fn front(lapce: &Lapce) -> Front {
    read_first_tab(lapce, |tab| active_diff(tab).front())
}

fn view(lapce: &Lapce) -> DiffView {
    read_first_tab(lapce, |tab| tab.common.diff_view.get_untracked())
}

pub fn show_as(lapce: &mut Lapce, view: DiffView) {
    let command = match view {
        DiffView::SideBySide => LapceWorkbenchCommand::DiffSideBySide,
        DiffView::Unified => LapceWorkbenchCommand::DiffUnified,
        DiffView::FullFile => LapceWorkbenchCommand::DiffFullFile,
    };
    send(lapce, command);
    lapce.settle();
}

/// Puts the caret of the editor in front on a line, from 1, of its own text.
pub fn put_caret(lapce: &mut Lapce, side: Side, line: usize, col: usize) {
    with_first_tab(lapce, move |tab| {
        let diff = active_diff(tab);
        diff.focus_right.set(side == Side::Right);
        let editor = match side {
            Side::Left => &diff.left,
            Side::Right => &diff.right,
        };
        put_caret_of(editor, line, col);
    });
    lapce.settle();
}

fn put_caret_of(editor: &EditorData, line: usize, col: usize) {
    let offset = editor.editor.offset_of_line_col(line - 1, col);
    let mut cursor = editor.cursor().get_untracked();
    cursor.set_offset(offset, CursorAffinity::Backward, false, false);
    editor.cursor().set(cursor);
}

fn open_in_review(names: &[&str]) -> Lapce {
    let mut lapce = start(files(names, &[]));
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    go_to(&mut lapce, names[0], None, true);
    wait_for_kind(&mut lapce, names[0], true);
    lapce
}

pub fn s_goes_round_the_views_with_the_caret_on_its_line() {
    let mut lapce = open_in_review(&["a.txt"]);
    let views = [DiffView::Unified, DiffView::FullFile, DiffView::SideBySide];
    // An added one, a removed one, one that is alike, and one that was hidden.
    for (side, line, col) in [
        (Side::Right, 20, 3),
        (Side::Left, 150, 2),
        (Side::Right, 18, 0),
        (Side::Left, 22, 4),
        (Side::Right, 90, 1),
    ] {
        put_caret(&mut lapce, side, line, col);
        let before = seat(&lapce);
        assert_eq!((before.side, before.line, before.col), (side, line, col));
        for next in views {
            lapce.press_key("s", &[]);
            assert_eq!(view(&lapce), next);
            let is_one = next != DiffView::SideBySide;
            assert_eq!(front(&lapce) == Front::Both, is_one);
            let now = seat(&lapce);
            // A line of both sides is the new one's in one column, and from then on.
            let is_alike = line != 20 && line != 150;
            let side = if is_alike { Side::Right } else { side };
            let wanted = Seat {
                side,
                ..before.clone()
            };
            assert_near(&now, &wanted, &format!("{side:?} {line} {next:?}"));
        }
    }
    turn_off(&mut lapce);
}

pub fn a_press_on_the_path_of_a_side_brings_the_keys_there() {
    let mut lapce = open_in_review(&["a.txt"]);
    for side in [Side::Right, Side::Left, Side::Right] {
        let outline = lapce.snapshot();
        let of_path = |node: &&str| node.starts_with("Label value=\"a.txt\"");
        let of_switch = find_node(&outline, "Button \"Unified\"");
        let height = of_switch.and_then(bounds).unwrap().1;
        let paths = nodes(&outline).filter(of_path).filter_map(bounds);
        let mut paths =
            Vec::from_iter(paths.filter(|at| (at.1 - height).abs() < 10.0));
        assert_eq!(paths.len(), 2, "{outline}");
        paths.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (x, y, w, h) = paths[side as usize];
        lapce.click_at(x + w / 2.0, y + h / 2.0);
        lapce.settle();
        let before = seat(&lapce);
        assert_eq!(before.side, side);
        lapce.press_key("j", &[]);
        let now = seat(&lapce);
        assert_eq!((now.side, now.line), (side, before.line + 1));
    }
}

pub fn a_press_of_the_switch_leaves_the_caret_on_the_old_side() {
    let mut lapce = open_in_review(&["a.txt"]);
    for (name, wanted) in [
        ("Unified", DiffView::Unified),
        ("Full File", DiffView::FullFile),
        ("Side by Side", DiffView::SideBySide),
    ] {
        show_as(&mut lapce, DiffView::SideBySide);
        put_caret(&mut lapce, Side::Right, 90, 1);
        put_caret(&mut lapce, Side::Left, 150, 2);
        let before = seat(&lapce);
        assert_eq!((before.side, before.line), (Side::Left, 150));
        lapce.click_node(&format!("Button \"{name}\""));
        lapce.settle();
        assert_eq!(view(&lapce), wanted);
        assert_near(&seat(&lapce), &before, name);
        // The keys go to it.
        lapce.press_key("l", &[]);
        assert_eq!(seat(&lapce).col, 3, "{name}");
    }
    turn_off(&mut lapce);
}

pub fn is_open_as(lapce: &mut Lapce, wanted: Front) {
    lapce.wait_until_app(&format!("{wanted:?}"), |lapce| {
        read_first_tab(lapce, |tab| {
            tab.main_split.active_diff().map(|diff| diff.front())
        }) == Some(wanted)
    });
    lapce.settle();
}

/// The changes since the last commit, with review off.
pub fn open_as(fixture: Fixture, name: &str, view: DiffView) -> Lapce {
    let mut lapce = start(fixture);
    open_changes(&mut lapce, name);
    lapce.wait_until_app("the change", |lapce| {
        read_first_tab(lapce, |tab| {
            let diff = tab.main_split.active_diff();
            diff.is_some_and(|diff| !diff.right.kind.get_untracked().is_normal())
        })
    });
    lapce.settle();
    show_as(&mut lapce, view);
    is_open_as(&mut lapce, Front::Both);
    lapce
}

fn text_of(doc: &Doc) -> Rope {
    doc.buffer.with_untracked(|buffer| buffer.text().clone())
}

/// Claims that the one column has the texts that its sides have now, and the caret in it.
#[track_caller]
fn assert_is_of_the_sides(lapce: &Lapce) {
    let (is_current, shown, wanted, caret) = read_first_tab(lapce, |tab| {
        let diff = active_diff(tab);
        let editor = active(tab);
        let both = editor.doc().both().expect("one column");
        let sides = [&diff.left, &diff.right].map(|side| text_of(&side.doc()));
        let caret = editor.cursor().with_untracked(|cursor| cursor.offset());
        (
            both.is_current(),
            text_of(&editor.doc()).to_string(),
            both.table.text(sides.each_ref()).to_string(),
            caret,
        )
    });
    assert!(is_current, "it has another revision");
    assert_eq!(shown, wanted);
    assert!(caret <= shown.len());
}

/// The caret of the one column to a line of a side, from 1.
pub fn put_caret_on(lapce: &mut Lapce, side: Side, line: usize, col: usize) {
    with_first_tab(lapce, move |tab| {
        let editor = active(tab);
        let both = editor.doc().both().expect("one column");
        let line = both.table.line_of(side, line - 1).expect("the line");
        put_caret_of(&editor, line + 1, col);
    });
    lapce.settle();
}

pub fn edit_the_file(lapce: &Lapce, at: std::ops::Range<usize>, put_in: String) {
    read_first_tab(lapce, move |tab| {
        let doc = active_diff(tab).right.doc();
        let region = Selection::region(at.start, at.end, CursorAffinity::Backward);
        let edit = [(region, put_in.as_str())];
        let edited = doc.do_raw_edit(&edit, EditType::InsertChars);
        assert!(edited.is_some(), "it takes no edit");
    })
}

fn status(lapce: &mut Lapce) -> String {
    let outline = lapce.snapshot();
    let at = outline.find("\"Ln ").expect("the caret's place");
    outline[at + 1..].split('"').next().unwrap().to_string()
}

pub fn s_brings_the_note_where_there_is_no_difference() {
    let mut lapce = start(files(&["a.txt"], &["same.txt"]));
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    go_to(&mut lapce, "same.txt", None, true);
    wait_for_kind(&mut lapce, "same.txt", false);
    lapce.press_key("s", &[]);
    lapce.settle();
    assert_eq!(note(&lapce), Some(ReadOnly::InReview));
    assert_eq!(view(&lapce), DiffView::SideBySide);
}

pub fn open_from_the_list(lapce: &mut Lapce, name: &'static str) {
    with_first_tab(lapce, move |tab| {
        let review = tab.review.review().unwrap().unwrap();
        let is_it = |file: &&ReviewFile| file.diff.path().ends_with(name);
        let file = review.files.iter().find(is_it).unwrap();
        tab.review.open(file);
    });
}

pub fn a_new_and_a_deleted_file_have_one_column_whatever_is_chosen() {
    let fixture = files(&["a.txt"], &["gone.txt"]);
    let folder = fixture.workspace().to_path_buf();
    std::fs::write(folder.join("new.txt"), text("new", false)).unwrap();
    std::fs::remove_file(folder.join("gone.txt")).unwrap();
    let mut lapce = start(fixture);
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    for (name, side, words) in [
        ("new.txt", Side::Right, "A new file has one column."),
        ("gone.txt", Side::Left, "A deleted file has one column."),
    ] {
        open_from_the_list(&mut lapce, name);
        is_open_as(&mut lapce, Front::One(side));
        lapce.focus_editor();
        lapce.press_key("s", &[]);
        lapce.settle();
        let outline = lapce.snapshot();
        assert!(has_words(&outline, words), "{outline}");
        assert_eq!(view(&lapce), DiffView::SideBySide);
        assert_eq!(front(&lapce), Front::One(side));
        show_as(&mut lapce, DiffView::FullFile);
        assert_eq!(view(&lapce), DiffView::SideBySide, "by its command");
    }
}

pub fn a_deleted_file_that_is_back_has_two_sides_again() {
    let fixture = files(&["a.txt"], &["gone.txt"]);
    let gone = fixture.workspace().join("gone.txt");
    std::fs::remove_file(&gone).unwrap();
    let mut lapce = start(fixture);
    open_changes(&mut lapce, "gone.txt");
    is_open_as(&mut lapce, Front::One(Side::Left));
    std::fs::write(&gone, text("gone.txt", true)).unwrap();
    is_open_as(&mut lapce, Front::Sides);
    let is_right =
        read_first_tab(&lapce, |tab| active_diff(tab).focus_right.get_untracked());
    assert!(is_right, "the caret is in the file");
}

pub fn the_caret_stays_on_its_line_while_a_side_changes() {
    let mut lapce = open_in_review(&["a.txt"]);
    show_as(&mut lapce, DiffView::Unified);
    // Some of what is hidden is shown.
    put_caret_on(&mut lapce, Side::Right, 100, 0);
    put_caret_on(&mut lapce, Side::Right, 151, 2);
    let before = seat(&lapce);
    let shows = |lapce: &Lapce, line: usize| {
        read_first_tab(lapce, move |tab| {
            let editor = active(tab);
            let both = editor.doc().both().unwrap();
            let line = both.table.line_of(Side::Right, line - 1).unwrap();
            let (rows, side) = editor.diff_rows().unwrap();
            !rows.with_untracked(|rows| rows.hides(side, line))
        })
    };
    assert!(shows(&lapce, 100) && !shows(&lapce, 80));

    let more = format!("one\ntwo\n{}", text("a.txt", true));
    write_from_outside(&mut lapce, "a.txt", &more);
    lapce.wait_until_app("the lines", |lapce| {
        active_editor_text(lapce).starts_with("one\ntwo\n")
    });
    lapce.settle();
    let line = before.line + 2;
    assert_near(
        &seat(&lapce),
        &Seat {
            line,
            ..before.clone()
        },
        "from outside",
    );
    assert!(shows(&lapce, 102) && !shows(&lapce, 82));
    assert_is_of_the_sides(&lapce);

    // Its own line is gone: the nearest before it.
    let without = more.replace("a.txt 151\n", "");
    write_from_outside(&mut lapce, "a.txt", &without);
    lapce.wait_until_app("the line is gone", |lapce| {
        read_first_tab(lapce, |tab| {
            active_diff(tab)
                .right
                .doc()
                .buffer
                .with_untracked(|b| b.num_lines())
        }) == 202
    });
    lapce.settle();
    let now = seat(&lapce);
    assert_eq!((now.side, now.line), (Side::Left, 151));
    turn_off(&mut lapce);
}

/// Before the answer to an edit is there the column shows what it showed.
pub fn edits_at_random_leave_the_column_of_its_sides() {
    let mut lapce = open_as(files(&["a.txt"], &[]), "a.txt", DiffView::Unified);
    let mut random = 0x2545_f491_4f6c_dd1d_u64;
    let mut below = |end: usize| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random % end as u64) as usize
    };
    for n in 0..40 {
        if n == 20 {
            show_as(&mut lapce, DiffView::FullFile);
        }
        let len = read_first_tab(&lapce, |tab| {
            text_of(&active_diff(tab).right.doc()).len()
        });
        let line = below(150) + 1;
        let start = below(len + 1);
        let end = (start + below(2) * below(400)).min(len);
        let put_in = ["", "x", "one\ntwo\n", "\n"][below(4)].repeat(below(3));
        edit_the_file(&lapce, start..end, put_in);
        // Asked for between the edit and its comparison.
        let location = EditorLocation {
            path: path_of(&lapce, "a.txt"),
            position: Some(EditorPosition::Line(line - 1)),
            scroll_offset: None,
            ignore_unconfirmed: false,
            same_editor_tab: false,
        };
        with_first_tab(&mut lapce, |tab| {
            active_diff(tab).go_to_location(location);
        });
        lapce.settle();
        assert_is_of_the_sides(&lapce);
        let lines = read_first_tab(&lapce, |tab| {
            active_diff(tab)
                .right
                .doc()
                .buffer
                .with_untracked(|b| b.num_lines())
        });
        let now = seat(&lapce);
        assert_eq!((now.side, now.line), (Side::Right, line.min(lines)), "{n}");
    }
}

pub fn a_number_of_a_line_is_the_files_and_a_removed_line_says_so() {
    let mut lapce = open_in_review(&["a.txt"]);
    for wanted in [DiffView::Unified, DiffView::FullFile] {
        show_as(&mut lapce, wanted);
        // Below a removed line, in hidden lines, and in one that was added.
        for line in [24, 90, 150] {
            go_to(&mut lapce, "a.txt", Some(line), true);
            let now = seat(&lapce);
            assert_eq!((now.side, now.line), (Side::Right, line), "{wanted:?}");
            assert!(status(&mut lapce).starts_with(&format!("Ln {line}, ")));
            lapce.press_key("1", &[]);
            lapce.type_keys("");
        }
        lapce.press_key("Escape", &[]);
        lapce.type_keys("120");
        lapce.press_key("G", &["shift"]);
        lapce.settle();
        let now = seat(&lapce);
        assert_eq!((now.side, now.line), (Side::Right, 120), "120G");

        put_caret_on(&mut lapce, Side::Left, 150, 3);
        assert_eq!(status(&mut lapce).split(", Char").next(), {
            Some("Ln 150 (removed), Col 4")
        });
    }
    turn_off(&mut lapce);
}

fn with_a_server() -> Lapce {
    let fixture = files(&["a.txt"], &["b.txt"]);
    let script = Script::new()
        .hover("told of a line")
        .definition("b.txt", 41);
    let mut lapce =
        open_as(fixture.language_server(script), "a.txt", DiffView::Unified);
    let fixture = lapce.fixture.clone();
    lapce.wait_until("the server has the file", || {
        let all = fixture.server_received();
        all.iter().any(|m| m["method"] == "textDocument/didOpen")
    });
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    lapce
}

/// What the server was asked for, with the line, from 1.
fn asked(lapce: &Lapce, method: &str) -> Vec<u64> {
    let all = lapce.fixture.server_received();
    all.iter()
        .filter(|message| message["method"] == method)
        .map(|message| message["params"]["position"]["line"].as_u64().unwrap() + 1)
        .collect()
}

pub fn a_server_is_asked_for_the_files_line_and_not_from_a_removed_one() {
    let mut lapce = with_a_server();
    let definition = "textDocument/definition";
    for (side, line) in [(Side::Right, 20), (Side::Right, 23)] {
        put_caret_on(&mut lapce, side, line, 1);
        let count = asked(&lapce, definition).len();
        lapce.type_keys("gd");
        wait_for_kind(&mut lapce, "b.txt", false);
        assert_eq!(asked(&lapce, definition)[count..], [line as u64]);
        send(&mut lapce, LapceWorkbenchCommand::JumpLocationBackward);
        wait_for_kind(&mut lapce, "a.txt", true);
        assert_eq!(front(&lapce), Front::Both);
        let now = seat(&lapce);
        assert_eq!((now.side, now.line), (side, line), "and back");
    }

    put_caret_on(&mut lapce, Side::Left, 20, 1);
    let count = asked(&lapce, definition).len();
    let nothing = "Nothing can be found from a removed line.";
    lapce.type_keys("gd");
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(has_words(&outline, nothing), "{outline}");
    lapce.press_key("ArrowRight", &[]);
    lapce.settle();
    lapce.type_keys("gh");
    lapce.settle();
    assert!(has_words(&lapce.snapshot(), nothing), "a hover");
    for command in [
        LapceWorkbenchCommand::FindReferences,
        LapceWorkbenchCommand::GoToImplementation,
        LapceWorkbenchCommand::ShowCallHierarchy,
    ] {
        lapce.press_key("ArrowRight", &[]);
        lapce.settle();
        assert!(!has_words(&lapce.snapshot(), nothing));
        send(&mut lapce, command.clone());
        lapce.settle();
        assert!(has_words(&lapce.snapshot(), nothing), "{command:?}");
    }
    assert_eq!(asked(&lapce, definition).len(), count);
    assert!(asked(&lapce, "textDocument/references").is_empty());

    put_caret_on(&mut lapce, Side::Right, 23, 1);
    send(&mut lapce, LapceWorkbenchCommand::FindReferences);
    lapce.wait_until_app("the question", |lapce| {
        asked(lapce, "textDocument/references") == [23]
    });
}

pub fn unsaved_text_stays_with_the_tab_in_every_view() {
    let mut lapce = open_as(files(&["a.txt"], &[]), "a.txt", DiffView::Unified);
    show_as(&mut lapce, DiffView::SideBySide);
    edit_the_file(&lapce, 0..0, "typed ".to_string());
    lapce.settle();
    let typed = format!("typed {}", text("a.txt", true));
    let on_the_right = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            text_of(&active_diff(tab).right.doc()).to_string()
        })
    };
    for view in [DiffView::Unified, DiffView::FullFile] {
        show_as(&mut lapce, view);
        assert!(active_editor_text(&lapce).contains("typed a.txt 1\n"));
        assert_eq!(on_the_right(&lapce), typed);
        close_focused_editor(&mut lapce);
        let outline = lapce.snapshot();
        assert!(has_node(&outline, "AlertDialog"), "{outline}");
        give_answer(&mut lapce, "Cancel");
    }

    let mut lapce = restart(lapce);
    is_open_as(&mut lapce, Front::Both);
    assert_eq!(view(&lapce), DiffView::FullFile);
    assert_eq!(on_the_right(&lapce), typed);
    assert_is_of_the_sides(&lapce);
    assert_eq!(on_disk(&lapce, "a.txt"), Some(text("a.txt", true)));
    save(&mut lapce);
    lapce.wait_until_app("the save", |lapce| {
        on_disk(lapce, "a.txt").is_some_and(|text| text.starts_with("typed "))
    });
    assert_eq!(on_disk(&lapce, "a.txt"), Some(typed));
}

pub fn a_key_that_writes_in_one_column_offers_the_file() {
    let fixture = files(&["a.txt", "b.txt"], &[]);
    let mut lapce = open_as(fixture, "a.txt", DiffView::Unified);
    for (name, side, line, wanted) in [
        ("a.txt", Side::Right, 151, 151),
        ("b.txt", Side::Left, 150, 149),
    ] {
        open_changes(&mut lapce, name);
        wait_for_kind(&mut lapce, name, true);
        is_open_as(&mut lapce, Front::Both);
        lapce.focus_editor();
        put_caret_on(&mut lapce, side, line, 2);
        let before = active_editor_text(&lapce);
        lapce.type_text("x");
        lapce.settle();
        assert_eq!(note(&lapce), Some(ReadOnly::OneColumn));
        assert_eq!(active_editor_text(&lapce), before);
        let height = seat(&lapce).y;
        lapce.click_node("Button \"Open File\"");
        wait_for_kind(&mut lapce, name, false);
        let (now, y) = read_first_tab(&lapce, |tab| {
            let editor = active(tab);
            let offset = editor.cursor().with_untracked(|cursor| cursor.offset());
            let line = editor.editor.line_of_offset(offset);
            let view = editor.viewport().get_untracked();
            (line + 1, line as f64 * line_height(&editor) - view.y0)
        });
        assert_eq!(now, wanted, "{side:?}");
        if side == Side::Right {
            assert!((y - height).abs() < 1.5, "{y} and not {height}");
        }
        lapce.type_text("x");
        lapce.settle();
        assert_ne!(active_editor_text(&lapce), text(name, true));
    }
}

pub fn no_command_edits_in_one_column() {
    let mut lapce = open_as(files(&["a.txt"], &[]), "a.txt", DiffView::FullFile);
    for is_on in [false, true] {
        if is_on {
            turn_on(&mut lapce);
            wait_for_the_answer(&mut lapce);
            is_open_as(&mut lapce, Front::Both);
        }
        let outcomes = read_first_tab(&lapce, |tab| {
            let editor = active(tab);
            let diff = active_diff(tab);
            let texts = || {
                [&diff.left, &diff.right, &editor]
                    .map(|editor| text_of(&editor.doc()).to_string())
            };
            let before = texts();
            let mut outcomes = Vec::new();
            for kind in commands() {
                for cursor in cursors() {
                    editor.find_focus.set(false);
                    editor.cursor().set(cursor);
                    tab.common.caret_note.set(None);
                    run_on(&editor, &kind);
                    let has_note = tab.common.caret_note.get_untracked().is_some();
                    outcomes.push((kind.clone(), texts() == before, has_note));
                }
            }
            outcomes
        });
        for (kind, is_as_before, has_note) in outcomes {
            assert!(is_as_before, "{kind:?} edits, review {is_on}");
            let wants_note = kind.on_text() != OnText::Keeps;
            assert_eq!(has_note, wants_note, "{kind:?}, review {is_on}");
        }
    }
}

pub fn a_copy_over_both_sides_has_their_lines_alone() {
    let mut lapce = open_in_review(&["a.txt"]);
    show_as(&mut lapce, DiffView::Unified);
    put_caret_on(&mut lapce, Side::Right, 19, 0);
    for _ in 0..3 {
        lapce.press_key("ArrowDown", &["shift"]);
    }
    lapce.press_command_key("c", &[]);
    lapce.settle();
    let copied =
        read_first_tab(&lapce, |_| floem::Clipboard::get_contents().unwrap());
    assert_eq!(copied, "a.txt 19\na.txt 20\na.txt new 20\n");

    // Tab has no other side to go to.
    let before = seat(&lapce);
    lapce.press_key("Tab", &[]);
    lapce.settle();
    assert_eq!(seat(&lapce), before);
}

pub fn a_word_is_found_in_a_removed_line_too() {
    let mut lapce = open_in_review(&["a.txt"]);
    show_as(&mut lapce, DiffView::Unified);
    put_caret_on(&mut lapce, Side::Right, 19, 0);
    lapce.press_command_key("f", &[]);
    lapce.settle();
    lapce.type_text("txt 150");
    lapce.press_key("Enter", &[]);
    lapce.settle();
    let now = seat(&lapce);
    assert_eq!((now.side, now.line), (Side::Left, 150));
}

/// The files take the same tab, and with it the text of both sides is another one or none.
pub fn a_search_and_carets_in_one_column_do_not_go_along_to_another_file() {
    let fixture = files(&["a.txt", "b.txt"], &["gone.txt"]);
    let folder = fixture.workspace().to_path_buf();
    std::fs::write(folder.join("new.txt"), "one\n").unwrap();
    std::fs::remove_file(folder.join("gone.txt")).unwrap();
    let mut lapce = start(fixture);
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    open_from_the_list(&mut lapce, "a.txt");
    is_open_as(&mut lapce, Front::Sides);
    show_as(&mut lapce, DiffView::Unified);
    is_open_as(&mut lapce, Front::Both);
    let is_shown = |lapce: &mut Lapce, name: &'static str, front| {
        lapce.wait_until_app(name, move |lapce| {
            read_first_tab(lapce, move |tab| {
                let diff = active_diff(tab);
                let path = diff.right.doc().content.get_untracked();
                let path = path.path_now().cloned().unwrap();
                path.ends_with(name) && Effect::untrack(|| diff.front()) == front
            })
        });
        lapce.settle();
    };
    let found = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let doc = active(tab).doc();
            let text = doc.buffer.with_untracked(|b| b.text().clone());
            let found = doc.find_result.occurrences.get_untracked();
            let of = |of: &SelRegion| text.slice_to_cow(of.min()..of.max());
            found
                .regions()
                .iter()
                .map(|region| of(region).to_string())
                .collect::<Vec<_>>()
        })
    };
    for (name, front) in [
        ("b.txt", Front::Both),
        ("new.txt", Front::One(Side::Right)),
        ("gone.txt", Front::One(Side::Left)),
    ] {
        for what in ["found", "carets", "selected", "letters on screen"] {
            put_caret_on(&mut lapce, Side::Right, 19, 0);
            if what == "found" {
                lapce.press_command_key("f", &[]);
                lapce.settle();
                lapce.type_text("txt 150");
                lapce.press_key("Enter", &[]);
                lapce.settle();
                lapce.press_key("Escape", &[]);
                lapce.wait_until_app("the match", |lapce| {
                    found(lapce) == ["txt 150"]
                });
            }
            with_first_tab(&mut lapce, move |tab| {
                let editor = active(tab);
                let end = editor.text().len();
                let mut selection = Selection::new();
                for (start, to) in match what {
                    "carets" => vec![(end - 90, end - 90), (end - 3, end - 3)],
                    "selected" => vec![(end - 90, end - 3)],
                    _ => vec![],
                } {
                    let affinity = CursorAffinity::Backward;
                    selection.add_region(SelRegion::new(start, to, affinity, None));
                }
                if !selection.is_empty() {
                    let mode = CursorMode::Insert(selection);
                    editor.cursor().set(Cursor::new(mode, None, None));
                }
                if what == "letters on screen" {
                    editor.on_screen_find.update(|find| {
                        let affinity = CursorAffinity::Backward;
                        find.active = true;
                        find.regions =
                            vec![SelRegion::new(end - 9, end - 3, affinity, None)];
                    });
                }
            });
            open_from_the_list(&mut lapce, name);
            is_shown(&mut lapce, name, front);
            open_from_the_list(&mut lapce, "a.txt");
            is_shown(&mut lapce, "a.txt", Front::Both);
            assert_is_of_the_sides(&lapce);
            let is_active = read_first_tab(&lapce, |tab| {
                active(tab)
                    .on_screen_find
                    .with_untracked(|find| find.active)
            });
            assert!(!is_active, "{name}: {what}");
            lapce.wait_until_app("the match is of the text", |lapce| {
                found(lapce).iter().all(|text| text == "txt 150")
            });
        }
    }
    // A place that is not of the text goes to its end.
    with_first_tab(&mut lapce, |tab| {
        let affinity = CursorAffinity::Backward;
        let far = SelRegion::new(1 << 20, 1 << 21, affinity, None);
        let occurrences = active(tab).doc().find_result.occurrences;
        occurrences.update(|found| found.add_region(far));
    });
    write_from_outside(&mut lapce, "a.txt", &text("again", true));
    lapce.wait_until_app("the edit", |lapce| {
        read_first_tab(lapce, |tab| active(tab).text().to_string()).contains("again")
    });
    lapce.settle();
    assert_is_of_the_sides(&lapce);
}

pub fn each_column_has_the_find_bar_over_it() {
    let mut lapce = open_as(files(&["a.txt"], &[]), "a.txt", DiffView::Unified);
    // 20 and 200 on each side, and the new side's own 20.
    for (view, count, columns) in [
        (DiffView::Unified, "of 3", 1),
        (DiffView::SideBySide, "of 2", 2),
        (DiffView::FullFile, "of 3", 1),
    ] {
        show_as(&mut lapce, view);
        match view {
            DiffView::SideBySide => put_caret(&mut lapce, Side::Right, 19, 0),
            _ => put_caret_on(&mut lapce, Side::Right, 19, 0),
        }
        lapce.press_command_key("f", &[]);
        lapce.settle();
        with_first_tab(&mut lapce, |tab| tab.common.find.set_find(" 20"));
        lapce.settle();
        let outline = lapce.snapshot();
        let bars: Vec<_> = nodes(&outline)
            .filter(|node| node.starts_with("Label value=\""))
            .filter(|node| node.contains(count))
            .collect();
        assert_eq!(bars.len(), columns, "{view:?}");
        lapce.press_key("Escape", &[]);
        lapce.settle();
    }
}

fn looked_for(lapce: &Lapce) -> String {
    read_first_tab(lapce, |tab| {
        let find = tab.common.find.search_string.get_untracked();
        find.map(|find| find.content).unwrap_or_default()
    })
}

/// A point in the line of the caret.
fn point_at_caret(lapce: &Lapce) -> (f64, f64) {
    read_first_tab(lapce, |tab| {
        let editor = active(tab);
        let origin = editor.window_origin().get_untracked();
        let y = seat_in(&editor).y + line_height(&editor) / 2.0;
        (origin.x + 30.0, origin.y + y)
    })
}

pub fn the_keys_of_a_find_field_go_along_and_leave_the_view_before() {
    let mut lapce = open_in_review(&["a.txt"]);
    for (first, then, button) in [
        (DiffView::Unified, DiffView::SideBySide, "Side by Side"),
        (DiffView::SideBySide, DiffView::FullFile, "Full File"),
    ] {
        show_as(&mut lapce, first);
        match first {
            DiffView::SideBySide => put_caret(&mut lapce, Side::Left, 20, 0),
            _ => put_caret_on(&mut lapce, Side::Left, 20, 0),
        }
        lapce.press_command_key("f", &[]);
        lapce.settle();
        lapce.click_node(&format!("Button \"{button}\""));
        lapce.settle();
        lapce.type_keys("txt");
        lapce.settle();
        assert_eq!(looked_for(&lapce), "txt", "{then:?}");

        let (x, y) = point_at_caret(&lapce);
        lapce.click_at(x, y);
        lapce.settle();
        for view in [then, first, then] {
            show_as(&mut lapce, view);
            let before = seat(&lapce);
            lapce.press_key("l", &[]);
            assert_eq!(seat(&lapce).col, before.col + 1, "{view:?}");
            assert_eq!(looked_for(&lapce), "txt", "{view:?}");
        }

        // The file that comes in the difference's place has them too.
        show_as(&mut lapce, DiffView::Unified);
        lapce.press_command_key("f", &[]);
        lapce.settle();
        // On macOS a find field has the key of review for its own.
        send(&mut lapce, LapceWorkbenchCommand::ToggleReview);
        wait_for_kind(&mut lapce, "a.txt", false);
        lapce.type_keys("new");
        lapce.settle();
        assert_eq!(looked_for(&lapce), "new");
        send(&mut lapce, LapceWorkbenchCommand::ToggleReview);
        wait_for_kind(&mut lapce, "a.txt", true);
        lapce.type_keys("er");
        lapce.settle();
        assert_eq!(looked_for(&lapce), "newer");
        lapce.press_key("Escape", &[]);
    }
}

pub fn a_view_that_comes_back_waits_for_nothing() {
    let mut lapce = open_in_review(&["a.txt"]);
    // Before the letter that is to be found.
    for (first, then) in [
        (DiffView::Unified, DiffView::SideBySide),
        (DiffView::SideBySide, DiffView::Unified),
    ] {
        for command in [FocusCommand::InlineFindRight, FocusCommand::OnScreenFind] {
            show_as(&mut lapce, first);
            match first {
                DiffView::SideBySide => put_caret(&mut lapce, Side::Right, 18, 0),
                _ => put_caret_on(&mut lapce, Side::Right, 18, 0),
            }
            read_first_tab(&lapce, {
                let command = command.clone();
                move |tab| run_on(&active(tab), &CommandKind::Focus(command))
            });
            show_as(&mut lapce, then);
            show_as(&mut lapce, first);
            lapce.press_key("l", &[]);
            assert_eq!(seat(&lapce).col, 1, "{first:?} {command:?}");
        }
    }

    // The other side has not the find field's keys either.
    show_as(&mut lapce, DiffView::SideBySide);
    put_caret(&mut lapce, Side::Left, 18, 0);
    lapce.press_command_key("f", &[]);
    lapce.settle();
    show_as(&mut lapce, DiffView::Unified);
    let (x, y) = point_at_caret(&lapce);
    lapce.click_at(x, y);
    lapce.settle();
    show_as(&mut lapce, DiffView::SideBySide);
    assert_eq!(seat(&lapce).side, Side::Right);
    lapce.press_key("Tab", &[]);
    assert_eq!(seat(&lapce).side, Side::Left);
    let before = seat(&lapce).col;
    lapce.press_key("l", &[]);
    assert_eq!(seat(&lapce).col, before + 1);
    show_as(&mut lapce, DiffView::Unified);

    // With the button of the mouse held.
    let (x, y) = point_at_caret(&lapce);
    lapce.pointer_down("primary", x, y);
    lapce.settle();
    show_as(&mut lapce, DiffView::SideBySide);
    lapce.pointer_up("primary", x, y);
    lapce.settle();
    show_as(&mut lapce, DiffView::Unified);
    let before = seat(&lapce);
    move_pointer(&lapce, x + 30.0, y + 60.0);
    lapce.settle();
    assert_eq!(seat(&lapce), before);
}

pub fn what_the_full_file_shows_is_hidden_again_after_it() {
    let mut lapce = open_in_review(&["a.txt"]);
    show_as(&mut lapce, DiffView::Unified);
    put_caret_on(&mut lapce, Side::Right, 100, 0);
    put_caret_on(&mut lapce, Side::Right, 20, 0);
    let height =
        |lapce: &Lapce| read_first_tab(lapce, |tab| active(tab).drawn_rows());
    let before = height(&lapce);
    show_as(&mut lapce, DiffView::FullFile);
    assert_eq!(height(&lapce), 203);
    show_as(&mut lapce, DiffView::Unified);
    assert_eq!(height(&lapce), before);

    // A caret that goes to a hidden line shows it in each view.
    show_as(&mut lapce, DiffView::FullFile);
    put_caret_on(&mut lapce, Side::Right, 60, 0);
    show_as(&mut lapce, DiffView::Unified);
    assert_eq!(seat(&lapce).line, 60);
    assert_eq!(height(&lapce), before + 8);
}

pub fn a_text_of_any_shape_is_shown_in_one_column() {
    let committed = [
        ("no_end.txt", "one\ntwo"),
        ("ends.txt", "one\r\ntwo\r\nthree\r\n"),
        ("emptied.txt", "one\n"),
        ("filled.txt", ""),
        ("words.txt", "é\n\t漢字\n"),
    ];
    let mut fixture = Fixture::new();
    for (name, text) in committed {
        fixture = fixture.file(name, text);
    }
    let fixture = fixture.git(
        "main",
        &[
            ("no_end.txt", "one\ntwo\nthree"),
            ("ends.txt", "one\r\n2\r\nthree\r\n"),
            ("emptied.txt", ""),
            ("filled.txt", "one\n"),
            ("words.txt", "e\n\t漢字\nlast"),
        ],
    );
    let mut lapce = open_as(fixture, "no_end.txt", DiffView::Unified);
    let column = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            text_of(&active(tab).doc()).to_string().replace('\r', "")
        })
    };
    for (name, wanted) in [
        ("no_end.txt", "one\ntwo\nthree"),
        ("ends.txt", "one\ntwo\n2\nthree\n"),
        ("emptied.txt", "one\n"),
        ("filled.txt", "one\n"),
        ("words.txt", "é\ne\n\t漢字\nlast\n"),
    ] {
        open_changes(&mut lapce, name);
        lapce.wait_until_app(name, |lapce| {
            read_first_tab(lapce, move |tab| {
                let path = tab.main_split.active_path();
                path.is_some_and(|path| path.ends_with(name))
                    && active(tab)
                        .doc()
                        .both()
                        .is_some_and(|both| both.is_current())
            })
        });
        lapce.settle();
        assert_eq!(column(&lapce), wanted, "{name}");
        assert_is_of_the_sides(&lapce);
        for key in ["End", "ArrowDown", "PageDown", "ArrowUp"] {
            lapce.press_key(key, &[]);
        }
        lapce.settle();
    }
}

pub fn the_view_is_the_window_tabs_and_is_there_after_a_restart() {
    let mut lapce = open_in_review(&["a.txt"]);
    show_as(&mut lapce, DiffView::Unified);
    let folder = lapce.fixture.workspace().join("other");
    std::fs::create_dir(&folder).unwrap();
    lapce.with_app(move |app| {
        use lapce_app::{command::WindowCommand, workspace::LapceWorkspace};
        let windows = app.windows.get_untracked();
        let window = windows.values().next().unwrap();
        let workspace = LapceWorkspace {
            path: Some(folder),
            ..Default::default()
        };
        let command = WindowCommand::NewWorkspaceTab {
            workspace,
            end: true,
        };
        window.common.window_command.send(command);
    });
    lapce.settle();
    let views = |lapce: &Lapce| {
        lapce.with_app(|app| {
            let windows = app.windows.get_untracked();
            let tabs = windows.values().next().unwrap().window_tabs.get_untracked();
            tabs.iter()
                .map(|(_, tab)| tab.common.diff_view.get_untracked())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(views(&lapce), [DiffView::Unified; 2], "the last one chosen");
    show_as(&mut lapce, DiffView::FullFile);
    let now = [DiffView::FullFile, DiffView::Unified];
    assert_eq!(views(&lapce), now, "its own choice");
    let mut lapce = restart(lapce);
    lapce.settle();
    assert_eq!(views(&lapce)[0], DiffView::FullFile);
}

pub fn a_file_from_the_list_in_one_column_becomes_the_file_with_review_off() {
    let mut lapce = start(files(&["a.txt", "b.txt"], &[]));
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    for name in ["a.txt", "b.txt"] {
        with_first_tab(&mut lapce, |tab| tab.review.step(Step::Next));
        wait_for_kind(&mut lapce, name, true);
    }
    lapce.focus_editor();
    show_as(&mut lapce, DiffView::Unified);
    turn_off(&mut lapce);
    assert!(kinds(&lapce).iter().all(|is_diff| !is_diff));
    press_the_button(&mut lapce);
}

/// The layouts are counted, as the time is another one on each machine.
pub fn a_long_file_lays_out_what_is_shown_alone() {
    let line = |n: usize, is_new: bool| match n % 10_000 {
        500 if is_new => format!("new {n}\n"),
        _ => format!("line {n}\n"),
    };
    let [old, new] =
        [false, true].map(|is| (0..50_000).map(|n| line(n, is)).collect::<String>());
    let fixture = Fixture::new()
        .settings("[editor]\nwrap-style = \"editor-width\"\n")
        .file("a.txt", &old)
        .git("main", &[("a.txt", &new)]);
    let mut lapce = open_as(fixture, "a.txt", DiffView::Unified);
    let laid_out = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let diff = active_diff(tab);
            let count = |editor: &EditorData| {
                let doc = editor.doc();
                let rev = doc.cache_rev.get_untracked();
                let config = editor.editor.config_id();
                let lines = editor.editor.lines();
                (0..=editor.editor.last_line())
                    .filter(|line| {
                        lines.try_get_text_layout(rev, config, *line).is_some()
                    })
                    .count()
            };
            [count(&active(tab)), count(&diff.left), count(&diff.right)]
        })
    };
    let bound = |lapce: &Lapce, when: &str| {
        let laid_out = laid_out(lapce);
        assert!(laid_out.iter().all(|n| *n < 400), "{when}: {laid_out:?}");
    };
    bound(&lapce, "opened");
    edit_the_file(&lapce, 0..0, "one more\n".to_string());
    lapce.wait_until_app("the comparison", |lapce| {
        read_first_tab(lapce, |tab| {
            let both = active(tab).doc().both();
            both.is_some_and(|both| both.is_current())
        })
    });
    lapce.settle();
    assert_is_of_the_sides(&lapce);
    bound(&lapce, "after an edit");
    show_as(&mut lapce, DiffView::SideBySide);
    show_as(&mut lapce, DiffView::Unified);
    bound(&lapce, "after the views");
    with_first_tab(&mut lapce, |tab| {
        active(tab).scroll_to().set(Some(Vec2::new(0.0, 400.0)));
    });
    lapce.settle();
    bound(&lapce, "scrolled");
}

pub fn the_switch_shows_the_view_that_is_chosen() {
    let mut lapce = open_as(files(&["a.txt"], &[]), "a.txt", DiffView::Unified);
    for (name, wanted) in [
        ("Side by Side", DiffView::SideBySide),
        ("Full File", DiffView::FullFile),
        ("Unified", DiffView::Unified),
    ] {
        lapce.click_node(&format!("Button \"{name}\""));
        lapce.settle();
        assert_eq!(view(&lapce), wanted);
        let is_one = wanted != DiffView::SideBySide;
        assert_eq!(front(&lapce) == Front::Both, is_one, "{name}");
        // One switch, in a line that is as high with it as without.
        let outline = lapce.snapshot();
        assert_eq!(count_nodes(&outline, "Button \"Full File\""), 1);
        // The path is there in each, to the left of it.
        let button = find_node(&outline, "Button \"Side by Side\"").and_then(bounds);
        let (x, y, ..) = button.unwrap();
        let is_beside = |node: &&str| {
            node.starts_with("Label value=\"a.txt\"")
                && bounds(node).is_some_and(|at| at.0 < x && (at.1 - y).abs() < 10.0)
        };
        let paths = nodes(&outline).filter(is_beside).count();
        assert_eq!(paths, if is_one { 1 } else { 2 }, "{name}: {outline}");
    }
}

pub fn a_split_goes_on_with_the_same_lines_in_one_column() {
    let mut lapce = open_in_review(&["a.txt"]);
    show_as(&mut lapce, DiffView::FullFile);
    put_caret_on(&mut lapce, Side::Right, 120, 1);
    let before = seat(&lapce);
    lapce.run_command("Split Vertical");
    lapce.settle();
    assert_eq!(front(&lapce), Front::Both);
    assert_is_of_the_sides(&lapce);
    assert_near(&seat(&lapce), &before, "the one that was there");
    let (count, copy) = read_first_tab(&lapce, |tab| {
        let shown = active_diff(tab).id;
        let diffs = tab.main_split.diff_editors.get_untracked();
        let copy = diffs.values().find(|diff| diff.id != shown).unwrap();
        assert_eq!(copy.front(), Front::Both);
        let editor = copy.editor_in_front();
        let seen = (seat_in(editor), editor.drawn_rows());
        (diffs.len(), seen)
    });
    assert_eq!(count, 2);
    assert_near(&copy.0, &before, "the copy");
    assert_eq!(copy.1, 203, "all lines");
    lapce.press_key("s", &[]);
    lapce.settle();
    assert_eq!(front(&lapce), Front::Sides);
}

pub fn a_press_of_the_switch_brings_its_group_in_front() {
    let mut lapce = open_in_review(&["a.txt"]);
    resized_window_layout(&mut lapce, 1200, 900);
    show_as(&mut lapce, DiffView::Unified);
    put_caret_on(&mut lapce, Side::Right, 120, 1);
    lapce.run_command("Split Vertical");
    lapce.settle();
    let in_front = |lapce: &Lapce| read_first_tab(lapce, |tab| active_diff(tab).id);
    let mut seen = vec![in_front(&lapce)];
    for at in [0, 1, 0] {
        let outline = lapce.snapshot();
        let of_switch = |node: &&str| node.starts_with("Button \"Unified\"");
        let buttons = nodes(&outline).filter(of_switch).filter_map(bounds);
        let mut buttons = Vec::from_iter(buttons);
        assert_eq!(buttons.len(), 2, "{outline}");
        buttons.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (x, y, w, h) = buttons[at];
        lapce.click_at(x + w / 2.0, y + h / 2.0);
        lapce.settle();
        let before = seat(&lapce).col;
        lapce.press_key("l", &[]);
        assert_eq!(seat(&lapce).col, before + 1, "the keys go to group {at}");
        seen.push(in_front(&lapce));
    }
    assert_ne!(seen[1], seen[2]);
    assert_eq!(seen[1], seen[3]);
}

pub fn a_renamed_file_and_a_problem_in_it_are_in_one_column() {
    let fixture = files(&[], &["old.txt"]);
    let folder = fixture.workspace().to_path_buf();
    std::fs::remove_file(folder.join("old.txt")).unwrap();
    std::fs::write(folder.join("moved.txt"), text("old.txt", true)).unwrap();
    git_in(&folder, &["add", "-A"]);
    let script = Script::new().on_open(vec![
        diagnostic(100, 3, 1, "hidden"),
        diagnostic(151, 3, 1, "far"),
    ]);
    let mut lapce = start(fixture.language_server(script));
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    go_to(&mut lapce, "moved.txt", None, true);
    wait_for_kind(&mut lapce, "moved.txt", true);
    show_as(&mut lapce, DiffView::Unified);
    is_open_as(&mut lapce, Front::Both);
    assert_is_of_the_sides(&lapce);
    assert_eq!(read_first_tab(&lapce, |tab| active(tab).drawn_rows()), 19);
    let path = folder.join("moved.txt");
    lapce.wait_until_app("the problems", move |lapce| {
        let path = path.clone();
        read_first_tab(lapce, move |tab| {
            let all = tab.main_split.diagnostics.get_untracked();
            all.get(&path).is_some_and(|of| {
                of.diagnostics.with_untracked(|all| all.len()) == 2
            })
        })
    });
    // In hidden lines, and below a removed one.
    for line in [101, 152] {
        send(&mut lapce, LapceWorkbenchCommand::NextError);
        lapce.settle();
        let now = seat(&lapce);
        assert_eq!((now.side, now.line), (Side::Right, line));
        assert_eq!(front(&lapce), Front::Both);
    }
}

/// The path over the one column.
fn path_line(lapce: &Lapce) -> String {
    read_first_tab(lapce, |tab| {
        let content = active(tab).doc().content.get_untracked();
        match content {
            DocContent::Both { path } => path.file_name().unwrap().to_owned(),
            _ => panic!("no one column"),
        }
    })
    .into_string()
    .unwrap()
}

pub fn the_path_is_that_of_the_file_that_came_last_to_the_tab() {
    let mut lapce =
        open_as(files(&["a.txt", "b.txt"], &[]), "a.txt", DiffView::Unified);
    assert_eq!(path_line(&lapce), "a.txt");
    open_changes(&mut lapce, "b.txt");
    lapce.wait_until_app("the other file", |lapce| {
        read_first_tab(lapce, |tab| {
            active(tab).doc().both().is_some_and(|both| {
                let path = both.doc(Side::Right).content.get_untracked();
                path.path().is_some_and(|path| path.ends_with("b.txt"))
            })
        })
    });
    assert_eq!(kinds(&lapce).len(), 1, "one tab");
    assert_eq!(path_line(&lapce), "b.txt");
}

pub fn the_one_column_goes_along_to_another_group_of_tabs() {
    let mut lapce = open_as(files(&["a.txt"], &[]), "a.txt", DiffView::Unified);
    edit_the_file(&lapce, 0..0, "typed ".to_string());
    let ids = |tab: &WindowTabData| {
        let diff = active_diff(tab);
        let ids = diff
            .editors()
            .map(|editor| editor.diff_editor_id.get_untracked());
        ids.map(|id| id.unwrap().0).collect::<Vec<_>>()
    };
    let before = read_first_tab(&lapce, ids);
    with_first_tab(&mut lapce, |tab| {
        tab.run_workbench_command(LapceWorkbenchCommand::NewFile, None);
        let main_split = &tab.main_split;
        let from = main_split.active_editor_tab.get_untracked().unwrap();
        let group = main_split.editor_tabs.get_untracked()[&from];
        let child = group.with_untracked(|group| group.children[0].2.clone());
        assert!(matches!(child, EditorTabChild::DiffEditor(_)));
        main_split
            .move_editor_tab_child_to_new_split(
                &child,
                from,
                from,
                SplitMoveDirection::Right,
            )
            .unwrap();
    });
    lapce.settle();
    is_open_as(&mut lapce, Front::Both);
    let after = read_first_tab(&lapce, ids);
    assert_ne!(after[0], before[0], "another group");
    assert_eq!(after, vec![after[0]; 3]);
    lapce.press_command_key("s", &[]);
    lapce.wait_until_app("the save", |lapce| {
        on_disk(lapce, "a.txt").is_some_and(|text| text.starts_with("typed "))
    });
}

/// Scrolls to a row of the difference in front, with the caret out of view.
pub fn scroll_to_row(lapce: &mut Lapce, row: usize) {
    with_first_tab(lapce, move |tab| {
        let editor = active(tab);
        let y = row as f64 * line_height(&editor);
        editor.scroll_to().set(Some(Vec2::new(0.0, y)));
    });
    lapce.settle();
}

/// The first line in view of the one column, by the new side's, from 1.
fn first_in_view(lapce: &Lapce) -> usize {
    read_first_tab(lapce, |tab| {
        let editor = active(tab);
        let top = editor.viewport().get_untracked().y0;
        let row = ((top + 1.0) / line_height(&editor)) as usize;
        let (rows, side) = editor.diff_rows().unwrap();
        let rows = rows.get_untracked();
        let line_at = |row| match rows.at(side, row) {
            Place::Line { line, .. } => Some(line),
            _ => None,
        };
        let line = (row..rows.height()).find_map(line_at).unwrap();
        let both = editor.doc().both().unwrap();
        both.table.numbers(line)[1].unwrap() + 1
    })
}

pub fn the_full_file_begins_with_the_line_below_hidden_ones() {
    let fixture = many_changes();
    let mut lapce = open_as(fixture, "a.txt", DiffView::Unified);
    let caret = 900;
    for view in [DiffView::SideBySide, DiffView::Unified] {
        for (bar, line) in [(0, 97), (1, 197)] {
            show_as(&mut lapce, view);
            match view {
                DiffView::SideBySide => put_caret(&mut lapce, Side::Right, caret, 0),
                _ => put_caret_on(&mut lapce, Side::Right, caret, 0),
            }
            let row = read_first_tab(&lapce, move |tab| {
                let (rows, _) = active(tab).diff_rows().unwrap();
                rows.with_untracked(|rows| rows.bars().nth(bar).unwrap().0)
            });
            scroll_to_row(&mut lapce, row);
            show_as(&mut lapce, DiffView::FullFile);
            assert_eq!(first_in_view(&lapce), line, "{view:?}");
        }
    }
}

pub fn the_caret_keeps_its_height_far_into_a_wrapped_line() {
    let long =
        |text: String| text.replace('\n', &format!("{}\n", " words".repeat(60)));
    let [before, after] = [false, true].map(|is| long(text("a.txt", is)));
    let fixture = Fixture::new()
        .settings("[editor]\nwrap-style = \"editor-width\"\n")
        .file("a.txt", &before)
        .git("main", &[("a.txt", &after)]);
    let mut lapce = start(fixture);
    resized_window_layout(&mut lapce, 1200, 900);
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    go_to(&mut lapce, "a.txt", Some(100), true);
    wait_for_kind(&mut lapce, "a.txt", true);
    put_caret(&mut lapce, Side::Right, 100, 320);
    // Where a line wraps, a caret is in the row before or in the one after.
    let affinities = [CursorAffinity::Backward, CursorAffinity::Forward];
    for at_the_end in [None].into_iter().chain(affinities.map(Some)) {
        if let Some(affinity) = at_the_end {
            lapce.press_key("End", &[]);
            with_first_tab(&mut lapce, move |tab| {
                active(tab).cursor().update(|cursor| {
                    cursor.set_offset(cursor.offset(), affinity, false, false)
                });
            });
            lapce.settle();
        }
        let wanted = seat(&lapce);
        for step in 1..=6 {
            lapce.press_key("s", &[]);
            lapce.settle();
            let what = format!("{at_the_end:?}, step {step}");
            assert_near(&seat(&lapce), &wanted, &what);
            // It is of the same row then, once that wraps there again.
            if let Some(affinity) = at_the_end {
                let now = read_first_tab(&lapce, |tab| {
                    active(tab).cursor().with_untracked(|c| c.affinity())
                });
                assert_eq!(now, affinity, "{what}");
            }
        }
    }
}

/// More lines are gone than the view has rows.
pub fn a_change_opens_with_the_caret_on_its_first_row() {
    let lines = |range: std::ops::RangeInclusive<usize>| -> String {
        range.map(|n| format!("line {n}\n")).collect()
    };
    let (old, last) = (lines(1..=100), lines(91..=100));
    let new = format!("{}one\n{last}", lines(1..=10));
    let fixture = Fixture::new()
        .file("a.txt", &old)
        .file("b.txt", &old)
        .git("main", &[("a.txt", &new), ("b.txt", "")]);
    let mut lapce = start(fixture);
    with_first_tab(&mut lapce, |tab| {
        tab.common.diff_view.set(DiffView::Unified);
    });
    for (name, line) in [("a.txt", 11), ("b.txt", 1)] {
        open_changes(&mut lapce, name);
        lapce.wait_until_app("the difference", move |lapce| {
            read_first_tab(lapce, move |tab| {
                active(tab).doc().both().is_some_and(|both| {
                    let path = both.doc(Side::Right).content.get_untracked();
                    path.path().is_some_and(|path| path.ends_with(name))
                })
            })
        });
        lapce.settle();
        let now = seat(&lapce);
        assert_eq!((now.side, now.line), (Side::Left, line), "{name}");
    }
}

pub fn a_tab_behind_another_takes_the_view_once_it_is_in_front() {
    let mut lapce = open_in_review(&["a.txt", "b.txt"]);
    go_to(&mut lapce, "b.txt", None, true);
    wait_for_kind(&mut lapce, "b.txt", true);
    show_as(&mut lapce, DiffView::Unified);
    let fronts = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let diffs = tab.main_split.diff_editors.get_untracked();
            let mut diffs: Vec<_> = diffs.iter().collect();
            diffs.sort_by_key(|(id, _)| id.to_raw());
            diffs
                .iter()
                .map(|(_, diff)| diff.front())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(fronts(&lapce), [Front::Sides, Front::Both]);
    show_tab(&mut lapce, 0);
    lapce.settle();
    assert_eq!(fronts(&lapce), [Front::Both; 2]);
    assert_eq!(path_line(&lapce), "a.txt");
}

pub fn the_place_in_the_status_bar_is_the_files() {
    let mut lapce = open_as(files(&["a.txt"], &[]), "a.txt", DiffView::Unified);
    let place = |is_changed: bool, line: usize| {
        let text = text("a.txt", is_changed);
        let before: usize = text.lines().take(line - 1).map(|l| l.len() + 1).sum();
        before + 3
    };
    for view in [DiffView::Unified, DiffView::FullFile] {
        show_as(&mut lapce, view);
        for (side, line) in
            [(Side::Right, 150), (Side::Right, 90), (Side::Left, 150)]
        {
            put_caret_on(&mut lapce, side, line, 3);
            let place = place(side == Side::Right, line);
            let removed = match side {
                Side::Left => " (removed)",
                Side::Right => "",
            };
            let wanted = format!("Ln {line}{removed}, Col 4, Char {place}");
            assert_eq!(status(&mut lapce), wanted);
        }
    }
}

pub fn a_file_without_text_to_compare_keeps_its_view_and_says_why() {
    let fixture = files(&["a.txt"], &[]);
    let folder = fixture.workspace().to_path_buf();
    let path = folder.join("a.txt");
    std::fs::write(&path, [0xff, 0xfe, 0, 1]).unwrap();
    git_in(&folder, &["commit", "-qam", "no text"]);
    std::fs::write(&path, "now a text\n").unwrap();
    let mut lapce = start(fixture);
    open_changes(&mut lapce, "a.txt");
    lapce.wait_until_app("what cannot be read", |lapce| {
        read_first_tab(lapce, |tab| {
            let diff = tab.main_split.active_diff();
            diff.is_some_and(|diff| diff.only_view.get_untracked().is_some())
        })
    });
    turn_on(&mut lapce);
    lapce.focus_editor();
    lapce.press_key("s", &[]);
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        has_words(&outline, "There is no text to compare."),
        "{outline}"
    );
    let button = "Button \"There is no text to compare.\" disabled";
    assert_eq!(count_nodes(&outline, button), 3, "{outline}");
    show_as(&mut lapce, DiffView::FullFile);
    assert_eq!(view(&lapce), DiffView::SideBySide);
    assert_eq!(front(&lapce), Front::Sides);
}

pub fn the_line_ending_is_not_changed_in_one_column() {
    let mut lapce = open_as(files(&["a.txt"], &[]), "a.txt", DiffView::Unified);
    lapce.focus_editor();
    send(&mut lapce, LapceWorkbenchCommand::ChangeFileLineEnding);
    lapce.settle();
    assert_eq!(note(&lapce), Some(ReadOnly::OneColumn));
    let is_open = read_first_tab(&lapce, |tab| {
        tab.palette.status.get_untracked() != PaletteStatus::Inactive
    });
    assert!(!is_open, "the list to choose from");
}

pub fn a_hover_is_told_of_the_files_line() {
    let mut lapce = with_a_server();
    turn_off(&mut lapce);
    // Added, alike and removed.
    for (side, line, is_told) in [
        (Side::Right, 20, true),
        (Side::Right, 23, true),
        (Side::Left, 20, false),
    ] {
        put_caret_on(&mut lapce, side, line, 1);
        let y = seat(&lapce).y;
        let origin = read_first_tab(&lapce, |tab| {
            active(tab).window_origin().get_untracked()
        });
        let count = asked(&lapce, "textDocument/hover").len();
        move_pointer(&lapce, origin.x + 20.0, origin.y + y + 10.0);
        pass_time(&mut lapce, 1000);
        lapce.settle();
        if is_told {
            lapce.wait_for("the box", |o| o.contains("told of a line"));
            let asked = asked(&lapce, "textDocument/hover");
            assert_eq!(asked[count..], [line as u64]);
        } else {
            let asked = asked(&lapce, "textDocument/hover");
            assert_eq!(asked[count..], [0; 0], "a removed line");
        }
        move_pointer(&lapce, 5.0, 5.0);
        pass_time(&mut lapce, 1000);
        lapce.wait_for("no box", |o| !o.contains("told of a line"));
    }
}

/// With the caret out of view, so that the first line in view is the one that stays.
pub fn the_line_below_hidden_ones_is_the_first_after_one_column() {
    let mut lapce = start(many_changes());
    go_to(&mut lapce, "a.txt", Some(900), true);
    wait_for_kind(&mut lapce, "a.txt", false);
    with_first_tab(&mut lapce, |tab| {
        tab.common.diff_view.set(DiffView::Unified);
    });
    let to_bar = |lapce: &mut Lapce, bar: usize| {
        let row = read_first_tab(lapce, move |tab| {
            let (rows, _) = active(tab).diff_rows().unwrap();
            rows.with_untracked(|rows| rows.bars().nth(bar).unwrap().0)
        });
        scroll_to_row(lapce, row);
    };
    for (bar, line) in [(0, 97), (1, 197)] {
        turn_on(&mut lapce);
        wait_for_kind(&mut lapce, "a.txt", true);
        is_open_as(&mut lapce, Front::Both);
        to_bar(&mut lapce, bar);
        turn_off(&mut lapce);
        wait_for_kind(&mut lapce, "a.txt", false);
        let first = read_first_tab(&lapce, |tab| {
            let editor = active(tab);
            let top = editor.viewport().get_untracked().y0;
            ((top + 1.0) / line_height(&editor)) as usize + 1
        });
        assert_eq!(first, line);
    }

    // After a restart too, where the first of the hidden lines is one still.
    turn_on(&mut lapce);
    wait_for_kind(&mut lapce, "a.txt", true);
    is_open_as(&mut lapce, Front::Both);
    to_bar(&mut lapce, 1);
    let before = first_in_view(&lapce);
    let mut lapce = restart(lapce);
    is_open_as(&mut lapce, Front::Both);
    assert_eq!(first_in_view(&lapce), before);
    let is_hidden = read_first_tab(&lapce, |tab| {
        let editor = active(tab);
        let both = editor.doc().both().unwrap();
        let line = both.table.line_of(Side::Right, 104).unwrap();
        let (rows, side) = editor.diff_rows().unwrap();
        rows.with_untracked(|rows| rows.hides(side, line))
    });
    assert!(is_hidden);
}

pub fn the_mode_goes_along_to_the_other_view() {
    let mut lapce = open_as(files(&["a.txt"], &[]), "a.txt", DiffView::Unified);
    set_modal(&mut lapce, true);
    for is_insert in [false, true] {
        for next in [DiffView::SideBySide, DiffView::Unified, DiffView::FullFile] {
            with_first_tab(&mut lapce, move |tab| {
                let editor = active(tab);
                let offset = editor.cursor().with_untracked(Cursor::offset);
                let affinity = CursorAffinity::Backward;
                let mode = match is_insert {
                    true => CursorMode::Insert(Selection::caret(offset, affinity)),
                    false => CursorMode::Normal { offset, affinity },
                };
                editor.cursor().set(Cursor::new(mode, None, None));
            });
            show_as(&mut lapce, next);
            let is = read_first_tab(&lapce, |tab| {
                active(tab).cursor().with_untracked(Cursor::is_insert)
            });
            assert_eq!(is, is_insert, "{next:?}");
        }
    }
}

pub fn one_column_opens_where_the_file_and_the_session_were() {
    let mut lapce = start(many_changes());
    go_to(&mut lapce, "a.txt", Some(450), true);
    wait_for_kind(&mut lapce, "a.txt", false);
    let height = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let editor = active(tab);
            let line = editor.cursor().with_untracked(|cursor| {
                editor.editor.line_of_offset(cursor.offset())
            });
            let y = line as f64 * line_height(&editor);
            (line + 1, y - editor.viewport().get_untracked().y0)
        })
    };
    with_first_tab(&mut lapce, |tab| {
        tab.common.diff_view.set(DiffView::FullFile);
        let editor = active(tab);
        let y = 445.0 * line_height(&editor) + 7.0;
        editor.scroll_to().set(Some(Vec2::new(0.0, y)));
    });
    lapce.settle();
    let (line, y) = height(&lapce);
    assert_eq!(line, 450);
    let wanted = Seat {
        side: Side::Right,
        line,
        col: 0,
        y,
    };
    turn_on(&mut lapce);
    wait_for_kind(&mut lapce, "a.txt", true);
    is_open_as(&mut lapce, Front::Both);
    assert_near(&seat(&lapce), &wanted, "with review on");
    let mut lapce = restart(lapce);
    is_open_as(&mut lapce, Front::Both);
    assert_near(&seat(&lapce), &wanted, "after a restart");
}

pub fn a_caret_whose_line_goes_is_on_the_line_above_it() {
    let mut lapce = open_as(files(&["a.txt"], &[]), "a.txt", DiffView::Unified);
    // Only the new side has it.
    put_caret_on(&mut lapce, Side::Right, 150, 2);
    let changed = text("a.txt", true);
    let start = changed
        .lines()
        .take(149)
        .map(|l| l.len() + 1)
        .sum::<usize>();
    let line = changed.lines().nth(149).unwrap().len() + 1;
    edit_the_file(&lapce, start..start + line, String::new());
    lapce.settle();
    assert_is_of_the_sides(&lapce);
    let now = seat(&lapce);
    assert_eq!((now.side, now.line), (Side::Left, 150));
}

pub fn each_change_in_view_has_its_colour() {
    let mut lapce = open_as(files(&["a.txt"], &[]), "a.txt", DiffView::Unified);
    let sections = read_first_tab(&lapce, |tab| {
        let lines = active(tab).screen_lines().get_untracked();
        let sections = lines.diff_sections.as_ref().unwrap();
        let is_added = |kind: &DiffSectionKind| *kind == DiffSectionKind::Added;
        sections
            .iter()
            .map(|of| (of.y_idx, of.height, is_added(&of.kind)))
            .collect::<Vec<_>>()
    });
    // Each time three lines alike around one that changed, and a bar before them.
    let wanted = [(4, 1, false), (5, 1, true), (13, 1, false), (14, 1, true)];
    assert_eq!(sections, wanted);
    lapce.settle();
}

pub fn colours_that_come_later_are_in_one_column_too() {
    let fixture = Fixture::new()
        .file("a.json", "[\n1,\n2\n]\n")
        .git("main", &[("a.json", "[\n1,\n\"b\"\n]\n")]);
    let mut lapce = open_as(fixture, "a.json", DiffView::Unified);
    let coloured = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let doc = active(tab).doc();
            let both = doc.both().unwrap();
            let is_coloured = |line: &usize| !doc.line_style(*line).is_empty();
            let lines = (0..both.table.len()).filter(is_coloured);
            lines
                .map(|line| both.table.place(line).unwrap())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(coloured(&lapce), []);
    with_first_tab(&mut lapce, |tab| {
        let query = "(string) @string (number) @constant";
        let language = tree_sitter_json::language();
        let config = HighlightConfiguration::new(language, query, "", "");
        let mut syntax = Syntax::from_language(LapceLanguage::Json);
        syntax.layers = Some(SyntaxLayers::new_empty(config.unwrap().into()));
        let doc = active_diff(tab).right.doc();
        doc.set_syntax(syntax);
        doc.parse_anew();
    });
    lapce.wait_until_app("the colours of the new side", move |lapce| {
        // The bracket at the start has one of its own.
        coloured(lapce) == [0, 1, 2].map(|line| (Side::Right, line))
    });
}

pub fn the_note_tells_why_one_column_takes_no_edit() {
    let mut lapce = open_in_review(&["a.txt"]);
    show_as(&mut lapce, DiffView::Unified);
    lapce.focus_editor();
    lapce.press_key("x", &[]);
    lapce.settle();
    assert_eq!(note(&lapce), Some(ReadOnly::InReview));
}

pub fn the_note_says_that_the_file_of_one_column_is_not_on_disk() {
    let mut lapce = start(left_out("1\n2\n"));
    lapce.click_panel_switcher("Review");
    lapce.wait_for("the file", |o| has_node(o, "ListBoxOption \"a.rs\""));
    lapce.click_node("ListBoxOption \"a.rs\"");
    is_open_as(&mut lapce, Front::Sides);
    show_as(&mut lapce, DiffView::Unified);
    is_open_as(&mut lapce, Front::Both);
    lapce.focus_editor();
    lapce.type_text("x");
    lapce.settle();
    assert_eq!(note(&lapce), Some(ReadOnly::NotOnDisk));
}

/// A difference scrolled sideways keeps that in the next view, over a restart, in a split and as
/// the file that it turns back to.
pub fn a_place_to_the_right_stays_in_every_view() {
    let long = |text: String| -> String {
        let line = |line: &str| format!("{line} {}\n", "that is long ".repeat(30));
        text.lines().map(line).collect()
    };
    let fixture = Fixture::new()
        .settings("[editor]\nwrap-style = \"none\"\n")
        .file("a.txt", &long(text("a.txt", false)))
        .git("main", &[("a.txt", &long(text("a.txt", true)))]);
    let mut lapce = start(fixture);
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    go_to(&mut lapce, "a.txt", None, true);
    wait_for_kind(&mut lapce, "a.txt", true);
    lapce.settle();
    let across = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| active(tab).viewport().get_untracked().x0)
    };
    put_caret(&mut lapce, Side::Left, 150, 40);
    with_first_tab(&mut lapce, |tab| {
        let editor = active(tab);
        let y0 = editor.viewport().get_untracked().y0;
        editor.scroll_to().set(Some(Vec2::new(60.0, y0)));
    });
    lapce.settle();
    let before = (across(&lapce), seat(&lapce));
    assert!(before.0 > 50.0, "{before:?}");
    assert_eq!((before.1.side, before.1.line), (Side::Left, 150));
    let is_the_same = |lapce: &Lapce, of: &str| {
        assert!(
            (across(lapce) - before.0).abs() < 1.0,
            "{of}: {}",
            across(lapce)
        );
        assert_near(&seat(lapce), &before.1, of);
    };
    for view in [DiffView::Unified, DiffView::FullFile, DiffView::SideBySide] {
        show_as(&mut lapce, view);
        is_the_same(&lapce, &format!("{view:?}"));
        let wanted = match view {
            DiffView::SideBySide => Front::Sides,
            _ => Front::Both,
        };
        lapce = restart(lapce);
        // A headless window tells its size once it is given one, and the next run asks for that.
        resized_window_layout(&mut lapce, 1200, 900);
        is_open_as(&mut lapce, wanted);
        is_the_same(&lapce, &format!("{view:?} after a restart"));
    }
    show_as(&mut lapce, DiffView::Unified);
    lapce.run_command("Split Vertical");
    lapce.settle();
    let all = read_first_tab(&lapce, |tab| {
        let diffs = tab.main_split.diff_editors.get_untracked();
        let x0 = |diff: &DiffEditorData| {
            diff.editor_in_front().viewport().get_untracked().x0
        };
        diffs.values().map(x0).collect::<Vec<_>>()
    });
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|x| (x - before.0).abs() < 1.0), "{all:?}");
    turn_off(&mut lapce);
    assert!(kinds(&lapce).iter().all(|is_diff| !is_diff));
    assert!(
        (across(&lapce) - before.0).abs() < 1.0,
        "{}",
        across(&lapce)
    );
}
