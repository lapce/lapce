//! The find bar over an editor and the field of the Search panel.

use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
use lapce_app::{editor::EditorData, window_tab::WindowTabData};
use lapce_core::{cursor::CursorAffinity, selection::Selection};

use crate::{
    driver::{Fixture, Lapce, bounds, has_node, nodes},
    tests::{
        active_editor_text, open_a_diff_editor, open_confirmed, read_first_tab,
        resized_window_layout, with_first_tab,
    },
};

fn text_of(editor: &EditorData) -> String {
    editor.doc().buffer.with_untracked(|b| b.to_string())
}

fn text_in(
    lapce: &Lapce,
    editor: impl FnOnce(&WindowTabData) -> EditorData + Send + 'static,
) -> String {
    read_first_tab(lapce, |tab| text_of(&editor(tab)))
}

fn active_editor(tab: &WindowTabData) -> EditorData {
    tab.main_split.active_editor.get_untracked().unwrap()
}

/// Lapce with a.txt of `text` open, and the keys in it.
fn on_a_txt(text: &str) -> Lapce {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", text));
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    select(&mut lapce, 0, 0);
    lapce
}

fn select(lapce: &mut Lapce, start: usize, end: usize) {
    with_first_tab(lapce, move |tab| {
        let selection = Selection::region(start, end, CursorAffinity::Backward);
        active_editor(tab)
            .cursor()
            .update(|cursor| cursor.set_insert(selection));
    });
}

fn find(lapce: &mut Lapce, pattern: &str) {
    lapce.press_command_key("f", &[]);
    lapce.press_command_key("a", &[]);
    lapce.type_text(pattern);
    lapce.settle();
}

/// The caret after each Enter in the field Replace, with the text.
fn replaced_by_enter(
    lapce: &mut Lapce,
    with: &str,
    times: usize,
) -> Vec<(usize, String)> {
    lapce.click_node("Button \"Toggle Replace\"");
    lapce.settle();
    lapce.press_key("Tab", &[]);
    lapce.type_text(with);
    let mut all = Vec::new();
    for _ in 0..times {
        lapce.press_key("Enter", &[]);
        lapce.settle();
        let caret = read_first_tab(lapce, |tab| {
            let cursor = active_editor(tab).cursor();
            cursor.with_untracked(|cursor| cursor.offset())
        });
        all.push((caret, active_editor_text(lapce)));
    }
    let outline = lapce.snapshot();
    let focused = nodes(&outline).find(|node| node.contains(" focused"));
    let focused = focused.expect("a view has the focus");
    assert!(focused.starts_with("TextInput \"Replace\""), "{focused}");
    let replace = text_in(lapce, |tab| tab.main_split.replace_editor.clone());
    assert_eq!(replace, with);
    all
}

pub fn a_click_in_the_text_beside_the_find_bar_goes_there() {
    let mut lapce = on_a_txt("ab\ncd\n");
    resized_window_layout(&mut lapce, 1200, 800);
    find(&mut lapce, "cd");
    let outline = lapce.snapshot();
    let text = nodes(&outline).find(|n| n.starts_with("MultilineTextInput"));
    let (left, top, _, _) = text.and_then(bounds).unwrap();
    lapce.click_at(left + 200.0, top + 10.0);
    lapce.settle();
    lapce.type_text("x");
    assert_eq!(active_editor_text(&lapce), "abx\ncd\n");
}

pub fn enter_in_the_replace_field_replaces_and_goes_to_the_next() {
    let mut lapce = on_a_txt("cat, a cat, cat\n");
    find(&mut lapce, "cat");
    let expected = [
        (8, "cats, a cat, cat\n"),
        (14, "cats, a cats, cat\n"),
        (0, "cats, a cats, cats\n"),
        (9, "catss, a cats, cats\n"),
    ]
    .map(|(caret, text)| (caret, text.to_string()));
    assert_eq!(replaced_by_enter(&mut lapce, "cats", 4), expected);
}

pub fn the_match_that_is_found_is_the_one_that_is_replaced() {
    let mut lapce = on_a_txt("a cat, cat, cat\n");
    find(&mut lapce, "cat");
    // To the first, and on to the second.
    lapce.press_key("Enter", &[]);
    lapce.press_key("Enter", &[]);
    lapce.settle();
    let expected = vec![(12, "a cat, dog, cat\n".to_string())];
    assert_eq!(replaced_by_enter(&mut lapce, "dog", 1), expected);
}

pub fn matches_that_touch_are_replaced_one_by_one() {
    let mut lapce = on_a_txt("aaa\n");
    find(&mut lapce, "a");
    let expected = [(2, "xaaa\n"), (4, "xaxaa\n"), (1, "xaxaxa\n")]
        .map(|(caret, text)| (caret, text.to_string()));
    assert_eq!(replaced_by_enter(&mut lapce, "xa", 3), expected);
}

pub fn the_match_that_is_selected_or_has_the_caret_in_it_is_replaced() {
    let mut lapce = on_a_txt("cat, a cat and the cat\n");
    find(&mut lapce, "cat");
    for ((start, end), expected) in [
        ((7, 10), "cat, a dog and the cat\n"),
        ((20, 20), "cat, a dog and the dog\n"),
    ] {
        select(&mut lapce, start, end);
        with_first_tab(&mut lapce, |tab| active_editor(tab).replace_next("dog"));
        lapce.settle();
        assert_eq!(active_editor_text(&lapce), expected);
    }
}

pub fn nothing_is_replaced_in_the_old_side_of_a_diff() {
    let fixture = Fixture::new()
        .file("changed.txt", "one cat, a cat and the cat\n")
        .git("main", &[("changed.txt", "none\n")]);
    let mut lapce = Lapce::start(fixture);
    open_a_diff_editor(&mut lapce);
    let old = |tab: &WindowTabData| {
        let diffs = tab.main_split.diff_editors.get_untracked();
        diffs.values().next().unwrap().left.clone()
    };
    lapce.wait_until_app("the old text", move |lapce| {
        text_in(lapce, old).starts_with("one cat")
    });
    for with in ["", "a much longer text"] {
        with_first_tab(&mut lapce, move |tab| {
            tab.common.find.set_find("cat");
            old(tab).replace_next(with);
        });
        let caret = read_first_tab(&lapce, move |tab| {
            old(tab).cursor().with_untracked(|cursor| cursor.offset())
        });
        assert_eq!(caret, 0, "{with:?}");
    }
    assert!(text_in(&lapce, old).starts_with("one cat, a cat"));
}

/// The palette has it too, where the find bar can be closed.
pub fn replace_next_is_a_command() {
    let mut lapce = on_a_txt("cat, a cat\n");
    lapce.run_command("Replace Next");
    lapce.settle();
    assert_eq!(active_editor_text(&lapce), "cat, a cat\n", "with no find");
    find(&mut lapce, "cat");
    with_first_tab(&mut lapce, |tab| {
        let replace = tab.main_split.replace_editor.doc();
        replace.reload("dog".into(), true);
    });
    lapce.run_command("Replace Next");
    lapce.settle();
    assert_eq!(active_editor_text(&lapce), "dog, a cat\n");
    lapce.press_key("Escape", &[]);
    lapce.run_command("Replace Next");
    lapce.settle();
    assert_eq!(active_editor_text(&lapce), "dog, a cat\n", "closed");
}

pub fn the_next_occurrence_shows_its_text_in_the_find_bar() {
    let mut lapce = on_a_txt("one two\none two\ntwo\n");
    find(&mut lapce, "one");
    lapce.wait_for("both", |o| has_node(o, "Label value=\"1 of 2\""));
    lapce.press_key("Escape", &[]);
    select(&mut lapce, 4, 7);
    lapce.press_command_key("d", &[]);
    lapce.settle();
    let pattern = text_in(&lapce, |tab| tab.main_split.find_editor.clone());
    assert_eq!(pattern, "two");
    let caret = read_first_tab(&lapce, |tab| {
        active_editor(tab).cursor().with_untracked(|cursor| {
            let regions = cursor.edit_selection(&active_editor(tab).rope_text());
            regions.len()
        })
    });
    assert_eq!(caret, 2, "selections");
}

pub fn the_search_field_has_one_line() {
    let fixture = Fixture::new()
        .file("a.txt", "alpha\nbeta\n")
        .file("b.txt", "alpha\n");
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    lapce.focus_editor();
    select(&mut lapce, 0, 5);
    let field = |lapce: &Lapce| {
        let text = text_in(lapce, |tab| tab.global_search.editor.clone());
        let files = read_first_tab(lapce, |tab| {
            tab.global_search.search_result.with_untracked(|r| r.len())
        });
        (text, files)
    };
    let found = ("alpha".to_string(), 2);
    lapce.run_command("Toggle Search Focus");
    lapce.wait_until_app("the results", |lapce| field(lapce) == found);
    lapce.press_key("Enter", &[]);
    lapce.settle();
    assert_eq!(field(&lapce), found, "after Enter");

    lapce.focus_editor();
    select(&mut lapce, 0, 10);
    lapce.run_command("Toggle Search Focus");
    lapce.settle();
    assert_eq!(field(&lapce), found, "with two lines selected");
}

/// The row of hidden lines is at the top of this diff.
pub fn the_find_bar_is_over_the_hidden_lines_of_a_diff() {
    let lines = |last: &str| {
        let same: String = (0..60).map(|n| format!("line {n}\n")).collect();
        format!("{same}{last}\n")
    };
    let fixture = Fixture::new()
        .file("changed.txt", &lines("old"))
        .git("main", &[("changed.txt", &lines("new"))]);
    let mut lapce = Lapce::start(fixture);
    open_a_diff_editor(&mut lapce);
    lapce.wait_for("the hidden lines", |o| o.contains("Hidden Lines\""));
    lapce.focus_editor();
    for (side, name) in ["left", "right"].into_iter().enumerate() {
        with_first_tab(&mut lapce, |tab| {
            tab.main_split.common.find.visual.set(true);
            for (_, diff) in tab.main_split.diff_editors.get_untracked() {
                let top = floem::kurbo::Vec2::ZERO;
                diff.right.editor.scroll_to.set(Some(top));
            }
        });
        let outline = lapce.snapshot();
        let hidden = nodes(&outline)
            .find(|node| node.contains("Hidden Lines\""))
            .and_then(bounds)
            .expect("the row is in view");
        let mut toggles: Vec<_> = nodes(&outline)
            .filter(|node| node.starts_with("Button \"Toggle Replace\""))
            .filter_map(bounds)
            .filter(|(_, y, _, h)| (*y..y + h).contains(&(hidden.1 + hidden.3)))
            .collect();
        toggles.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(toggles.len(), 2, "each side has a bar; outline:\n{outline}");
        let (x, _, w, _) = toggles[side];
        lapce.click_at(x + w / 2.0, hidden.1 + hidden.3 - 1.0);
        lapce.settle();
        let is_on = read_first_tab(&lapce, |tab| {
            tab.common.find.replace_active.get_untracked()
        });
        assert_eq!(is_on, side == 0, "the {name} bar has the click");
    }
}

pub fn the_find_bar_stays_in_a_narrow_pane() {
    let mut lapce = on_a_txt("one two\n");
    lapce.run_command("Split Vertical");
    let outline = lapce.snapshot();
    let mut panes: Vec<_> = nodes(&outline)
        .filter(|node| node.starts_with("MultilineTextInput"))
        .filter_map(bounds)
        .collect();
    panes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let pane = panes[1];
    // The numbers of the lines are beside the text and have the bar over them too.
    let left = panes[0].0 + panes[0].2;
    assert!(pane.2 < 300.0, "{pane:?}");
    find(&mut lapce, "one");
    let outline = lapce.snapshot();
    for name in [
        "Button \"Toggle Replace\"",
        "TextInput \"Find\"",
        "Button \"Close\"",
    ] {
        let in_pane = nodes(&outline)
            .filter(|node| node.starts_with(name))
            .filter_map(bounds)
            .any(|(x, y, w, _)| {
                let below = y - pane.1;
                (-5.0..60.0).contains(&below)
                    && x >= left
                    && x + w <= pane.0 + pane.2 + 1.0
                    && w > 15.0
            });
        assert!(in_pane, "{name} is not in {pane:?}; outline:\n{outline}");
    }
    let field = nodes(&outline)
        .filter(|node| node.starts_with("TextInput \"Find\""))
        .filter_map(bounds)
        .find(|field| field.0 >= left)
        .unwrap();
    assert!(field.2 > 80.0, "the text has {field:?}");
}
