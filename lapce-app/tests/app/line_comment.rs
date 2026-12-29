use crate::{
    driver::{Fixture, Lapce},
    tests::{active_editor_text, open_confirmed},
};

pub fn a_line_comment_has_its_end_in_a_language_where_it_needs_one() {
    let files = [
        ("a.css", "color: red;\n", "/* color: red; */\n"),
        ("b.xml", "<b/>\n", "<!-- <b/> -->\n"),
        ("c.ml", "let a = 1\n", "(* let a = 1 *)\n"),
        ("d.cs", "int a;\n", "// int a;\n"),
        ("e.elm", "a = 1\n", "-- a = 1\n"),
    ];
    let mut fixture = Fixture::new();
    for (file, text, _) in files {
        fixture = fixture.file(file, text);
    }
    let mut lapce = Lapce::start(fixture);
    for (file, text, commented) in files {
        open_confirmed(&mut lapce, file);
        lapce.focus_editor();
        lapce.press_key("ArrowUp", &[]);
        for expected in [commented, text] {
            lapce.run_command("Toggle Line Comment");
            lapce.settle();
            assert_eq!(active_editor_text(&lapce), expected, "{file}");
        }
    }
}
