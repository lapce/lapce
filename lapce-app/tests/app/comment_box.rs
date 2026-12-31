//! Writing a comment in its box, under the line it is about.

use std::cell::RefCell;

use floem::{
    kurbo::Vec2,
    menu::items::MenuItemKind,
    reactive::{Effect, Scope, SignalGet, SignalTrack, SignalUpdate, SignalWith},
    views::editor::visual_line::RVLine,
};
use lapce_app::{
    app::{AppCommand, AppData},
    caret_note::{CaretNote, ReadOnly, Why},
    command::WindowCommand,
    db::LapceDb,
    editor::{
        diff_rows::{Place, Side},
        location::EditorLocation,
        unified::DiffView,
    },
    review::{
        all_comments::WorkComments,
        comment::{About, Comment, CommentSide},
        commented::NoComment,
    },
    window::WindowData,
    window_tab::{Focus, WindowTabData},
};
use lapce_core::{
    buffer::rope_text::RopeText,
    command::EditCommand,
    cursor::{CursorAffinity, CursorMode},
    editor::EditType,
    selection::Selection,
};
use lapce_rpc::source_control::ReviewFile;

use crate::{
    comment_rows::boxes,
    diff::open_changes,
    driver::{Fixture, Lapce, bounds, count_nodes, find_node, nodes, subtree},
    edit_menu::{clipboard, set_clipboard},
    review_files::{
        files, first_line, go_to, line_height, turn_off, wait_for_kind,
        wait_for_the_answer,
    },
    review_on::{active, has_words, note, start, turn_on},
    tests::{
        Screenshot, git_in, move_pointer, pass_time, read_first_tab,
        resized_window_layout, restart, with_first_tab, write_from_outside,
    },
    unified::{active_diff, put_caret, put_caret_on, seat, show_as},
};

const VIEWS: [DiffView; 3] =
    [DiffView::SideBySide, DiffView::Unified, DiffView::FullFile];

const MODAL: &str = "[core]\nmodal = true\n";

pub fn in_review(fixture: Fixture) -> Lapce {
    let mut lapce = start(fixture);
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    go_to(&mut lapce, "a.txt", None, true);
    wait_for_kind(&mut lapce, "a.txt", true);
    wait_for_the_work(&mut lapce);
    lapce
}

pub fn wait_for_the_work(lapce: &mut Lapce) {
    lapce.wait_until_app("the work", |lapce| {
        read_first_tab(lapce, |tab| {
            let comments = tab.review.comments();
            comments.is_some_and(|all| all.all().with_untracked(Option::is_some))
        })
    });
}

pub fn put(lapce: &mut Lapce, view: DiffView, side: Side, line: usize) {
    match view {
        DiffView::SideBySide => put_caret(lapce, side, line, 0),
        _ => put_caret_on(lapce, side, line, 0),
    }
}

/// Those that are not deleted.
pub fn kept(lapce: &Lapce) -> Vec<Comment> {
    read_first_tab(lapce, |tab| {
        let all = tab.review.comments().unwrap().all().get_untracked();
        let all = all.unwrap().into_iter();
        all.filter(|of| !of.is_deleted).collect()
    })
}

pub fn texts(lapce: &Lapce) -> Vec<String> {
    kept(lapce).into_iter().map(|of| of.text).collect()
}

pub fn is_open(lapce: &Lapce) -> bool {
    read_first_tab(lapce, |tab| {
        Effect::untrack(|| tab.common.commented.open().is_some())
    })
}

fn file(lapce: &Lapce) -> String {
    read_first_tab(lapce, |tab| active_diff(tab).right.text().to_string())
}

/// The list has the text of a comment too.
fn in_a_box<'a>(outline: &'a str, node: &str) -> Option<&'a str> {
    let of_box = subtree(outline, "Group \"Comment")?;
    of_box.into_iter().find(|of| of.starts_with(node))
}

/// Presses a button that a box has while the pointer is over it.
fn click_in_a_box(lapce: &mut Lapce, name: &str) {
    let button = format!("Button \"{name}\"");
    move_pointer(lapce, 5.0, 5.0);
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(find_node(&outline, &button).is_none(), "{outline}");
    let of_box = nodes(&outline).find(|node| node.starts_with("Group \"Comment"));
    let (x, y, _, _) = of_box.and_then(bounds).expect(&outline);
    move_pointer(lapce, x + 5.0, y + 5.0);
    lapce.settle();
    lapce.click_node(&button);
    lapce.settle();
}

pub fn press(lapce: &mut Lapce, key: &str) {
    lapce.press_key(key, &[]);
    lapce.settle();
}

/// Every key of a letter types, whatever it does in Review or in vim's style.
fn a_box_is_written_in(fixture: Fixture) {
    let mut lapce = in_review(fixture);
    let before = file(&lapce);
    for (i, view) in VIEWS.into_iter().enumerate() {
        show_as(&mut lapce, view);
        put(&mut lapce, view, Side::Right, 20 + i);
        let caret = seat(&lapce);
        press(&mut lapce, "c");
        assert!(is_open(&lapce), "{view:?}");
        lapce.type_keys("c");
        lapce.press_key("J", &["shift"]);
        lapce.type_keys("s ru:/ dd");
        press(&mut lapce, "Tab");
        press(&mut lapce, "Enter");
        lapce.type_keys("x");
        lapce.settle();
        let now = texts(&lapce);
        assert_eq!(now.len(), i + 1, "{view:?}: {now:?}");
        assert!(now[i].starts_with("cJs ru:/ dd"), "{view:?}: {now:?}");
        assert!(now[i].ends_with("\nx"), "{view:?}: {now:?}");
        press(&mut lapce, "Escape");
        assert!(!is_open(&lapce), "{view:?}");
        assert_eq!(seat(&lapce), caret, "{view:?}");
        press(&mut lapce, "j");
        assert_eq!(seat(&lapce).line, caret.line + 1, "{view:?}: keys are back");
        press(&mut lapce, "k");

        press(&mut lapce, "c");
        lapce.type_keys("!");
        lapce.settle();
        let now = texts(&lapce);
        assert_eq!(now.len(), i + 1, "{view:?}: it is the same one");
        assert!(now[i].ends_with("x!"), "{view:?}: {now:?}");
        lapce.press_command_key("Enter", &[]);
        lapce.settle();
        assert!(!is_open(&lapce), "{view:?}");
    }
    assert_eq!(file(&lapce), before);
    lapce.wait_until_app("the numbers", |lapce| {
        let numbers: Vec<_> = kept(lapce).iter().map(|of| of.number).collect();
        numbers == [Some(1), Some(2), Some(3)]
    });
}

pub fn a_box_types_each_key() {
    a_box_is_written_in(files(&["a.txt"], &[]));
}

pub fn a_box_types_each_key_in_vims_style() {
    a_box_is_written_in(files(&["a.txt"], &[]).settings(MODAL));
}

fn text_of_a(lapce: &Lapce) -> String {
    read_first_tab(lapce, |tab| active(tab).text().to_string())
}

/// The height in the view of the row that the caret is in, and its line.
fn caret(lapce: &Lapce) -> (usize, f64) {
    read_first_tab(lapce, |tab| {
        let editor = active(tab);
        let (offset, affinity) = editor
            .cursor()
            .with_untracked(|cursor| (cursor.offset(), cursor.affinity()));
        let row = editor.editor.rvline_of_offset(offset, affinity);
        let y = editor.drawn_row(row).unwrap() as f64 * line_height(&editor);
        (row.line + 1, y - editor.viewport().get_untracked().y0)
    })
}

fn rows_of_boxes(lapce: &Lapce) -> Vec<(usize, usize)> {
    read_first_tab(lapce, |tab| {
        let editor = active(tab);
        editor.diff_rows().map_or(Vec::new(), |_| boxes(&editor))
    })
}

/// It differs from the file by its boxes alone, and with review off it has none.
pub fn a_file_without_changes_takes_comments_in_review() {
    let mut lapce = start(files(&["a.txt"], &["same.txt", "other.txt"]));
    resized_window_layout(&mut lapce, 1200, 900);
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    wait_for_the_work(&mut lapce);
    go_to(&mut lapce, "same.txt", Some(100), true);
    lapce.settle();
    let before = caret(&lapce);
    press(&mut lapce, "c");
    assert!(is_open(&lapce));
    lapce.type_keys("why");
    lapce.settle();
    press(&mut lapce, "Escape");
    assert_eq!(texts(&lapce), ["why"]);
    assert_eq!(caret(&lapce), before);
    assert_eq!(rows_of_boxes(&lapce), [(100, 2)]);
    let is_normal = read_first_tab(&lapce, |tab| {
        let kind = active(tab).kind;
        kind.with_untracked(|kind| kind.is_normal())
    });
    assert!(is_normal, "no colours, and the numbers of a file");
    press(&mut lapce, "j");
    let below = caret(&lapce);
    let line = read_first_tab(&lapce, |tab| line_height(&active(tab)));
    assert_eq!(below, (101, before.1 + 3.0 * line));
    assert!(text_of_a(&lapce).starts_with("same.txt 1\n"));

    // With review off there is none, and the caret keeps its height.
    turn_off(&mut lapce);
    lapce.settle();
    assert_eq!(rows_of_boxes(&lapce), []);
    assert_eq!(caret(&lapce), below);
    turn_on(&mut lapce);
    lapce.wait_until_app("the box", |lapce| !rows_of_boxes(lapce).is_empty());
    lapce.settle();
    assert_eq!(caret(&lapce), below);

    // Another file in the same tab begins at a place of its own.
    go_to(&mut lapce, "other.txt", Some(150), false);
    lapce.settle();
    let of_other = caret(&lapce);
    assert_eq!(of_other.0, 150);
    assert_eq!(rows_of_boxes(&lapce), []);
    go_to(&mut lapce, "same.txt", Some(100), false);
    lapce.wait_until_app("the box", |lapce| !rows_of_boxes(lapce).is_empty());
    lapce.settle();
    assert_eq!(caret(&lapce).0, 100);
    press(&mut lapce, "c");
    assert!(is_open(&lapce));
    lapce.type_keys("!");
    turn_off(&mut lapce);
    lapce.settle();
    assert!(!is_open(&lapce));
    assert_eq!(texts(&lapce)[0].len(), 4);
}

/// The lines that each is about, from 1.
fn lines(lapce: &Lapce) -> Vec<Vec<(usize, usize)>> {
    let of = |of: &Comment| {
        let about = of.about.iter();
        about.map(|of| (of.lines.start + 1, of.lines.end)).collect()
    };
    kept(lapce).iter().map(of).collect()
}

/// Where a line of the new side is in the window, a little into its text.
pub fn point_of(lapce: &Lapce, line: usize) -> (f64, f64) {
    read_first_tab(lapce, move |tab| {
        let editor = active(tab);
        let at = match editor.doc().both() {
            Some(both) => both.table.line_of(Side::Right, line - 1).unwrap(),
            None => line - 1,
        };
        let height = line_height(&editor);
        let row = editor.drawn_row(RVLine::new(at, 0)).unwrap() as f64;
        let origin = editor.window_origin().get_untracked();
        let y = row * height - editor.viewport().get_untracked().y0;
        (origin.x + 50.0, origin.y + y + height / 2.0)
    })
}

const BUTTON: &str = "Button \"Comment\"";

/// The row in the window that the button is in.
fn button(lapce: &mut Lapce) -> Option<f64> {
    let outline = lapce.snapshot();
    assert!(count_nodes(&outline, BUTTON) < 2, "{outline}");
    let (_, y, _, height) = find_node(&outline, BUTTON).and_then(bounds)?;
    Some(y + height / 2.0)
}

pub fn the_button_at_the_end_of_a_line_opens_its_box() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    for (i, view) in VIEWS.into_iter().enumerate() {
        show_as(&mut lapce, view);
        let line = 17 + i;
        let (x, y) = point_of(&lapce, line);
        move_pointer(&lapce, x, y);
        lapce.settle();
        let at = button(&mut lapce).expect("a button");
        assert!((at - y).abs() < 4.0, "{view:?}: {at} and {y}");
        lapce.click_node(BUTTON);
        lapce.settle();
        assert!(is_open(&lapce), "{view:?}");
        assert_eq!(button(&mut lapce), None, "{view:?}: one is open");
        lapce.type_keys("why");
        press(&mut lapce, "Escape");
        assert_eq!(lines(&lapce)[i], [(line, line)], "{view:?}");

        // After a key it is at the caret, till the pointer moves.
        put(&mut lapce, view, Side::Right, 21);
        press(&mut lapce, "ArrowDown");
        let (_, y) = point_of(&lapce, 22);
        let at = button(&mut lapce).expect("a button at the caret");
        assert!((at - y).abs() < 4.0, "{view:?}: {at} and {y}");
        move_pointer(&lapce, 5.0, 5.0);
        lapce.settle();
        assert_eq!(button(&mut lapce), None, "{view:?}: the pointer is away");
    }
    // The other side has none beside it.
    show_as(&mut lapce, DiffView::SideBySide);
    for side in [Side::Right, Side::Left, Side::Right] {
        put(&mut lapce, DiffView::SideBySide, side, 60);
        press(&mut lapce, "ArrowDown");
        assert!(button(&mut lapce).is_some(), "{side:?}");
    }
    turn_off(&mut lapce);
    let (x, y) = point_of(&lapce, 18);
    move_pointer(&lapce, x, y);
    lapce.settle();
    assert_eq!(button(&mut lapce), None, "review is off");
}

pub fn the_button_in_a_selection_takes_all_its_lines() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 17);
    for _ in 0..2 {
        lapce.press_key("ArrowDown", &["shift"]);
    }
    lapce.press_key("End", &["shift"]);
    lapce.settle();
    for (line, wanted) in [(18, (17, 19)), (21, (21, 21))] {
        let (x, y) = point_of(&lapce, line);
        move_pointer(&lapce, x, y);
        lapce.settle();
        lapce.click_node(BUTTON);
        lapce.settle();
        lapce.type_keys("why");
        press(&mut lapce, "Escape");
        assert_eq!(lines(&lapce).last().unwrap(), &[wanted]);
    }
}

thread_local! {
    static RAN: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}

pub fn a_letter_in_a_box_counts_no_row_anew() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    for line in [18, 22] {
        put(&mut lapce, DiffView::SideBySide, Side::Right, line);
        press(&mut lapce, "c");
        lapce.type_keys("why");
        press(&mut lapce, "Escape");
    }
    press(&mut lapce, "c");
    lapce.settle();
    read_first_tab(&lapce, |tab| {
        let editor = active(tab);
        let shown = editor.comments.get_untracked().unwrap().shown();
        let (rows, _) = editor.diff_rows().unwrap();
        let ran = |name| RAN.with_borrow_mut(|ran| ran.push(name));
        Scope::new().create_effect(move |_| {
            shown.track();
            ran("shown");
        });
        Scope::new().create_effect(move |_| {
            rows.track();
            ran("rows");
        });
        RAN.take();
    });
    lapce.type_keys("ab c");
    lapce.settle();
    assert_eq!(texts(&lapce), ["why", "whyab c"]);
    assert_eq!(lapce.with_app(|_| RAN.take()), [""; 0]);
    press(&mut lapce, "Enter");
    assert_eq!(lapce.with_app(|_| RAN.take()), ["rows"]);
}

pub fn each_way_to_close_a_box_keeps_its_text() {
    let mut lapce = in_review(files(&["a.txt", "b.txt"], &[]));
    let ways: [(&str, fn(&mut Lapce)); 6] = [
        ("Done", |lapce| lapce.click_node("Button \"Done\"")),
        ("a click in the text", |lapce| {
            let (x, y) = point_of(lapce, 20);
            lapce.click_at(x, y);
        }),
        ("another view", |lapce| {
            show_as(lapce, DiffView::Unified);
            show_as(lapce, DiffView::SideBySide);
        }),
        ("another file", |lapce| {
            go_to(lapce, "b.txt", None, true);
            wait_for_kind(lapce, "b.txt", true);
            go_to(lapce, "a.txt", None, true);
            wait_for_kind(lapce, "a.txt", true);
        }),
        ("review off", |lapce| {
            turn_off(lapce);
            assert!(!is_open(lapce));
            turn_on(lapce);
            wait_for_the_answer(lapce);
            wait_for_kind(lapce, "a.txt", true);
        }),
        ("another branch", |lapce| {
            let folder = lapce.fixture.workspace().to_path_buf();
            let of = |lapce: &Lapce| {
                read_first_tab(lapce, |tab| Some(tab.review.work()??.name))
            };
            let before = of(lapce);
            git_in(&folder, &["switch", "-q", "-c", "other"]);
            lapce.wait_until_app("the other branch", move |lapce| {
                of(lapce) != before && !is_open(lapce)
            });
            wait_for_the_work(lapce);
        }),
    ];
    let last = ways.len() - 1;
    let mut wanted: Vec<String> = Vec::new();
    for (i, (way, close)) in ways.into_iter().enumerate() {
        for is_empty in [true, false] {
            // Two clicks on "Done" at one place would be a double click.
            let line = if is_empty { 23 } else { 17 + i };
            put(&mut lapce, DiffView::SideBySide, Side::Right, line);
            press(&mut lapce, "c");
            assert!(is_open(&lapce), "{way}");
            if !is_empty {
                lapce.type_keys(&format!("text {i}"));
                wanted.push(format!("text {i}"));
            }
            lapce.settle();
            if i == last && is_empty {
                press(&mut lapce, "Escape");
            } else {
                close(&mut lapce);
            }
            lapce.settle();
            assert!(!is_open(&lapce), "{way}");
            if i < last {
                assert_eq!(texts(&lapce), wanted, "{way}, empty: {is_empty}");
            }
        }
    }
    let folder = lapce.fixture.workspace().to_path_buf();
    git_in(&folder, &["switch", "-q", "main"]);
    lapce.wait_until_app("the comments of the branch before", move |lapce| {
        read_first_tab(lapce, |tab| tab.review.comments().is_some())
            && texts(lapce) == wanted
    });
}

pub fn a_box_that_is_open_at_the_end_is_kept() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    press(&mut lapce, "c");
    lapce.type_keys("why");
    let mut lapce = restart(lapce);
    wait_for_the_work(&mut lapce);
    lapce.wait_until_app("the comment", |lapce| texts(lapce) == ["why"]);
}

/// The width of a scroll bar.
const BAR: f64 = 10.0;

const DELETED: &str = "Comment deleted.";

pub fn a_deleted_comment_comes_back_after_another_file_too() {
    let mut lapce = in_review(files(&["a.txt", "b.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    press(&mut lapce, "c");
    lapce.type_keys("why");
    press(&mut lapce, "Escape");
    let delete = |lapce: &mut Lapce| {
        click_in_a_box(lapce, "Delete Comment");
        lapce.settle();
        assert_eq!(texts(lapce), [""; 0]);
        assert!(has_words(&lapce.snapshot(), DELETED));
    };
    delete(&mut lapce);
    press(&mut lapce, "u");
    assert_eq!(texts(&lapce), ["why"]);
    assert!(!has_words(&lapce.snapshot(), DELETED));
    delete(&mut lapce);
    lapce.click_node("Button \"Undo\"");
    lapce.settle();
    assert_eq!(texts(&lapce), ["why"]);

    // One that is emptied is deleted, and comes back as it was.
    press(&mut lapce, "c");
    lapce.press_command_key("a", &[]);
    press(&mut lapce, "Backspace");
    assert!(is_open(&lapce));
    press(&mut lapce, "Escape");
    assert_eq!(texts(&lapce), [""; 0]);
    press(&mut lapce, "u");
    assert_eq!(texts(&lapce), ["why"]);

    delete(&mut lapce);
    go_to(&mut lapce, "b.txt", None, true);
    wait_for_kind(&mut lapce, "b.txt", true);
    go_to(&mut lapce, "a.txt", None, true);
    wait_for_kind(&mut lapce, "a.txt", true);
    assert!(!has_words(&lapce.snapshot(), DELETED));
    press(&mut lapce, "u");
    assert_eq!(texts(&lapce), ["why"]);
}

pub fn what_a_narrow_box_has_is_all_within_it() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    resized_window_layout(&mut lapce, 820, 700);
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    press(&mut lapce, "c");
    lapce.type_text(&"More words than ten rows have. ".repeat(20));
    press(&mut lapce, "Escape");
    let at = |lapce: &mut Lapce, node: &str| {
        let outline = lapce.snapshot();
        find_node(&outline, node).and_then(bounds).expect(&outline)
    };
    // The bar of a text that scrolls is beside it, and the buttons over its end.
    let outline = lapce.snapshot();
    let text = in_a_box(&outline, "Label value=\"More words");
    let text = text.and_then(bounds).expect(&outline);
    let scrolls = nodes(&outline).filter(|node| node.starts_with("ScrollView"));
    let of_text = scrolls.filter_map(bounds).find(|at| at.0 == text.0);
    let (x, _, width, _) = of_text.expect(&outline);
    let of_box = at(&mut lapce, "Group \"Comment");
    let end = of_box.0 + of_box.2;
    assert!(text.0 + text.2 + BAR <= x + width, "{text:?}, {x} {width}");
    assert!(
        (0.0..4.0).contains(&(end - x - width)),
        "{x} {width}, {end}"
    );
    move_pointer(&lapce, of_box.0 + 5.0, of_box.1 + 5.0);
    lapce.settle();
    let button = at(&mut lapce, "Button \"Delete Comment\"");
    assert!(button.0 + button.2 <= end, "{button:?} and {end}");

    click_in_a_box(&mut lapce, "Delete Comment");
    let outline = lapce.snapshot();
    let deleted = nodes(&outline).find(|node| node.starts_with("Group \"Comment"));
    let of_box = deleted.and_then(bounds).expect(&outline);
    let undo = at(&mut lapce, "Button \"Undo\"");
    assert!(
        undo.0 + undo.2 <= of_box.0 + of_box.2,
        "{undo:?} in {of_box:?}"
    );
}

pub fn an_agent_writes_the_file_under_an_open_box() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 22);
    press(&mut lapce, "c");
    lapce.type_keys("why");
    lapce.settle();
    let above = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let shown = active(tab).comments.get_untracked().unwrap().shown();
            shown.with_untracked(|shown| shown[0].lines())
        })
    };
    assert_eq!(above(&lapce), "Line 22");
    let now = format!("first\nsecond\n{}", file(&lapce));
    write_from_outside(&mut lapce, "a.txt", &now);
    lapce.wait_until_app("it goes along", move |lapce| above(lapce) == "Line 24");
    lapce.settle();
    assert!(is_open(&lapce));
    lapce.type_keys("!");
    lapce.settle();
    assert_eq!(texts(&lapce), ["why!"]);
}

/// The keys go to where the box is that is pressed.
pub fn a_press_in_a_box_has_the_keys_there() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    press(&mut lapce, "c");
    lapce.type_keys(" ");
    lapce.settle();
    assert_eq!(kept(&lapce).len(), 0, "no text yet");
    lapce.type_keys("why");
    lapce.settle();
    // Beside its field.
    let of_box = "Group \"Comment 1 on line 18\"";
    lapce.wait_until_app("the number", |lapce| kept(lapce)[0].number.is_some());
    lapce.settle();
    let outline = lapce.snapshot();
    let at = find_node(&outline, of_box)
        .and_then(bounds)
        .expect(&outline);
    lapce.click_at(at.0 + 3.0, at.1 + 3.0);
    lapce.settle();
    lapce.type_keys("y");
    lapce.settle();
    assert_eq!(texts(&lapce)[0].trim(), "whyy");
    assert_eq!(seat(&lapce).line, 18);
    // A panel that is only shown takes no keys.
    lapce.run_command("Toggle Terminal Visual");
    lapce.settle();
    lapce.type_keys("x");
    lapce.settle();
    assert_eq!(texts(&lapce)[0].trim(), "whyyx");
    press(&mut lapce, "Escape");
    assert!(!is_open(&lapce));
    lapce.run_command("Toggle Terminal Visual");
    lapce.settle();
    let line = seat(&lapce).line;
    lapce.click_node(of_box);
    lapce.settle();
    press(&mut lapce, "j");
    assert_eq!(seat(&lapce).line, line + 1);

    // It brings its side in front.
    put_caret(&mut lapce, Side::Left, 18, 0);
    // Elsewhere in it, as two clicks at one place open it.
    lapce.click_at(at.0 + 3.0, at.1 + 3.0);
    lapce.settle();
    let line = seat(&lapce).line;
    press(&mut lapce, "j");
    let now = seat(&lapce);
    assert_eq!((now.side, now.line), (Side::Right, line + 1));
}

/// Another window writes in the same comment.
pub fn a_box_shows_what_another_window_makes_of_its_text() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    press(&mut lapce, "c");
    lapce.type_keys("why");
    lapce.settle();
    let id = kept(&lapce)[0].id.clone();
    read_first_tab(&lapce, move |tab| {
        let comments = tab.review.comments().unwrap();
        comments.change(&id, |comment| comment.set_text("there".into()));
    });
    lapce.settle();
    assert!(is_open(&lapce));
    lapce.type_keys("x");
    lapce.settle();
    let text = texts(&lapce).remove(0);
    assert_eq!(text.replace('x', ""), "there");
    assert_eq!(text.len(), 6);
}

pub fn an_input_method_takes_its_keys_in_a_box_first() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    press(&mut lapce, "c");
    let preedit = winit::event::Ime::Preedit("ni".to_string(), Some((2, 2)));
    lapce.send_ime(preedit);
    lapce.settle();
    press(&mut lapce, "Escape");
    assert!(is_open(&lapce), "the first Escape is the input method's");
    assert_eq!(texts(&lapce), [""; 0]);
    lapce.send_ime(winit::event::Ime::Commit("你".to_string()));
    lapce.settle();
    assert_eq!(texts(&lapce), ["你"]);
    press(&mut lapce, "Escape");
    assert!(!is_open(&lapce));
}

pub fn c_says_why_there_is_no_box() {
    let said = |lapce: &Lapce| match read_first_tab(lapce, |tab| {
        tab.common.caret_note.get_untracked()
    }) {
        Some(CaretNote {
            why: Why::NoComment(why),
            ..
        }) => Some(why),
        _ => None,
    };
    let mut lapce = in_review(files(&["a.txt"], &[]));
    let outside = lapce.fixture.workspace().parent().unwrap().join("out.txt");
    std::fs::write(&outside, "one\n").unwrap();
    with_first_tab(&mut lapce, move |tab| {
        tab.main_split.jump_to_location(
            EditorLocation {
                path: outside,
                position: None,
                scroll_offset: None,
                ignore_unconfirmed: false,
                same_editor_tab: false,
            },
            None,
        )
    });
    lapce.settle();
    press(&mut lapce, "c");
    assert_eq!(said(&lapce), Some(NoComment::OtherFile));
    turn_off(&mut lapce);
    lapce.run_command("Comment");
    lapce.settle();
    assert_eq!(said(&lapce), Some(NoComment::NotInReview));
}

fn count_of_boxes(lapce: &Lapce) -> usize {
    rows_of_boxes(lapce).len()
}

/// It shows those of the file with review off, which can be written on. New ones it takes in review.
pub fn the_difference_of_source_control_shows_the_comments_of_its_file() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    press(&mut lapce, "c");
    lapce.type_keys("why");
    press(&mut lapce, "Escape");
    turn_off(&mut lapce);
    let mut lapce = restart(lapce);
    resized_window_layout(&mut lapce, 1200, 900);
    open_changes(&mut lapce, "a.txt");
    lapce.wait_until_app("the box", |lapce| {
        read_first_tab(lapce, |tab| {
            let diff = tab.main_split.active_diff();
            diff.is_some_and(|diff| {
                diff.right.diff_rows().is_some_and(|(rows, _)| {
                    rows.with_untracked(|rows| rows.boxes().count()) == 1
                })
            })
        })
    });
    lapce.settle();
    assert!(!read_first_tab(&lapce, |tab| tab
        .common
        .is_reviewing_untracked()));
    click_in_a_box(&mut lapce, "Edit Comment");
    lapce.settle();
    assert!(is_open(&lapce));
    lapce.type_keys("x");
    press(&mut lapce, "Escape");
    assert!(!is_open(&lapce));
    assert_eq!(texts(&lapce)[0].len(), 4);
    click_in_a_box(&mut lapce, "Delete Comment");
    lapce.settle();
    assert_eq!(texts(&lapce), [""; 0]);
    lapce.click_node("Button \"Undo\"");
    lapce.settle();
    assert_eq!(texts(&lapce).len(), 1);
    // Another branch has its own.
    let folder = lapce.fixture.workspace().to_path_buf();
    git_in(&folder, &["symbolic-ref", "HEAD", "refs/heads/other"]);
    lapce.wait_until_app("no box", |lapce| texts_if_read(lapce) == Some(0));
}

fn texts_if_read(lapce: &Lapce) -> Option<usize> {
    read_first_tab(lapce, |tab| {
        let all = tab.review.comments()?.all().get_untracked()?;
        Some(all.iter().filter(|of| !of.is_deleted).count())
    })
}

pub fn comments_go_along_with_a_renamed_file_and_stay_in_a_deleted_one() {
    let mut lapce = in_review(files(&["a.txt", "b.txt"], &[]));
    for (name, line) in [("a.txt", 18), ("b.txt", 22)] {
        go_to(&mut lapce, name, None, true);
        wait_for_kind(&mut lapce, name, true);
        put(&mut lapce, DiffView::SideBySide, Side::Right, line);
        press(&mut lapce, "c");
        lapce.type_keys(name);
        press(&mut lapce, "Escape");
        assert_eq!(count_of_boxes(&lapce), 1, "{name}");
    }
    let folder = lapce.fixture.workspace().to_path_buf();
    git_in(&folder, &["mv", "a.txt", "c.txt"]);
    std::fs::remove_file(folder.join("b.txt")).unwrap();
    lapce.wait_until_app("the list", |lapce| {
        read_first_tab(lapce, |tab| {
            let review = tab.review.review().and_then(Result::ok);
            review.is_some_and(|review| {
                let is_c = |path: &std::path::Path| path.ends_with("c.txt");
                review.files.iter().any(|file| is_c(file.diff.path()))
            })
        })
    });
    go_to(&mut lapce, "c.txt", None, true);
    wait_for_kind(&mut lapce, "c.txt", true);
    lapce.wait_until_app("the box", |lapce| count_of_boxes(lapce) == 1);
    // It is open with its text, and after a restart there is the old side alone.
    for side in [Side::Right, Side::Left] {
        lapce.wait_until_app("the list", |lapce| {
            read_first_tab(lapce, |tab| {
                matches!(tab.review.review(), Some(Ok(_)))
                    && tab.review.comments().is_some()
            })
        });
        with_first_tab(&mut lapce, |tab| {
            let review = tab.review.review().unwrap().unwrap();
            let of_b = |file: &&ReviewFile| file.diff.path().ends_with("b.txt");
            tab.review.open(review.files.iter().find(of_b).unwrap());
        });
        lapce.wait_until_app(&format!("{side:?}"), move |lapce| {
            read_first_tab(lapce, move |tab| {
                let Some(diff) = tab.main_split.active_diff() else {
                    return false;
                };
                let path = diff.right.doc().content.get_untracked();
                let is_b =
                    path.path_now().is_some_and(|path| path.ends_with("b.txt"));
                let editor = match side {
                    Side::Left => &diff.left,
                    Side::Right => &diff.right,
                };
                let sides = editor.diff_rows().map(|(rows, _)| {
                    rows.with_untracked(|rows| {
                        rows.boxes().map(|at| at.side).collect::<Vec<_>>()
                    })
                });
                is_b && sides == Some(vec![side])
            })
        });
        if side == Side::Right {
            lapce = restart(lapce);
        }
    }
}

pub fn a_box_is_open_in_one_of_two_splits() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    press(&mut lapce, "c");
    lapce.type_keys("why");
    press(&mut lapce, "Escape");
    lapce.run_command("Split Vertical");
    lapce.settle();
    let fields = |lapce: &mut Lapce| {
        let outline = lapce.snapshot();
        let field = "MultilineTextInput \"Comment\"";
        let comment = "Group \"Comment 1 on line 18\"";
        (count_nodes(&outline, field), count_nodes(&outline, comment))
    };
    lapce.wait_until_app("the number", |lapce| kept(lapce)[0].number.is_some());
    lapce.settle();
    assert_eq!(fields(&mut lapce), (0, 2));
    press(&mut lapce, "c");
    assert_eq!(fields(&mut lapce), (1, 2));
    lapce.type_keys("x");
    lapce.settle();
    assert_eq!(texts(&lapce)[0].len(), 4);
}

pub fn a_letter_in_one_of_many_boxes_in_a_long_file_is_quick() {
    let line = |n: usize, is_new: bool| match n % 250 {
        100 if is_new => format!("new {n}\n"),
        _ => format!("line {n}\n"),
    };
    let [old, new] =
        [false, true].map(|is| (0..50_000).map(|n| line(n, is)).collect::<String>());
    let fixture = Fixture::new()
        .file("a.txt", &old)
        .git("main", &[("a.txt", &new)]);
    let mut lapce = in_review(fixture);
    with_first_tab(&mut lapce, |tab| {
        let comments = tab.review.comments().unwrap();
        let text = comments.keep_text(&active_diff(tab).right.text().to_string());
        for n in 0..200 {
            let about = About {
                side: CommentSide::New,
                lines: n * 250 + 100..n * 250 + 101,
                path: "a.txt".to_string(),
                base_path: Some("a.txt".to_string()),
                text: text.clone(),
            };
            comments.add(Comment::new(format!("why {n}"), vec![about], true));
        }
    });
    lapce.wait_until_app("the boxes", |lapce| count_of_boxes(lapce) == 200);
    lapce.settle();
    put(&mut lapce, DiffView::SideBySide, Side::Right, 101);
    press(&mut lapce, "c");
    assert!(is_open(&lapce));
    read_first_tab(&lapce, |tab| {
        let (rows, _) = active(tab).diff_rows().unwrap();
        Scope::new().create_effect(move |_| {
            rows.track();
            RAN.with_borrow_mut(|ran| ran.push("rows"));
        });
        RAN.take();
    });
    for _ in 0..10 {
        lapce.type_keys("x");
    }
    lapce.settle();
    assert_eq!(lapce.with_app(|_| RAN.take()), [""; 0]);
    assert_eq!(texts(&lapce)[0].len(), "why 0".len() + 10);
    let drawn = count_nodes(&lapce.snapshot(), "Group \"Comment");
    assert!(drawn < 10, "{drawn} boxes are drawn");
}

pub fn the_note_and_the_menu_of_a_line_open_a_box_too() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    press(&mut lapce, "x");
    assert_eq!(note(&lapce), Some(ReadOnly::InReview));
    // The pointer is elsewhere, so that this is the note's.
    move_pointer(&lapce, 5.0, 5.0);
    lapce.settle();
    lapce.click_node(BUTTON);
    lapce.settle();
    assert!(is_open(&lapce));
    assert_eq!(note(&lapce), None);
    press(&mut lapce, "Escape");

    let (x, y) = point_of(&lapce, 22);
    lapce.click_at_with("secondary", x, y);
    lapce.settle();
    let first = lapce.with_headless(|lapce| {
        let window = lapce.app.windows()[0];
        let menu = lapce.app.context_menu(window).expect("a menu");
        match &menu.items()[0] {
            MenuItemKind::MenuItem(item) => item.text(),
            _ => String::new(),
        }
    });
    assert_eq!(first, "Comment");
}

/// It has the keys and its text whatever is in view.
pub fn a_box_out_of_sight_stays_open() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    show_as(&mut lapce, DiffView::FullFile);
    put_caret_on(&mut lapce, Side::Right, 20, 0);
    press(&mut lapce, "c");
    lapce.type_keys("why");
    lapce.settle();
    let top = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| active(tab).viewport().get_untracked().y0)
    };
    with_first_tab(&mut lapce, |tab| {
        active(tab).scroll_to().set(Some(Vec2::new(0.0, 2500.0)));
    });
    lapce.settle();
    assert!(top(&lapce) > 2000.0);
    assert!(is_open(&lapce));
    lapce.type_keys("x");
    lapce.settle();
    assert_eq!(texts(&lapce), ["whyx"]);
    press(&mut lapce, "Escape");
    assert_eq!(caret(&lapce).0, 21, "the caret is where it was");
}

/// The lines that are selected are those of a comment, or it is another one.
pub fn c_on_the_same_selection_opens_the_same_comment() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    let select = |lapce: &mut Lapce, rows: usize| {
        put(lapce, DiffView::SideBySide, Side::Right, 17);
        for _ in 0..rows {
            lapce.press_key("ArrowDown", &["shift"]);
        }
        lapce.press_key("End", &["shift"]);
        lapce.settle();
    };
    for (rows, text) in [(1, "two"), (2, "three"), (1, "")] {
        select(&mut lapce, rows);
        press(&mut lapce, "c");
        lapce.type_keys(text);
        press(&mut lapce, "Escape");
    }
    assert_eq!(texts(&lapce), ["two", "three"]);
    assert_eq!(lines(&lapce), [[(17, 18)], [(17, 19)]]);
    select(&mut lapce, 1);
    press(&mut lapce, "c");
    lapce.type_keys("x");
    press(&mut lapce, "Escape");
    assert_eq!(texts(&lapce)[0].len(), 4);
    assert_eq!(texts(&lapce)[1], "three");
}

/// The caret stays at the end that it was at.
fn a_selection_ends_with_its_comment(fixture: Fixture) {
    let mut lapce = in_review(fixture);
    let selected = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let editor = active(tab);
            let line_of = |offset| editor.editor.line_of_offset(offset) + 1;
            editor.cursor().with_untracked(|cursor| match &cursor.mode {
                CursorMode::Visual { start, end, .. } => {
                    (line_of(*start), line_of(*end))
                }
                CursorMode::Normal { offset, .. } => {
                    (line_of(*offset), line_of(*offset))
                }
                CursorMode::Insert(selection) => {
                    let of = selection.regions()[0];
                    (line_of(of.start), line_of(of.end))
                }
            })
        })
    };
    for (written, end) in [("why", "Escape"), ("", "Escape")] {
        put(&mut lapce, DiffView::SideBySide, Side::Right, 17);
        for key in ["v", "j", "j"] {
            press(&mut lapce, key);
        }
        assert_eq!(selected(&lapce), (17, 19));
        press(&mut lapce, "c");
        assert_eq!(selected(&lapce), (17, 19), "it shows what it is about");
        lapce.type_keys(written);
        press(&mut lapce, end);
        assert_eq!(selected(&lapce), (19, 19), "{written:?}");
        press(&mut lapce, "k");
        assert_eq!(selected(&lapce), (18, 18), "{written:?}");
    }
    assert_eq!(texts(&lapce), ["why"]);
}

/// The selected lines of the text in front, from 1, and the column that it ends at.
fn selection(lapce: &Lapce) -> ((usize, usize), (usize, usize)) {
    read_first_tab(lapce, |tab| {
        let editor = active(tab);
        editor
            .cursor()
            .with_untracked(|cursor| {
                let CursorMode::Insert(selection) = &cursor.mode else {
                    panic!("{:?}", cursor.mode);
                };
                let of = selection.regions()[0];
                [of.start, of.end].map(|at| {
                    let (line, col) = editor.editor.offset_to_line_col(at);
                    (line + 1, col)
                })
            })
            .into()
    })
}

/// The lines are those of the caret and not of the end of the selection, which is at the start of a
/// line that has nothing of it.
pub fn a_selection_by_shift_ends_with_the_caret_where_it_was() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 21);
    for _ in 0..2 {
        lapce.press_key("ArrowDown", &["shift"]);
    }
    lapce.settle();
    assert_eq!(selection(&lapce), ((21, 0), (23, 0)));
    press(&mut lapce, "c");
    press(&mut lapce, "Escape");
    let end = "a.txt 22".len();
    assert_eq!(selection(&lapce), ((22, end), (22, end)));
}

pub fn a_selection_that_is_made_beside_a_comment_stays() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 17);
    for key in ["v", "j"] {
        press(&mut lapce, key);
    }
    press(&mut lapce, "c");
    lapce.type_keys("why");
    let select = |tab: &WindowTabData| {
        let editor = active(tab);
        let [start, end] = [29, 30].map(|line| editor.editor.offset_of_line(line));
        let mut cursor = editor.cursor().get_untracked();
        cursor.mode = CursorMode::Insert(Selection::region(
            start,
            end,
            CursorAffinity::Backward,
        ));
        editor.cursor().set(cursor);
    };
    read_first_tab(&lapce, select);
    press(&mut lapce, "Escape");
    assert_eq!(texts(&lapce), ["why"]);
    assert_eq!(selection(&lapce), ((30, 0), (31, 0)));
}

/// The button of another line opens one that is not on the selection.
pub fn a_selection_ends_with_no_other_comment_than_its_own() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    let select = |lapce: &mut Lapce| {
        put(lapce, DiffView::SideBySide, Side::Right, 17);
        lapce.press_key("ArrowDown", &["shift"]);
        lapce.settle();
    };
    let press_at = |lapce: &mut Lapce, line| {
        let (x, y) = point_of(lapce, line);
        move_pointer(lapce, x, y);
        lapce.settle();
        lapce.click_node(BUTTON);
        lapce.settle();
    };
    let selected = ((17, 0), (18, 0));
    select(&mut lapce);
    press_at(&mut lapce, 22);
    lapce.type_keys("why");
    press(&mut lapce, "Escape");
    assert_eq!(texts(&lapce), ["why"]);
    assert_eq!(selection(&lapce), selected);

    press(&mut lapce, "c");
    lapce.type_keys("on it");
    assert_eq!(selection(&lapce), selected, "it stays till then");
    // As a press on a comment does, with this one open.
    read_first_tab(&lapce, |tab| active(tab).comment_on_line(23));
    lapce.settle();
    let end = "a.txt 17".len();
    assert_eq!(selection(&lapce), ((17, end), (17, end)));
}

pub fn a_selection_ends_as_its_comment_is_written_or_left() {
    a_selection_ends_with_its_comment(files(&["a.txt"], &[]));
}

pub fn a_selection_ends_as_its_comment_is_written_or_left_in_vims_style() {
    let fixture = files(&["a.txt"], &[]).settings(MODAL);
    a_selection_ends_with_its_comment(fixture);
}

/// Opens a file of Review's list.
pub fn open_from_list(lapce: &mut Lapce, name: &'static str) {
    lapce.wait_until_app("the list has it", move |lapce| {
        read_first_tab(lapce, move |tab| {
            let review = tab.review.review().and_then(Result::ok);
            review.is_some_and(|review| {
                let is_it = |file: &ReviewFile| file.diff.path().ends_with(name);
                review.files.iter().any(is_it)
            })
        })
    });
    with_first_tab(lapce, move |tab| {
        let review = tab.review.review().unwrap().unwrap();
        let is_it = |file: &&ReviewFile| file.diff.path().ends_with(name);
        tab.review.open(review.files.iter().find(is_it).unwrap());
    });
    wait_for_kind(lapce, name, true);
}

/// The empty line at its end is alike with the only one of the new text, which is not shown.
pub fn each_line_of_a_deleted_file_takes_a_comment() {
    let mut lapce = start(files(&["a.txt", "gone.txt"], &[]));
    std::fs::remove_file(lapce.fixture.workspace().join("gone.txt")).unwrap();
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    wait_for_the_work(&mut lapce);
    open_from_list(&mut lapce, "gone.txt");
    lapce.settle();
    let last = read_first_tab(&lapce, |tab| active(tab).editor.last_line() + 1);
    for (i, line) in [last, 18].into_iter().enumerate() {
        put_caret(&mut lapce, Side::Left, line, 0);
        press(&mut lapce, "c");
        assert!(is_open(&lapce), "line {line}");
        assert_eq!(count_of_boxes(&lapce), i + 1, "line {line}");
        lapce.type_keys("why");
        press(&mut lapce, "Escape");
        assert!(!is_open(&lapce), "line {line}");
        assert_eq!(lines(&lapce)[i], [(line, line)]);
        assert_eq!(kept(&lapce)[i].about[0].side, CommentSide::Old);
        press(&mut lapce, "k");
        assert_eq!(seat(&lapce).line, line - 1);
    }
}

/// The file is moved while the box is open in the tab of its old name.
pub fn a_box_that_is_shown_nowhere_is_closed() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    press(&mut lapce, "c");
    lapce.type_keys("why");
    press(&mut lapce, "Escape");
    press(&mut lapce, "c");
    assert!(is_open(&lapce));
    let folder = lapce.fixture.workspace().to_path_buf();
    git_in(&folder, &["mv", "a.txt", "c.txt"]);
    lapce.wait_until_app("the box is gone", |lapce| count_of_boxes(lapce) == 0);
    lapce.settle();
    assert!(!is_open(&lapce));
    assert_eq!(texts(&lapce), ["why"]);
    let line = seat(&lapce).line;
    press(&mut lapce, "j");
    assert_eq!(seat(&lapce).line, line + 1);
}

/// A box has the rows that its text is laid out in.
pub fn a_box_is_as_high_as_its_text() {
    const WORDS: [&str; 9] = [
        "i", "ti,", "function", "Will", "wrap", "a", "ffi", "WWW", "comment",
    ];
    let mut lapce = in_review(files(&["a.txt"], &[]));
    resized_window_layout(&mut lapce, 1000, 900);
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    press(&mut lapce, "c");
    lapce.type_keys("why");
    press(&mut lapce, "Escape");
    let id = kept(&lapce)[0].id.clone();
    let height = read_first_tab(&lapce, |tab| line_height(&active(tab)));
    let mut n = 7_u32;
    let mut several = 0;
    for _ in 0..100 {
        let mut next = |of: u32| {
            n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (n >> 16) % of
        };
        let words = 1 + next(14);
        let words = (0..words).map(|_| WORDS[next(WORDS.len() as u32) as usize]);
        let text = words.collect::<Vec<_>>().join(" ");
        let (of, now) = (id.clone(), text.clone());
        read_first_tab(&lapce, move |tab| {
            let comments = tab.review.comments().unwrap();
            comments.change(&of, |comment| comment.set_text(now));
        });
        lapce.settle();
        let outline = lapce.snapshot();
        let label = format!("Label value=\"{text}\"");
        let (_, _, _, laid_out) =
            in_a_box(&outline, &label).and_then(bounds).expect(&outline);
        let laid_out = (laid_out / height).round() as usize;
        let (_, rows) = rows_of_boxes(&lapce)[0];
        assert_eq!(rows, 1 + laid_out, "{text:?}");
        several += (laid_out > 1) as usize;
    }
    assert!((20..80).contains(&several), "{several} of 100 are wrapped");
}

/// Has the lines of `heads`, from 0, stick for those that come after them, up to `end`.
fn stick(lapce: &mut Lapce, heads: &'static [usize], end: usize) {
    with_first_tab(lapce, move |tab| {
        let doc = active(tab).doc();
        let mut all = doc.sticky_headers.borrow_mut();
        for line in 0..200 {
            let own = heads.iter().copied().filter(|head| *head <= line);
            let own = own.filter(|_| line < end);
            all.insert(line, Some(own.collect()));
        }
    });
}

/// Has the view begin at a row, from 0.
fn scroll_to_row(lapce: &mut Lapce, row: f64) {
    with_first_tab(lapce, move |tab| {
        let editor = active(tab);
        let y = row * line_height(&editor);
        editor.scroll_to().set(Some(Vec2::new(0.0, y)));
    });
    lapce.settle();
}

/// A file without changes that has a comment on each of these lines.
fn with_comments_on(lines: &[usize]) -> Lapce {
    let mut lapce = start(files(&["a.txt"], &["same.txt"]));
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    wait_for_the_work(&mut lapce);
    for line in lines {
        go_to(&mut lapce, "same.txt", Some(*line), true);
        lapce.settle();
        press(&mut lapce, "c");
        lapce.type_keys("why");
        press(&mut lapce, "Escape");
    }
    lapce
}

/// The lines that stick at the top, from 0, and the rows they are as high as.
fn stuck(lapce: &Lapce) -> (Vec<usize>, f64) {
    read_first_tab(lapce, |tab| {
        let editor = active(tab);
        let info = editor.sticky_header_info.get_untracked();
        let height = editor.sticky_header_height.get_untracked();
        (info.sticky_lines, height / line_height(&editor))
    })
}

/// The lines that stick at the top of a file are over its boxes.
pub fn a_box_goes_under_the_lines_that_stick_at_the_top() {
    let mut lapce = with_comments_on(&[60]);
    let height = read_first_tab(&lapce, |tab| line_height(&active(tab)));
    let origin =
        read_first_tab(&lapce, |tab| active(tab).window_origin().get_untracked());
    // The box begins half a row down, and has two.
    let line_of_box = |lapce: &mut Lapce| {
        let shown = Screenshot::take(lapce);
        [1.0, 2.1].map(|row| shown.at(origin.x + 0.3, origin.y + row * height))
    };
    scroll_to_row(&mut lapce, 59.5);
    assert_eq!(stuck(&lapce).1, 0.0);
    let [first, second] = line_of_box(&mut lapce);
    assert_eq!(first, second);
    stick(&mut lapce, &[10, 20], 200);
    scroll_to_row(&mut lapce, 50.0);
    scroll_to_row(&mut lapce, 59.5);
    assert_eq!(stuck(&lapce), (vec![10, 20], 2.0));
    let [under, beside] = line_of_box(&mut lapce);
    assert_eq!(beside, second);
    assert_ne!(under, first);

    // A press on one goes to its line, though a box's rows are under it.
    lapce.click_at(origin.x + 60.0, origin.y + 1.2 * height);
    lapce.settle();
    assert_eq!(caret(&lapce).0, 21);
}

/// The rows of a box are of the line that it is under.
pub fn the_lines_that_stick_are_those_of_the_line_over_a_box() {
    let mut lapce = with_comments_on(&[41, 60]);
    let rows = rows_of_boxes(&lapce);
    assert_eq!(rows, [(41, 2), (62, 2)]);
    stick(&mut lapce, &[40], 60);
    for (first, wanted) in [
        (39.0, (vec![], 0.0)),
        // The line itself is the first one, and then half of it.
        (40.0, (vec![], 0.0)),
        (40.5, (vec![40], 1.0)),
        // In its box.
        (41.0, (vec![40], 1.0)),
        (42.5, (vec![40], 1.0)),
        (43.0, (vec![40], 1.0)),
        // The last line, and in the box of that.
        (61.0, (vec![40], 1.0)),
        (62.5, (vec![40], 1.0)),
        // The next line pushes it out.
        (63.5, (vec![40], 0.5)),
        (64.0, (vec![], 0.0)),
    ] {
        scroll_to_row(&mut lapce, first);
        assert_eq!(stuck(&lapce), wanted, "from row {first}");
    }
}

/// The line that a box is opened under stays clear of them.
pub fn a_box_opens_below_the_lines_that_stick() {
    let mut lapce = with_comments_on(&[]);
    go_to(&mut lapce, "same.txt", Some(100), true);
    lapce.settle();
    stick(&mut lapce, &[10, 20], 200);
    scroll_to_row(&mut lapce, 98.5);
    assert_eq!(stuck(&lapce).1, 2.0);
    press(&mut lapce, "c");
    let (line, y) = caret(&lapce);
    let height = read_first_tab(&lapce, |tab| line_height(&active(tab)));
    assert_eq!(line, 100);
    assert!(y >= 2.0 * height, "{} rows down", y / height);
}

/// Lapce or its window ends while the box is open.
pub fn an_emptied_comment_is_gone_after_its_window_ends() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    for is_kept in [true, false] {
        go_to(&mut lapce, "a.txt", None, true);
        wait_for_kind(&mut lapce, "a.txt", true);
        put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
        press(&mut lapce, "c");
        lapce.type_keys("why");
        if is_kept {
            press(&mut lapce, "Escape");
            press(&mut lapce, "c");
        }
        for _ in 0..3 {
            press(&mut lapce, "Backspace");
        }
        assert!(is_open(&lapce));
        assert_eq!(texts(&lapce), [""]);
        lapce = restart(lapce);
        wait_for_the_work(&mut lapce);
        assert_eq!(texts(&lapce), [""; 0], "{is_kept}");
        resized_window_layout(&mut lapce, 1200, 900);
    }
}

/// Its tab turns into the difference, and the box goes on there.
pub fn an_agent_changes_a_file_without_changes_under_an_open_box() {
    let mut lapce = start(files(&["a.txt"], &["one.txt", "two.txt"]));
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    wait_for_the_work(&mut lapce);
    let views = [
        (DiffView::SideBySide, "one.txt"),
        (DiffView::Unified, "two.txt"),
    ];
    for (i, (view, name)) in views.into_iter().enumerate() {
        show_as(&mut lapce, view);
        go_to(&mut lapce, name, Some(100), true);
        wait_for_kind(&mut lapce, name, false);
        press(&mut lapce, "c");
        lapce.type_keys("why");
        lapce.settle();
        let now = format!("first\nsecond\n{}", text_of_a(&lapce));
        write_from_outside(&mut lapce, name, &now);
        wait_for_kind(&mut lapce, name, true);
        lapce.wait_until_app("the box", |lapce| count_of_boxes(lapce) == 1);
        lapce.settle();
        assert!(is_open(&lapce), "{view:?}");
        lapce.type_keys("cj!");
        lapce.settle();
        assert_eq!(texts(&lapce)[i], "whycj!", "{view:?}");
        press(&mut lapce, "Escape");
        assert!(!is_open(&lapce), "{view:?}");
        let line = seat(&lapce).line;
        assert_eq!(line, 102, "{view:?}");
        press(&mut lapce, "j");
        assert_eq!(seat(&lapce).line, line + 1, "{view:?}");
    }
}

thread_local! {
    static COMMENTS: RefCell<Option<WorkComments>> = const { RefCell::new(None) };
}

/// A comment that is emptied in its box is gone once `close` has run in its window.
fn an_emptied_one_is_gone_after(
    lapce: &mut Lapce,
    close: impl Fn(&AppData, &WindowData) + Send + 'static,
) {
    put(lapce, DiffView::SideBySide, Side::Right, 18);
    press(lapce, "c");
    lapce.type_keys("w");
    press(lapce, "Backspace");
    assert_eq!(texts(lapce), [""]);
    lapce.with_app(move |app| {
        let windows = app.windows.get_untracked();
        let window = windows.values().next().unwrap();
        let tabs = window.window_tabs.get_untracked();
        COMMENTS.set(tabs[0].1.review.comments());
        close(app, window);
    });
    lapce.wait_until_app("the comment is gone", |lapce| {
        lapce.with_app(|_| {
            let all = COMMENTS.with_borrow(|of| of.as_ref().unwrap().all());
            let all = all.get_untracked().unwrap();
            all.iter().all(|of| of.is_deleted)
        })
    });
}

pub fn an_emptied_comment_is_gone_with_its_window() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    let close = |app: &AppData, window: &WindowData| {
        app.run_app_command(AppCommand::NewWindow { folder: None });
        app.run_app_command(AppCommand::CloseWindow(window.window_id));
    };
    an_emptied_one_is_gone_after(&mut lapce, close);
}

pub fn an_emptied_comment_is_gone_with_its_window_tab() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    let new = || WindowCommand::NewWorkspaceTab {
        workspace: Default::default(),
        end: true,
    };
    let close = move |_: &AppData, window: &WindowData| {
        window.run_window_command(new());
        window
            .run_window_command(WindowCommand::CloseWorkspaceTab { index: Some(0) });
    };
    an_emptied_one_is_gone_after(&mut lapce, close);
}

pub fn an_emptied_comment_is_gone_with_another_folder_in_its_window() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    let close = |_: &AppData, window: &WindowData| {
        window.run_window_command(WindowCommand::SetWorkspace {
            workspace: Default::default(),
        });
    };
    an_emptied_one_is_gone_after(&mut lapce, close);
}

/// It is written while another tab shows the file, which is deleted before it is opened.
pub fn a_comment_on_a_file_that_is_deleted_since_is_on_its_old_text() {
    let mut lapce = in_review(files(&["a.txt", "b.txt"], &[]));
    let folder = lapce.fixture.workspace().to_path_buf();
    let text = std::fs::read_to_string(folder.join("b.txt")).unwrap();
    with_first_tab(&mut lapce, move |tab| {
        let comments = tab.review.comments().unwrap();
        let about = About {
            side: CommentSide::New,
            lines: 21..22,
            path: "b.txt".to_string(),
            base_path: Some("b.txt".to_string()),
            text: comments.keep_text(&text),
        };
        comments.add(Comment::new("why".to_string(), vec![about], true));
    });
    std::fs::remove_file(folder.join("b.txt")).unwrap();
    open_from_list(&mut lapce, "b.txt");
    lapce.wait_until_app("the box", |lapce| count_of_boxes(lapce) == 1);
    let side = read_first_tab(&lapce, |tab| {
        let (rows, _) = active(tab).diff_rows().unwrap();
        rows.with_untracked(|rows| rows.boxes().next().unwrap().side)
    });
    assert_eq!(side, Side::Left);
    assert_eq!(rows_of_boxes(&lapce)[0].0, 22);
}

/// The file turns into its difference then, with another field for the comment.
pub fn a_box_keeps_its_selection_as_an_agent_changes_its_file() {
    let mut lapce = start(files(&["a.txt"], &["one.txt", "two.txt"]));
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    wait_for_the_work(&mut lapce);
    for (i, name) in ["one.txt", "two.txt"].into_iter().enumerate() {
        go_to(&mut lapce, name, Some(100), true);
        wait_for_kind(&mut lapce, name, false);
        press(&mut lapce, "c");
        lapce.type_text("why is it");
        for _ in 0..3 {
            press(&mut lapce, "ArrowLeft");
        }
        // The caret alone, and then a selection.
        for _ in 0..2 * i {
            lapce.press_key("ArrowLeft", &["shift"]);
        }
        lapce.settle();
        let now = format!("first\n{}", text_of_a(&lapce));
        write_from_outside(&mut lapce, name, &now);
        wait_for_kind(&mut lapce, name, true);
        lapce.wait_until_app("the box", |lapce| count_of_boxes(lapce) == 1);
        lapce.settle();
        lapce.type_text("X");
        lapce.settle();
        let wanted = ["why isX it", "why X it"][i];
        assert_eq!(texts(&lapce)[i], wanted);
        press(&mut lapce, "Escape");
    }
}

/// The box shows them no more, so they do not come back as it closes.
pub fn letters_composed_as_an_agent_changes_the_file_go_with_their_field() {
    let mut lapce = start(files(&["a.txt"], &["one.txt"]));
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    wait_for_the_work(&mut lapce);
    go_to(&mut lapce, "one.txt", Some(100), true);
    wait_for_kind(&mut lapce, "one.txt", false);
    press(&mut lapce, "c");
    lapce.type_text("why");
    compose(&mut lapce, "ni");
    let now = format!("first\n{}", text_of_a(&lapce));
    write_from_outside(&mut lapce, "one.txt", &now);
    wait_for_kind(&mut lapce, "one.txt", true);
    lapce.wait_until_app("the box", |lapce| count_of_boxes(lapce) == 1);
    lapce.settle();
    press(&mut lapce, "ArrowLeft");
    with_first_tab(&mut lapce, |tab| tab.common.commented.close());
    assert_eq!(texts(&lapce), ["why"]);
    // The new field composes as the one before it.
    press(&mut lapce, "c");
    compose(&mut lapce, "ni");
    with_first_tab(&mut lapce, |tab| tab.common.commented.close());
    assert_eq!(texts(&lapce), ["whyni"]);
}

/// Over the text of a comment.
pub fn a_box_tells_its_lines_and_what_the_first_one_was() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 17);
    for _ in 0..2 {
        lapce.press_key("ArrowDown", &["shift"]);
    }
    lapce.press_key("End", &["shift"]);
    lapce.settle();
    press(&mut lapce, "c");
    lapce.type_keys("several");
    press(&mut lapce, "Escape");
    for line in [40, 60] {
        put(&mut lapce, DiffView::SideBySide, Side::Right, line);
        press(&mut lapce, "c");
        lapce.type_keys("one");
        press(&mut lapce, "Escape");
    }
    // Both sides of the changed line 20.
    show_as(&mut lapce, DiffView::Unified);
    put_caret_on(&mut lapce, Side::Left, 20, 0);
    lapce.press_key("ArrowDown", &["shift"]);
    lapce.press_key("End", &["shift"]);
    lapce.settle();
    press(&mut lapce, "c");
    lapce.type_keys("both");
    press(&mut lapce, "Escape");
    show_as(&mut lapce, DiffView::FullFile);
    let told = |lapce: &mut Lapce, words: &str| has_words(&lapce.snapshot(), words);
    scroll_to_row(&mut lapce, 10.0);
    assert!(told(&mut lapce, "Lines 17 to 19"));
    assert!(told(&mut lapce, "Line 20, removed 20"));
    assert!(!told(&mut lapce, "Line 40"), "one line needs no words");
    assert!(!told(&mut lapce, "line was"));

    let now = file(&lapce)
        .replace("a.txt 17\n", "a.txt seventeen\n")
        .replace("a.txt 40\n", "a.txt forty\n")
        .replace("a.txt 60\n", "");
    write_from_outside(&mut lapce, "a.txt", &now);
    lapce.wait_until_app("the lines have changed", |lapce| {
        read_first_tab(lapce, |tab| {
            let shown = active(tab).comments.get_untracked().unwrap().shown();
            shown.with_untracked(|shown| {
                shown.iter().filter(|of| of.old_line().is_some()).count() == 3
            })
        })
    });
    lapce.settle();
    scroll_to_row(&mut lapce, 10.0);
    assert!(told(&mut lapce, "The first line was: a.txt 17"));
    for (row, line) in [(35.0, "a.txt 40"), (55.0, "a.txt 60")] {
        scroll_to_row(&mut lapce, row);
        assert!(told(&mut lapce, &format!("The line was: {line}")), "{line}");
    }
}

/// The box of the open comment in the window: its top and its bottom.
fn open_box(lapce: &mut Lapce) -> (f64, f64) {
    let outline = lapce.snapshot();
    let field = "MultilineTextInput \"Comment\"";
    let (_, y, _, height) =
        find_node(&outline, field).and_then(bounds).expect(&outline);
    (y, y + height)
}

/// As it is opened under the last row in view, as it grows, and as one types after it was moved.
pub fn a_box_that_is_written_in_comes_into_view() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    show_as(&mut lapce, DiffView::FullFile);
    let (top, bottom, rows) = read_first_tab(&lapce, |tab| {
        let editor = active(tab);
        let top = editor.window_origin().get_untracked().y;
        let view = editor.viewport().get_untracked();
        (
            top,
            top + view.height(),
            view.height() / line_height(&editor),
        )
    });
    let assert_in_view = |lapce: &mut Lapce, when: &str| {
        let (from, to) = open_box(lapce);
        assert!(from >= top && to <= bottom, "{when}: {from} to {to}");
    };
    // One row is of the removed line 20.
    put_caret_on(&mut lapce, Side::Right, rows as usize - 1, 0);
    press(&mut lapce, "c");
    assert_in_view(&mut lapce, "opened");
    for _ in 0..5 {
        press(&mut lapce, "Enter");
        lapce.type_keys("why");
        lapce.settle();
        assert_in_view(&mut lapce, "grown");
    }
    let above: String = (0..60).map(|n| format!("above {n}\n")).collect();
    let now = format!("{above}{}", file(&lapce));
    write_from_outside(&mut lapce, "a.txt", &now);
    lapce.settle();
    scroll_to_row(&mut lapce, 0.0);
    let (from, _) = open_box(&mut lapce);
    assert!(from > bottom, "{from} is in view");
    lapce.type_keys("x");
    lapce.settle();
    assert_in_view(&mut lapce, "typed in");
    assert!(texts(&lapce)[0].ends_with("whyx"));
}

pub fn u_brings_the_one_back_that_was_deleted_last() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    for (line, text) in [(18, "one"), (22, "two"), (26, "three")] {
        put(&mut lapce, DiffView::SideBySide, Side::Right, line);
        press(&mut lapce, "c");
        lapce.type_keys(text);
        press(&mut lapce, "Escape");
    }
    // They are listed by their numbers, which they get as they are written to the disk.
    lapce.wait_until_app("their numbers", |lapce| {
        kept(lapce).iter().all(|of| of.number.is_some())
    });
    let ids = kept(&lapce).into_iter().map(|of| of.id).collect::<Vec<_>>();
    for i in [1, 2, 0] {
        let id = ids[i].clone();
        read_first_tab(&lapce, move |tab| {
            tab.common.commented.delete(&id);
        });
        lapce.settle();
    }
    for wanted in [&["one"][..], &["one", "three"], &["one", "two", "three"]] {
        press(&mut lapce, "u");
        assert_eq!(texts(&lapce), wanted);
    }
}

/// What has to be locked to write the comments, of which some are on disk.
fn lock_of_comments(lapce: &Lapce) -> std::fs::File {
    let folder = lapce.with_app(|app| {
        app.comments.flush();
        LapceDb::global().comments_folder()
    });
    let of_repository = std::fs::read_dir(&folder).unwrap().next();
    let lock = of_repository.unwrap().unwrap().path().join("lock");
    std::fs::File::options().write(true).open(lock).unwrap()
}

pub fn comments_deleted_before_they_were_written_come_back_in_order() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    let write = |lapce: &mut Lapce, line: usize, text: &str| {
        put(lapce, DiffView::SideBySide, Side::Right, line);
        press(lapce, "c");
        lapce.type_keys(text);
        press(lapce, "Escape");
    };
    write(&mut lapce, 18, "one");
    let lock = lock_of_comments(&lapce);
    lock.lock().unwrap();
    // The write of this one waits, and the next one after it.
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    press(&mut lapce, "c");
    lapce.type_keys("x");
    press(&mut lapce, "Escape");
    std::thread::sleep(std::time::Duration::from_secs(1));
    lapce.settle();
    write(&mut lapce, 22, "two");
    write(&mut lapce, 26, "three");
    let all = kept(&lapce);
    let change = |lapce: &mut Lapce, n: usize, change: fn(&mut Comment)| {
        let id = all[n].id.clone();
        read_first_tab(lapce, move |tab| {
            tab.review.comments().unwrap().change(&id, change);
        });
        lapce.settle();
    };
    change(&mut lapce, 1, Comment::delete);
    change(&mut lapce, 2, Comment::delete);
    lock.unlock().unwrap();
    let write_all = |lapce: &mut Lapce| {
        lapce.with_app(|app| app.comments.flush());
        lapce.settle();
    };
    write_all(&mut lapce);
    for n in [2, 1] {
        change(&mut lapce, n, Comment::bring_back);
        write_all(&mut lapce);
    }
    assert_eq!(texts(&lapce), ["onex", "two", "three"]);
}

thread_local! {
    static OVER_BOX: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Till the lines are looked for in the new text.
pub fn a_box_goes_along_with_each_letter_typed_above_it() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 30);
    press(&mut lapce, "c");
    lapce.type_keys("why");
    press(&mut lapce, "Escape");
    turn_off(&mut lapce);
    open_changes(&mut lapce, "a.txt");
    lapce.wait_until_app("the box", |lapce| {
        read_first_tab(lapce, |tab| tab.main_split.active_diff().is_some())
            && count_of_boxes(lapce) == 1
    });
    lapce.settle();
    put_caret(&mut lapce, Side::Right, 18, 0);
    read_first_tab(&lapce, |tab| {
        let editor = active_diff(tab).right;
        let shown = editor.comments.get_untracked().unwrap().shown();
        let (rows, _) = editor.diff_rows().unwrap();
        Scope::new().create_effect(move |_| {
            rows.track();
            let text = Effect::untrack(|| {
                let line = shown.with(|shown| shown[0].places[0].place.lines.start);
                let text = editor.editor.rope_text();
                text.line_content(line).to_string()
            });
            OVER_BOX.with_borrow_mut(|over| over.push(text));
        });
    });
    // Faster than the lines are found.
    for _ in 0..30 {
        read_first_tab(&lapce, |tab| {
            let doc = active_diff(tab).right.doc();
            let start = doc.buffer.with_untracked(|text| text.offset_of_line(17));
            let region = Selection::region(start, start, CursorAffinity::Backward);
            let edit = [(region, "new\n")];
            doc.do_raw_edit(&edit, EditType::InsertChars)
                .expect("an edit");
        });
    }
    lapce.settle();
    let over = lapce.with_app(|_| OVER_BOX.take());
    assert!(over.len() > 1, "{over:?}");
    for text in over {
        assert_eq!(text.trim(), "a.txt 30");
    }
}

/// What a file with comments shows is there in a split of it, and after a restart.
pub fn a_file_with_comments_keeps_its_place() {
    let mut lapce = with_comments_on(&[60, 95]);
    scroll_to_row(&mut lapce, 103.0);
    let first = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let all = tab.main_split.editors.in_tabs().into_iter();
            let shown = all.filter(|of| of.diff_rows().is_some());
            shown.map(|of| of.first_row()).collect::<Vec<_>>()
        })
    };
    let before = first(&lapce);
    assert_eq!(before.len(), 1);
    lapce.run_command("Split Vertical");
    lapce.settle();
    let both = [before[0], before[0]];
    assert_eq!(first(&lapce), both);
    let mut lapce = restart(lapce);
    let is_shown = move |lapce: &Lapce| first(lapce).len() == 2;
    lapce.wait_until_app("the boxes", is_shown);
    lapce.settle();
    assert_eq!(first(&lapce), both);
}

pub fn a_shortcut_of_two_keys_works_in_a_box() {
    let command = if cfg!(target_os = "macos") {
        "meta"
    } else {
        "ctrl"
    };
    let keys = format!(
        "[[keymaps]]\nkey = \"{command}+k q\"\ncommand = \"palette.command\"\n"
    );
    let mut lapce = in_review(files(&["a.txt"], &[]).keymaps(&keys));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    press(&mut lapce, "c");
    lapce.type_keys("why");
    lapce.press_command_key("k", &[]);
    press(&mut lapce, "q");
    assert_eq!(texts(&lapce), ["why"]);
    let focus = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| tab.common.focus.get_untracked())
    };
    assert_eq!(focus(&lapce), Focus::Palette);
}

/// At the top of the text the rows under a box move up as the press closes it, and those over the
/// pointer with them.
pub fn a_press_that_closes_a_box_selects_nothing() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    resized_window_layout(&mut lapce, 1200, 1300);
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    press(&mut lapce, "c");
    lapce.type_keys("why");
    lapce.settle();
    show_as(&mut lapce, DiffView::FullFile);
    put_caret_on(&mut lapce, Side::Right, 18, 0);
    press(&mut lapce, "c");
    assert!(is_open(&lapce));
    with_first_tab(&mut lapce, |tab| {
        active(tab).scroll_to().set(Some(Vec2::ZERO))
    });
    lapce.settle();
    let (x, y) = point_of(&lapce, 25);
    move_pointer(&lapce, x, y);
    lapce.settle();
    lapce.pointer_down("primary", x, y);
    lapce.settle();
    assert!(!is_open(&lapce));
    let now = point_of(&lapce, 25).1;
    assert!(now < y, "the rows go up");
    move_pointer(&lapce, x, y);
    lapce.settle();
    lapce.pointer_up("primary", x, y);
    lapce.settle();
    assert_eq!(seat(&lapce).line, 25);
    press(&mut lapce, "c");
    lapce.type_keys("one");
    press(&mut lapce, "Escape");
    assert_eq!(lines(&lapce)[1], [(25, 25)]);

    // One that moves selects.
    let (x, y) = point_of(&lapce, 27);
    lapce.pointer_down("primary", x, y);
    move_pointer(&lapce, x, y + 40.0);
    lapce.settle();
    lapce.pointer_up("primary", x, y + 40.0);
    lapce.settle();
    press(&mut lapce, "c");
    lapce.type_keys("three");
    press(&mut lapce, "Escape");
    assert_eq!(lines(&lapce)[2], [(27, 29)]);
}

/// The caret of the text is not drawn beside the one in the box.
pub fn one_caret_is_drawn_while_a_box_is_open() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    let (origin, y) = read_first_tab(&lapce, |tab| {
        let editor = active(tab);
        let origin = editor.window_origin().get_untracked();
        (origin, line_height(&editor) / 2.0)
    });
    // It is blue, as no letter is.
    let is_drawn = |lapce: &mut Lapce| {
        // It does not blink now.
        with_first_tab(lapce, |tab| {
            let caret = active(tab).editor.cursor_info.clone();
            caret.blink_timer.set(None);
            caret.hidden.set(false);
        });
        lapce.settle();
        let y = origin.y + seat(lapce).y + y;
        let shown = Screenshot::take(lapce);
        let mut start = (0..40).filter_map(|x| shown.at(origin.x + x as f64, y));
        start.any(|[red, _, blue]| blue > 200 && blue - red > 100)
    };
    assert!(is_drawn(&mut lapce));
    press(&mut lapce, "c");
    assert!(!is_drawn(&mut lapce));
    press(&mut lapce, "Escape");
    assert!(is_drawn(&mut lapce));
}

pub fn a_box_closes_what_the_pointer_told() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    let is_told = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| tab.common.hover.active.get_untracked())
    };
    with_first_tab(&mut lapce, |tab| {
        let editor = active(tab);
        let hover = &tab.common.hover;
        hover.buffer_id.set(Some(editor.doc().buffer_id));
        hover.editor_id.set(editor.id());
        tab.common.hover.active.set(true);
    });
    assert!(is_told(&lapce));
    press(&mut lapce, "c");
    assert!(!is_told(&lapce));
}

/// A difference draws none of the lines that stick in a file.
pub fn a_press_on_the_first_row_of_a_difference_stays_there() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    show_as(&mut lapce, DiffView::FullFile);
    show_as(&mut lapce, DiffView::SideBySide);
    stick(&mut lapce, &[1, 2], 200);
    scroll_to_row(&mut lapce, 3.0);
    let (at, line) = read_first_tab(&lapce, |tab| {
        let editor = active(tab);
        assert!(editor.sticky_header_height.get_untracked() > 0.0);
        let first = editor.screen_lines().get_untracked().lines[0].line;
        (editor.window_origin().get_untracked(), first + 1)
    });
    lapce.click_at(at.x + 60.0, at.y + 8.0);
    lapce.settle();
    assert_eq!(seat(&lapce).line, line);
}

/// a.txt is there, and its comments are not until the lock is let go.
fn restart_without_comments(lapce: Lapce) -> (Lapce, std::fs::File) {
    let fixture = lapce.fixture.clone();
    let lock = lock_of_comments(&lapce);
    drop(lapce);
    lock.lock().unwrap();
    let mut lapce = Lapce::start(fixture);
    wait_for_the_answer(&mut lapce);
    wait_for_kind(&mut lapce, "a.txt", true);
    (lapce, lock)
}

pub fn a_line_stays_under_the_pointer_after_a_start() {
    line_23_stays_after_a_start(&[(false, true), (true, true)]);
}

pub fn a_line_stays_under_the_pointer_before_the_comments_come() {
    line_23_stays_after_a_start(&[(true, false)]);
}

/// The comments that come late are of another file. Lines below line 23 are expanded, or it gets a
/// comment, after they came or before that.
fn line_23_stays_after_a_start(cases: &[(bool, bool)]) {
    let mut lapce = in_review(files(&["a.txt"], &["same.txt"]));
    go_to(&mut lapce, "same.txt", Some(100), true);
    lapce.settle();
    press(&mut lapce, "c");
    lapce.type_keys("why");
    press(&mut lapce, "Escape");
    go_to(&mut lapce, "a.txt", None, true);
    wait_for_kind(&mut lapce, "a.txt", true);
    show_as(&mut lapce, DiffView::SideBySide);
    for &(expands, comes_first) in cases {
        resized_window_layout(&mut lapce, 1200, 700);
        put(&mut lapce, DiffView::SideBySide, Side::Right, 150);
        press(&mut lapce, "ArrowDown");
        let lock;
        (lapce, lock) = restart_without_comments(lapce);
        let comes = |lapce: &mut Lapce| {
            lock.unlock().unwrap();
            wait_for_the_work(lapce);
            lapce.settle();
        };
        if comes_first {
            comes(&mut lapce);
        }
        let (x, y) = point_of(&lapce, 23);
        assert!(y > 100.0, "{expands} {comes_first}: {y}");
        if expands {
            let outline = lapce.snapshot();
            let bars = nodes(&outline)
                .filter(|node| node.contains("Label value=\"Expand Down\""));
            let bars = bars.filter_map(bounds);
            let bar = bars
                .filter(|bar| bar.1 > y)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let bar = bar.expect(&outline);
            lapce.click_at(bar.0 + bar.2 / 2.0, bar.1 + bar.3 / 2.0);
        } else {
            move_pointer(&lapce, x, y);
            lapce.settle();
            lapce.click_node(BUTTON);
        }
        lapce.settle();
        let now = point_of(&lapce, 23).1;
        assert!(
            (now - y).abs() < 1.5,
            "{expands} {comes_first}: {y} to {now}"
        );
        if !comes_first {
            comes(&mut lapce);
            let now = point_of(&lapce, 23).1;
            assert!((now - y).abs() < 1.5, "{expands}: {y} to {now}");
        }
        if is_open(&lapce) {
            press(&mut lapce, "Escape");
        }
    }
}

/// The disk has the comments when the view stands already.
pub fn a_difference_is_at_its_place_as_its_comments_come_late() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    resized_window_layout(&mut lapce, 1200, 780);
    for (side, line) in [(Side::Right, 18), (Side::Left, 20)] {
        put(&mut lapce, DiffView::SideBySide, side, line);
        press(&mut lapce, "c");
        lapce.type_text("one\ntwo\nthree\nfour\nfive");
        press(&mut lapce, "Escape");
    }
    for view in VIEWS {
        resized_window_layout(&mut lapce, 1200, 780);
        show_as(&mut lapce, view);
        put(&mut lapce, view, Side::Right, 150);
        press(&mut lapce, "ArrowDown");
        let before = seat(&lapce);
        let lock;
        (lapce, lock) = restart_without_comments(lapce);
        assert_eq!(count_of_boxes(&lapce), 0, "{view:?}");
        lock.unlock().unwrap();
        lapce.wait_until_app("the boxes", |lapce| count_of_boxes(lapce) == 2);
        lapce.settle();
        let now = seat(&lapce);
        assert_eq!((now.side, now.line), (before.side, before.line), "{view:?}");
        assert!(
            (now.y - before.y).abs() < 1.5,
            "{view:?}: {now:?}, {before:?}"
        );
    }
}

/// Two on the same line, one of each side.
pub fn boxes_of_both_sides_are_beside_each_other() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    for (side, text) in [(Side::Right, "right"), (Side::Left, "left")] {
        put(&mut lapce, DiffView::SideBySide, side, 20);
        press(&mut lapce, "c");
        lapce.type_keys(text);
        press(&mut lapce, "Escape");
    }
    let tops = |lapce: &mut Lapce| {
        let outline = lapce.snapshot();
        ["Comment 1 on line 20", "Comment 2 on removed line 20"].map(|name| {
            let node = format!("Group \"{name}\"");
            let (_, y, _, height) =
                find_node(&outline, &node).and_then(bounds).expect(&outline);
            (y, height)
        })
    };
    lapce.wait_until_app("the numbers", |lapce| {
        kept(lapce).iter().all(|of| of.number.is_some())
    });
    lapce.settle();
    let [right, left] = tops(&mut lapce);
    assert_eq!(right, left);
    let below = point_of(&lapce, 21).1;
    let row = read_first_tab(&lapce, |tab| line_height(&active(tab)));

    // The lines below go down as it gets higher than the other one: it has a row for "Done" too.
    press(&mut lapce, "c");
    press(&mut lapce, "Enter");
    let [now, open] = tops(&mut lapce);
    assert_eq!(now, right);
    assert_eq!(open, (left.0, left.1 + 2.0 * row));
    assert_eq!(point_of(&lapce, 21).1, below + 2.0 * row);
    press(&mut lapce, "Escape");

    // The other one moves nothing until it is the higher one.
    put(&mut lapce, DiffView::SideBySide, Side::Left, 20);
    press(&mut lapce, "c");
    lapce.type_text(&"\nmore".repeat(4));
    press(&mut lapce, "Escape");
    let high = point_of(&lapce, 21).1;
    assert_eq!(high, below + 5.0 * row);
    put(&mut lapce, DiffView::SideBySide, Side::Right, 20);
    press(&mut lapce, "c");
    lapce.settle();
    assert_eq!(point_of(&lapce, 21).1, high);
    lapce.type_text(&"\nmore".repeat(5));
    lapce.settle();
    assert!(point_of(&lapce, 21).1 > high);
    press(&mut lapce, "Escape");

    // The caret goes past both in one step.
    for side in Side::BOTH {
        put(&mut lapce, DiffView::SideBySide, side, 20);
        press(&mut lapce, "ArrowDown");
        assert_eq!(seat(&lapce).line, 21, "{side:?}");
        press(&mut lapce, "ArrowUp");
        assert_eq!(seat(&lapce).line, 20, "{side:?}");
    }
}

/// The line that the selection begins on, and what is selected.
fn selected(lapce: &Lapce) -> (String, String) {
    read_first_tab(lapce, |tab| {
        let editor = active(tab);
        let doc = editor.doc();
        let region = editor.cursor().with_untracked(|cursor| {
            let selection = cursor.edit_selection(&doc.buffer.get_untracked());
            let region = selection.first().unwrap();
            (region.min(), region.max())
        });
        doc.buffer.with_untracked(|buffer| {
            let line = buffer.line_of_offset(region.0);
            let text = buffer.text().slice(region.0..region.1).to_string();
            (buffer.line_content(line).trim_end().to_string(), text)
        })
    })
}

/// The first press closes the box above, at the top of the text, and the bar below comes up under
/// the pointer.
pub fn a_double_click_above_hidden_lines_selects_its_word_and_shows_none() {
    /// Those of the bar below line 20, from the left, by the middle of each.
    fn buttons(lapce: &mut Lapce) -> Vec<(f64, f64)> {
        let (_, above) = point_of(lapce, 20);
        let outline = lapce.snapshot();
        let all = nodes(&outline)
            .filter(|node| node.starts_with("Label value=\"Expand "))
            .filter_map(bounds)
            .map(|(x, y, width, height)| (x + width / 2.0, y + height / 2.0));
        let below: Vec<_> = all.filter(|(_, y)| *y > above).collect();
        let first = below.first().map(|(_, y)| *y);
        let is_first = |(_, y): &(f64, f64)| Some(*y) == first;
        below.into_iter().filter(is_first).collect()
    }
    fn to_the_top(lapce: &mut Lapce) {
        with_first_tab(lapce, |tab| active(tab).scroll_to().set(Some(Vec2::ZERO)));
        lapce.settle();
    }
    let mut lapce = in_review(files(&["a.txt"], &[]));
    resized_window_layout(&mut lapce, 1200, 1000);
    put(&mut lapce, DiffView::SideBySide, Side::Right, 17);
    press(&mut lapce, "c");
    lapce.type_text("one");
    press(&mut lapce, "Escape");
    for view in VIEWS.into_iter().filter(|view| *view != DiffView::FullFile) {
        show_as(&mut lapce, view);
        put(&mut lapce, view, Side::Right, 17);
        to_the_top(&mut lapce);
        let closed = buttons(&mut lapce);
        // The one between is over the line numbers of the new side.
        for n in [0, 2] {
            let (x, y) = closed[n];
            put(&mut lapce, view, Side::Right, 17);
            press(&mut lapce, "c");
            to_the_top(&mut lapce);
            // The line that the bar takes the place of.
            let mut lines = 18..=33;
            let line =
                lines.find(|line| (point_of(&lapce, *line).1 - y).abs() < 1.5);
            let line = line.expect("a line above the bar");
            lapce.click_at(x, y);
            lapce.settle();
            assert!(!is_open(&lapce), "{view:?}");
            lapce.click_at(x, y);
            lapce.settle();
            let now = buttons(&mut lapce);
            assert_eq!(now.get(n), Some(&(x, y)), "none came out: {view:?} {n}");
            let (of, word) = selected(&lapce);
            assert_eq!(of, format!("a.txt {line}"), "{view:?} {n}");
            assert!(!word.is_empty(), "{view:?} {n}");
            pass_time(&mut lapce, 1000);
        }
        // By itself a press of a button is one.
        let (x, y) = buttons(&mut lapce)[1];
        lapce.click_at(x, y);
        lapce.settle();
        assert_ne!(buttons(&mut lapce).get(1), Some(&(x, y)));
        pass_time(&mut lapce, 1000);
    }
}

/// The first press closes the box above, and the second is on the same word.
pub fn a_double_click_below_an_open_box_selects_its_word() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    resized_window_layout(&mut lapce, 1200, 1000);
    put(&mut lapce, DiffView::SideBySide, Side::Right, 17);
    press(&mut lapce, "c");
    lapce.type_text("one");
    press(&mut lapce, "Escape");
    for view in VIEWS {
        show_as(&mut lapce, view);
        for is_scrolled in [false, true] {
            put(&mut lapce, view, Side::Right, 17);
            press(&mut lapce, "c");
            let top = if is_scrolled { 90.0 } else { 0.0 };
            with_first_tab(&mut lapce, move |tab| {
                active(tab).scroll_to().set(Some(Vec2::new(0.0, top)))
            });
            lapce.settle();
            assert!(is_open(&lapce));
            let (x, y) = point_of(&lapce, 22);
            lapce.click_at(x, y);
            lapce.settle();
            assert!(!is_open(&lapce), "{view:?}");
            let (_, now) = point_of(&lapce, 22);
            if is_scrolled {
                assert!((now - y).abs() < 1.5, "{view:?}: {y} to {now}");
            }
            lapce.click_at(x, y);
            lapce.settle();
            assert_eq!(
                selected(&lapce),
                ("a.txt 22".to_string(), "22".to_string()),
                "{view:?} {is_scrolled}"
            );
            pass_time(&mut lapce, 1000);
            // The next click is where it is.
            let (x, y) = point_of(&lapce, 21);
            for _ in 0..2 {
                lapce.click_at(x - 45.0, y);
            }
            lapce.settle();
            assert_eq!(selected(&lapce), ("a.txt 21".to_string(), "a".to_string()));
            pass_time(&mut lapce, 1000);
        }
    }
}

/// The first press closes the box above, at the top of the text, and that of the comment on the
/// pressed line comes up under the pointer.
pub fn a_double_click_on_a_line_with_a_comment_does_not_open_that() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    resized_window_layout(&mut lapce, 1200, 1000);
    for line in [17, 20] {
        put(&mut lapce, DiffView::SideBySide, Side::Right, line);
        press(&mut lapce, "c");
        lapce.type_text("one");
        press(&mut lapce, "Escape");
    }
    for view in VIEWS {
        show_as(&mut lapce, view);
        put(&mut lapce, view, Side::Right, 17);
        press(&mut lapce, "c");
        with_first_tab(&mut lapce, |tab| {
            active(tab).scroll_to().set(Some(Vec2::ZERO))
        });
        lapce.settle();
        assert!(is_open(&lapce));
        let (x, y) = point_of(&lapce, 20);
        lapce.click_at(x, y);
        lapce.settle();
        assert!(!is_open(&lapce), "{view:?}");
        assert!(
            point_of(&lapce, 20).1 < y - 1.5,
            "the line went up: {view:?}"
        );
        lapce.click_at(x, y);
        lapce.settle();
        assert!(!is_open(&lapce), "{view:?}");
        let word = ("a.txt new 20".to_string(), "new".to_string());
        assert_eq!(selected(&lapce), word, "{view:?}");
        set_clipboard(&lapce, "before");
        lapce.press_command_key("c", &[]);
        lapce.settle();
        assert_eq!(clipboard(&lapce), "new", "{view:?}");
        pass_time(&mut lapce, 1000);
        // By itself a double click there opens it.
        for _ in 0..2 {
            lapce.click_at(x, y);
        }
        lapce.settle();
        assert!(is_open(&lapce), "{view:?}");
        press(&mut lapce, "Escape");
        pass_time(&mut lapce, 1000);
    }
}

/// Two comments of the new side, with one line more that both sides have between them. Beside each
/// box the old side has an empty place, and the lower one comes under the pointer as the first press
/// of a double click closes the upper box.
pub fn a_double_click_goes_on_in_the_empty_place_beside_a_box() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    resized_window_layout(&mut lapce, 1200, 1000);
    for line in [19, 18] {
        put(&mut lapce, DiffView::SideBySide, Side::Right, line);
        press(&mut lapce, "c");
        lapce.type_text("one");
        if line == 19 {
            press(&mut lapce, "Escape");
        }
    }
    // There is nothing above to scroll to.
    with_first_tab(&mut lapce, |tab| {
        active(tab).scroll_to().set(Some(Vec2::ZERO))
    });
    lapce.settle();
    assert!(is_open(&lapce));
    let (x, y) = read_first_tab(&lapce, |tab| {
        let left = active_diff(tab).left;
        let height = line_height(&left);
        let row = left.drawn_row(RVLine::new(18, 0)).unwrap() as f64;
        let origin = left.window_origin().get_untracked();
        let y = row * height - left.viewport().get_untracked().y0;
        (origin.x + 55.0, origin.y + y + height / 2.0)
    });
    lapce.click_at(x, y);
    lapce.settle();
    assert!(!is_open(&lapce));
    let place = read_first_tab(&lapce, move |tab| {
        let left = active_diff(tab).left;
        let (rows, side) = left.diff_rows().unwrap();
        let y = y - left.window_origin().get_untracked().y;
        let y = y + left.viewport().get_untracked().y0;
        let row = (y / line_height(&left)) as usize;
        rows.with_untracked(|rows| rows.at(side, row))
    });
    assert!(matches!(place, Place::Comment { .. }), "{place:?}");
    lapce.click_at(x, y);
    lapce.settle();
    assert!(!is_open(&lapce));
    let word = ("a.txt 19".to_string(), "19".to_string());
    assert_eq!(selected(&lapce), word);
    set_clipboard(&lapce, "before");
    lapce.press_command_key("c", &[]);
    lapce.settle();
    assert_eq!(clipboard(&lapce), "19");
}

/// The lines that come into sight above it go up out of the view.
pub fn the_row_of_the_caret_stays_as_a_box_opens_beside_hidden_lines() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    for view in [DiffView::SideBySide, DiffView::Unified] {
        show_as(&mut lapce, view);
        for line in [17, 147] {
            put(&mut lapce, view, Side::Right, line);
            let before = seat(&lapce);
            press(&mut lapce, "c");
            assert!(is_open(&lapce));
            let now = seat(&lapce);
            assert_eq!(now.line, line);
            assert!(
                (now.y - before.y).abs() < 1.5,
                "{view:?}: {before:?} {now:?}"
            );
            lapce.type_text("one");
            press(&mut lapce, "Escape");
            let id = kept(&lapce).pop().unwrap().id;
            read_first_tab(&lapce, move |tab| {
                tab.review.comments().unwrap().change(&id, Comment::delete);
            });
            lapce.settle();
        }
    }
}

/// The row that stayed as a box opened is no more than any other after that.
pub fn the_first_line_stays_as_a_comment_comes_after_a_box_was_opened() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    show_as(&mut lapce, DiffView::FullFile);
    put(&mut lapce, DiffView::FullFile, Side::Right, 40);
    press(&mut lapce, "c");
    lapce.type_text("one");
    press(&mut lapce, "Escape");
    scroll_to_row(&mut lapce, 110.0);
    let first = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| first_line(&active(tab)).unwrap())
    };
    let before = first(&lapce);
    read_first_tab(&lapce, move |tab| {
        let comments = tab.review.comments().unwrap();
        let mut about = comments.about().remove(0);
        about.lines = before..before + 1;
        comments.add(Comment::new(
            "from elsewhere".to_string(),
            vec![about],
            true,
        ));
    });
    lapce.settle();
    let is_there = |lapce: &Lapce| rows_of_boxes(lapce).len() == 2;
    lapce.wait_until_app("its box", is_there);
    assert_eq!(first(&lapce), before);
}

fn compose(lapce: &mut Lapce, text: &str) {
    let end = text.len();
    let preedit = winit::event::Ime::Preedit(text.to_string(), Some((end, end)));
    lapce.send_ime(preedit);
    lapce.settle();
}

/// The system can end the app too, and nothing runs then after the word that it does.
pub fn what_is_composed_in_a_box_is_kept_by_a_quit() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    press(&mut lapce, "c");
    lapce.type_text("why not");
    for _ in 0..3 {
        lapce.press_key("ArrowLeft", &["shift"]);
    }
    compose(&mut lapce, "n");
    compose(&mut lapce, "ni");
    assert_eq!(texts(&lapce), ["why "]);
    crate::quit::quit(&mut lapce);
    crate::quit::wait_ended(&mut lapce);
    let mut lapce = restart(lapce);
    wait_for_the_work(&mut lapce);
    lapce.wait_until_app("the comment", |lapce| texts(lapce) == ["why ni"]);
}

pub fn a_box_is_closed_with_what_was_typed_after_a_composition() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    press(&mut lapce, "c");
    lapce.type_text("a");
    let close = |lapce: &mut Lapce| {
        with_first_tab(lapce, |tab| tab.common.commented.close());
        texts(lapce)
    };
    // One that ended by a key, by its own end, and by nothing.
    compose(&mut lapce, "ni");
    lapce.press_key("ArrowLeft", &[]);
    lapce.type_text("x");
    assert_eq!(close(&mut lapce), ["anxi"]);
    press(&mut lapce, "c");
    compose(&mut lapce, "ni");
    compose(&mut lapce, "");
    assert_eq!(close(&mut lapce), ["anxi"]);
    press(&mut lapce, "c");
    compose(&mut lapce, "ni");
    lapce.send_ime(winit::event::Ime::Commit("you".to_string()));
    lapce.settle();
    assert_eq!(close(&mut lapce), ["anxiyou"]);
    // Two letters are selected, and one is all that is composed in their place.
    press(&mut lapce, "c");
    lapce.press_key("ArrowLeft", &["shift"]);
    lapce.press_key("ArrowLeft", &["shift"]);
    compose(&mut lapce, "n");
    assert_eq!(close(&mut lapce), ["anxiyn"]);
}

pub fn shift_alone_leaves_what_is_composed() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    press(&mut lapce, "c");
    lapce.type_text("why not");
    for _ in 0..3 {
        lapce.press_key("ArrowLeft", &["shift"]);
    }
    compose(&mut lapce, "n");
    lapce.press_key("Shift", &[]);
    lapce.settle();
    with_first_tab(&mut lapce, |tab| tab.common.commented.close());
    assert_eq!(texts(&lapce), ["why n"]);
}

pub fn a_box_has_room_for_what_is_composed() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    resized_window_layout(&mut lapce, 1000, 900);
    put(&mut lapce, DiffView::SideBySide, Side::Right, 22);
    press(&mut lapce, "c");
    lapce.type_text("other");
    press(&mut lapce, "Escape");
    let of_other = rows_of_boxes(&lapce)[0].1;
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    press(&mut lapce, "c");
    let rows = |lapce: &Lapce| {
        let rows = rows_of_boxes(lapce);
        assert_eq!(rows[1].1, of_other);
        rows[0].1
    };
    let one = rows(&lapce);
    while rows(&lapce) == one {
        lapce.type_text("w");
        lapce.settle();
    }
    // The first line is full, and another one comes after it.
    press(&mut lapce, "Backspace");
    press(&mut lapce, "Enter");
    lapce.type_text("last");
    press(&mut lapce, "ArrowUp");
    press(&mut lapce, "End");
    let two = rows(&lapce);
    assert_eq!(two, one + 1);

    compose(&mut lapce, "ni");
    assert_eq!(rows(&lapce), two + 1);
    let outline = lapce.snapshot();
    assert!(!outline.contains("ScrollBar"), "{outline}");
    compose(&mut lapce, "");
    assert_eq!(rows(&lapce), two);
    compose(&mut lapce, "ni");
    press(&mut lapce, "Escape");
    assert_eq!(rows(&lapce), two);
    compose(&mut lapce, "ni");
    lapce.send_ime(winit::event::Ime::Commit("ni".to_string()));
    lapce.settle();
    assert_eq!(rows(&lapce), two + 1);

    // It is as high as its text again in a box that was closed, and in one that is open anew.
    compose(
        &mut lapce,
        "wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww",
    );
    let composed = rows(&lapce);
    assert!(composed > two + 1);
    with_first_tab(&mut lapce, |tab| tab.common.commented.close());
    lapce.settle();
    assert_eq!(rows(&lapce), composed - 1, "without the row of Done");
    press(&mut lapce, "c");
    assert_eq!(rows(&lapce), composed);
    compose(
        &mut lapce,
        "wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww",
    );
    assert!(rows(&lapce) > composed);
}

pub fn what_a_key_took_out_of_a_composition_does_not_come_back() {
    let mut lapce = in_review(files(&["a.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    press(&mut lapce, "c");
    lapce.type_text("\u{e9} why not");
    for _ in 0..3 {
        lapce.press_key("ArrowLeft", &["shift"]);
    }
    compose(&mut lapce, "ni");
    press(&mut lapce, "Escape");
    assert_eq!(texts(&lapce), ["\u{e9} why "], "the box is still there");
    press(&mut lapce, "Escape");
    assert_eq!(texts(&lapce), ["\u{e9} why "]);

    press(&mut lapce, "c");
    compose(&mut lapce, "ni");
    lapce.press_command_key("z", &[]);
    lapce.settle();
    let after_undo = texts(&lapce);
    assert!(!after_undo[0].contains("ni"), "{after_undo:?}");
    with_first_tab(&mut lapce, |tab| tab.common.commented.close());
    assert_eq!(texts(&lapce), after_undo);

    // As a menu asks for it.
    press(&mut lapce, "c");
    compose(&mut lapce, "ni");
    with_first_tab(&mut lapce, |tab| {
        let field = tab.common.keyboard_focus.get_untracked().unwrap();
        field.edit(EditCommand::Undo);
    });
    lapce.settle();
    let after_undo = texts(&lapce);
    assert!(!after_undo[0].contains("ni"), "{after_undo:?}");
    with_first_tab(&mut lapce, |tab| tab.common.commented.close());
    assert_eq!(texts(&lapce), after_undo);

    press(&mut lapce, "c");
    compose(&mut lapce, "ni");
    press(&mut lapce, "Escape");
    crate::quit::quit(&mut lapce);
    crate::quit::wait_ended(&mut lapce);
    let mut lapce = restart(lapce);
    wait_for_the_work(&mut lapce);
    lapce.wait_until_app("the comment", move |lapce| texts(lapce) == after_undo);
}
