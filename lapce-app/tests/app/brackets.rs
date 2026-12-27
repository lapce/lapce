//! The brackets around the caret.

use floem::reactive::{SignalGet, SignalUpdate};
use lapce_app::test_support::{bracket_searches, painted_brackets};
use lapce_core::{cursor::CursorAffinity, editor::EditType, selection::Selection};

use crate::{
    driver::{Fixture, Lapce},
    tests::{open_confirmed, read_first_tab, set_tree, turn_wheel},
};

fn open(name: &str, text: &str) -> Lapce {
    open_in(Fixture::new(), name, text)
}

fn open_in(fixture: Fixture, name: &str, text: &str) -> Lapce {
    let mut lapce = Lapce::start(fixture.file(name, text));
    open_confirmed(&mut lapce, name);
    lapce.focus_editor();
    lapce.settle();
    lapce
}

fn put_caret_at(lapce: &mut Lapce, offset: usize) {
    read_first_tab(lapce, move |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor.cursor().update(|cursor| {
            cursor.set_offset(offset, CursorAffinity::Forward, false, false)
        });
    });
    lapce.settle();
}

pub fn a_blink_and_a_scroll_look_for_no_brackets() {
    let text = format!("(\n{})\n", "some words\n".repeat(2_000));
    let mut lapce = open("a.txt", &text);
    let searches = |lapce: &mut Lapce, act: &mut dyn FnMut(&mut Lapce)| {
        let before = bracket_searches();
        act(lapce);
        lapce.settle();
        bracket_searches() - before
    };
    let letter = searches(&mut lapce, &mut |lapce| lapce.type_text("x"));
    assert!((1..=2).contains(&letter), "{letter} searches for a letter");
    let step = searches(&mut lapce, &mut |lapce| {
        lapce.press_key("ArrowDown", &[]);
    });
    assert_eq!(step, 1, "searches for a step of the caret");
    let scroll = searches(&mut lapce, &mut |lapce| {
        for _ in 0..5 {
            turn_wheel(lapce, 600.0, 180.0, 0.0, -2.0);
            lapce.settle();
        }
    });
    assert_eq!(scroll, 0, "searches for a scroll");
    let blink = searches(&mut lapce, &mut |lapce| {
        read_first_tab(lapce, |tab| {
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            for hidden in [true, false] {
                editor.editor.cursor_info.hidden.set(hidden);
            }
            let view = editor.editor.editor_view_id.get_untracked().unwrap();
            view.request_paint();
        });
    });
    assert_eq!(blink, 0, "searches for a blink");
}

pub fn the_brackets_around_the_caret_go_along_with_it() {
    let mut lapce = open("a.rs", "fn main() { a(1); b[2]; }\n");
    put_caret_at(&mut lapce, 14);
    assert_eq!(painted_brackets(), Some((13, 15)));
    put_caret_at(&mut lapce, 21);
    assert_eq!(painted_brackets(), Some((19, 21)));
    lapce.type_text("3");
    lapce.settle();
    assert_eq!(painted_brackets(), Some((19, 22)));
    put_caret_at(&mut lapce, 3);
    assert_eq!(painted_brackets(), None);
    lapce.press_command_key("z", &[]);
    lapce.settle();
    assert_eq!(painted_brackets(), Some((19, 21)));
}

/// A parse that comes in knows that a bracket is in a string.
pub fn the_brackets_around_the_caret_are_those_of_a_new_parse() {
    let mut lapce = open("a.json", "[ \"(x)\", 1 ]\n");
    put_caret_at(&mut lapce, 4);
    assert_eq!(painted_brackets(), Some((3, 5)));
    read_first_tab(&lapce, |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        set_tree(&editor.doc());
    });
    lapce.settle();
    assert_eq!(painted_brackets(), Some((0, 11)));
}

/// With no parse the search is through the text, and goes no further than 100,000 bytes.
pub fn brackets_far_away_are_not_looked_for_in_plain_text() {
    let words = "some words\n".repeat(9_100);
    let mut lapce = open("a.txt", &format!("({words})\n"));
    assert!(words.len() > 100_000);
    put_caret_at(&mut lapce, 99_990);
    assert_eq!(painted_brackets(), Some((0, words.len() + 1)));
    put_caret_at(&mut lapce, words.len());
    assert_eq!(painted_brackets(), None);
}

/// The caret stays where it is, and nothing comes in but the edit.
pub fn an_edit_behind_the_caret_moves_the_closing_bracket() {
    let mut lapce = open("a.txt", "(xy)\n");
    put_caret_at(&mut lapce, 1);
    assert_eq!(painted_brackets(), Some((0, 3)));
    read_first_tab(&lapce, |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        let at = Selection::caret(2, CursorAffinity::Backward);
        editor
            .doc()
            .do_raw_edit(&[(at, "more ")], EditType::InsertChars);
        assert_eq!(editor.cursor().get_untracked().offset(), 1);
    });
    lapce.settle();
    assert_eq!(painted_brackets(), Some((0, 8)));
}

pub fn another_file_at_the_same_caret_has_its_own_brackets() {
    let fixture = Fixture::new().file("b.txt", "(more)\n");
    let mut lapce = open_in(fixture, "a.txt", "(xy)\n");
    put_caret_at(&mut lapce, 1);
    assert_eq!(painted_brackets(), Some((0, 3)));
    let path = lapce.fixture.workspace().join("b.txt");
    let load = path.clone();
    read_first_tab(&lapce, move |tab| {
        tab.main_split.get_doc(load, None);
    });
    lapce.wait_until_app("b.txt has its text", |lapce| {
        lapce
            .document_text("b.txt")
            .is_some_and(|text| !text.is_empty())
    });
    read_first_tab(&lapce, move |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor.update_doc(tab.main_split.get_doc(path, None).0);
        assert_eq!(editor.cursor().get_untracked().offset(), 1);
    });
    lapce.settle();
    assert_eq!(painted_brackets(), Some((0, 5)));
}

pub fn scope_lines_are_shown_without_the_brackets() {
    let settings = "[editor]\nhighlight-matching-brackets = false\n\
                    highlight-scope-lines = true\n";
    let fixture = Fixture::new().settings(settings);
    let mut lapce = open_in(fixture, "a.txt", "(xy)\n");
    put_caret_at(&mut lapce, 1);
    assert_eq!(painted_brackets(), Some((0, 3)));
}
