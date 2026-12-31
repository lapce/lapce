//! The entries of the window menu's Edit menu, which edit what has the focus.

use std::cell::{Cell, RefCell};

use floem::{
    HasViewId, ViewId,
    menu::items::{MenuItemKind, Submenu},
    views::{Decorators, Empty},
    window::Window,
};
use lapce_app::{
    app::EDIT_MENU, command::InternalCommand, title::edit_what_has_the_focus,
};
use lapce_core::command::EditCommand;

use crate::{
    driver::{Fixture, Lapce, has_node, nodes},
    terminal,
    tests::{open_confirmed, read_first_tab, terminals, with_first_tab},
};

fn names(menu: &Submenu) -> Vec<String> {
    menu.items()
        .iter()
        .map(|item| match item {
            MenuItemKind::MenuItem(item) => item.text(),
            _ => "-".to_string(),
        })
        .collect()
}

/// Does what the entry `name` of the window's Edit menu does. Off macOS the menu is under a button
/// in the title, and a click there must not take the focus from what is edited.
#[track_caller]
fn choose(lapce: &mut Lapce, name: &str) {
    let is_in_the_title = cfg!(not(target_os = "macos"));
    if is_in_the_title {
        lapce.click_at(51.0, 18.0);
        lapce.settle();
    }
    let entries = lapce.with_headless(move |lapce| {
        let window = lapce.app.windows()[0];
        let menu = if is_in_the_title {
            lapce.app.context_menu(window)
        } else {
            lapce.app.window_menu(window)
        };
        let items = menu.expect("a menu").items();
        let edit = items.into_iter().find_map(|item| match item {
            MenuItemKind::Submenu(menu) if menu.text() == "Edit" => Some(menu),
            _ => None,
        });
        names(&edit.expect("an Edit menu"))
    });
    // A new entry comes into the table, or here if it does not act on the focus.
    let mut known: Vec<_> = EDIT_MENU.iter().map(|(name, _)| *name).collect();
    known.insert(3, "-");
    known.extend(["-", "Find"]);
    assert_eq!(entries, known);
    let entry = EDIT_MENU.into_iter().find(|entry| entry.0 == name);
    let (_, command) = entry.expect("an entry that edits");
    with_first_tab(lapce, |tab| {
        let command = InternalCommand::EditInFocus { command };
        tab.common.internal_command.send(command);
    });
    lapce.settle();
}

pub fn set_clipboard(lapce: &Lapce, text: &'static str) {
    read_first_tab(lapce, move |_| {
        floem::Clipboard::set_contents(text.to_string()).unwrap()
    });
}

pub fn clipboard(lapce: &Lapce) -> String {
    read_first_tab(lapce, |_| floem::Clipboard::get_contents().unwrap())
}

/// Lapce with `kept.txt` open and its editor focused.
fn with_file(fixture: Fixture) -> Lapce {
    let mut lapce = Lapce::start(fixture.file("kept.txt", "kept\n"));
    lapce.wait_for("the explorer lists kept.txt", |o| {
        has_node(o, "Label value=\"kept.txt\"")
    });
    lapce.click_node("Label value=\"kept.txt\"");
    lapce.settle();
    lapce.focus_editor();
    lapce
}

fn focused(lapce: &mut Lapce) -> String {
    lapce.settle();
    let outline = lapce.snapshot();
    let node = nodes(&outline).find(|node| node.contains(" focused"));
    node.unwrap_or_default().to_string()
}

#[track_caller]
fn assert_file_unchanged(lapce: &Lapce, after: &str) {
    let text = lapce.document_text("kept.txt");
    assert_eq!(text.as_deref(), Some("kept\n"), "the file after {after}");
}

/// Every entry in the field `node`, which has the focus.
#[track_caller]
fn every_entry_edits(mut lapce: Lapce, node: &str) {
    let shows = |lapce: &mut Lapce, text: &str, after: &str| {
        let focused = focused(lapce);
        assert!(
            focused.starts_with(node),
            "the focus after {after}: {focused}"
        );
        let has_text = if text.is_empty() {
            !focused.contains("value=\"o") && !focused.contains("value=\"p")
        } else {
            focused.contains(&format!("value=\"{text}\""))
        };
        assert!(has_text, "{after}: {focused}");
        assert_file_unchanged(lapce, after);
    };
    lapce.press_command_key("a", &[]);
    lapce.type_keys("one");
    shows(&mut lapce, "one", "typing");
    set_clipboard(&lapce, "pasted");
    choose(&mut lapce, "Paste");
    shows(&mut lapce, "onepasted", "Paste");
    choose(&mut lapce, "Undo");
    shows(&mut lapce, "one", "Undo");
    choose(&mut lapce, "Redo");
    shows(&mut lapce, "onepasted", "Redo");
    lapce.press_command_key("a", &[]);
    choose(&mut lapce, "Copy");
    shows(&mut lapce, "onepasted", "Copy");
    assert_eq!(clipboard(&lapce), "onepasted");
    set_clipboard(&lapce, "before");
    choose(&mut lapce, "Cut");
    shows(&mut lapce, "", "Cut");
    assert_eq!(clipboard(&lapce), "onepasted");
}

pub fn the_edit_menu_edits_the_editor() {
    let mut lapce = with_file(Fixture::new());
    lapce.press_command_key("a", &[]);
    let text = |lapce: &Lapce| lapce.document_text("kept.txt").unwrap();
    choose(&mut lapce, "Cut");
    assert_eq!(
        (text(&lapce), clipboard(&lapce)),
        (String::new(), "kept\n".into())
    );
    choose(&mut lapce, "Undo");
    assert_eq!(text(&lapce), "kept\n");
    choose(&mut lapce, "Redo");
    assert_eq!(text(&lapce), "");
    set_clipboard(&lapce, "pasted");
    choose(&mut lapce, "Paste");
    assert_eq!(text(&lapce), "pasted");
    lapce.press_command_key("a", &[]);
    set_clipboard(&lapce, "before");
    choose(&mut lapce, "Copy");
    assert_eq!(
        (text(&lapce), clipboard(&lapce)),
        ("pasted".into(), "pasted".into())
    );
}

pub fn the_edit_menu_edits_the_commit_message() {
    let mut lapce = with_file(
        Fixture::new()
            .file("changed.txt", "before\n")
            .git("main", &[("changed.txt", "after\n")]),
    );
    lapce.open_source_control();
    lapce.click_node("MultilineTextInput \"Commit Message\"");
    every_entry_edits(lapce, "MultilineTextInput \"Commit Message\"");
}

pub fn the_edit_menu_edits_the_extension_search() {
    let mut lapce = with_file(Fixture::new());
    lapce.click_panel_switcher("Plugins");
    lapce.click_node("TextInput \"Search extensions\"");
    every_entry_edits(lapce, "TextInput \"Search extensions\"");
}

pub fn the_edit_menu_edits_the_global_search() {
    let mut lapce = with_file(Fixture::new());
    lapce.click_panel_switcher("Search");
    lapce.click_node("TextInput \"Search\"");
    every_entry_edits(lapce, "TextInput \"Search\"");
}

pub fn the_edit_menu_edits_the_palette() {
    let mut lapce = with_file(Fixture::new());
    lapce.press_command_key("p", &[]);
    every_entry_edits(lapce, "TextInput");
}

pub fn the_edit_menu_edits_find() {
    let mut lapce = with_file(Fixture::new());
    lapce.press_command_key("f", &[]);
    every_entry_edits(lapce, "TextInput \"Find\"");
}

pub fn the_edit_menu_edits_replace() {
    let mut lapce = with_file(Fixture::new());
    lapce.press_command_key("f", &[]);
    lapce.settle();
    lapce.click_node("Button \"Toggle Replace\"");
    lapce.settle();
    lapce.press_key("Tab", &[]);
    every_entry_edits(lapce, "TextInput \"Replace\"");
}

/// The file is in a split beside the settings, and so the last editor that was active.
pub fn the_edit_menu_edits_a_settings_field() {
    let mut lapce = with_file(Fixture::new());
    lapce.run_command("Split Vertical");
    lapce.run_command("Open Settings");
    lapce.click_node("TextInput \"Search Settings\"");
    every_entry_edits(lapce, "TextInput \"Search Settings\"");
}

/// The menu in the title takes the focus for a moment, which ends the naming.
#[cfg(target_os = "macos")]
pub fn the_edit_menu_edits_a_name_in_the_explorer() {
    let mut lapce = with_file(Fixture::new());
    lapce.run_command("Toggle File Explorer Focus");
    lapce.press_key("F2", &[]);
    every_entry_edits(lapce, "TextInput \"Rename\"");
}

pub fn the_edit_menu_pastes_into_the_terminal() {
    let mut lapce = with_file(Fixture::new());
    let id = terminals(&lapce).0[0][0];
    lapce.focus_editor();
    lapce.press_command_key("a", &[]);
    lapce.focus_terminal();
    set_clipboard(&lapce, "pasted");
    choose(&mut lapce, "Copy");
    assert_eq!(clipboard(&lapce), "pasted", "nothing is selected there");
    choose(&mut lapce, "Paste");
    lapce.wait_until_app("the shell shows what is pasted", move |lapce| {
        terminal::text(lapce, id).contains("pasted")
    });
    for entry in ["Cut", "Undo", "Redo"] {
        choose(&mut lapce, entry);
        assert_eq!(clipboard(&lapce), "pasted", "{entry}");
    }
    assert_file_unchanged(&lapce, "the entries in the terminal");
}

/// The file's text is selected, so that every entry could change it.
pub fn the_edit_menu_does_nothing_where_no_text_has_the_focus() {
    let mut lapce = with_file(
        Fixture::new()
            .file("changed.txt", "before\n")
            .git("main", &[("changed.txt", "after\n")]),
    );
    lapce.press_command_key("a", &[]);
    lapce.run_command("Toggle File Explorer Focus");
    set_clipboard(&lapce, "pasted");
    let nothing_changes = |lapce: &mut Lapce, place: &str| {
        for (entry, _) in EDIT_MENU {
            choose(lapce, entry);
            assert_file_unchanged(lapce, &format!("{entry} in {place}"));
            assert_eq!(clipboard(lapce), "pasted", "{entry} in {place}");
        }
    };
    nothing_changes(&mut lapce, "the explorer");
    lapce.open_source_control();
    lapce.click_node("MultilineTextInput \"Commit Message\"");
    lapce.press_key("Tab", &[]);
    let beside = focused(&mut lapce);
    assert!(!beside.contains("Commit Message"), "{beside}");
    nothing_changes(&mut lapce, "a control beside the commit message");
    let message = crate::tests::commit_message(&lapce);
    assert_eq!(message, "");
    // A press on the title closes the popup.
    if cfg!(target_os = "macos") {
        lapce.run_command("About Lapce");
        nothing_changes(&mut lapce, "the about popup");
    }
}

/// The view that had the focus is gone, with nothing to tell that it lost it.
pub fn the_edit_menu_edits_the_editor_after_a_field_is_closed() {
    let mut lapce = with_file(Fixture::new());
    open_confirmed(&mut lapce, "kept.txt");
    set_clipboard(&lapce, "pasted");
    let edits_the_editor = |lapce: &mut Lapce, after: &str| {
        lapce.focus_editor();
        let editor = focused(lapce);
        assert!(
            editor.starts_with("MultilineTextInput"),
            "{after}: {editor}"
        );
        lapce.press_command_key("a", &[]);
        choose(lapce, "Paste");
        let text = lapce.document_text("kept.txt");
        assert_eq!(text.as_deref(), Some("pasted"), "{after}");
        choose(lapce, "Undo");
        assert_file_unchanged(lapce, after);
    };
    lapce.run_command("Open Settings");
    lapce.click_node("TextInput \"Search Settings\"");
    with_first_tab(&mut lapce, |tab| {
        tab.main_split.editor_tab_child_close_active();
    });
    edits_the_editor(&mut lapce, "the settings");
    lapce.click_panel_switcher("Plugins");
    lapce.click_node("TextInput \"Search extensions\"");
    lapce.open_file_explorer();
    edits_the_editor(&mut lapce, "the extensions");
}

/// On Linux the menu in the title is a view that takes the focus as it opens. A headless window
/// shows none, so another view takes it here.
pub fn the_menu_in_the_title_edits_the_field_it_took_the_focus_from() {
    type Edit = Box<dyn Fn(EditCommand)>;
    thread_local! {
        static EDIT: RefCell<Option<Edit>> = const { RefCell::new(None) };
        static MENU: Cell<Option<ViewId>> = const { Cell::new(None) };
    }
    let mut lapce = with_file(
        Fixture::new()
            .file("changed.txt", "before\n")
            .git("main", &[("changed.txt", "after\n")]),
    );
    let pastes = |lapce: &mut Lapce, node: &str| {
        lapce.click_node(node);
        lapce.type_keys("one");
        set_clipboard(lapce, "pasted");
        with_first_tab(lapce, |tab| {
            let edit = edit_what_has_the_focus(&tab.common);
            EDIT.set(Some(Box::new(edit)));
            let menu = Window::current().add_overlay(|| {
                let menu = Empty::new().style(|s| s.size(9.0, 9.0).focusable());
                menu.view_id().request_focus();
                menu
            });
            MENU.set(menu);
        });
        let menu = focused(lapce);
        assert!(!menu.starts_with(node), "the focus in the menu: {menu}");
        with_first_tab(lapce, |_| {
            Window::current().remove_overlay(MENU.take().unwrap());
            EDIT.take().unwrap()(EditCommand::ClipboardPaste)
        });
        lapce.settle();
        lapce.type_keys("d");
        let field = focused(lapce);
        assert!(
            field.starts_with(node) && field.contains("value=\"onepastedd\""),
            "{node}: {field}"
        );
        assert_file_unchanged(lapce, node);
    };
    lapce.open_source_control();
    pastes(&mut lapce, "MultilineTextInput \"Commit Message\"");
    lapce.click_panel_switcher("Plugins");
    pastes(&mut lapce, "TextInput \"Search extensions\"");
    lapce.focus_editor();
    lapce.run_command("Split Vertical");
    lapce.run_command("Open Settings");
    pastes(&mut lapce, "TextInput \"Search Settings\"");
}

pub fn the_edit_menu_does_nothing_behind_an_alert() {
    let mut lapce = with_file(Fixture::new());
    lapce.press_command_key("a", &[]);
    set_clipboard(&lapce, "pasted");
    with_first_tab(&mut lapce, |tab| {
        tab.common
            .internal_command
            .send(InternalCommand::ShowAlert {
                title: "An alert".to_string(),
                msg: String::new(),
                buttons: Vec::new(),
                is_warning: true,
            });
    });
    lapce.settle();
    for command in [EditCommand::ClipboardPaste, EditCommand::ClipboardCut] {
        with_first_tab(&mut lapce, move |tab| tab.edit_in_focus(command));
        lapce.settle();
        assert_file_unchanged(&lapce, "an entry behind an alert");
    }
    assert_eq!(clipboard(&lapce), "pasted");
}
