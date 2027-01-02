//! The keys while review is on: a letter is one of vim's normal mode, without modal editing too.

use floem::{
    event::KeyEvent,
    reactive::{SignalGet, SignalUpdate, SignalWith},
    ui_events::keyboard::{Key, KeyboardEvent, Modifiers},
};
use lapce_app::{
    caret_note::Why,
    command::{InternalCommand, LapceWorkbenchCommand},
    config::LapceConfig,
    doc::{DocContent, DocHistory},
    editor::{
        EditorData,
        reading::{block_of, mode_to_read},
        unified::DiffView,
    },
    panel::kind::PanelKind,
    review::Step,
    window_tab::{Focus, WindowTabData},
};
use lapce_core::{
    buffer::rope_text::RopeText,
    cursor::{Cursor, CursorAffinity, CursorMode},
    mode::{Mode, Modes, VisualMode},
    selection::Selection,
};

use crate::{
    comment_box::{is_open, texts, wait_for_the_work},
    driver::{Fixture, Lapce, find_node, has_node},
    review_files::{files, text, turn_off, wait_for_kind, wait_for_the_answer},
    review_on::{
        active, has_words, is_on, note, press_the_button, send, start, turn_on,
    },
    tests::{
        active_editor_text, close_focused_editor, git_in, lapce_focus,
        open_confirmed, pass_time, read_first_tab, resized_window_layout,
        with_first_tab,
    },
    unified::seat,
};

const TEXT: &str =
    "fn one(a: (u8, u8)) {\n    let two = { one };\n\n    two one ;é\n}\nlast";

fn with_text() -> Fixture {
    Fixture::new()
        .file("a.txt", TEXT)
        .git("main", &[("a.txt", &format!("{TEXT} line"))])
}

/// Presses each letter of `keys`, a capital one with Shift.
fn press(lapce: &mut Lapce, keys: &str) {
    for key in keys.chars() {
        match key {
            ' ' => lapce.press_key("Space", &[]),
            _ if key.is_uppercase() => {
                lapce.press_key("Shift", &[]);
                lapce.press_key(&key.to_string(), &["shift"]);
            }
            _ => lapce.press_key(&key.to_string(), &[]),
        }
    }
    lapce.settle();
}

pub fn set_modal(lapce: &mut Lapce, is_modal: bool) {
    let command = match is_modal {
        true => LapceWorkbenchCommand::EnableModal,
        false => LapceWorkbenchCommand::DisableModal,
    };
    send(lapce, command);
    let is = move |lapce: &Lapce| {
        read_first_tab(lapce, move |tab| {
            tab.reload_config();
            let config = tab.common.config;
            config.with_untracked(|config: &std::sync::Arc<LapceConfig>| {
                config.core.modal == is_modal
            })
        })
    };
    lapce.wait_until_app("the setting", is);
    lapce.settle();
}

fn cursor(lapce: &Lapce) -> CursorMode {
    read_first_tab(lapce, |tab| active(tab).cursor().get_untracked().mode)
}

fn put_caret(lapce: &mut Lapce, at: usize) {
    with_first_tab(lapce, move |tab| put_caret_of(tab, at));
    lapce.settle();
}

fn put_caret_of(tab: &WindowTabData, at: usize) {
    let editor = active(tab);
    let affinity = CursorAffinity::Backward;
    let is_modal = tab.common.config.get_untracked().core.modal;
    let mode = match is_modal {
        true => {
            let text = editor.rope_text();
            let offset = text.offset_line_end(at, false).min(at);
            CursorMode::Normal { offset, affinity }
        }
        false => CursorMode::Insert(Selection::caret(at, affinity)),
    };
    editor.cursor().set(Cursor::new(mode, None, None));
    tab.common.caret_note.set(None);
}

/// What a person sees of an editor, whatever the mode of the caret.
#[derive(Debug, PartialEq)]
struct Seen {
    mode: Mode,
    /// Where the block of the caret is, and all that is selected.
    caret: usize,
    selected: Option<Vec<(usize, usize)>>,
    register: String,
    has_note: bool,
    search: Option<String>,
    focus: Focus,
}

fn seen(lapce: &Lapce) -> Seen {
    read_first_tab(lapce, seen_of)
}

fn seen_of(tab: &WindowTabData) -> Seen {
    let editor = active(tab);
    let text = editor.rope_text();
    let cursor = editor.cursor().get_untracked();
    let selected = cursor.edit_selection(&text);
    let mode = mode_to_read(&cursor);
    let has_selection = matches!(mode, Mode::Visual(_));
    Seen {
        mode,
        caret: match &cursor.mode {
            CursorMode::Insert(selection) => {
                block_of(selection.last_inserted().unwrap(), &text)
            }
            // Some commands leave vim's caret past the last letter of a line.
            _ => {
                let offset = cursor.offset();
                text.offset_line_end(offset, false).min(offset)
            }
        },
        selected: has_selection.then(|| {
            let regions = selected.regions().iter();
            regions.map(|r| (r.min(), r.max())).collect()
        }),
        register: tab
            .common
            .register
            .with_untracked(|register| register.unnamed.content.clone()),
        has_note: tab.common.caret_note.get_untracked().is_some(),
        search: tab
            .common
            .find
            .visual
            .get_untracked()
            .then(|| tab.common.find.search_string.get_untracked())
            .flatten()
            .map(|search| search.content),
        focus: tab.common.focus.get_untracked(),
    }
}

/// Sequences over all the bindings of normal and visual mode that stay in the file, with letters
/// that have none. C opens the box of a comment, which takes the letters after it.
const SEQUENCES: &[&str] = &[
    "h", "j", "k", "l", "w", "e", "b", "0", "^", "$", "G", "gg", "3l", "2j", "2w",
    "10l", "f(", "F(", "f(;", "2f(", "%", "])", "[(", "]}", "[{", "*", "*n", "*N",
    "v", "vl", "vj", "vjj", "ve", "v$", "vh", "vk", "vG", "vlv", "vf(", "V", "Vj",
    "VV", "vV", "vly", "vky", "Vjy", "yy", "yw", "yj", "y$", "ygg", "yh", "zz",
    "zt", "zb", "x", "X", "dd", "dw", "d", "vd", "Vd", "S", "C", "o", "O", "a", "A",
    "i", "I", "p", "P", "u", ">", "<", "v>", "v<", "q", "Q", "é", "vq", "ma", " ",
    "  ", "vlx",
];

/// The keys go to the window tab with nothing drawn between them: there are many.
fn sequences_seen(lapce: &mut Lapce) -> Vec<(usize, &'static str, Seen)> {
    // At the start, in a word, on a bracket, past the end of a line, in an empty line, at the end.
    let places = [
        0,
        TEXT.find("two").unwrap(),
        TEXT.find("};").unwrap(),
        TEXT.find("\n\n").unwrap(),
        TEXT.find("\n\n").unwrap() + 1,
        TEXT.len(),
    ];
    let mut all = Vec::new();
    for at in places {
        all.extend(read_first_tab(lapce, move |tab| {
            let each = SEQUENCES.iter().map(|keys| {
                put_caret_of(tab, at);
                keys.chars().for_each(|key| {
                    tab.key_down(&key_event(key));
                });
                let seen = seen_of(tab);
                // What waits for another key, or searches, does not go on.
                let editor = active(tab);
                tab.key_down(&key_event('q'));
                editor.inline_find.set(None);
                editor.cursor().update(|cursor| cursor.motion_mode = None);
                tab.common.find.visual.set(false);
                tab.common.register.update(|r| r.unnamed.content.clear());
                (at, *keys, seen)
            });
            each.collect::<Vec<_>>()
        }));
    }
    all
}

pub fn key_event(key: char) -> KeyEvent {
    let is_capital = key.is_uppercase();
    KeyEvent {
        event: KeyboardEvent {
            key: Key::Character(key.to_string()),
            modifiers: match is_capital {
                true => Modifiers::SHIFT,
                false => Modifiers::empty(),
            },
            ..Default::default()
        },
        key_without_modifiers: Key::Character(key.to_lowercase().to_string()),
        dead_char: None,
    }
}

pub fn a_letter_does_the_same_with_and_without_modal_editing() {
    let mut lapce = start(with_text());
    open_confirmed(&mut lapce, "a.txt");
    let text = active_editor_text(&lapce);
    turn_on(&mut lapce);
    let without = sequences_seen(&mut lapce);
    put_caret(&mut lapce, 0);
    press(&mut lapce, "l");
    assert!(matches!(cursor(&lapce), CursorMode::Insert(_)));
    set_modal(&mut lapce, true);
    let with = sequences_seen(&mut lapce);
    put_caret(&mut lapce, 0);
    press(&mut lapce, "l");
    assert!(matches!(cursor(&lapce), CursorMode::Normal { .. }));
    let unlike: Vec<_> = without
        .iter()
        .zip(&with)
        .filter(|(without, with)| without != with)
        .collect();
    assert!(unlike.is_empty(), "{unlike:#?}");
    assert_eq!(active_editor_text(&lapce), text);
    let moved = |keys| {
        let of = |(at, k, _): &&(usize, &str, Seen)| *k == keys && *at == 0;
        without.iter().find(of).unwrap().2.caret
    };
    assert_eq!((moved("j"), moved("f("), moved("10l")), (22, 6, 10));
}

pub fn v_selects_until_it_is_over() {
    let mut lapce = start(with_text());
    open_confirmed(&mut lapce, "a.txt");
    turn_on(&mut lapce);
    let word = |lapce: &mut Lapce, word: &str| {
        let outline = lapce.snapshot();
        assert!(has_words(&outline, word), "{word}: {outline}");
    };
    word(&mut lapce, "Review");
    let is_insert = |lapce: &Lapce| matches!(cursor(lapce), CursorMode::Insert(_));
    let ends: [fn(&mut Lapce); 4] = [
        |lapce| press(lapce, "v"),
        |lapce| press(lapce, "y"),
        |lapce| lapce.press_key("Escape", &[]),
        |lapce| lapce.click_at(1000.0, 200.0),
    ];
    for end in ends {
        put_caret(&mut lapce, 3);
        press(&mut lapce, "vll");
        assert!(matches!(cursor(&lapce), CursorMode::Visual { .. }));
        word(&mut lapce, "Visual");
        end(&mut lapce);
        lapce.settle();
        assert!(is_insert(&lapce), "{:?}", cursor(&lapce));
        word(&mut lapce, "Review");
    }

    // Turned off, what was selected still is, and typing takes its place.
    put_caret(&mut lapce, 3);
    press(&mut lapce, "vll");
    press_the_button(&mut lapce);
    let affinity = CursorAffinity::Backward;
    let selected = CursorMode::Insert(Selection::region(3, 6, affinity));
    assert_eq!(cursor(&lapce), selected);
    assert!(!has_words(&lapce.snapshot(), "Visual"));
    press(&mut lapce, "x");
    assert!(active_editor_text(&lapce).starts_with("fn x("));
}

pub fn a_key_that_types_nothing_does_what_it_does_without_review() {
    type Press = (&'static str, &'static [&'static str]);
    const SELECT: &[Press] = if cfg!(target_os = "macos") {
        &[
            ("d", &["meta"]),
            ("l", &["meta"]),
            ("l", &["meta", "shift"]),
            ("ArrowUp", &["alt", "meta"]),
            ("ArrowDown", &["alt", "meta"]),
            ("a", &["meta"]),
            ("c", &["meta"]),
        ]
    } else {
        &[
            ("d", &["ctrl"]),
            ("l", &["ctrl"]),
            ("l", &["ctrl", "shift"]),
            ("ArrowUp", &["ctrl", "alt"]),
            ("ArrowDown", &["ctrl", "alt"]),
            ("a", &["ctrl"]),
            ("c", &["ctrl"]),
        ]
    };
    const MOVE: &[Press] = &[
        ("ArrowRight", &["shift"]),
        ("ArrowDown", &["shift"]),
        ("ArrowLeft", &["shift"]),
        ("End", &[]),
        ("ArrowRight", &[]),
        ("ArrowLeft", &[]),
        ("ArrowUp", &[]),
        ("Home", &["shift"]),
        ("PageDown", &[]),
    ];
    let fixture = Fixture::new().file("a.txt", TEXT).git("main", &[]);
    let mut lapce = start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    let outcomes = |lapce: &mut Lapce| {
        let mut all = Vec::new();
        for (key, held) in SELECT.iter().chain(MOVE) {
            for at in [TEXT.find("two").unwrap(), TEXT.find("\n\n").unwrap()] {
                put_caret(lapce, at);
                read_first_tab(lapce, |tab| {
                    tab.common.find.visual.set(false);
                    floem::Clipboard::set_contents("before".to_string()).unwrap();
                });
                lapce.press_key(key, held);
                lapce.press_key(key, held);
                lapce.settle();
                assert_eq!(note(lapce), None, "{key} {held:?}");
                let copied =
                    read_first_tab(lapce, |_| floem::Clipboard::get_contents().ok());
                all.push((key, held, at, cursor(lapce), copied));
            }
        }
        all
    };
    let off = outcomes(&mut lapce);
    turn_on(&mut lapce);
    let on = outcomes(&mut lapce);
    for (off, on) in off.iter().zip(&on) {
        assert_eq!(off, on);
    }
    let whole_line = &off.iter().find(|(key, ..)| **key == "c").unwrap().4;
    assert_eq!(whole_line.as_deref(), Some("    let two = { one };\n"));

    // From visual mode too: the selection is the one that goes on.
    put_caret(&mut lapce, TEXT.find("one").unwrap());
    press(&mut lapce, "ve");
    let (key, held) = SELECT[0];
    lapce.press_key(key, held);
    lapce.settle();
    let CursorMode::Insert(selection) = cursor(&lapce) else {
        panic!("{:?}", cursor(&lapce));
    };
    assert_eq!(selection.regions().len(), 2);

    for (key, held) in [
        ("Backspace", &[][..]),
        ("Delete", &[]),
        ("Enter", &[]),
        ("Tab", &[]),
        ("Delete", &["shift"]),
        ("Insert", &["shift"]),
        ("ArrowUp", &["alt"]),
    ] {
        // macOS pastes and cuts with Cmd alone.
        if held == ["shift"] && cfg!(target_os = "macos") {
            continue;
        }
        put_caret(&mut lapce, 3);
        lapce.press_key(key, held);
        lapce.settle();
        assert!(note(&lapce).is_some(), "{key} {held:?}");
    }
}

/// `keys` on a selection made with Shift and arrows are those of visual mode.
pub fn a_letter_goes_on_from_a_selection_of_the_arrows() {
    let mut lapce = start(with_text());
    open_confirmed(&mut lapce, "a.txt");
    turn_on(&mut lapce);
    put_caret(&mut lapce, 3);
    lapce.press_key("ArrowRight", &["shift"]);
    lapce.press_key("ArrowRight", &["shift"]);
    press(&mut lapce, "l");
    let seen_now = seen(&lapce);
    assert_eq!(seen_now.mode, Mode::Visual(VisualMode::Normal));
    assert_eq!(seen_now.selected, Some(vec![(3, 6)]));
    press(&mut lapce, "y");
    assert_eq!(seen(&lapce).register, "one");

    // The first letter after the arrows is one of visual mode already.
    put_caret(&mut lapce, 3);
    lapce.press_key("ArrowRight", &["shift"]);
    lapce.press_key("ArrowRight", &["shift"]);
    press(&mut lapce, "y");
    assert_eq!(seen(&lapce).register, "on");

    // A key that is refused leaves the selection as it was made.
    lapce.press_key("ArrowRight", &["shift"]);
    let before = cursor(&lapce);
    press(&mut lapce, "x");
    assert!(note(&lapce).is_some());
    assert_eq!(cursor(&lapce), before);

    // And an arrow goes on with what a letter has begun.
    put_caret(&mut lapce, 3);
    press(&mut lapce, "y");
    lapce.press_key("ArrowDown", &[]);
    lapce.settle();
    let lines: String = TEXT.split_inclusive('\n').take(2).collect();
    assert_eq!(seen(&lapce).register, lines);
}

/// Who has no modal editing knows no registers.
pub fn y_copies_to_the_clipboard_without_modal_editing() {
    let mut lapce = start(with_text());
    open_confirmed(&mut lapce, "a.txt");
    turn_on(&mut lapce);
    let set_clipboard = |lapce: &Lapce| {
        read_first_tab(lapce, |_| {
            floem::Clipboard::set_contents("before".to_string()).unwrap();
        })
    };
    let clipboard =
        |lapce: &Lapce| read_first_tab(lapce, |_| floem::Clipboard::get_contents());
    for is_modal in [false, true] {
        if is_modal {
            set_modal(&mut lapce, true);
        }
        for (keys, text) in [
            ("vly", "on"),
            ("yw", "one"),
            ("yf(", "one"),
            ("yF ", " "),
            ("yy", "fn one(a: (u8, u8)) {\n"),
            ("Vy", "fn one(a: (u8, u8)) {\n"),
        ] {
            put_caret(&mut lapce, 3);
            set_clipboard(&lapce);
            press(&mut lapce, keys);
            assert_eq!(seen(&lapce).register, text, "{keys}, modal {is_modal}");
            let copied = if is_modal { "before" } else { text };
            let now = clipboard(&lapce).unwrap();
            assert_eq!(now, copied, "{keys}, modal {is_modal}");
        }
    }
    // Escape ends what waits for a motion, with modal editing too.
    let line = "fn one(a: (u8, u8)) {\n";
    press(&mut lapce, "y");
    lapce.press_key("Escape", &[]);
    press(&mut lapce, "l");
    assert_eq!(seen(&lapce).register, line);
    set_modal(&mut lapce, false);
    // What copies nothing leaves both as they are.
    set_clipboard(&lapce);
    for keys in ["y", "l"] {
        press(&mut lapce, keys);
        lapce.press_key("Escape", &[]);
        lapce.settle();
        assert_eq!(clipboard(&lapce).unwrap(), "before", "{keys}");
        assert_eq!(seen(&lapce).register, line, "{keys}");
    }
}

/// Vim has one caret alone.
pub fn a_letter_does_something_with_several_selections_too() {
    let mut lapce = start(with_text());
    open_confirmed(&mut lapce, "a.txt");
    turn_on(&mut lapce);
    let select_two = |lapce: &mut Lapce| {
        put_caret(lapce, 3);
        lapce.press_command_key("d", &[]);
        lapce.press_command_key("d", &[]);
        lapce.settle();
        let two = seen(lapce).selected.map(|selected| selected.len());
        assert_eq!(two, Some(2));
    };
    let second = TEXT.find("{ one }").unwrap();
    for (keys, found) in [("f}", second + 6), ("F{", second), ("fq", second + 4)] {
        select_two(&mut lapce);
        press(&mut lapce, keys);
        let seen_now = seen(&lapce);
        assert_eq!(
            (seen_now.caret, seen_now.has_note),
            (found, false),
            "{keys}"
        );
        let waits = read_first_tab(&lapce, |tab| {
            active(tab).inline_find.get_untracked().is_some()
        });
        assert!(!waits, "{keys}");
        assert!(matches!(cursor(&lapce), CursorMode::Insert(_)), "{keys}");
        if keys != "fq" {
            press(&mut lapce, "l");
            assert_eq!(seen(&lapce).caret, found + 1, "{keys}");
        }
    }

    select_two(&mut lapce);
    let clipboard =
        |lapce: &Lapce| read_first_tab(lapce, |_| floem::Clipboard::get_contents());
    lapce.press_command_key("c", &[]);
    lapce.settle();
    let copied = clipboard(&lapce).unwrap();
    assert_eq!(copied.matches("one").count(), 2);
    read_first_tab(&lapce, |_| {
        floem::Clipboard::set_contents("before".to_string()).unwrap();
    });
    press(&mut lapce, "y");
    assert_eq!(clipboard(&lapce).unwrap(), copied);
    assert_eq!(note(&lapce), None);
}

pub fn the_other_keys_of_a_person_hold_in_review() {
    let keys = "[[keymaps]]\nkey = \"ctrl+k x\"\ncommand = \"line_end\"\n\
        mode = \"i\"\n\n\
        [[keymaps]]\nkey = \"q\"\ncommand = \"document_end\"\nmode = \"n\"\n\n\
        [[keymaps]]\nkey = \"j\"\ncommand = \"-down\"\nmode = \"nv\"\n\n\
        [[keymaps]]\nkey = \"shift+j\"\ncommand = \"document_start\"\n\
        mode = \"n\"\n";
    let mut lapce = start(with_text().keymaps(keys));
    open_confirmed(&mut lapce, "a.txt");
    turn_on(&mut lapce);
    let at = |lapce: &Lapce| seen(lapce).caret;
    put_caret(&mut lapce, 0);
    lapce.press_key("k", &["ctrl"]);
    press(&mut lapce, "x");
    assert_eq!((at(&lapce), note(&lapce)), (20, None));
    press(&mut lapce, "q");
    assert_eq!(at(&lapce), TEXT.len() + 4);
    press(&mut lapce, "J");
    assert_eq!(at(&lapce), 0);
    press(&mut lapce, "j");
    assert_eq!(at(&lapce), 0, "a default that was removed");
}

const CHANGED: [(&str, &str); 2] = [("a.txt", "a"), ("b.txt", "b")];

/// Two files with a change in their second line and one in the line before the last.
fn two_changed_files() -> Fixture {
    let text = |name: &str| -> String {
        (1..=60).map(|n| format!("{name} {n}\n")).collect()
    };
    let changed = CHANGED.map(|(file, name)| {
        let text = text(name)
            .replace(&format!("{name} 2\n"), &format!("{name} two\n"))
            .replace(&format!("{name} 59\n"), &format!("{name} fifty\n"));
        (file, text)
    });
    let fixture = Fixture::new()
        .file("a.txt", &text("a"))
        .file("b.txt", &text("b"))
        .file("c.txt", "as it was\n");
    let changed = changed
        .each_ref()
        .map(|(file, text)| (*file, text.as_str()));
    fixture.git("main", &changed)
}

/// The file, the side and the line that the caret is in, once a difference is shown.
fn place(lapce: &mut Lapce, what: (&str, bool, usize)) {
    let (name, is_right, line) = what;
    let name = name.to_string();
    lapce.wait_until_app(&format!("{what:?}"), move |lapce| {
        let name = name.clone();
        read_first_tab(lapce, move |tab| {
            let Some(diff) = tab.main_split.active_diff() else {
                return false;
            };
            let editor = active(tab);
            let caret = editor.cursor().with_untracked(|c| c.offset());
            let path = tab.main_split.active_path().unwrap();
            path.ends_with(name)
                && editor.diff_rows().is_some()
                && diff.focus_right.get_untracked() == is_right
                && editor.editor.line_of_offset(caret) + 1 == line
        })
    });
}

fn told(lapce: &Lapce) -> Option<(Step, Option<String>)> {
    read_first_tab(lapce, |tab| {
        match tab.common.caret_note.get_untracked()?.why {
            Why::NoChange { step, file } => {
                let name = |file: std::path::PathBuf| {
                    file.file_name().unwrap().to_string_lossy().into_owned()
                };
                Some((step, file.map(name)))
            }
            _ => None,
        }
    })
}

fn is_in_view(editor: &EditorData) -> bool {
    let caret = editor.cursor().with_untracked(|c| c.offset());
    let line = editor.editor.line_of_offset(caret);
    let (rows, side) = editor.diff_rows().unwrap();
    let row = rows.with_untracked(|rows| rows.row_of_line(side, line));
    let height = editor.common.config.get_untracked().editor.line_height();
    let y = (row.unwrap() * height) as f64;
    let view = editor.viewport().get_untracked();
    y >= view.y0 - 1.0 && y + height as f64 <= view.y1 + 1.0
}

fn goes_through_the_changes(lapce: &mut Lapce, next: &str, previous: &str) {
    let b = Some("b.txt".to_string());
    let a = Some("a.txt".to_string());
    place(lapce, ("a.txt", true, 2));
    press(lapce, next);
    place(lapce, ("a.txt", true, 59));
    assert_eq!(told(lapce), None);
    press(lapce, next);
    place(lapce, ("a.txt", true, 59));
    assert_eq!(told(lapce), Some((Step::Next, b.clone())));
    let outline = lapce.snapshot();
    assert!(
        has_words(&outline, "Last change in this file."),
        "{outline}"
    );
    assert!(has_node(&outline, "Button \"Go to b.txt\""), "{outline}");
    // Another key comes between, so it is told again.
    press(lapce, "h");
    assert_eq!(told(lapce), None);
    press(lapce, next);
    assert_eq!(told(lapce), Some((Step::Next, b)));
    press(lapce, next);
    place(lapce, ("b.txt", true, 2));
    assert_eq!(told(lapce), None);
    press(lapce, previous);
    assert_eq!(told(lapce), Some((Step::Previous, a)));
    assert!(has_words(&lapce.snapshot(), "First change in this file."));
    // The other direction from there is no second press of the same.
    press(lapce, next);
    place(lapce, ("b.txt", true, 59));
    press(lapce, next);
    assert_eq!(told(lapce), Some((Step::Next, None)), "there is no other");
    press(lapce, next);
    place(lapce, ("b.txt", true, 59));
    press(lapce, previous);
    press(lapce, previous);
    press(lapce, previous);
    place(lapce, ("a.txt", true, 59));
    lapce.settle();
    assert!(read_first_tab(lapce, |tab| is_in_view(&active(tab))));
}

fn first_file(lapce: &mut Lapce) {
    turn_on(lapce);
    lapce.wait_until_app("the files", |lapce| {
        read_first_tab(lapce, |tab| tab.review.beside_active(Step::Next).is_some())
    });
    send(lapce, LapceWorkbenchCommand::ReviewNextFile);
    lapce.settle();
}

pub fn shift_j_and_k_go_from_change_to_change_and_into_the_next_file() {
    let mut lapce = start(two_changed_files());
    first_file(&mut lapce);
    goes_through_the_changes(&mut lapce, "J", "K");
}

/// The keys come faster than the differences of a file that opens.
pub fn a_press_while_a_difference_loads_passes_no_change() {
    let mut lapce = start(two_changed_files());
    first_file(&mut lapce);
    place(&mut lapce, ("a.txt", true, 2));
    press(&mut lapce, "JJ");
    assert!(told(&lapce).is_some());
    read_first_tab(&lapce, |tab| {
        for _ in 0..3 {
            tab.key_down(&key_event('J'));
            assert!(active(tab).diff_rows().is_none());
            assert!(tab.common.caret_note.get_untracked().is_none());
        }
    });
    place(&mut lapce, ("b.txt", true, 2));
    assert_eq!(told(&lapce), None);
}

/// The file is there before its old text, and stands beside an empty one till then.
/// Shift+K goes into the file, and is pressed `more` times while its old text is not there.
fn press_before_the_old_text_is_there(more: usize) {
    let mut lapce = start(two_changed_files());
    open_confirmed(&mut lapce, "b.txt");
    open_confirmed(&mut lapce, "c.txt");
    turn_on(&mut lapce);
    lapce.wait_until_app("the files", |lapce| {
        read_first_tab(lapce, |tab| {
            tab.review.beside_active(Step::Previous).is_some()
        })
    });
    let old = |tab: &WindowTabData| tab.main_split.active_diff().unwrap().left.doc();
    // An answer to another version than the one there is now is dropped.
    let version = read_first_tab(&lapce, move |tab| {
        tab.key_down(&key_event('K'));
        let old = old(tab);
        assert!(!old.loaded());
        let content = old.content.get_untracked();
        let DocContent::History(history) = content.clone() else {
            panic!("no old text")
        };
        let version = "another".to_string();
        let path = history.path.clone();
        old.content
            .set(DocContent::History(DocHistory { path, version }));
        history.version
    });
    lapce.wait_until_app("the file beside nothing", |lapce| {
        read_first_tab(lapce, |tab| active(tab).diff_rows().is_some())
    });
    lapce.settle();
    for _ in 0..more {
        press(&mut lapce, "K");
        assert_eq!(told(&lapce), None);
    }
    read_first_tab(&lapce, move |tab| {
        let old = old(tab);
        assert!(!old.loaded());
        let path = active(tab).doc().content.get_untracked().path().cloned();
        let path = path.unwrap();
        old.show_version(DocHistory { path, version });
    });
    place(&mut lapce, ("b.txt", true, 59));
    assert_eq!(told(&lapce), None);
    lapce.settle();
    assert!(read_first_tab(&lapce, |tab| is_in_view(&active(tab))));
}

/// The caret goes to the last change at once, and shows no line on its way.
pub fn a_file_entered_backwards_begins_with_its_hidden_lines() {
    // More changes than the view has room for, the last one in line 160.
    let text = |word: &str| -> String {
        let line = |n: usize| match n % 20 == 0 && n <= 160 {
            true => format!("{word} {n}\n"),
            false => format!("a {n}\n"),
        };
        (1..=200).map(line).collect()
    };
    let fixture = Fixture::new()
        .file("a.txt", &text("was"))
        .file("c.txt", "as it was\n")
        .git("main", &[("a.txt", &text("now"))]);
    let mut lapce = start(fixture);
    open_confirmed(&mut lapce, "c.txt");
    turn_on(&mut lapce);
    lapce.wait_until_app("the files", |lapce| {
        read_first_tab(lapce, |tab| {
            tab.review.beside_active(Step::Previous).is_some()
        })
    });
    press(&mut lapce, "K");
    place(&mut lapce, ("a.txt", true, 160));
    lapce.settle();
    let hidden = read_first_tab(&lapce, |tab| {
        let diff = tab.main_split.active_diff().unwrap();
        [&diff.left, &diff.right].map(|editor| {
            let (rows, side) = editor.diff_rows().unwrap();
            rows.with_untracked(|rows| [0, 89].map(|line| rows.hides(side, line)))
        })
    });
    assert_eq!(hidden, [[true; 2]; 2]);
    assert!(read_first_tab(&lapce, |tab| is_in_view(&active(tab))));
}

pub fn a_press_before_the_old_text_is_there_passes_no_change() {
    press_before_the_old_text_is_there(2);
}

/// The old side has its one line below all of the file's then, and its caret there takes the view
/// to the end.
pub fn the_last_change_of_a_file_is_shown_when_its_old_text_comes_late() {
    press_before_the_old_text_is_there(0);
}

/// It has no differences to go to, and none that are still to come.
pub fn the_next_change_goes_on_from_a_file_that_cannot_be_compared() {
    let fixture = two_changed_files();
    let path = fixture.workspace().join("b.txt");
    let text = std::fs::read(&path).unwrap();
    std::fs::write(&path, [0xff, 0xfe, 0, 1]).unwrap();
    git_in(&fixture.workspace(), &["commit", "-qm", "bytes", "b.txt"]);
    std::fs::write(&path, text).unwrap();
    let mut lapce = start(fixture);
    first_file(&mut lapce);
    place(&mut lapce, ("a.txt", true, 2));
    press(&mut lapce, "JJJ");
    lapce.wait_until_app("what cannot be read", |lapce| {
        read_first_tab(lapce, |tab| {
            tab.main_split
                .active_diff()
                .is_some_and(|diff| diff.left.doc().is_unreadable.get())
        })
    });
    lapce.settle();
    press(&mut lapce, "K");
    assert_eq!(
        told(&lapce),
        Some((Step::Previous, Some("a.txt".to_string())))
    );
    press(&mut lapce, "K");
    place(&mut lapce, ("a.txt", true, 59));
}

pub fn a_bracket_and_c_go_from_change_to_change_and_into_the_next_file() {
    let fixture = two_changed_files().settings("[core]\nmodal = true\n");
    let mut lapce = start(fixture);
    first_file(&mut lapce);
    goes_through_the_changes(&mut lapce, "]c", "[c");
}

pub fn a_bracket_typed_with_altgr_or_option_goes_to_the_next_change() {
    // Of a German keyboard: [ and ], and what is held to type them.
    let (open, close, os, held) = if cfg!(target_os = "macos") {
        ("Digit5", "Digit6", "macos", "alt")
    } else {
        ("Digit8", "Digit9", "linux", "altgr")
    };
    let mut lapce = start(two_changed_files());
    first_file(&mut lapce);
    place(&mut lapce, ("a.txt", true, 2));
    lapce.press_physical_key(close, "de", os, &[held]);
    lapce.press_physical_key("KeyC", "de", os, &[]);
    place(&mut lapce, ("a.txt", true, 59));
    lapce.press_physical_key(open, "de", os, &[held]);
    lapce.press_physical_key("KeyC", "de", os, &[]);
    place(&mut lapce, ("a.txt", true, 2));

    // It begins the sequences of normal mode alone too: ] and ).
    open_with_brackets(&mut lapce);
    put_caret(&mut lapce, TEXT.find("(u8").unwrap() + 1);
    lapce.press_physical_key(close, "de", os, &[held]);
    lapce.press_physical_key("Digit9", "de", os, &["shift"]);
    lapce.settle();
    assert_eq!(seen(&lapce).caret, TEXT.find("))").unwrap());
}

fn open_with_brackets(lapce: &mut Lapce) {
    let path = lapce.fixture.workspace().join("brackets.txt");
    std::fs::write(&path, TEXT).unwrap();
    read_first_tab(lapce, move |tab| {
        let open = InternalCommand::OpenFile { path };
        tab.common.internal_command.send(open);
    });
    lapce.wait_until_app("the brackets", |lapce| active_editor_text(lapce) == TEXT);
    lapce.settle();
}

pub fn the_note_has_a_button_into_the_next_file() {
    let mut lapce = start(two_changed_files());
    first_file(&mut lapce);
    place(&mut lapce, ("a.txt", true, 2));
    press(&mut lapce, "JJ");
    let (x, y, w, h) = lapce.node_bounds("Button \"Go to b.txt\"");
    lapce.click_at(x + w / 2.0, y + h / 2.0);
    place(&mut lapce, ("b.txt", true, 2));
    assert_eq!(told(&lapce), None);
    assert!(is_on(&lapce));
}

pub fn the_next_change_from_a_file_is_in_its_difference_or_the_next_one() {
    let mut lapce = start(two_changed_files());
    open_confirmed(&mut lapce, "c.txt");
    open_confirmed(&mut lapce, "a.txt");
    put_caret(&mut lapce, 0);
    turn_on(&mut lapce);
    // It has turned on its line.
    place(&mut lapce, ("a.txt", true, 1));
    press(&mut lapce, "J");
    place(&mut lapce, ("a.txt", true, 2));

    let path = lapce.fixture.workspace().join("c.txt");
    read_first_tab(&lapce, move |tab| {
        let open = InternalCommand::OpenFile { path };
        tab.common.internal_command.send(open);
    });
    lapce.settle();
    press(&mut lapce, "K");
    place(&mut lapce, ("b.txt", true, 59));
}

pub fn tab_goes_to_the_other_side() {
    let mut lapce = start(two_changed_files());
    first_file(&mut lapce);
    place(&mut lapce, ("a.txt", true, 2));
    press(&mut lapce, "ll");
    lapce.press_key("Tab", &[]);
    place(&mut lapce, ("a.txt", false, 2));
    assert_eq!(note(&lapce), None);
    let col = |lapce: &Lapce| seen(lapce).caret - "a 1\n".len();
    assert_eq!(col(&lapce), 2);
    press(&mut lapce, "j");
    place(&mut lapce, ("a.txt", false, 3));
    lapce.press_key("Tab", &[]);
    place(&mut lapce, ("a.txt", true, 3));

    // The caret of normal mode is on a letter, on a shorter line too.
    set_modal(&mut lapce, true);
    press(&mut lapce, "k$");
    assert_eq!(col(&lapce), "a two".len() - 1);
    lapce.press_key("Tab", &[]);
    place(&mut lapce, ("a.txt", false, 2));
    let offset = read_first_tab(&lapce, |tab| {
        active(tab).cursor().with_untracked(|c| c.offset())
    });
    assert_eq!(offset, "a 1\na 2".len() - 1);
    lapce.press_key("Tab", &[]);
    place(&mut lapce, ("a.txt", true, 2));
    set_modal(&mut lapce, false);

    // Off, it is a key of the text again.
    press_the_button(&mut lapce);
    lapce.click_at(1000.0, 200.0);
    let text = active_editor_text(&lapce);
    lapce.press_key("Tab", &[]);
    lapce.settle();
    assert_ne!(active_editor_text(&lapce), text);
}

/// Without modal editing the letters are for a file that is read alone.
pub fn a_letter_out_of_a_file_does_what_it_does_without_review() {
    let mut lapce = start(with_text());
    turn_on_out_of_a_file(&mut lapce);
    for keys in [":", "/", "gg", "G", "j", "x", "v", "J", "]c", " "] {
        press(&mut lapce, keys);
        assert_eq!(lapce_focus(&lapce), Focus::Workbench, "{keys} with no tab");
        assert_eq!(note(&lapce), None);
    }

    // The field to find in, of an editor that is read.
    open_confirmed(&mut lapce, "a.txt");
    lapce.press_command_key("f", &[]);
    lapce.settle();
    press(&mut lapce, "jxv]cruR");
    let search = |lapce: &Lapce| seen(lapce).search;
    assert_eq!(search(&lapce).as_deref(), Some("jxv]cruR"));
    assert_eq!((note(&lapce), told(&lapce)), (None, None));
    lapce.press_key("Escape", &[]);
    lapce.press_key("Escape", &[]);

    // The commit message, and the palette.
    lapce.open_source_control();
    let box_of_message = "MultilineTextInput \"Commit Message\"";
    if has_node(&lapce.snapshot(), box_of_message) {
        lapce.click_node(box_of_message);
        lapce.settle();
        press(&mut lapce, "jxJruR");
        let outline = lapce.snapshot();
        let node = find_node(&outline, box_of_message).unwrap();
        assert!(node.contains("jxJruR"), "{node}");
    } else {
        panic!("{}", lapce.snapshot());
    }
    lapce.press_command_key("p", &[]);
    lapce.settle();
    press(&mut lapce, "jx");
    assert_eq!(lapce_focus(&lapce), Focus::Palette);
}

fn turn_on_out_of_a_file(lapce: &mut Lapce) {
    press_the_button(lapce);
    assert!(is_on(lapce));
    read_first_tab(lapce, |tab| tab.common.focus.set(Focus::Workbench));
    lapce.settle();
}

/// Nothing that lists the keys of a command has those of vim's modes without modal editing.
pub fn the_keys_of_vims_modes_are_listed_with_modal_editing_alone() {
    let mut lapce = start(with_text());
    open_confirmed(&mut lapce, "a.txt");
    turn_on(&mut lapce);
    let listed = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            tab.common.keypress.with_untracked(|keypress| {
                let only_modal = |modes: Modes| {
                    !modes.is_empty()
                        && !modes.intersects(Modes::INSERT | Modes::TERMINAL)
                };
                keypress
                    .commands_with_keymap
                    .iter()
                    .chain(keypress.command_keymaps.values().flatten())
                    .filter(|keymap| only_modal(keymap.modes))
                    .count()
            })
        })
    };
    assert_eq!(listed(&lapce), 0);
    set_modal(&mut lapce, true);
    assert_ne!(listed(&lapce), 0);
}

pub fn modal_editing_can_be_turned_on_and_off_in_review() {
    let mut lapce = start(with_text());
    open_confirmed(&mut lapce, "a.txt");
    let text = active_editor_text(&lapce);
    turn_on(&mut lapce);
    let word = |lapce: &mut Lapce, word: &str| {
        assert!(has_words(&lapce.snapshot(), word), "{word}");
    };
    word(&mut lapce, "Review");
    set_modal(&mut lapce, true);
    word(&mut lapce, "Normal");
    assert!(matches!(cursor(&lapce), CursorMode::Normal { .. }));
    press(&mut lapce, "vl");
    set_modal(&mut lapce, false);
    assert!(matches!(cursor(&lapce), CursorMode::Insert(_)));
    lapce.press_key("Escape", &[]);
    lapce.settle();
    word(&mut lapce, "Review");
    // Of several selections the last one's caret stays, and nothing waits for a motion.
    put_caret(&mut lapce, 3);
    lapce.press_command_key("d", &[]);
    lapce.press_command_key("d", &[]);
    lapce.settle();
    set_modal(&mut lapce, true);
    assert!(matches!(cursor(&lapce), CursorMode::Normal { .. }));
    assert_eq!(seen(&lapce).caret, TEXT.find("one }").unwrap() + 3);
    press(&mut lapce, "y");
    let waits = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            active(tab)
                .cursor()
                .with_untracked(|c| c.motion_mode.is_some())
        })
    };
    assert!(waits(&lapce));
    set_modal(&mut lapce, false);
    assert!(!waits(&lapce));
    press(&mut lapce, "x");
    assert!(note(&lapce).is_some());
    assert_eq!(active_editor_text(&lapce), text);
    press_the_button(&mut lapce);
    lapce.focus_editor();
    press(&mut lapce, "x");
    assert_ne!(active_editor_text(&lapce), text, "it can be typed in");
}

/// A file with the caret at its first word, where `keys` are pressed before modal editing is
/// turned off. Review is never on.
fn turned_off_after(keys: &str) -> Lapce {
    let mut lapce = start(with_text());
    open_confirmed(&mut lapce, "a.txt");
    set_modal(&mut lapce, true);
    put_caret(&mut lapce, 3);
    press(&mut lapce, keys);
    assert!(!matches!(cursor(&lapce), CursorMode::Insert(_)));
    set_modal(&mut lapce, false);
    lapce
}

fn assert_starts_with(lapce: &Lapce, start: &str) {
    let text = active_editor_text(lapce);
    assert!(text.starts_with(start), "{start:?} in {text:?}");
}

pub fn a_letter_is_typed_once_modal_editing_is_off() {
    let mut lapce = turned_off_after("x");
    press(&mut lapce, "k");
    assert_starts_with(&lapce, "fn kne(");
}

pub fn a_letter_takes_the_place_of_a_visual_selection_once_modal_editing_is_off() {
    let mut lapce = turned_off_after("vl");
    press(&mut lapce, "k");
    assert_starts_with(&lapce, "fn ke(");
}

/// Undo and Redo bring back the caret of normal mode that was saved with the edit.
pub fn a_letter_is_typed_after_undo_and_redo_once_modal_editing_is_off() {
    let mut lapce = turned_off_after("x");
    lapce.press_command_key("z", &[]);
    lapce.press_command_key("z", &["shift"]);
    press(&mut lapce, "k");
    assert_starts_with(&lapce, "fn kne(");
    lapce.press_command_key("z", &[]);
    lapce.press_command_key("z", &[]);
    lapce.settle();
    assert_starts_with(&lapce, "fn one(");
    press(&mut lapce, "k");
    assert_starts_with(&lapce, "fn kone(");
}

/// Review found an editor of a person with modal editing in insert mode.
pub fn review_ends_the_insert_mode_of_modal_editing() {
    let fixture = with_text().settings("[core]\nmodal = true\n");
    let mut lapce = start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    press(&mut lapce, "i");
    assert!(matches!(cursor(&lapce), CursorMode::Insert(_)));
    turn_on(&mut lapce);
    assert!(matches!(cursor(&lapce), CursorMode::Normal { .. }));
    assert!(has_words(&lapce.snapshot(), "Normal"));
}

pub fn the_next_file_can_be_one_that_a_sparse_checkout_leaves_out() {
    let fixture = Fixture::new()
        .file("in/a.txt", "kept\n")
        .file("out/b.txt", "alpha\n")
        .git("main", &[]);
    let folder = fixture.workspace().to_path_buf();
    git_in(&folder, &["checkout", "-q", "-b", "work"]);
    for name in ["in/a.txt", "out/b.txt"] {
        std::fs::write(folder.join(name), "changed\n").unwrap();
    }
    git_in(&folder, &["commit", "-q", "-a", "-m", "changed"]);
    git_in(&folder, &["sparse-checkout", "set", "in"]);
    assert!(!folder.join("out/b.txt").exists());
    let mut lapce = start(fixture);
    lapce.click_panel_switcher("Review");
    lapce.wait_for("the file", |o| has_node(o, "ListBoxOption \"a.txt\""));
    lapce.click_node("ListBoxOption \"a.txt\"");
    lapce.settle();
    turn_on(&mut lapce);
    lapce.focus_editor();
    // The first one names the next file, if the caret is not on the only change before.
    for _ in 0..3 {
        press(&mut lapce, "J");
        if has_node(&lapce.snapshot(), "Tab \"b.txt\"") {
            break;
        }
    }
    lapce.wait_until_app("the text of the index", |lapce| {
        read_first_tab(lapce, |tab| {
            tab.main_split.active_diff().is_some_and(|diff| {
                let texts = [&diff.left, &diff.right].map(|side| side.text());
                texts.map(|text| text.to_string()) == ["alpha\n", "changed\n"]
            })
        })
    });
}

fn is_list_in_keys(lapce: &Lapce) -> bool {
    lapce_focus(lapce) == Focus::Panel(PanelKind::Review)
}

/// Review with two files, the first of which was clicked in the list.
fn with_a_click_in_the_list() -> Lapce {
    let mut lapce = start(files(&["a.txt", "b.txt"], &[]));
    resized_window_layout(&mut lapce, 1200, 900);
    press_the_button(&mut lapce);
    wait_for_the_answer(&mut lapce);
    click_in_the_list(&mut lapce, "a.txt");
    lapce
}

fn click_in_the_list(lapce: &mut Lapce, name: &'static str) {
    // It is no double click with the one before.
    pass_time(lapce, 1000);
    lapce.click_node(&format!("ListBoxOption \"{name}\""));
    wait_for_kind(lapce, name, true);
    lapce.settle();
    assert!(is_list_in_keys(lapce));
}

pub fn the_list_of_files_has_its_keys_until_one_goes_into_the_text() {
    let mut lapce = with_a_click_in_the_list();
    let caret = seat(&lapce);
    assert_eq!(caret.line, 20);
    for key in ["h", "l", " ", "g"] {
        press(&mut lapce, key);
        assert!(is_list_in_keys(&lapce), "{key}");
        assert_eq!(seat(&lapce), caret, "{key}");
    }
    for (keys, name) in [
        ("j", "b.txt"),
        ("k", "a.txt"),
        ("G", "b.txt"),
        ("gg", "a.txt"),
        ("G", "b.txt"),
        ("gkg", "a.txt"),
        ("j", "b.txt"),
        // The second is the first of two again.
        ("gjg", "b.txt"),
        ("g", "a.txt"),
    ] {
        press(&mut lapce, keys);
        wait_for_kind(&mut lapce, name, true);
        lapce.settle();
        assert!(is_list_in_keys(&lapce), "{keys}");
    }
    for (key, name) in [
        ("ArrowDown", "b.txt"),
        ("ArrowDown", "b.txt"),
        ("ArrowUp", "a.txt"),
        ("ArrowUp", "a.txt"),
        ("End", "b.txt"),
        ("Home", "a.txt"),
    ] {
        lapce.press_key(key, &[]);
        wait_for_kind(&mut lapce, name, true);
        lapce.settle();
        assert!(is_list_in_keys(&lapce), "{key}");
    }
    lapce.press_key("Enter", &[]);
    lapce.settle();
    assert_eq!(lapce_focus(&lapce), Focus::Workbench);
    press(&mut lapce, "j");
    assert_eq!(seat(&lapce).line, 21);

    click_in_the_list(&mut lapce, "b.txt");
    pass_time(&mut lapce, 1000);
    for _ in 0..2 {
        lapce.click_node("ListBoxOption \"b.txt\"");
    }
    lapce.settle();
    assert_eq!(lapce_focus(&lapce), Focus::Workbench);
    press(&mut lapce, "j");
    assert_eq!(seat(&lapce).line, 21);
}

/// The step begins at the caret of the text, and the keys go along with it.
pub fn the_keys_of_changes_work_from_the_panel() {
    let mut lapce = with_a_click_in_the_list();
    wait_for_the_work(&mut lapce);
    for is_modal in [false, true] {
        set_modal(&mut lapce, is_modal);
        for (next, previous) in [("J", "K"), ("]c", "[c")] {
            press(&mut lapce, next);
            assert_eq!(seat(&lapce).line, 150, "{next}");
            assert_eq!(lapce_focus(&lapce), Focus::Workbench);
            click_in_the_list(&mut lapce, "a.txt");
            press(&mut lapce, previous);
            assert_eq!(seat(&lapce).line, 20, "{previous}");
            assert_eq!(lapce_focus(&lapce), Focus::Workbench);
            click_in_the_list(&mut lapce, "a.txt");
        }
        let view = |lapce: &Lapce| {
            read_first_tab(lapce, |tab| tab.common.diff_view.get_untracked())
        };
        press(&mut lapce, "s");
        assert_eq!(view(&lapce), DiffView::Unified);
        assert!(is_list_in_keys(&lapce));
        press(&mut lapce, "s");
        press(&mut lapce, "s");
        assert_eq!(view(&lapce), DiffView::SideBySide);
        assert!(is_list_in_keys(&lapce));
        press(&mut lapce, "c");
        assert!(is_open(&lapce), "modal {is_modal}");
        press(&mut lapce, "why");
        press_named(&mut lapce, "Escape");
        // It is the same comment the second time.
        assert_eq!(texts(&lapce), ["why".repeat(1 + usize::from(is_modal))]);
        click_in_the_list(&mut lapce, "a.txt");
        with_first_tab(&mut lapce, |tab| tab.common.commented.close());
    }
}

fn press_named(lapce: &mut Lapce, key: &str) {
    lapce.press_key(key, &[]);
    lapce.settle();
}

fn show_the_panel(lapce: &mut Lapce) {
    send(lapce, LapceWorkbenchCommand::ToggleReviewFocus);
    wait_for_the_answer(lapce);
    assert!(is_list_in_keys(lapce));
}

/// With review off the text can be edited.
pub fn keys_of_the_panel_type_nothing_with_review_off() {
    let mut lapce = start(files(&["a.txt", "b.txt"], &[]));
    resized_window_layout(&mut lapce, 1200, 900);
    show_the_panel(&mut lapce);
    click_in_the_list(&mut lapce, "a.txt");
    let before = active_editor_text(&lapce);
    for is_modal in [false, true] {
        set_modal(&mut lapce, is_modal);
        for (keys, name, line) in [
            ("J", "a.txt", 150),
            ("JJ", "b.txt", 20),
            ("]c", "b.txt", 150),
            ("[c", "b.txt", 20),
            ("KK", "a.txt", 150),
            ("K", "a.txt", 20),
        ] {
            press(&mut lapce, keys);
            wait_for_kind(&mut lapce, name, true);
            assert_eq!(seat(&lapce).line, line, "{keys}, modal {is_modal}");
            assert!(is_list_in_keys(&lapce), "{keys}, modal {is_modal}");
        }
        press(&mut lapce, "c");
        assert!(!is_open(&lapce));
        assert!(is_list_in_keys(&lapce));
        press(&mut lapce, "why");
        assert_eq!(active_editor_text(&lapce), before);
    }
}

pub fn a_key_of_changes_opens_a_file_of_the_list_while_none_is_in_front() {
    let mut lapce = start(files(&["a.txt", "b.txt"], &[]));
    resized_window_layout(&mut lapce, 1200, 900);
    show_the_panel(&mut lapce);
    for reviews in [false, true] {
        if reviews {
            turn_on(&mut lapce);
        }
        for has_settings in [false, true] {
            for (key, name, line) in [("J", "a.txt", 20), ("K", "b.txt", 150)] {
                if has_settings {
                    send(&mut lapce, LapceWorkbenchCommand::OpenSettings);
                    lapce.settle();
                }
                put_the_keys_in_the_list(&mut lapce);
                press(&mut lapce, key);
                wait_for_kind(&mut lapce, name, true);
                assert_eq!(seat(&lapce).line, line, "{key}, review {reviews}");
                let in_list = is_list_in_keys(&lapce);
                assert_eq!(in_list, !reviews, "{key}, review {reviews}");
                close_focused_editor(&mut lapce);
                if has_settings {
                    close_focused_editor(&mut lapce);
                }
            }
        }
    }
}

fn put_the_keys_in_the_list(lapce: &mut Lapce) {
    read_first_tab(lapce, |tab| {
        tab.common.focus.set(Focus::Panel(PanelKind::Review));
    });
    lapce.settle();
}

fn has_the_list_the_focus(lapce: &mut Lapce) -> bool {
    let outline = lapce.snapshot();
    let list = find_node(&outline, "ListBox \"Changed files\"");
    list.is_some_and(|list| list.contains("focused"))
}

/// The list is there only once the changes are told.
pub fn the_command_of_the_panel_gives_the_keys_to_the_list() {
    let mut lapce = start(files(&["a.txt", "b.txt"], &[]));
    show_the_panel(&mut lapce);
    assert!(has_the_list_the_focus(&mut lapce));
    let active = read_first_tab(&lapce, |tab| tab.main_split.active_path());
    assert_eq!(active, None);
    lapce.press_key("ArrowDown", &[]);
    wait_for_kind(&mut lapce, "b.txt", true);
    lapce.focus_editor();
    lapce.settle();
    assert!(!has_the_list_the_focus(&mut lapce));
    send(&mut lapce, LapceWorkbenchCommand::ToggleReviewFocus);
    lapce.settle();
    assert!(has_the_list_the_focus(&mut lapce));
    lapce.press_key("ArrowUp", &[]);
    wait_for_kind(&mut lapce, "a.txt", true);
}

pub fn a_double_click_on_a_row_that_opens_nothing_leaves_the_keys_in_the_list() {
    let fixture = files(&["a.txt"], &[]);
    let inner = fixture.workspace().join("inner");
    std::fs::create_dir(&inner).unwrap();
    git_in(&inner, &["init", "-q"]);
    std::fs::write(inner.join("x.txt"), "x\n").unwrap();
    git_in(&inner, &["add", "-A"]);
    git_in(&inner, &["commit", "-q", "-m", "one"]);
    let mut lapce = start(fixture);
    press_the_button(&mut lapce);
    wait_for_the_answer(&mut lapce);
    click_in_the_list(&mut lapce, "a.txt");
    pass_time(&mut lapce, 1000);
    for _ in 0..2 {
        lapce.click_node("ListBoxOption \"inner\"");
    }
    lapce.settle();
    assert!(is_list_in_keys(&lapce));
}

/// Tab comes to the list while no file is open: the keys are at its first row, and nothing opens.
pub fn the_keys_of_the_list_begin_at_its_first_file() {
    let mut lapce = start(files(&["a.txt", "b.txt"], &[]));
    press_the_button(&mut lapce);
    wait_for_the_answer(&mut lapce);
    let active = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| tab.main_split.active_path().is_some())
    };
    tab_to_the_files(&mut lapce);
    lapce.press_key("ArrowUp", &[]);
    lapce.settle();
    assert!(!active(&lapce));
    lapce.press_key("ArrowDown", &[]);
    wait_for_kind(&mut lapce, "b.txt", true);
    lapce.settle();
    assert!(is_list_in_keys(&lapce));

    close_focused_editor(&mut lapce);
    lapce.settle();
    assert!(!active(&lapce));
    tab_to_the_files(&mut lapce);
    // They are still at the row that they had come to.
    lapce.press_key("Enter", &[]);
    wait_for_kind(&mut lapce, "b.txt", true);
    assert_eq!(lapce_focus(&lapce), Focus::Workbench);
}

fn tab_to_the_files(lapce: &mut Lapce) {
    read_first_tab(lapce, |tab| {
        tab.common.focus.set(Focus::Panel(PanelKind::Review));
    });
    lapce.settle();
    for _ in 0..12 {
        if has_the_list_the_focus(lapce) {
            return;
        }
        lapce.press_key("Tab", &[]);
        lapce.settle();
    }
    panic!("Tab does not reach the list: {}", lapce.snapshot());
}

/// A name in a row would take the keys for itself, and then Enter as a click on it.
pub fn a_press_on_a_name_gives_the_keys_to_the_list() {
    let mut lapce = with_a_click_in_the_list();
    for name in ["b.txt", "a.txt"] {
        pass_time(&mut lapce, 1000);
        let (x, y, _, height) =
            lapce.node_bounds(&format!("ListBoxOption \"{name}\""));
        // Past the icon.
        lapce.click_at(x + 40.0, y + height / 2.0);
        wait_for_kind(&mut lapce, name, true);
        assert!(has_the_list_the_focus(&mut lapce), "{}", lapce.snapshot());
    }
    lapce.press_key("ArrowDown", &[]);
    wait_for_kind(&mut lapce, "b.txt", true);
    lapce.press_key("Enter", &[]);
    lapce.settle();
    wait_for_kind(&mut lapce, "b.txt", true);
    assert_eq!(lapce_focus(&lapce), Focus::Workbench);
}

/// With review off the second one would type into the text.
pub fn shift_c_from_the_panel_stays_there_with_review_off() {
    let mut lapce = with_a_click_in_the_list();
    wait_for_the_work(&mut lapce);
    for name in ["a.txt", "b.txt"] {
        click_in_the_list(&mut lapce, name);
        press(&mut lapce, "c");
        press(&mut lapce, "why");
        press_named(&mut lapce, "Escape");
    }
    turn_off(&mut lapce);
    show_the_panel(&mut lapce);
    click_in_the_list(&mut lapce, "a.txt");
    let before = active_editor_text(&lapce);
    click_in_the_list(&mut lapce, "b.txt");
    for name in ["a.txt", "b.txt", "a.txt"] {
        press(&mut lapce, "C");
        wait_for_kind(&mut lapce, name, true);
        assert!(is_list_in_keys(&lapce), "{name}");
    }
    // The list of the comments keeps them too.
    click_in_the_list(&mut lapce, "b.txt");
    let comments = "ListBox \"Comments\"";
    lapce.press_key("Tab", &["shift"]);
    lapce.settle();
    let has_them = |lapce: &mut Lapce| {
        let outline = lapce.snapshot();
        find_node(&outline, comments).is_some_and(|of| of.contains("focused"))
    };
    assert!(has_them(&mut lapce), "{}", lapce.snapshot());
    press(&mut lapce, "C");
    wait_for_kind(&mut lapce, "a.txt", true);
    assert!(has_them(&mut lapce), "{}", lapce.snapshot());
    click_in_the_list(&mut lapce, "a.txt");
    assert_eq!(active_editor_text(&lapce), before);
}

/// Each goes to its panel, and hides it from there.
#[track_caller]
fn both_keys_lead_there(lapce: &mut Lapce, from: &str) {
    let command = if cfg!(target_os = "macos") {
        "meta"
    } else {
        "ctrl"
    };
    let before = lapce_focus(lapce);
    for (key, kind) in [("r", PanelKind::Review), ("b", PanelKind::Branches)] {
        lapce.press_key(key, &[command, "shift"]);
        lapce.settle();
        assert_eq!(lapce_focus(lapce), Focus::Panel(kind), "{from}: {key}");
        assert!(!is_on(lapce));
        lapce.press_key(key, &[command, "shift"]);
        lapce.settle();
        assert_eq!(lapce_focus(lapce), Focus::Workbench, "{from}: {key}");
        let before = before.clone();
        with_first_tab(lapce, move |tab| tab.common.focus.set(before));
    }
}

pub fn two_keys_go_to_the_review_and_to_the_branches() {
    let mut lapce = start(files(&["a.txt"], &[]));
    open_confirmed(&mut lapce, "a.txt");
    both_keys_lead_there(&mut lapce, "a text");
    with_first_tab(&mut lapce, |tab| tab.show_panel(PanelKind::Terminal));
    lapce.settle();
    both_keys_lead_there(&mut lapce, "a terminal");
}

pub fn two_keys_go_to_the_review_and_to_the_branches_from_vims_modes() {
    let fixture = files(&["a.txt"], &[]).settings("[core]\nmodal = true\n");
    let mut lapce = start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    let modes = [
        ("", Mode::Normal),
        ("v", Mode::Visual(VisualMode::Normal)),
        ("i", Mode::Insert),
    ];
    for (keys, mode) in modes {
        lapce.type_keys(keys);
        lapce.settle();
        let now = read_first_tab(&lapce, |tab| {
            active(tab).cursor().with_untracked(Cursor::get_mode)
        });
        assert_eq!(now, mode);
        both_keys_lead_there(&mut lapce, &format!("{mode:?}"));
        lapce.press_key("Escape", &[]);
        lapce.settle();
    }
    assert_eq!(active_editor_text(&lapce), text("a.txt", true));
}
