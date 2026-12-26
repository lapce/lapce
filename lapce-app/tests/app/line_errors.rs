//! What a file with many errors costs.

use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
use lapce_app::{
    diagnostics::EditorDiagnostic, test_support::diagnostics_looked_at,
};
use lsp_types::{Diagnostic, DiagnosticSeverity, Position, Range};

use crate::{
    driver::{Fixture, Lapce},
    tests::{open_confirmed, read_first_tab},
};

fn set_errors(lapce: &mut Lapce, errors: Vec<(Range, String)>) {
    read_first_tab(lapce, move |tab| {
        let error = |(range, message)| -> EditorDiagnostic {
            Diagnostic {
                range,
                severity: Some(DiagnosticSeverity::ERROR),
                message,
                ..Diagnostic::default()
            }
            .into()
        };
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        let doc = editor.doc();
        let all: im::Vector<_> = errors.into_iter().map(error).collect();
        doc.diagnostics().diagnostics.set(all.into());
        doc.init_diagnostics();
    });
    lapce.settle();
}

/// How many diagnostics are looked at for one letter in a wrapped file with an error on each of the
/// first `errors` lines.
fn looked_at_for_a_letter(lapce: &mut Lapce, errors: u32) -> usize {
    let error = |line: u32| {
        let range = Range::new(Position::new(line, 0), Position::new(line, 4));
        (range, format!("error {line}"))
    };
    set_errors(lapce, (0..errors).map(error).collect());
    let before = diagnostics_looked_at();
    lapce.type_text("x");
    lapce.settle();
    let looked_at = diagnostics_looked_at() - before;
    let placed = read_first_tab(lapce, move |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor
            .doc()
            .diagnostics()
            .diagnostics
            .with_untracked(|all| {
                all.iter().filter(|error| error.range.is_some()).count()
            })
    });
    assert_eq!(placed, errors as usize);
    looked_at
}

pub fn a_letter_looks_at_the_errors_of_the_lines_in_view_alone() {
    let text: String = (0..10_000)
        .map(|n| format!("line {n} {}\n", "and more words ".repeat(n % 2 * 12)))
        .collect();
    let settings = "[editor]\nwrap-style = \"editor-width\"\n";
    let mut lapce =
        Lapce::start(Fixture::new().file("a.txt", &text).settings(settings));
    open_confirmed(&mut lapce, "a.txt");
    lapce.settle();
    let few = looked_at_for_a_letter(&mut lapce, 100);
    let many = looked_at_for_a_letter(&mut lapce, 10_000);
    assert!(few > 0, "the errors are shown");
    assert!(many < 3 * few, "{few} with 100 errors, {many} with 10,000");
}

pub fn an_error_over_lines_has_its_message_on_the_last_one() {
    let text = "zero\none\ntwo\nthree\nfour\n";
    let settings = "[editor]\nonly-render-error-styling = false\n";
    let mut lapce =
        Lapce::start(Fixture::new().file("a.txt", text).settings(settings));
    open_confirmed(&mut lapce, "a.txt");
    let range = Range::new(Position::new(1, 1), Position::new(3, 2));
    set_errors(&mut lapce, vec![(range, "too long".to_string())]);
    let with_message: Vec<usize> = read_first_tab(&lapce, |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        let has_message = |line: &usize| {
            let phantom = editor.editor.phantom_text(*line);
            phantom
                .text
                .iter()
                .any(|text| text.text.contains("too long"))
        };
        (0..5).filter(has_message).collect()
    });
    assert_eq!(with_message, [3]);
}
