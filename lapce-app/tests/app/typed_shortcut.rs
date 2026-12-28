//! The box that records a shortcut, by the keyboard alone.

use crate::driver::{Fixture, Lapce, has_node, nodes};

const HINT: &str = "Label value=\"Press Escape twice to stop recording\"";

/// Opens the box for Close Modal, which `keymaps` binds.
fn open() -> Lapce {
    let keymaps = "[[keymaps]]\ncommand = \"modal.close\"\nkey = \"F6\"\n";
    let fixture = Fixture::new().file("a.txt", "alpha\n").keymaps(keymaps);
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    lapce.run_command("Open Keyboard Shortcuts");
    lapce.settle();
    lapce.type_text("f6");
    lapce.settle();
    open_again(&mut lapce);
    lapce
}

fn open_again(lapce: &mut Lapce) {
    lapce.click_node("ListItem \"Close Modal\"");
    assert!(is_open(lapce), "a click on the row opens the box");
}

fn is_open(lapce: &mut Lapce) -> bool {
    lapce.settle();
    has_node(&lapce.snapshot(), HINT)
}

fn press(lapce: &mut Lapce, keys: &[&str]) {
    for key in keys {
        match key.strip_prefix("shift+") {
            Some(key) => lapce.press_key(key, &["shift"]),
            None => lapce.press_key(key, &[]),
        }
        lapce.settle();
    }
}

#[track_caller]
fn assert_keys_at(lapce: &mut Lapce, node: &str) {
    let outline = lapce.snapshot();
    let focused = nodes(&outline).find(|node| node.contains(" focused"));
    assert!(
        focused.is_some_and(|focused| focused.starts_with(node)),
        "{node} has the keys, not {focused:?}"
    );
}

/// The keys that keymaps.toml binds, once the box has closed.
fn saved(lapce: &mut Lapce) -> Vec<String> {
    assert!(!is_open(lapce), "the box is closed");
    let file = lapce.fixture.profile().join("config/keymaps.toml");
    let text = std::fs::read_to_string(file).unwrap();
    let keys = text.lines().filter_map(|line| line.strip_prefix("key = "));
    keys.map(|key| key.trim_matches('"').to_string()).collect()
}

fn assert_saved(keys: &[&str], recorded: &str) {
    let mut lapce = open();
    press(&mut lapce, keys);
    assert!(is_open(&mut lapce), "{keys:?} are recorded");
    press(&mut lapce, &["Escape", "Escape"]);
    assert_keys_at(&mut lapce, "Button \"Save\"");
    press(&mut lapce, &["Enter"]);
    assert_eq!(saved(&mut lapce), [recorded], "{keys:?}");
}

pub fn a_shortcut_is_recorded_and_saved_by_the_keyboard() {
    assert_saved(&["F7", "F8"], "F7 F8");
}

pub fn an_escape_before_another_key_is_recorded() {
    assert_saved(&["F7", "F8", "Escape", "Tab"], "Escape Tab");
}

pub fn a_shift_escape_is_recorded_and_ends_nothing() {
    assert_saved(&["Enter", "Escape", "shift+Escape"], "Shift+Escape");
}

pub fn a_recorded_shortcut_is_given_up_by_the_keyboard() {
    let after = [&["Escape"][..], &["Tab", "Enter"], &["Tab", "Escape"]];
    let mut lapce = open();
    for (n, keys) in after.into_iter().enumerate() {
        if n > 0 {
            open_again(&mut lapce);
        }
        press(&mut lapce, &["F7", "Escape", "Escape"]);
        press(&mut lapce, keys);
        assert_eq!(saved(&mut lapce), ["F6"], "{keys:?}");
    }
}

pub fn tab_stays_in_the_box_of_a_shortcut() {
    let mut lapce = open();
    press(&mut lapce, &["F7", "Escape", "Escape"]);
    for name in ["Cancel", "Save", "Cancel"] {
        press(&mut lapce, &["Tab"]);
        assert_keys_at(&mut lapce, &format!("Button {name:?}"));
    }
}

/// An empty shortcut takes the binding away, which Escape and Enter are not to do.
pub fn nothing_recorded_leads_to_cancel() {
    let mut lapce = open();
    press(&mut lapce, &["Escape", "Escape"]);
    assert_keys_at(&mut lapce, "Button \"Cancel\"");
    press(&mut lapce, &["Enter"]);
    assert_eq!(saved(&mut lapce), ["F6"]);
}
