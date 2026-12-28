//! Writing a comment in its box, under the line it is about.

use std::cell::RefCell;

use floem::{
    kurbo::Vec2,
    menu::items::MenuItemKind,
    reactive::{Effect, Scope, SignalGet, SignalTrack, SignalUpdate, SignalWith},
    views::editor::visual_line::RVLine,
};
use lapce_app::{
    caret_note::{CaretNote, ReadOnly, Why},
    editor::{diff_rows::Side, location::EditorLocation, unified::DiffView},
    review::{
        comment::{About, Comment, CommentSide},
        commented::NoComment,
    },
};
use lapce_rpc::source_control::ReviewFile;

use crate::{
    comment_rows::boxes,
    diff::open_changes,
    driver::{Fixture, Lapce, bounds, count_nodes, find_node, nodes},
    review_files::{
        files, go_to, line_height, turn_off, wait_for_kind, wait_for_the_answer,
    },
    review_on::{active, has_words, note, start, turn_on},
    tests::{
        git_in, move_pointer, read_first_tab, resized_window_layout, restart,
        with_first_tab, write_from_outside,
    },
    unified::{active_diff, put_caret, put_caret_on, seat, show_as},
};

const VIEWS: [DiffView; 3] =
    [DiffView::SideBySide, DiffView::Unified, DiffView::FullFile];

const MODAL: &str = "[core]\nmodal = true\n";

fn in_review(fixture: Fixture) -> Lapce {
    let mut lapce = start(fixture);
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    go_to(&mut lapce, "a.txt", None, true);
    wait_for_kind(&mut lapce, "a.txt", true);
    wait_for_the_work(&mut lapce);
    lapce
}

fn wait_for_the_work(lapce: &mut Lapce) {
    lapce.wait_until_app("the work", |lapce| {
        read_first_tab(lapce, |tab| {
            let comments = tab.review.comments();
            comments.is_some_and(|all| all.all().with_untracked(Option::is_some))
        })
    });
}

fn put(lapce: &mut Lapce, view: DiffView, side: Side, line: usize) {
    match view {
        DiffView::SideBySide => put_caret(lapce, side, line, 0),
        _ => put_caret_on(lapce, side, line, 0),
    }
}

/// Those that are not deleted.
fn kept(lapce: &Lapce) -> Vec<Comment> {
    read_first_tab(lapce, |tab| {
        let all = tab.review.comments().unwrap().all().get_untracked();
        let all = all.unwrap().into_iter();
        all.filter(|of| !of.is_deleted).collect()
    })
}

fn texts(lapce: &Lapce) -> Vec<String> {
    kept(lapce).into_iter().map(|of| of.text).collect()
}

fn is_open(lapce: &Lapce) -> bool {
    read_first_tab(lapce, |tab| {
        Effect::untrack(|| tab.common.commented.open().is_some())
    })
}

fn file(lapce: &Lapce) -> String {
    read_first_tab(lapce, |tab| active_diff(tab).right.text().to_string())
}

fn press(lapce: &mut Lapce, key: &str) {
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
        lapce.type_keys("s u:/ dd");
        press(&mut lapce, "Tab");
        press(&mut lapce, "Enter");
        lapce.type_keys("x");
        lapce.settle();
        let now = texts(&lapce);
        assert_eq!(now.len(), i + 1, "{view:?}: {now:?}");
        assert!(now[i].starts_with("cJs u:/ dd"), "{view:?}: {now:?}");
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
fn point_of(lapce: &Lapce, line: usize) -> (f64, f64) {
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

pub fn a_deleted_comment_comes_back_until_another_file_is_shown() {
    let mut lapce = in_review(files(&["a.txt", "b.txt"], &[]));
    put(&mut lapce, DiffView::SideBySide, Side::Right, 18);
    press(&mut lapce, "c");
    lapce.type_keys("why");
    press(&mut lapce, "Escape");
    let delete = |lapce: &mut Lapce| {
        lapce.click_node("Button \"Delete Comment\"");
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
    assert_eq!(texts(&lapce), [""; 0]);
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
    // The bar of a text that scrolls is beside it, and before the buttons.
    let text = at(&mut lapce, "Label value=\"More words");
    let outline = lapce.snapshot();
    let scrolls = nodes(&outline).filter(|node| node.starts_with("ScrollView"));
    let of_text = scrolls.filter_map(bounds).find(|at| at.0 == text.0);
    let (x, _, width, _) = of_text.expect(&outline);
    let button = at(&mut lapce, "Button \"Edit Comment\"").0;
    assert!(text.0 + text.2 + BAR <= x + width, "{text:?}, {x} {width}");
    assert!(x + width <= button, "{x} {width} and {button}");

    lapce.click_node("Button \"Delete Comment\"");
    lapce.settle();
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
    let field = "MultilineTextInput \"Comment\"";
    lapce.run_command("Toggle Terminal Visual");
    lapce.settle();
    if is_open(&lapce) {
        lapce.click_node(field);
        lapce.settle();
        lapce.type_keys("x");
        lapce.settle();
        assert!(texts(&lapce)[0].contains('x'), "{:?}", texts(&lapce));
        press(&mut lapce, "Escape");
    }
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
    lapce.click_node("Button \"Edit Comment\"");
    lapce.settle();
    assert!(is_open(&lapce));
    lapce.type_keys("x");
    press(&mut lapce, "Escape");
    assert!(!is_open(&lapce));
    assert_eq!(texts(&lapce)[0].len(), 4);
    lapce.click_node("Button \"Delete Comment\"");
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
