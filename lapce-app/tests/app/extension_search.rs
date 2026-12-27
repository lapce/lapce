//! The field that searches the extensions.

use lapce_app::{panel::kind::PanelKind, window_tab::Focus};

use crate::{
    driver::{Fixture, Lapce, has_node, nodes},
    tests::{lapce_focus, move_pointer, read_first_tab, with_first_tab},
};

const IN_THE_SEARCH: Focus = Focus::Panel(PanelKind::Plugin);
const NODE: &str = "TextInput \"Search extensions\"";

/// Lapce with an editor and the extensions open, and where their search is.
fn with_search(fixture: Fixture) -> (Lapce, (f64, f64, f64, f64)) {
    let mut lapce = Lapce::start(fixture.file("kept.txt", "kept\n"));
    lapce.wait_for("the explorer lists kept.txt", |o| {
        has_node(o, "Label value=\"kept.txt\"")
    });
    lapce.click_node("Label value=\"kept.txt\"");
    lapce.settle();
    lapce.click_panel_switcher("Plugins");
    lapce.settle();
    let search = lapce.node_bounds(NODE);
    (lapce, search)
}

fn click_the_search(lapce: &mut Lapce, (x, y, w, h): (f64, f64, f64, f64)) {
    lapce.click_at(x + w / 2.0, y + h / 2.0);
    lapce.settle();
}

fn query(lapce: &Lapce) -> String {
    read_first_tab(lapce, |tab| {
        use floem::reactive::SignalGet;
        tab.plugin.available.query.get_untracked()
    })
}

fn focused(lapce: &mut Lapce) -> Option<String> {
    lapce.settle();
    let outline = lapce.snapshot();
    let node = nodes(&outline).find(|node| node.contains(" focused"));
    node.map(str::to_string)
}

#[track_caller]
fn search_has_the_focus(lapce: &mut Lapce, after: &str) {
    let node = focused(lapce);
    let is_search = node.as_ref().is_some_and(|node| node.starts_with(NODE));
    assert!(is_search, "floem's focus after {after}: {node:?}");
    assert_eq!(
        lapce_focus(lapce),
        IN_THE_SEARCH,
        "Lapce's focus after {after}"
    );
}

pub fn the_extension_search_and_lapce_agree_on_the_focus() {
    let (mut lapce, search) = with_search(Fixture::new());
    lapce.focus_editor();
    assert_eq!(lapce_focus(&lapce), Focus::Workbench);
    click_the_search(&mut lapce, search);
    search_has_the_focus(&mut lapce, "a click");
    lapce.type_keys("a");
    lapce.focus_editor();
    assert_eq!(lapce_focus(&lapce), Focus::Workbench);
    lapce.type_keys("b");
    lapce.settle();
    assert_eq!(query(&lapce), "a");
    assert_eq!(lapce.document_text("kept.txt").as_deref(), Some("kept\nb"));
    with_first_tab(&mut lapce, |tab| tab.show_panel(PanelKind::Plugin));
    search_has_the_focus(&mut lapce, "the panel is shown");
    lapce.press_key("Escape", &[]);
    search_has_the_focus(&mut lapce, "Escape");
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    assert_eq!(lapce_focus(&lapce), Focus::Palette);
    lapce.press_key("Escape", &[]);
    search_has_the_focus(&mut lapce, "a palette");
    lapce.press_key("Enter", &[]);
    lapce.type_keys("c");
    search_has_the_focus(&mut lapce, "Enter");
    assert_eq!(query(&lapce), "ac");
}

pub fn the_extension_search_is_edited_by_keys_pointer_and_clipboard() {
    let (mut lapce, (x, y, w, h)) = with_search(Fixture::new());
    click_the_search(&mut lapce, (x, y, w, h));
    lapce.type_text("first second");
    lapce.settle();
    let (at, row) = (x + 20.0, y + h / 2.0);
    lapce.click_at(at, row);
    lapce.click_at(at, row);
    lapce.settle();
    lapce.type_text("1st");
    lapce.settle();
    assert_eq!(query(&lapce), "1st second");

    lapce.pointer_down("primary", x + w - 20.0, row);
    move_pointer(&lapce, x + w / 2.0, row);
    move_pointer(&lapce, x + 2.0, row);
    lapce.pointer_up("primary", x + 2.0, row);
    read_first_tab(&lapce, |_| {
        floem::Clipboard::set_contents("theme".to_string()).unwrap()
    });
    lapce.press_command_key("v", &[]);
    lapce.settle();
    assert_eq!(query(&lapce), "theme");
    lapce.press_command_key("z", &[]);
    lapce.settle();
    assert_eq!(query(&lapce), "1st second");
}

/// What an input method writes is no key, so no shortcut is found by it.
pub fn an_input_method_writes_in_the_extension_search_and_the_editor_has_its_own_after_it()
 {
    use winit::event::Ime;
    let (mut lapce, search) = with_search(
        Fixture::new()
            .keymaps("[[keymaps]]\nkey = \"â\"\ncommand = \"palette.command\"\n"),
    );
    click_the_search(&mut lapce, search);
    lapce.send_ime(Ime::Preedit("ni".to_string(), Some((2, 2))));
    lapce.settle();
    assert_eq!(query(&lapce), "", "while it is written");
    lapce.send_ime(Ime::Commit("你好".to_string()));
    lapce.settle();
    assert_eq!(query(&lapce), "你好");
    lapce.focus_editor();
    lapce.press_physical_key("Backquote", "de", "linux", &[]);
    lapce.press_physical_key("KeyA", "de", "linux", &[]);
    lapce.settle();
    assert_eq!(lapce_focus(&lapce), Focus::Workbench);
    assert_eq!(lapce.document_text("kept.txt").as_deref(), Some("kept\nâ"));
}

pub fn a_shortcut_of_two_keys_works_in_the_extension_search() {
    let command = if cfg!(target_os = "macos") {
        "meta"
    } else {
        "ctrl"
    };
    let (mut lapce, search) = with_search(Fixture::new().keymaps(&format!(
        "[[keymaps]]\nkey = \"{command}+k q\"\ncommand = \"palette.command\"\n"
    )));
    click_the_search(&mut lapce, search);
    lapce.press_command_key("k", &[]);
    lapce.press_key("x", &[]);
    lapce.settle();
    assert_eq!(query(&lapce), "x", "a key that ends the shortcut");
    lapce.press_command_key("k", &[]);
    lapce.press_key("q", &[]);
    lapce.settle();
    assert_eq!(lapce_focus(&lapce), Focus::Palette);
    assert_eq!(query(&lapce), "x");
}

/// Nothing in the panel has the focus by the keyboard yet.
pub fn tab_leaves_the_focus_in_the_extension_search() {
    let (mut lapce, search) = with_search(Fixture::new());
    click_the_search(&mut lapce, search);
    for held in [&[][..], &["shift"]] {
        lapce.press_key("Tab", held);
        search_has_the_focus(&mut lapce, "Tab");
    }
    assert_eq!(query(&lapce), "");
}

pub fn a_click_beside_the_extension_search_leaves_the_keys_to_it() {
    let (mut lapce, search) = with_search(Fixture::new());
    click_the_search(&mut lapce, search);
    for text in ["a", "aa"] {
        lapce.click_node("Label value=\"Installed\"");
        lapce.type_keys("a");
        lapce.settle();
        assert_eq!(query(&lapce), text);
        search_has_the_focus(&mut lapce, "a click on the heading");
    }
    for _ in ["folded", "unfolded"] {
        lapce.click_node("Label value=\"Available\"");
        lapce.settle();
    }
    lapce.type_keys("b");
    lapce.settle();
    assert_eq!(query(&lapce), "aab");
    search_has_the_focus(&mut lapce, "it was folded away");
}

pub fn a_right_click_in_the_extension_search_shows_its_menu() {
    use floem::menu::items::MenuItemKind;
    let (mut lapce, search) = with_search(Fixture::new());
    let (x, y, w, h) = search;
    lapce.click_at_with("secondary", x + w / 2.0, y + h / 2.0);
    lapce.settle();
    let items = lapce.with_headless(|lapce| {
        let window = lapce.app.windows()[0];
        let menu = lapce.app.context_menu(window).expect("a menu");
        let text = |item: &MenuItemKind| match item {
            MenuItemKind::MenuItem(item) => item.text(),
            _ => "-".to_string(),
        };
        menu.items().iter().map(text).collect::<Vec<_>>()
    });
    assert_eq!(items, ["Cut", "Copy", "Paste", "-", "Command Palette"]);
    search_has_the_focus(&mut lapce, "a right click");
}
