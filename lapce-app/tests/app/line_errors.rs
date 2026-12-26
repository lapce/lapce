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

/// How many diagnostics are looked at for one letter in a wrapped file with an error on each of the
/// first `errors` lines.
fn looked_at_for_a_letter(lapce: &mut Lapce, errors: u32) -> usize {
    read_first_tab(lapce, move |tab| {
        let error = |line: u32| -> EditorDiagnostic {
            let range = Range::new(Position::new(line, 0), Position::new(line, 4));
            Diagnostic {
                range,
                severity: Some(DiagnosticSeverity::ERROR),
                message: format!("error {line}"),
                ..Diagnostic::default()
            }
            .into()
        };
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        let doc = editor.doc();
        let all: im::Vector<_> = (0..errors).map(error).collect();
        doc.diagnostics().diagnostics.set(all.into());
        doc.init_diagnostics();
    });
    lapce.settle();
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
