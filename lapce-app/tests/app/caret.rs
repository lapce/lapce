//! When an editor scrolls to its caret: when the caret has moved in that editor, and not when an
//! edit made elsewhere has moved it along with the text.

use floem::{
    kurbo::{Rect, Vec2},
    reactive::{Effect, SignalGet, SignalUpdate, SignalWith},
};
use lapce_app::{
    command::CommandKind, editor::EditorData, keypress::KeyPressFocus,
    window_tab::WindowTabData,
};
use lapce_core::{
    buffer::rope_text::RopeText, command::FocusCommand, cursor::CursorAffinity,
    selection::Selection,
};

use crate::{
    diff::{b_is_open, open_changes, run},
    driver::{Fixture, Lapce},
    language_server::Script,
    tests::{
        active_editor_text, open_confirmed, pass_autosaves, read_first_tab, save,
        write_from_outside,
    },
};

/// Where a view is put, away from both ends of the text.
const AWAY: f64 = 1500.0;

fn lines(count: usize) -> String {
    (0..count).map(|n| format!("line {n}\n")).collect()
}

/// The active editor, and the others on the same file.
fn editors(tab: &WindowTabData) -> Vec<EditorData> {
    let active = tab.main_split.active_editor.get_untracked().unwrap();
    let same_text = |editor: &EditorData| {
        editor.id() != active.id()
            && editor.doc().buffer_id == active.doc().buffer_id
    };
    let others: Vec<_> = tab.main_split.editors.with_editors_untracked(|all| {
        all.values().filter(|e| same_text(e)).cloned().collect()
    });
    [vec![active], others].concat()
}

fn line_height(editor: &EditorData) -> f64 {
    editor.common.config.get_untracked().editor.line_height() as f64
}

/// Puts each editor's caret at one of `carets`, and its view away from both ends.
fn put(lapce: &mut Lapce, carets: &[usize]) {
    let carets = carets.to_vec();
    read_first_tab(lapce, move |tab| {
        for (editor, at) in editors(tab).iter().zip(&carets) {
            editor.cursor().update(|cursor| {
                cursor.set_offset(*at, CursorAffinity::Backward, false, false)
            });
        }
    });
    lapce.settle();
    read_first_tab(lapce, |tab| {
        for editor in editors(tab) {
            editor.scroll_to().set(Some(Vec2::new(0.0, AWAY)));
        }
    });
    lapce.settle();
    let tops: Vec<_> = views(lapce).iter().map(|view| view.y0).collect();
    assert_eq!(tops, vec![AWAY; tops.len()], "away");
}

fn views(lapce: &Lapce) -> Vec<Rect> {
    read_first_tab(lapce, |tab| {
        let editors = editors(tab);
        editors
            .iter()
            .map(|e| e.viewport().get_untracked())
            .collect()
    })
}

fn assert_away(lapce: &Lapce, editor: usize, when: &str) {
    assert_eq!(views(lapce)[editor].y0, AWAY, "editor {editor}: {when}");
}

/// The active editor has its caret in view, which is in the first or the last line.
fn assert_at_caret(lapce: &Lapce, when: &str) {
    let (view, row, height) = read_first_tab(lapce, |tab| {
        let editor = &editors(tab)[0];
        let caret = editor.cursor().with_untracked(|c| c.offset());
        let line = editor
            .doc()
            .buffer
            .with_untracked(|b| b.line_of_offset(caret));
        (editor.viewport().get_untracked(), line, line_height(editor))
    });
    let top = row as f64 * height;
    assert!(
        view.y0 <= top && top + height <= view.y1,
        "{when}: the caret's line at {top} is not in {view:?}"
    );
}

fn two_panes(text: &str) -> Lapce {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", text));
    open_confirmed(&mut lapce, "a.txt");
    lapce.run_command("Split Vertical");
    lapce.settle();
    assert_eq!(views(&lapce).len(), 2);
    lapce
}

pub fn an_edit_in_one_pane_leaves_the_other_where_it_is() {
    let text = lines(200);
    let mut lapce = two_panes(&text);
    for here in [0, text.len()] {
        for there in [0, text.len()] {
            let when = format!("carets at {here} and {there}");
            put(&mut lapce, &[here, there]);
            lapce.focus_editor();
            put(&mut lapce, &[here, there]);
            for _ in 0..2 {
                lapce.type_text("x");
                lapce.settle();
                assert_away(&lapce, 1, &when);
                assert_at_caret(&lapce, &when);
            }
            lapce.press_command_key("z", &[]);
            lapce.settle();
            assert_away(&lapce, 1, &format!("undone, {when}"));
            assert_eq!(active_editor_text(&lapce), text);
        }
    }
}

pub fn an_edit_in_a_pane_goes_to_its_caret_after_one_in_the_other() {
    let mut lapce = two_panes(&lines(200));
    lapce.focus_editor();
    put(&mut lapce, &[0, 0]);
    // Both at once, as when a handler of the one edits the other.
    read_first_tab(&lapce, |tab| {
        let editors = editors(tab);
        Effect::batch(|| {
            for editor in [&editors[1], &editors[0]] {
                editor.receive_char("x");
            }
        });
    });
    lapce.settle();
    assert_at_caret(&lapce, "both edited");
}

pub fn another_programs_text_leaves_the_views_where_they_are() {
    let text = lines(200);
    let mut lapce = two_panes(&text);
    put(&mut lapce, &[0, text.len()]);
    for changed in [
        format!("first\n{text}"),
        format!("first\n{text}last\n"),
        // Nothing of it is kept.
        "other\n".repeat(200),
    ] {
        write_from_outside(&mut lapce, "a.txt", &changed);
        lapce.settle();
        // The line that came in first is above them.
        let height = read_first_tab(&lapce, |tab| line_height(&editors(tab)[0]));
        let tops = views(&lapce).iter().map(|view| view.y0).collect::<Vec<_>>();
        assert_eq!(tops, [AWAY + height; 2], "{}", &changed[..10]);
    }
    // Of a text that is shorter the views show the end.
    write_from_outside(&mut lapce, "a.txt", &lines(60));
    lapce.settle();
    let height = read_first_tab(&lapce, |tab| line_height(&editors(tab)[0]));
    for view in views(&lapce) {
        // The empty line after the last break.
        let last = 60.0 * height;
        assert!(view.y0 > 0.0, "{view:?} at the start");
        assert!(view.y0 <= last && last <= view.y1, "{last} not in {view:?}");
    }
}

/// a.txt, long, with a formatter that is up, which puts an "f" before the text.
fn with_a_formatter(settings: &str) -> Lapce {
    let settings = format!("[editor]\nformat-on-save = true\n{settings}");
    let fixture = Fixture::new().file("a.txt", &lines(200));
    let fixture = fixture.settings(&settings).language_server(Script::new());
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    let started = std::time::Instant::now();
    while !active_editor_text(&lapce).starts_with('f') {
        assert!(started.elapsed().as_secs() < 30, "no formatter");
        lapce.type_text("x");
        save(&mut lapce);
    }
    lapce
}

pub fn a_save_that_formats_leaves_the_view_where_it_is() {
    let mut lapce = with_a_formatter("");
    for caret in [0, 5] {
        lapce.type_text("x");
        put(&mut lapce, &[caret]);
        let before = active_editor_text(&lapce);
        save(&mut lapce);
        assert_eq!(active_editor_text(&lapce), format!("f{before}"));
        assert_away(&lapce, 0, "saved and formatted");
    }
    let before = active_editor_text(&lapce);
    lapce.run_command("Format Document");
    lapce.settle();
    assert_eq!(active_editor_text(&lapce), format!("f{before}"));
    assert_at_caret(&lapce, "formatted by command");
}

pub fn an_autosave_that_formats_leaves_the_view_where_it_is() {
    let mut lapce = with_a_formatter("autosave-interval = 100\n");
    lapce.type_text("x");
    put(&mut lapce, &[0]);
    let before = active_editor_text(&lapce);
    pass_autosaves(&mut lapce);
    let after = format!("f{before}");
    lapce.wait_until_app("formatted", |l| active_editor_text(l) == after);
    lapce.settle();
    assert_away(&lapce, 0, "autosaved and formatted");
}

/// b.txt in an editor, and its changes in a diff beside it, whose right side has a caret of its
/// own. Each letter typed in the editor leaves the diff's view, wherever that caret is.
pub fn an_edit_beside_a_diff_leaves_the_diff_where_it_is() {
    let mut lapce = b_is_open();
    lapce.run_command("Split Vertical");
    lapce.settle();
    open_changes(&mut lapce, "b.txt");
    lapce.wait_until_app("the changes come", |lapce| {
        read_first_tab(lapce, |tab| diff_side(tab).diff_rows().is_some())
    });
    for at_end in [false, true] {
        read_first_tab(&lapce, move |tab| {
            let side = diff_side(tab);
            let end = side.doc().buffer.with_untracked(|b| b.len());
            let at = if at_end { end } else { 0 };
            side.cursor().update(|cursor| {
                cursor.set_offset(at, CursorAffinity::Backward, false, false)
            });
        });
        lapce.settle();
        read_first_tab(&lapce, |tab| {
            diff_side(tab).scroll_to().set(Some(Vec2::new(0.0, 400.0)));
        });
        lapce.settle();
        let top = |lapce: &Lapce| {
            read_first_tab(lapce, |tab| diff_side(tab).viewport().get_untracked().y0)
        };
        let before = top(&lapce);
        for letter in ["x", "y"] {
            read_first_tab(&lapce, move |tab| {
                let caret = Selection::caret(0, CursorAffinity::Backward);
                editor_beside(tab).do_edit(&caret, &[(caret.clone(), letter)]);
            });
            lapce.settle();
            assert_eq!(top(&lapce), before, "{letter}, at the end: {at_end}");
        }
    }
}

/// A diff that is split is two panes: an edit in the one takes both of its sides to its caret, and
/// leaves the other.
pub fn an_edit_in_a_split_diff_leaves_the_other_copy_where_it_is() {
    let mut lapce = b_is_open();
    open_changes(&mut lapce, "b.txt");
    lapce.wait_until_app("the changes come", |lapce| {
        read_first_tab(lapce, |tab| diff_side(tab).diff_rows().is_some())
    });
    run(&mut lapce, CommandKind::Focus(FocusCommand::SplitVertical));
    let tops = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let top = |e: &EditorData| e.viewport().get_untracked().y0;
            let diffs = tab.main_split.diff_editors.get_untracked();
            let diffs = diffs.values();
            diffs
                .map(|d| [top(&d.left), top(&d.right)])
                .collect::<Vec<_>>()
        })
    };
    for own in [0, 1] {
        read_first_tab(&lapce, |tab| {
            for diff in tab.main_split.diff_editors.get_untracked().values() {
                diff.right.cursor().update(|cursor| {
                    cursor.set_offset(0, CursorAffinity::Backward, false, false)
                });
            }
        });
        lapce.settle();
        read_first_tab(&lapce, |tab| {
            for diff in tab.main_split.diff_editors.get_untracked().values() {
                diff.right.scroll_to().set(Some(Vec2::new(0.0, 400.0)));
            }
        });
        lapce.settle();
        assert_eq!(tops(&lapce), [[400.0; 2]; 2], "away");
        read_first_tab(&lapce, move |tab| {
            let diffs = tab.main_split.diff_editors.get_untracked();
            let editor = &diffs.values().nth(own).unwrap().right;
            let caret = Selection::caret(0, CursorAffinity::Backward);
            editor.do_edit(&caret, &[(caret.clone(), "x")]);
        });
        lapce.settle();
        let mut expected = [[400.0; 2]; 2];
        expected[own] = [0.0; 2];
        assert_eq!(tops(&lapce), expected, "an edit in diff {own}");
    }
}

fn diff_side(tab: &WindowTabData) -> EditorData {
    let diffs = tab.main_split.diff_editors.get_untracked();
    diffs.values().next().expect("a diff").right.clone()
}

fn editor_beside(tab: &WindowTabData) -> EditorData {
    let side = diff_side(tab);
    tab.main_split.editors.with_editors_untracked(|all| {
        let is_beside = |editor: &&EditorData| {
            editor.id() != side.id()
                && editor.doc().buffer_id == side.doc().buffer_id
        };
        all.values().find(is_beside).expect("an editor").clone()
    })
}
