//! The field for the commit's message.

use lapce_app::{panel::kind::PanelKind, window_tab::Focus};

use crate::{
    driver::{Fixture, Lapce, has_node, nodes},
    tests::{
        commit_message, git_in, lapce_focus, move_pointer, read_first_tab,
        repository_to_commit_in, with_first_tab,
    },
};

const IN_THE_BOX: Focus = Focus::Panel(PanelKind::SourceControl);

/// Lapce with Source Control open, and where its box is.
fn with_box(fixture: Fixture) -> (Lapce, (f64, f64, f64, f64)) {
    let mut lapce = Lapce::start(
        fixture
            .file("kept.txt", "kept\n")
            .file("changed.txt", "before\n")
            .git("main", &[("changed.txt", "after\n")]),
    );
    lapce.wait_for("the explorer lists kept.txt", |o| {
        has_node(o, "Label value=\"kept.txt\"")
    });
    lapce.click_node("Label value=\"kept.txt\"");
    lapce.settle();
    lapce.open_source_control();
    lapce.settle();
    let the_box = lapce.node_bounds("MultilineTextInput \"Commit Message\"");
    (lapce, the_box)
}

fn click_the_box(lapce: &mut Lapce, (x, y, w, h): (f64, f64, f64, f64)) {
    lapce.click_at(x + w / 2.0, y + h / 2.0);
    lapce.settle();
}

#[track_caller]
fn box_has_the_focus(lapce: &mut Lapce, after: &str) {
    lapce.settle();
    let outline = lapce.snapshot();
    let focused = nodes(&outline).find(|node| node.contains(" focused"));
    let is_box = focused.is_some_and(|node| {
        node.starts_with("MultilineTextInput \"Commit Message\"")
    });
    assert!(is_box, "floem's focus after {after}: {focused:?}");
    assert_eq!(
        lapce_focus(lapce),
        IN_THE_BOX,
        "Lapce's focus after {after}"
    );
}

pub fn the_commit_box_and_lapce_agree_on_the_focus() {
    let (mut lapce, the_box) = with_box(Fixture::new());
    lapce.focus_editor();
    assert_eq!(lapce_focus(&lapce), Focus::Workbench);
    click_the_box(&mut lapce, the_box);
    box_has_the_focus(&mut lapce, "a click");
    lapce.type_keys("a");
    lapce.focus_editor();
    assert_eq!(lapce_focus(&lapce), Focus::Workbench);
    lapce.type_keys("b");
    lapce.settle();
    assert_eq!(commit_message(&lapce), "a");
    assert_eq!(lapce.document_text("kept.txt").as_deref(), Some("kept\nb"));
    with_first_tab(&mut lapce, |tab| tab.show_panel(PanelKind::SourceControl));
    box_has_the_focus(&mut lapce, "the panel is shown");
    lapce.press_key("Escape", &[]);
    box_has_the_focus(&mut lapce, "Escape");
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    assert_eq!(lapce_focus(&lapce), Focus::Palette);
    lapce.press_key("Escape", &[]);
    box_has_the_focus(&mut lapce, "a palette");
    lapce.type_keys("c");
    lapce.settle();
    assert_eq!(commit_message(&lapce), "ac");
}

/// Lapce sends keys to no view then: no editor is open.
pub fn typing_leaves_the_commit_box_with_lapces_focus() {
    let mut lapce =
        Lapce::start(Fixture::new().file("a.txt", "a\n").git("main", &[]));
    lapce.open_source_control();
    lapce.settle();
    let the_box = lapce.node_bounds("MultilineTextInput \"Commit Message\"");
    click_the_box(&mut lapce, the_box);
    lapce.type_keys("a");
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::SignalUpdate;
        tab.common.focus.set(Focus::Workbench);
    });
    lapce.settle();
    lapce.type_keys("b");
    lapce.settle();
    assert_eq!(commit_message(&lapce), "a");
}

pub fn a_shortcut_of_two_keys_works_in_the_commit_box() {
    let command = if cfg!(target_os = "macos") {
        "meta"
    } else {
        "ctrl"
    };
    let (mut lapce, the_box) = with_box(Fixture::new().keymaps(&format!(
        "[[keymaps]]\nkey = \"{command}+k q\"\ncommand = \"palette.command\"\n"
    )));
    click_the_box(&mut lapce, the_box);
    lapce.press_command_key("k", &[]);
    lapce.press_key("q", &[]);
    lapce.settle();
    assert_eq!(lapce_focus(&lapce), Focus::Palette);
    assert_eq!(commit_message(&lapce), "");
    lapce.press_key("Escape", &[]);
    lapce.settle();

    // A key that ends the shortcut is the box's, and the next shortcut is whole.
    lapce.press_command_key("k", &[]);
    lapce.press_key("x", &[]);
    lapce.settle();
    assert_eq!(commit_message(&lapce), "x");
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    assert_eq!(lapce_focus(&lapce), Focus::Palette);
}

pub fn the_commit_box_is_edited_by_pointer_and_clipboard() {
    let (mut lapce, (x, y, w, h)) = with_box(Fixture::new());
    click_the_box(&mut lapce, (x, y, w, h));
    lapce.type_text("first second");
    lapce.settle();
    let (at, row) = (x + 20.0, y + 14.0);
    lapce.click_at(at, row);
    lapce.click_at(at, row);
    lapce.settle();
    lapce.type_text("1st");
    lapce.settle();
    assert_eq!(commit_message(&lapce), "1st second");

    lapce.pointer_down("primary", x + w - 20.0, row);
    move_pointer(&lapce, x + w / 2.0, row);
    move_pointer(&lapce, x + 2.0, row);
    lapce.pointer_up("primary", x + 2.0, row);
    read_first_tab(&lapce, |_| {
        floem::Clipboard::set_contents("one\ntwo\n\nthree".to_string()).unwrap()
    });
    lapce.press_command_key("v", &[]);
    lapce.settle();
    assert_eq!(commit_message(&lapce), "one\ntwo\n\nthree");
    lapce.press_command_key("z", &[]);
    lapce.settle();
    assert_eq!(commit_message(&lapce), "1st second");
}

pub fn an_input_method_writes_in_the_commit_box() {
    use winit::event::Ime;
    let (mut lapce, the_box) = with_box(Fixture::new());
    click_the_box(&mut lapce, the_box);
    lapce.send_ime(Ime::Preedit("ni".to_string(), Some((2, 2))));
    lapce.settle();
    assert_eq!(commit_message(&lapce), "", "while it is written");
    lapce.send_ime(Ime::Commit("你好".to_string()));
    lapce.settle();
    assert_eq!(commit_message(&lapce), "你好");
    lapce.press_key("Backspace", &[]);
    lapce.settle();
    assert_eq!(commit_message(&lapce), "你");
}

pub fn a_letter_in_a_long_commit_message_costs_what_it_does_in_a_short_one() {
    let (mut lapce, the_box) = with_box(Fixture::new());
    click_the_box(&mut lapce, the_box);
    let mut cost = |lines: usize| {
        let text = "some words of a message\n".repeat(lines);
        with_first_tab(&mut lapce, move |tab| {
            use floem::reactive::SignalUpdate;
            tab.source_control.message.set(text);
        });
        lapce.settle();
        lapce.counts();
        lapce.type_text("a");
        lapce.settle();
        lapce.counts()
    };
    assert_eq!(cost(10), cost(1000));
}

/// What an input method writes is no key, so no shortcut is found by it.
pub fn an_editor_has_its_input_method_after_the_commit_box() {
    let (mut lapce, the_box) = with_box(
        Fixture::new()
            .keymaps("[[keymaps]]\nkey = \"â\"\ncommand = \"palette.command\"\n"),
    );
    lapce.focus_editor();
    let write = |lapce: &mut Lapce| {
        lapce.press_physical_key("Backquote", "de", "linux", &[]);
        lapce.press_physical_key("KeyA", "de", "linux", &[]);
        lapce.settle();
        (lapce_focus(lapce), lapce.document_text("kept.txt").unwrap())
    };
    let written = |text: &str| (Focus::Workbench, text.to_string());
    assert_eq!(write(&mut lapce), written("kept\nâ"));
    click_the_box(&mut lapce, the_box);
    lapce.focus_editor();
    assert_eq!(write(&mut lapce), written("kept\nââ"));
}

/// Vim's keys are no text, so an editor in normal mode has none.
pub fn an_editor_in_normal_mode_has_no_input_method_after_the_commit_box() {
    let (mut lapce, the_box) =
        with_box(Fixture::new().settings("[core]\nmodal = true\n"));
    lapce.focus_editor();
    lapce.type_keys("i    abc");
    lapce.press_key("Escape", &[]);
    click_the_box(&mut lapce, the_box);
    lapce.focus_editor();
    lapce.press_physical_key("Backquote", "de", "linux", &[]);
    lapce.press_physical_key("KeyX", "de", "linux", &[]);
    lapce.settle();
    let text = lapce.document_text("kept.txt");
    assert_eq!(text.as_deref(), Some("kept\n    bc"), "^ and x");
}

fn focused(lapce: &mut Lapce) -> String {
    lapce.settle();
    let outline = lapce.snapshot();
    let node = nodes(&outline).find(|node| node.contains(" focused"));
    node.expect("a view has the focus").to_string()
}

pub fn tab_goes_from_the_commit_box_to_commit_and_the_ticks_of_the_files_and_back() {
    let (mut lapce, the_box) = with_box(Fixture::new());
    click_the_box(&mut lapce, the_box);
    lapce.press_key("Tab", &[]);
    let commit = focused(&mut lapce);
    assert!(
        commit.starts_with("Button \"Commit\" value=\"Commit\" focused"),
        "{commit}"
    );
    lapce.press_key("Tab", &[]);
    let tick = focused(&mut lapce);
    assert!(tick.starts_with("CheckBox focused checked"), "{tick}");
    lapce.press_key("Space", &[]);
    let tick = focused(&mut lapce);
    assert!(tick.starts_with("CheckBox focused #"), "{tick}");
    lapce.press_key("Tab", &["shift"]);
    let commit = focused(&mut lapce);
    assert!(
        commit.starts_with("Button \"Commit\" value=\"Commit\" focused"),
        "{commit}"
    );
    lapce.press_key("Tab", &["shift"]);
    box_has_the_focus(&mut lapce, "Shift+Tab");
    assert_eq!(commit_message(&lapce), "");
}

fn commits_by_key(key: &str) {
    let mut lapce = Lapce::start(repository_to_commit_in());
    lapce.wait_for("the change mark", |o| {
        has_node(o, "Button \"Source Control\" value=\"main*\"")
    });
    lapce.open_source_control();
    lapce.settle();
    let the_box = lapce.node_bounds("MultilineTextInput \"Commit Message\"");
    click_the_box(&mut lapce, the_box);
    lapce.type_text("Mine");
    lapce.press_key("Tab", &[]);
    lapce.press_key(key, &[]);
    lapce.wait_for("no change mark", |o| {
        has_node(o, "Button \"Source Control\" value=\"main\"")
    });
    assert_eq!(commit_message(&lapce), "");
    let log = git_in(lapce.fixture.workspace(), &["log", "--format=%s"]);
    assert_eq!(log, "Mine\nfixture\n");
}

pub fn enter_on_commit_commits() {
    commits_by_key("Enter");
}

pub fn space_on_commit_commits() {
    commits_by_key("Space");
}

pub fn a_commit_message_is_there_after_a_restart_until_its_commit() {
    let typed = "First line\n\nand é";
    let mut lapce = Lapce::start(repository_to_commit_in());
    lapce.wait_for("the change mark", |o| {
        has_node(o, "Button \"Source Control\" value=\"main*\"")
    });
    with_first_tab(&mut lapce, move |tab| {
        use floem::reactive::SignalUpdate;
        tab.source_control.message.set(typed.to_string());
    });
    let restarted = |mut lapce: Lapce| {
        lapce.close_the_last_window_by_request();
        let fixture = lapce.fixture.clone();
        drop(lapce);
        let mut lapce = Lapce::start(fixture);
        lapce.settle();
        lapce
    };
    let mut lapce = restarted(lapce);
    assert_eq!(commit_message(&lapce), typed);
    lapce.wait_for("the change mark again", |o| {
        has_node(o, "Button \"Source Control\" value=\"main*\"")
    });
    with_first_tab(&mut lapce, |tab| tab.source_control.commit());
    lapce.wait_until_app("the commit", |lapce| commit_message(lapce).is_empty());
    assert_eq!(commit_message(&restarted(lapce)), "");
}

pub fn what_is_composed_in_the_commit_box_is_kept_by_a_quit() {
    use winit::event::Ime;
    let compose = |lapce: &mut Lapce, text: &str| {
        let end = text.len();
        lapce.send_ime(Ime::Preedit(text.to_string(), Some((end, end))));
        lapce.settle();
    };
    let restarted = |mut lapce: Lapce| {
        crate::quit::quit(&mut lapce);
        crate::quit::wait_ended(&mut lapce);
        crate::tests::restart(lapce)
    };
    let (mut lapce, the_box) = with_box(Fixture::new());
    click_the_box(&mut lapce, the_box);
    lapce.type_text("fix not");
    for _ in 0..3 {
        lapce.press_key("ArrowLeft", &["shift"]);
    }
    compose(&mut lapce, "n");
    compose(&mut lapce, "ni");
    let mut lapce = restarted(lapce);
    assert_eq!(commit_message(&lapce), "fix ni");

    // Letters that were dropped, and those of a text that has gone, are not.
    let the_box = lapce.node_bounds("MultilineTextInput \"Commit Message\"");
    click_the_box(&mut lapce, the_box);
    compose(&mut lapce, "hao");
    lapce.press_key("Escape", &[]);
    lapce.settle();
    let mut lapce = restarted(lapce);
    assert_eq!(commit_message(&lapce), "fix ni");
    let the_box = lapce.node_bounds("MultilineTextInput \"Commit Message\"");
    click_the_box(&mut lapce, the_box);
    compose(&mut lapce, "hao");
    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::SignalUpdate;
        tab.source_control.message.set(String::new());
    });
    lapce.settle();
    assert_eq!(commit_message(&restarted(lapce)), "");
}

/// floem gives its focus to a label that is clicked, which has no use for keys.
pub fn a_click_beside_the_commit_box_leaves_the_keys_to_it() {
    let mut lapce = Lapce::start(repository_to_commit_in());
    lapce.wait_for("the change mark", |o| {
        has_node(o, "Button \"Source Control\" value=\"main*\"")
    });
    lapce.open_source_control();
    lapce.settle();
    let the_box = lapce.node_bounds("MultilineTextInput \"Commit Message\"");
    click_the_box(&mut lapce, the_box);
    lapce.type_keys("a");
    for text in ["ab", "abb"] {
        lapce.click_node("Label value=\"Changes\"");
        lapce.type_keys("b");
        lapce.settle();
        assert_eq!(commit_message(&lapce), text);
        box_has_the_focus(&mut lapce, "a click on the heading");
    }
    lapce.click_node("Button \"Commit\" value=\"Commit\"");
    lapce.wait_for("no change mark", |o| {
        has_node(o, "Button \"Source Control\" value=\"main\"")
    });
    assert_eq!(commit_message(&lapce), "");
    lapce.type_keys("next");
    lapce.settle();
    assert_eq!(commit_message(&lapce), "next");
    box_has_the_focus(&mut lapce, "a click on Commit");
}

pub fn a_right_click_in_the_commit_box_shows_its_menu() {
    use floem::menu::items::MenuItemKind;
    let (mut lapce, the_box) = with_box(Fixture::new());
    let (x, y, w, h) = the_box;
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
    box_has_the_focus(&mut lapce, "a right click");
}

/// A key with Option writes a letter on macOS, which the field takes where Lapce has no use for it.
#[cfg(target_os = "macos")]
pub fn a_bound_key_with_option_is_lapces_in_the_commit_box() {
    let (mut lapce, the_box) =
        with_box(Fixture::new().keymaps(
            "[[keymaps]]\nkey = \"alt+l\"\ncommand = \"palette.command\"\n",
        ));
    click_the_box(&mut lapce, the_box);
    lapce.press_physical_key("KeyA", "us", "macos", &["alt"]);
    lapce.settle();
    assert_eq!(commit_message(&lapce), "å");
    lapce.press_physical_key("KeyL", "us", "macos", &["alt"]);
    lapce.settle();
    assert_eq!(lapce_focus(&lapce), Focus::Palette);
    assert_eq!(commit_message(&lapce), "å");
}
