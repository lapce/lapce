//! Where an input method gets the keys: in what takes text alone.

use floem::reactive::{SignalGet, SignalUpdate};
use lapce_app::{
    command::LapceWorkbenchCommand, panel::kind::PanelKind, window_tab::Focus,
};

use crate::{
    driver::{Fixture, Lapce, node_id, nodes},
    tests::{lapce_focus, open_confirmed, read_first_tab, resized_window_layout},
};

fn is_on(lapce: &Lapce) -> bool {
    read_first_tab(lapce, |tab| {
        tab.common.window_common.ime_allowed.get_untracked()
    })
}

fn start_in_the_explorer() -> Lapce {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    open_confirmed(&mut lapce, "a.txt");
    assert!(is_on(&lapce), "in the editor");
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    read_first_tab(&lapce, |tab| {
        tab.common.focus.set(Focus::Panel(PanelKind::FileExplorer))
    });
    lapce.settle();
    lapce
}

pub fn an_input_method_is_off_in_the_file_explorer_after_a_palette_too() {
    let mut lapce = start_in_the_explorer();
    assert!(!is_on(&lapce), "in the list of files");
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    assert!(is_on(&lapce), "in the palette");
    lapce.press_key("Escape", &[]);
    lapce.settle();
    let explorer = Focus::Panel(PanelKind::FileExplorer);
    assert_eq!(lapce_focus(&lapce), explorer);
    assert!(!is_on(&lapce), "in the list again");
    lapce.focus_editor();
    assert!(is_on(&lapce), "in the editor again");
}

pub fn an_input_method_is_on_in_the_name_of_a_file_in_the_explorer() {
    let mut lapce = start_in_the_explorer();
    read_first_tab(&lapce, |tab| {
        tab.run_workbench_command(LapceWorkbenchCommand::FileExplorerRename, None)
    });
    lapce.settle();
    lapce.type_keys("b");
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(outline.contains("\"Rename\""), "{outline}");
    assert!(is_on(&lapce), "in the name");
    lapce.press_key("Escape", &[]);
    lapce.settle();
    assert!(!is_on(&lapce), "in the list again");
}

pub fn an_input_method_is_on_in_the_fields_of_the_settings_alone() {
    let mut lapce = Lapce::start(Fixture::new());
    resized_window_layout(&mut lapce, 1200, 900);
    lapce.run_command("Open Settings");
    let outline = lapce.snapshot();
    let search = nodes(&outline).find(|node| {
        node.starts_with("TextInput") && node.contains("Search Settings")
    });
    let search = search.and_then(node_id);
    lapce.click(search.unwrap_or_else(|| panic!("{outline}")));
    lapce.settle();
    assert!(is_on(&lapce), "in the search");
    let list = "ComboBox \"Core: Color Theme\"";
    lapce.scroll_into_view(list);
    lapce.settle();
    lapce.click_node(list);
    lapce.settle();
    assert_eq!(lapce_focus(&lapce), Focus::Workbench);
    assert!(!is_on(&lapce), "in a list to pick from");
}
