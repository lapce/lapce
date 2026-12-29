//! Next and Previous Change stop where a function or a type begins.

use floem::reactive::SignalWith;
use lapce_app::{
    command::CommandKind,
    doc::Doc,
    editor::{
        diff::Front,
        diff_rows::Side::{self, Left, Right},
        unified::DiffView,
    },
    review::Step,
};
use lapce_core::{
    command::FocusCommand::{self, NextDiff, PreviousDiff},
    language::LapceLanguage,
    syntax::{Syntax, SyntaxLayers, highlight::HighlightConfiguration},
};

use crate::{
    driver::{Fixture, Lapce},
    review_files::{files, wait_for_kind, wait_for_the_answer},
    review_on::{active, run_on, start, turn_on},
    tests::{
        close_focused_editor, read_first_tab, resized_window_layout, with_first_tab,
    },
    unified::{
        active_diff, edit_the_file, is_open_as, open_as, open_from_the_list,
        put_caret, put_caret_on, seat, show_as,
    },
};

/// Gives a text the grammar that no installed one is here, for its next parse.
fn set_grammar(doc: &Doc) {
    let language = tree_sitter_rust::language();
    let config = HighlightConfiguration::new(language, "", "", "");
    let mut syntax = Syntax::from_language(LapceLanguage::Rust);
    syntax.layers = Some(SyntaxLayers::new_empty(config.unwrap().into()));
    doc.set_syntax(syntax);
}

/// Makes the tree of a side of the difference in front.
pub fn make_tree(lapce: &mut Lapce, side: Side) {
    of_doc(lapce, side, |doc| {
        set_grammar(doc);
        doc.parse_anew();
        true
    });
    tree_comes(lapce, side);
}

fn of_doc(lapce: &Lapce, side: Side, of: fn(&Doc) -> bool) -> bool {
    read_first_tab(lapce, move |tab| {
        let diff = active_diff(tab);
        let sides = [&diff.left, &diff.right];
        of(&sides[side as usize].doc())
    })
}

fn tree_comes(lapce: &mut Lapce, side: Side) {
    lapce.wait_until_app("the tree", move |lapce| {
        of_doc(lapce, side, |doc| {
            doc.syntax().with_untracked(|syntax| {
                syntax.styles.is_some() && syntax.rev == doc.rev()
            })
        })
    });
    lapce.settle();
}

fn step(lapce: &mut Lapce, command: FocusCommand) {
    let editor = read_first_tab(lapce, |tab| active(tab).id());
    with_first_tab(lapce, move |tab| {
        let editor = active(tab);
        run_on(&editor, &CommandKind::Focus(command));
    });
    lapce.settle();
    assert_eq!(editor, read_first_tab(lapce, |tab| active(tab).id()));
}

/// The lines, from 1, that the command goes to from where the caret is.
fn stops(lapce: &mut Lapce, command: FocusCommand) -> Vec<(Side, usize)> {
    let mut stops = Vec::new();
    let mut before = seat(lapce);
    loop {
        step(lapce, command.clone());
        let now = seat(lapce);
        if (now.side, now.line) == (before.side, before.line) {
            return stops;
        }
        assert!(stops.len() < 20, "{stops:?}");
        stops.push((now.side, now.line));
        before = now;
    }
}

const NEW: &str = "\
use std::fmt;

/// Right above.
fn a() {
    fn b() {}
}

struct C;

impl C {
    #[inline]
    fn d() {
        a();
    }

    fn e() {}
}
";

pub fn the_next_change_of_a_new_file_is_its_next_function() {
    let fixture = files(&["a.txt"], &[]);
    let path = fixture.workspace().join("new.rs");
    std::fs::write(path, NEW).unwrap();
    let mut lapce = start(fixture);
    resized_window_layout(&mut lapce, 1200, 900);
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    open_from_the_list(&mut lapce, "new.rs");
    is_open_as(&mut lapce, Front::One(Right));
    make_tree(&mut lapce, Right);
    put_caret(&mut lapce, Right, 1, 0);
    let below = [3, 8, 10, 11, 16].map(|line| (Right, line));
    for wanted in below {
        step(&mut lapce, NextDiff);
        let seat = seat(&lapce);
        assert_eq!((seat.side, seat.line), wanted);
    }
    let above = [11, 10, 8, 3, 1].map(|line| (Right, line));
    for wanted in above {
        step(&mut lapce, PreviousDiff);
        let seat = seat(&lapce);
        assert_eq!((seat.side, seat.line), wanted);
    }
}

/// No line of one is alike in another.
fn function(name: &str, lines: usize) -> String {
    let within: String = (0..lines).map(|n| format!("    {name}({n});\n")).collect();
    format!("fn {name}() {{\n{within}}} // {name}\n")
}

/// The first of the three functions stands for two of the old text.
fn three_functions(lines: usize) -> Fixture {
    let alike = "const A: u8 = 1;\n\n".repeat(3);
    let old = format!(
        "{alike}{}{}{alike}",
        function("a", lines),
        function("b", lines)
    );
    let new = ["c", "d", "e"].map(|name| function(name, lines)).concat();
    let new = format!("{alike}{new}{alike}");
    Fixture::new()
        .file("a.rs", &old)
        .git("main", &[("a.rs", &new)])
}

pub fn a_run_over_three_functions_has_three_changes_in_each_view() {
    let mut lapce = open_as(three_functions(1), "a.rs", DiffView::Unified);
    make_tree(&mut lapce, Left);
    make_tree(&mut lapce, Right);
    for view in [DiffView::Unified, DiffView::FullFile] {
        show_as(&mut lapce, view);
        put_caret_on(&mut lapce, Right, 1, 0);
        assert_eq!(
            stops(&mut lapce, NextDiff),
            [(Left, 7), (Right, 10), (Right, 13)],
            "{view:?}"
        );
        put_caret_on(&mut lapce, Right, 19, 0);
        assert_eq!(
            stops(&mut lapce, PreviousDiff),
            [(Right, 13), (Right, 10), (Left, 7)],
            "{view:?}"
        );
    }
    show_as(&mut lapce, DiffView::SideBySide);
    is_open_as(&mut lapce, Front::Sides);
    put_caret(&mut lapce, Right, 1, 0);
    let on_the_right = stops(&mut lapce, NextDiff);
    assert_eq!(on_the_right, [(Right, 7), (Right, 10), (Right, 13)]);
    put_caret(&mut lapce, Left, 1, 0);
    assert_eq!(stops(&mut lapce, NextDiff), [(Left, 7)]);
}

pub fn the_caret_stays_as_a_tree_comes_and_the_next_change_goes_by_it() {
    let mut lapce = open_as(three_functions(1), "a.rs", DiffView::Unified);
    put_caret_on(&mut lapce, Right, 1, 0);
    assert_eq!(stops(&mut lapce, NextDiff), [(Left, 7)], "one run");
    put_caret_on(&mut lapce, Right, 11, 6);
    let before = seat(&lapce);
    make_tree(&mut lapce, Right);
    assert_eq!(seat(&lapce), before);
    let is_of_its_text_alone = of_doc(&lapce, Right, |doc| {
        let cuts = |rev| doc.cuts(rev, std::slice::from_ref(&(0..20)));
        !cuts(doc.rev()).is_empty() && cuts(doc.rev() + 1).is_empty()
    });
    assert!(is_of_its_text_alone);
    assert_eq!(stops(&mut lapce, NextDiff), [(Right, 13)]);
}

pub fn an_edit_moves_a_change_under_the_caret() {
    let mut lapce = open_as(three_functions(1), "a.rs", DiffView::Unified);
    make_tree(&mut lapce, Right);
    put_caret_on(&mut lapce, Right, 10, 0);
    let text = read_first_tab(&lapce, |tab| {
        let doc = active_diff(tab).right.doc();
        doc.buffer.with_untracked(|buffer| buffer.to_string())
    });
    let at = text.find("fn d").unwrap();
    edit_the_file(&lapce, at..at, "/// Of it.\n".to_string());
    tree_comes(&mut lapce, Right);
    assert_eq!((seat(&lapce).side, seat(&lapce).line), (Right, 11));
    step(&mut lapce, PreviousDiff);
    assert_eq!((seat(&lapce).side, seat(&lapce).line), (Left, 7));
    let below = [(Right, 10), (Right, 14)];
    assert_eq!(stops(&mut lapce, NextDiff), below);
}

/// The tree is there from before, and the difference is not yet known as it opens.
pub fn review_goes_back_into_a_file_at_its_last_function() {
    let mut lapce = start(three_functions(40));
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    open_from_the_list(&mut lapce, "a.rs");
    wait_for_kind(&mut lapce, "a.rs", true);
    make_tree(&mut lapce, Right);
    close_focused_editor(&mut lapce);
    with_first_tab(&mut lapce, |tab| {
        let review = tab.review.review().unwrap().unwrap();
        let diff = tab.review.open(&review.files[0]).unwrap();
        diff.start_at(Step::Previous);
    });
    wait_for_kind(&mut lapce, "a.rs", true);
    lapce.settle();
    assert_eq!((seat(&lapce).side, seat(&lapce).line), (Right, 91));
}

/// Its last functions are removed ones, and the caret is on the side that has none of them. The many
/// new lines have the tree of the old text be there before the difference is.
pub fn a_file_that_ends_with_removed_functions_opens_backwards_at_its_caret() {
    let alike = "const A: u8 = 1;\n".repeat(6);
    let old = ["a", "b", "c"].map(|name| function(name, 40)).concat();
    let old = format!("{alike}{old}");
    let many: String = (0..30_000).map(|n| format!("// {n}\n")).collect();
    let new = format!("{many}{alike}");
    let fixture = Fixture::new()
        .file("a.rs", &old)
        .git("main", &[("a.rs", &new)]);
    let mut lapce = start(fixture);
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    with_first_tab(&mut lapce, |tab| {
        let review = tab.review.review().unwrap().unwrap();
        let diff = tab.review.open(&review.files[0]).unwrap();
        set_grammar(&diff.left.doc());
        diff.start_at(Step::Previous);
    });
    wait_for_kind(&mut lapce, "a.rs", true);
    tree_comes(&mut lapce, Left);
    // It asserts that the caret is in view.
    let seat = seat(&lapce);
    assert_eq!((seat.side, seat.line), (Right, 30_006));
}
