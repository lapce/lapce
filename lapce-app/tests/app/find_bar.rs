//! The find bar over an editor and the field of the Search panel.

use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
use lapce_app::{
    editor::EditorData,
    panel::kind::PanelKind,
    window_tab::{Focus, WindowTabData},
};
use lapce_core::{cursor::CursorAffinity, selection::Selection};

use crate::{
    driver::{Fixture, Lapce, bounds, has_node, nodes},
    tests::{
        Screenshot, active_editor_text, open_a_diff_editor, open_confirmed,
        read_first_tab, resized_window_layout, turn_wheel, with_first_tab,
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
    crate::tests::resized_window_layout(&mut lapce, 1200, 800);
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

fn focused(lapce: &mut Lapce) -> String {
    lapce.settle();
    let outline = lapce.snapshot();
    let node = nodes(&outline).find(|node| node.contains(" focused"));
    let node = node.expect("a view has the focus");
    node.split('"').take(2).collect::<Vec<_>>().join("\"")
}

/// Where the focus goes by `times` presses of Tab.
pub fn tabbed(lapce: &mut Lapce, modifiers: &[&str], times: usize) -> Vec<String> {
    (0..times)
        .map(|_| {
            lapce.press_key("Tab", modifiers);
            focused(lapce)
        })
        .collect()
}

const FIND: &str = "TextInput \"Find";
const REPLACE: &str = "TextInput \"Replace";
const SWITCHES: [&str; 3] = [
    "Button \"Case Sensitive",
    "Button \"Whole Word",
    "Button \"Use Regex",
];
const ARROWS: [&str; 2] = ["Button \"Previous Match", "Button \"Next Match"];

#[track_caller]
fn goes_there_and_back(lapce: &mut Lapce, stops: &[&str]) {
    assert_eq!(focused(lapce), stops[0]);
    let there = tabbed(lapce, &[], stops.len() - 1);
    assert_eq!(there, stops[1..]);
    let mut back = tabbed(lapce, &["shift"], stops.len() - 1);
    back.reverse();
    assert_eq!(back, stops[..stops.len() - 1]);
}

pub fn tab_goes_through_the_find_bar_and_back() {
    let mut lapce = on_a_txt("one two\n");
    find(&mut lapce, "one");
    let close = ["Button \"Close"];
    goes_there_and_back(
        &mut lapce,
        &[&[FIND][..], &SWITCHES, &ARROWS, &close].concat(),
    );
    let text = text_in(&lapce, |tab| tab.main_split.find_editor.clone());
    assert_eq!(text, "one");
    assert_eq!(active_editor_text(&lapce), "one two\n");
}

pub fn tab_goes_by_the_replace_field_where_it_is_open() {
    let mut lapce = on_a_txt("one two\n");
    find(&mut lapce, "one");
    lapce.click_node("Button \"Toggle Replace\"");
    let last = [
        "Button \"Replace Next",
        "Button \"Replace All",
        "Button \"Close",
    ];
    goes_there_and_back(
        &mut lapce,
        &[&[FIND, REPLACE][..], &SWITCHES, &ARROWS, &last].concat(),
    );
}

pub fn a_button_of_the_find_bar_is_pressed_by_key() {
    let mut lapce = on_a_txt("one, One, one\n");
    find(&mut lapce, "one");
    let matches = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let found = active_editor(tab).doc().find_result.occurrences;
            found.with_untracked(|found| found.regions().len())
        })
    };
    let caret = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let cursor = active_editor(tab).cursor();
            cursor.with_untracked(|cursor| cursor.offset())
        })
    };
    lapce.press_key("Tab", &[]);
    for (key, found) in [("Space", 2), ("Enter", 3), ("Space", 2)] {
        lapce.press_key(key, &[]);
        assert_eq!(focused(&mut lapce), SWITCHES[0], "{key}");
        assert_eq!(matches(&lapce), found, "{key}");
        assert_eq!(caret(&lapce), 0, "{key}");
    }
    assert_eq!(tabbed(&mut lapce, &[], 4)[3], ARROWS[1]);
    lapce.press_key("Enter", &[]);
    assert_eq!(focused(&mut lapce), ARROWS[1]);
    assert_eq!(caret(&lapce), 10);
    let text = text_in(&lapce, |tab| tab.main_split.find_editor.clone());
    assert_eq!(text, "one");

    lapce.press_key("Escape", &[]);
    assert!(focused(&mut lapce).starts_with("MultilineTextInput"));
    assert!(!has_node(&lapce.snapshot(), FIND));
}

pub fn a_click_on_a_switch_leaves_the_keys_to_the_field() {
    let mut lapce = on_a_txt("one\n");
    find(&mut lapce, "on");
    lapce.click_node("Button \"Case Sensitive\"");
    assert_eq!(focused(&mut lapce), FIND);
    lapce.type_text("e");
    lapce.settle();
    let text = text_in(&lapce, |tab| tab.main_split.find_editor.clone());
    assert_eq!(text, "one");
    lapce.press_key("Escape", &[]);
    lapce.run_command("Toggle Search Focus");
    assert_eq!(focused(&mut lapce), "TextInput \"Search");
    // The find bar has one too: it shows what the panel searches for.
    let outline = lapce.snapshot();
    let of_the_panel = nodes(&outline)
        .filter(|node| node.starts_with("Button \"Whole Word\""))
        .filter_map(bounds)
        .max_by(|a, b| a.1.total_cmp(&b.1));
    let (x, y, w, h) = of_the_panel.expect("a switch");
    lapce.click_at(x + w / 2.0, y + h / 2.0);
    assert_eq!(focused(&mut lapce), "TextInput \"Search");
    let is_on =
        read_first_tab(&lapce, |tab| tab.common.find.whole_words.get_untracked());
    assert!(is_on);
}

/// Lapce with the results of "alpha" in two files, and the focus in the field.
fn with_results() -> Lapce {
    let fixture = Fixture::new()
        .file("a.txt", "alpha\nbeta\nalpha\n")
        .file("b.txt", "alpha\n");
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    lapce.run_command("Toggle Search Focus");
    lapce.type_text("alpha");
    lapce.wait_until_app("the results", |lapce| {
        read_first_tab(lapce, |tab| {
            tab.global_search.search_result.with_untracked(|r| r.len()) == 2
        })
    });
    lapce
}

const RESULTS: &str = "List \"Search Results";

pub fn tab_goes_from_the_search_field_to_its_results() {
    let mut lapce = with_results();
    let field = ["TextInput \"Search"];
    goes_there_and_back(&mut lapce, &[&field[..], &SWITCHES, &[RESULTS]].concat());
    let text = text_in(&lapce, |tab| tab.global_search.editor.clone());
    assert_eq!(text, "alpha");

    assert_eq!(tabbed(&mut lapce, &[], 4)[3], RESULTS);
    lapce.press_key("Tab", &[]);
    assert_ne!(focused(&mut lapce), RESULTS);
    let text = text_in(&lapce, |tab| tab.global_search.editor.clone());
    assert_eq!(text, "alpha", "after a Tab on the results");
}

pub fn the_results_of_a_search_are_gone_through_by_key() {
    let mut lapce = with_results();
    assert_eq!(tabbed(&mut lapce, &[], 4)[3], RESULTS);
    let selected = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let search = &tab.global_search;
            let row = search.selected.get_untracked()?;
            let name = row.path.file_name()?.to_str()?.to_string();
            Some((search.selected_index()?, name, row.found.map(|f| f.0)))
        })
    };
    let files = read_first_tab(&lapce, |tab| {
        let name = |path: &std::path::PathBuf| {
            path.file_name().unwrap().to_str().unwrap().to_string()
        };
        tab.global_search
            .search_result
            .with_untracked(|r| r.keys().map(name).collect::<Vec<_>>())
    });
    // The files come in no order.
    let lines = |file: &str| match file {
        "a.txt" => vec![None, Some(1), Some(3)],
        _ => vec![None, Some(1)],
    };
    let rows: Vec<_> = files
        .iter()
        .flat_map(|file| lines(file).into_iter().map(|line| (file.clone(), line)))
        .enumerate()
        .map(|(index, (file, line))| Some((index, file, line)))
        .collect();
    let mut go = |key: &str| {
        lapce.press_key(key, &[]);
        assert_eq!(focused(&mut lapce), RESULTS);
        selected(&lapce)
    };
    let mut seen: Vec<_> = rows.iter().map(|_| go("ArrowDown")).collect();
    assert_eq!(seen, rows);
    assert_eq!(go("ArrowDown"), rows[4], "it ends there");
    seen = rows.iter().skip(1).map(|_| go("ArrowUp")).collect();
    seen.reverse();
    assert_eq!(seen, rows[..4]);
    assert_eq!(go("ArrowUp"), rows[0], "and here");

    // The first file is folded, so its matches are gone past.
    assert_eq!(go("Enter"), rows[0]);
    let second = go("ArrowDown").unwrap();
    assert_eq!((second.0, &second.1), (1, &files[1]));
    let found = go("ArrowDown").unwrap();
    assert_eq!((found.0, &found.1, found.2), (2, &files[1], Some(1)));

    lapce.press_key("Enter", &[]);
    lapce.settle();
    let open = files[1].clone();
    lapce.wait_until_app("the file is open", move |lapce| {
        let open = open.clone();
        read_first_tab(lapce, move |tab| {
            let path = tab.main_split.active_path();
            path.is_some_and(|path| path.ends_with(&open))
        })
    });
    assert!(focused(&mut lapce).starts_with("MultilineTextInput"));
    let text = text_in(&lapce, |tab| tab.global_search.editor.clone());
    assert_eq!(text, "alpha");
}

pub fn a_click_on_a_result_is_where_the_arrow_keys_go_on_from() {
    let fixture = (0..40).fold(Fixture::new(), |all, n| {
        all.file(&format!("f{n:02}.txt"), "alpha\n")
    });
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    lapce.run_command("Toggle Search Focus");
    lapce.type_text("alpha");
    lapce.wait_until_app("the results", |lapce| {
        read_first_tab(lapce, |tab| {
            tab.global_search.search_result.with_untracked(|r| r.len()) == 40
        })
    });
    lapce.settle();
    let (x, y, w, h) = lapce.node_bounds(RESULTS);
    turn_wheel(&lapce, x + w / 2.0, y + h / 2.0, 0.0, -1000.0);
    lapce.settle();
    let selected = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let search = &tab.global_search;
            let row = search.selected.get_untracked()?;
            let name = row.path.file_name()?.to_str()?.to_string();
            Some((name, row.found.is_some()))
        })
    };
    // The files that show, with their places from the top.
    let shown = |lapce: &mut Lapce| -> Vec<(String, f64)> {
        let outline = lapce.snapshot();
        nodes(&outline)
            .filter(|node| node.starts_with("Label value=\"f"))
            .filter_map(|node| {
                let name = node.split('"').nth(1)?.to_string();
                let (left, top, _, height) = bounds(node)?;
                let middle = top + height / 2.0;
                let is_in_list =
                    left >= x && left < x + w && middle > y && middle < y + h;
                is_in_list.then_some((name, middle))
            })
            .collect()
    };
    let before = shown(&mut lapce);
    let (name, at) = before[before.len() / 2].clone();
    let (next, _) = before[before.len() / 2 + 1].clone();
    lapce.click_at(x + 100.0, at);
    assert_eq!(focused(&mut lapce), RESULTS);
    assert_eq!(selected(&lapce), Some((name.clone(), false)));
    // It is folded now, so the next file is right below.
    lapce.press_key("ArrowDown", &[]);
    lapce.settle();
    assert_eq!(selected(&lapce), Some((next.clone(), false)));
    let after = shown(&mut lapce);
    let still = after.iter().any(|(n, _)| *n == name);
    assert!(still, "{name} shows still: {after:?}");

    let shot = Screenshot::take(&mut lapce);
    let colour = |name: &str| {
        let row = after.iter().find(|(n, _)| n == name).unwrap();
        shot.at(x + w - 30.0, row.1).unwrap()
    };
    assert_ne!(colour(&next), colour(&name), "the selected row's colour");

    // Two rows for each file above the folded one.
    for _ in 0..31 {
        lapce.press_key("ArrowUp", &[]);
    }
    lapce.settle();
    let above = shown(&mut lapce);
    assert!(above.iter().all(|(n, _)| *n != name), "{name} is far below");
    let (top, is_match) = selected(&lapce).unwrap();
    assert!(
        !is_match && above.iter().any(|(n, _)| *n == top),
        "{top}: {above:?}"
    );

    // A file's match is the row below it.
    let (name, at) = above[above.len() / 2].clone();
    let row = (above[above.len() / 2 + 1].1 - at) / 2.0;
    lapce.click_at(x + 100.0, at + row);
    lapce.settle();
    assert_eq!(selected(&lapce), Some((name, true)));
}

pub fn enter_on_a_result_goes_to_its_line() {
    let mut lapce = with_results();
    assert_eq!(tabbed(&mut lapce, &[], 4)[3], RESULTS);
    let is_there = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let row = tab.global_search.selected.get_untracked();
            row.is_some_and(|row| {
                row.path.ends_with("a.txt") && row.found.is_some_and(|f| f.0 == 3)
            })
        })
    };
    for _ in 0..5 {
        if !is_there(&lapce) {
            lapce.press_key("ArrowDown", &[]);
        }
    }
    assert!(is_there(&lapce));
    lapce.press_key("Enter", &[]);
    lapce.wait_until_app("a.txt is open with the caret in it", |lapce| {
        read_first_tab(lapce, |tab| {
            let path = tab.main_split.active_path();
            path.is_some_and(|path| path.ends_with("a.txt"))
        })
    });
    lapce.settle();
    let caret = read_first_tab(&lapce, |tab| {
        active_editor(tab).cursor().with_untracked(|c| c.offset())
    });
    assert_eq!(caret, "alpha\nbeta\n".len());
}

/// The text of the find bar's field. The Search panel's is the same after a change of either.
fn pattern(lapce: &Lapce) -> String {
    text_in(lapce, |tab| tab.main_split.find_editor.clone())
}

pub fn cmd_f_in_the_search_panel_goes_to_the_find_bar() {
    let mut lapce = on_a_txt("alpha\nbeta\n");
    select(&mut lapce, 6, 6);
    lapce.press_command_key("f", &["shift"]);
    lapce.settle();
    assert_eq!(pattern(&lapce), "beta");
    select(&mut lapce, 0, 0);
    lapce.press_command_key("f", &[]);
    lapce.settle();
    let at = focused(&mut lapce);
    assert_eq!(at, FIND);
    assert_eq!(pattern(&lapce), "alpha", "the word there");
    lapce.type_text("x");
    assert_eq!(pattern(&lapce), "x");
    assert_eq!(active_editor_text(&lapce), "alpha\nbeta\n");
}

pub fn cmd_f_in_a_panel_that_has_the_keys_goes_to_the_find_bar() {
    let mut lapce = on_a_txt("alpha\n");
    for kind in [
        PanelKind::SourceControl,
        PanelKind::Plugin,
        PanelKind::FileExplorer,
        PanelKind::Problem,
    ] {
        with_first_tab(&mut lapce, move |tab| {
            active_editor(tab).clear_search();
            tab.show_panel(kind);
        });
        lapce.settle();
        lapce.press_command_key("f", &[]);
        lapce.settle();
        let at = focused(&mut lapce);
        assert_eq!(at, FIND, "{kind:?}");
        let focus = read_first_tab(&lapce, |tab| tab.common.focus.get_untracked());
        assert_eq!(focus, Focus::Workbench, "{kind:?}");
    }
}

pub fn a_click_on_a_button_of_the_find_bar_takes_the_keys_from_the_text() {
    let mut lapce = on_a_txt("cat\ncat\n");
    resized_window_layout(&mut lapce, 1200, 800);
    find(&mut lapce, "cat");
    for name in [
        "Toggle Replace",
        "Case Sensitive",
        "Previous Match",
        "Next Match",
        "Replace Next",
    ] {
        lapce.focus_editor();
        let at = focused(&mut lapce);
        assert!(at.starts_with("MultilineTextInput"), "{at}");
        lapce.click_node(&format!("Button \"{name}\""));
        lapce.settle();
        let at = focused(&mut lapce);
        assert_eq!(at, FIND, "{name}");
    }
}

pub fn the_replace_field_that_a_click_folds_gives_the_keys_to_the_find_field() {
    let mut lapce = on_a_txt("cat\n");
    find(&mut lapce, "cat");
    lapce.click_node("Button \"Toggle Replace\"");
    lapce.settle();
    lapce.press_key("Tab", &[]);
    assert_eq!(focused(&mut lapce), REPLACE);
    lapce.click_node("Button \"Toggle Replace\"");
    assert_eq!(focused(&mut lapce), FIND);
    lapce.type_text("x");
    assert_eq!(active_editor_text(&lapce), "cat\n");
}

pub fn a_click_on_a_button_of_the_other_sides_find_bar_takes_the_keys_there() {
    let fixture = Fixture::new()
        .file("changed.txt", "a cat\n")
        .git("main", &[("changed.txt", "one cat\n")]);
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, 1400, 800);
    open_a_diff_editor(&mut lapce);
    let find_focus = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let diffs = tab.main_split.diff_editors.get_untracked();
            let diff = diffs.values().next().unwrap();
            let of = [&diff.left, &diff.right];
            let has = of.map(|side| side.find_focus.get_untracked());
            (diff.focus_right.get_untracked(), has)
        })
    };
    with_first_tab(&mut lapce, |tab| {
        let diffs = tab.main_split.diff_editors.get_untracked();
        diffs.values().next().unwrap().focus_right.set(true);
        tab.common.focus.set(Focus::Workbench);
        tab.common.find.visual.set(true);
    });
    lapce.settle();
    assert_eq!(find_focus(&lapce), (true, [false, false]));
    let outline = lapce.snapshot();
    let left = nodes(&outline)
        .filter(|node| node.starts_with("Button \"Next Match\""))
        .filter_map(bounds)
        .min_by(|a, b| a.0.total_cmp(&b.0));
    let (x, y, w, h) = left.unwrap();
    lapce.click_at(x + w / 2.0, y + h / 2.0);
    lapce.settle();
    assert_eq!(find_focus(&lapce), (false, [true, false]));
    assert_eq!(focused(&mut lapce), FIND);
}

pub fn cmd_shift_f_selects_the_text_of_the_search_field() {
    let mut lapce = on_a_txt("alpha\n\n");
    lapce.press_command_key("f", &["shift"]);
    lapce.type_text("one");
    lapce.settle();
    lapce.focus_editor();
    // No word is at the caret.
    select(&mut lapce, 6, 6);
    lapce.press_command_key("f", &["shift"]);
    lapce.settle();
    lapce.type_text("two");
    assert_eq!(pattern(&lapce), "two");
    // From another panel the caret's word is not taken.
    select(&mut lapce, 0, 0);
    with_first_tab(&mut lapce, |tab| tab.show_panel(PanelKind::FileExplorer));
    lapce.settle();
    lapce.press_command_key("f", &["shift"]);
    lapce.settle();
    assert_eq!(pattern(&lapce), "two");
    lapce.type_text("three");
    assert_eq!(pattern(&lapce), "three");
}
