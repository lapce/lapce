//! The settings whose value is picked from a list.

use floem::reactive::SignalGet;
use lapce_app::config::LapceConfig;

use crate::{
    driver::{
        Fixture, Lapce, bounds, count_nodes, find_node, has_node, node_id, nodes,
    },
    tests::{read_first_tab, resized_window_layout, turn_wheel},
};

const COLOR_THEME: &str = "Core: Color Theme";
const CLOSE_BUTTON: &str = "UI: Tab Close Button";

fn start(fixture: Fixture) -> Lapce {
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, 1200, 900);
    lapce.settle();
    lapce.run_command("Open Settings");
    lapce.settle();
    lapce
}

fn open(lapce: &mut Lapce, setting: &str) {
    let the_box = format!("ComboBox \"{setting}\"");
    lapce.scroll_into_view(&the_box);
    lapce.settle();
    lapce.click_node(&the_box);
    lapce.settle();
    assert!(is_open(lapce, setting), "the list of {setting}");
}

fn is_open(lapce: &mut Lapce, setting: &str) -> bool {
    lapce.settle();
    has_node(&lapce.snapshot(), &format!("ListBox \"{setting}\""))
}

fn value(lapce: &mut Lapce, setting: &str) -> String {
    let outline = lapce.snapshot();
    let the_box = find_node(&outline, &format!("ComboBox \"{setting}\" value="));
    let the_box = the_box.unwrap_or_else(|| panic!("{setting} in:\n{outline}"));
    let value = the_box.split(" value=\"").nth(1).unwrap();
    value.split('"').next().unwrap().to_string()
}

/// The entries of the open list, with "*" for the one that is marked.
fn entries(lapce: &mut Lapce) -> Vec<String> {
    let of = |node: &str| {
        let (name, rest) = node.strip_prefix("ListBoxOption \"")?.split_once('"')?;
        let mark = if rest.contains(" selected ") { "*" } else { "" };
        Some(format!("{mark}{name}"))
    };
    nodes(&lapce.snapshot()).filter_map(of).collect()
}

fn marked(lapce: &mut Lapce) -> String {
    let entries = entries(lapce);
    let marked: Vec<_> =
        entries.iter().filter_map(|e| e.strip_prefix('*')).collect();
    assert_eq!(marked.len(), 1, "one is marked of {entries:?}");
    marked[0].to_string()
}

#[track_caller]
fn assert_focused(lapce: &mut Lapce, node: &str) {
    lapce.settle();
    let outline = lapce.snapshot();
    let of = |node: &&str| node.contains(" focused ");
    let focused = nodes(&outline).find(of).unwrap_or("nothing");
    assert!(
        focused.starts_with(node),
        "{node} has the focus, not {focused}"
    );
}

fn saved(lapce: &Lapce) -> String {
    let settings = lapce.fixture.profile().join("config/settings.toml");
    std::fs::read_to_string(settings).unwrap()
}

/// What `read` gives of the settings once the saved ones are read. No watcher runs headless.
fn in_force<T: Send + 'static>(
    lapce: &mut Lapce,
    read: impl FnOnce(&LapceConfig) -> T + Send + 'static,
) -> T {
    read_first_tab(lapce, |tab| tab.reload_config());
    lapce.settle();
    read_first_tab(lapce, |tab| read(&tab.common.config.get_untracked()))
}

fn color_theme(lapce: &mut Lapce) -> String {
    in_force(lapce, |config| config.color_theme.name.clone())
}

fn centre(lapce: &mut Lapce, node: &str) -> (f64, f64) {
    let (x, y, w, h) = lapce.node_bounds(node);
    (x + w / 2.0, y + h / 2.0)
}

pub fn a_click_on_an_entry_of_a_settings_list_picks_it() {
    let mut lapce = start(Fixture::new());
    open(&mut lapce, COLOR_THEME);
    assert_eq!(marked(&mut lapce), "Lapce Dark");
    let (x, y) = centre(&mut lapce, "ListBoxOption \"Lapce Light\"");
    lapce.pointer_down("primary", x, y);
    assert_focused(&mut lapce, "ListBox \"Core: Color Theme\"");
    lapce.pointer_up("primary", x, y);
    assert!(!is_open(&mut lapce, COLOR_THEME));
    assert_eq!(value(&mut lapce, COLOR_THEME), "Lapce Light");
    let saved = saved(&lapce);
    assert!(saved.contains("color-theme = \"Lapce Light\""), "{saved}");
    assert_eq!(color_theme(&mut lapce), "Lapce Light");
    assert_eq!(value(&mut lapce, COLOR_THEME), "Lapce Light");
    assert_focused(&mut lapce, "ComboBox \"Core: Color Theme\"");
    open(&mut lapce, COLOR_THEME);
    assert_eq!(marked(&mut lapce), "Lapce Light");
}

pub fn an_entry_of_the_close_buttons_list_is_picked() {
    let mut lapce = start(Fixture::new());
    assert_eq!(value(&mut lapce, CLOSE_BUTTON), "Right");
    for entry in ["Off", "Left", "Right"] {
        open(&mut lapce, CLOSE_BUTTON);
        lapce.click_node(&format!("ListBoxOption \"{entry}\""));
        assert!(!is_open(&mut lapce, CLOSE_BUTTON));
        assert_eq!(value(&mut lapce, CLOSE_BUTTON), entry);
        let saved = saved(&lapce);
        let expected = format!("tab-close-button = \"{entry}\"");
        assert!(saved.contains(&expected), "{expected} in:\n{saved}");
        let place = in_force(&mut lapce, |c| format!("{:?}", c.ui.tab_close_button));
        assert_eq!(place, entry);
        assert_eq!(value(&mut lapce, CLOSE_BUTTON), entry, "read again");
    }
}

pub fn a_press_on_an_entry_let_go_elsewhere_picks_nothing() {
    let mut lapce = start(Fixture::new());
    let before = saved(&lapce);
    open(&mut lapce, COLOR_THEME);
    let on_light = centre(&mut lapce, "ListBoxOption \"Lapce Light\"");
    let on_dark = centre(&mut lapce, "ListBoxOption \"Lapce Dark\"");
    for (x, y) in [on_dark, (on_light.0 + 400.0, on_light.1)] {
        lapce.pointer_down("primary", on_light.0, on_light.1);
        lapce.pointer_up("primary", x, y);
        lapce.settle();
        assert_eq!(value(&mut lapce, COLOR_THEME), "Lapce Dark");
        assert_eq!(saved(&lapce), before);
    }
}

pub fn the_keys_pick_an_entry_of_a_settings_list() {
    let mut lapce = start(Fixture::new());
    open(&mut lapce, COLOR_THEME);
    let all: Vec<String> = entries(&mut lapce);
    let all: Vec<_> = all.iter().map(|e| e.trim_start_matches('*')).collect();
    assert_eq!(all, ["Lapce Dark", "Lapce Light"]);
    for (key, expected) in [
        ("ArrowUp", "Lapce Dark"),
        ("ArrowDown", "Lapce Light"),
        ("ArrowDown", "Lapce Light"),
        ("Home", "Lapce Dark"),
        ("End", "Lapce Light"),
        ("ArrowUp", "Lapce Dark"),
        ("ArrowDown", "Lapce Light"),
    ] {
        lapce.press_key(key, &[]);
        lapce.settle();
        assert_eq!(marked(&mut lapce), expected, "{key}");
        assert_eq!(value(&mut lapce, COLOR_THEME), "Lapce Dark", "{key}");
    }
    lapce.press_key("Enter", &[]);
    assert!(!is_open(&mut lapce, COLOR_THEME));
    assert_eq!(value(&mut lapce, COLOR_THEME), "Lapce Light");
    assert_focused(&mut lapce, "ComboBox \"Core: Color Theme\"");
    assert_eq!(color_theme(&mut lapce), "Lapce Light");
    assert_focused(&mut lapce, "ComboBox \"Core: Color Theme\"");
    lapce.press_key("Enter", &[]);
    assert!(is_open(&mut lapce, COLOR_THEME), "Enter on the box");
    assert_eq!(marked(&mut lapce), "Lapce Light");
}

pub fn escape_closes_a_settings_list_without_a_change() {
    let mut lapce = start(Fixture::new());
    let before = saved(&lapce);
    open(&mut lapce, COLOR_THEME);
    lapce.press_key("ArrowDown", &[]);
    lapce.press_key("Escape", &[]);
    assert!(!is_open(&mut lapce, COLOR_THEME));
    assert_focused(&mut lapce, "ComboBox \"Core: Color Theme\"");
    assert_eq!(value(&mut lapce, COLOR_THEME), "Lapce Dark");
    assert_eq!(saved(&lapce), before);
    lapce.press_key("Enter", &[]);
    assert!(is_open(&mut lapce, COLOR_THEME), "Enter on the box");
    assert_eq!(marked(&mut lapce), "Lapce Dark");
}

/// Whether the marked entry is all within the list, which is shorter than its entries.
#[track_caller]
fn assert_marked_is_in_view(lapce: &mut Lapce, expected: &str) {
    lapce.settle();
    assert_eq!(marked(lapce), expected);
    let (_, top, _, height) = lapce.node_bounds("ListBox \"Core: Color Theme\"");
    let entry = format!("ListBoxOption \"{expected}\"");
    let outline = lapce.snapshot();
    let node = find_node(&outline, &entry).unwrap();
    let (_, y, _, h) = bounds(node).unwrap_or_else(|| panic!("{node} is in view"));
    assert!(
        top - 0.5 <= y && y + h <= top + height + 0.5 && h > 10.0,
        "{expected} at {y} to {} in {top} to {}",
        y + h,
        top + height
    );
}

pub fn a_long_settings_list_shows_what_is_marked() {
    let current = "[core]\ncolor-theme = \"Theme 7\"\n";
    let mut lapce = start(Fixture::new().themes(40).settings(current));
    open(&mut lapce, COLOR_THEME);
    assert_marked_is_in_view(&mut lapce, "Theme 7");
    let all = entries(&mut lapce);
    let name = |at: usize| all[at].trim_start_matches('*').to_string();
    let at = all.iter().position(|e| e.starts_with('*')).unwrap();
    for (key, at) in [
        ("Home", 0),
        ("End", all.len() - 1),
        ("ArrowUp", all.len() - 2),
        ("Home", 0),
    ] {
        lapce.press_key(key, &[]);
        assert_marked_is_in_view(&mut lapce, &name(at));
    }
    for at in 1..=at {
        lapce.press_key("ArrowDown", &[]);
        assert_marked_is_in_view(&mut lapce, &name(at));
    }
    let (x, y, w, h) = lapce.node_bounds("ListBox \"Core: Color Theme\"");
    lapce.click_at(x + w - 4.0, y + h - 4.0);
    assert!(is_open(&mut lapce, COLOR_THEME), "a click on the bar");
    assert_eq!(value(&mut lapce, COLOR_THEME), "Theme 7");
    lapce.press_key("Home", &[]);
    assert_marked_is_in_view(&mut lapce, &name(0));
}

pub fn the_box_of_a_settings_list_follows_the_file() {
    let mut lapce = start(Fixture::new());
    assert_eq!(value(&mut lapce, COLOR_THEME), "Lapce Dark");
    assert_eq!(value(&mut lapce, CLOSE_BUTTON), "Right");
    let settings = lapce.fixture.profile().join("config/settings.toml");
    let text = "[core]\ncolor-theme = \"Lapce Light\"\n\
        [ui]\ntab-close-button = \"Off\"\n";
    std::fs::write(settings, text).unwrap();
    assert_eq!(color_theme(&mut lapce), "Lapce Light");
    assert_eq!(value(&mut lapce, COLOR_THEME), "Lapce Light");
    assert_eq!(value(&mut lapce, CLOSE_BUTTON), "Off");
}

pub fn a_page_scrolled_under_a_settings_list_leaves_the_focus_on_its_box() {
    let mut lapce = start(Fixture::new());
    open(&mut lapce, COLOR_THEME);
    let the_box = "ComboBox \"Core: Color Theme\"";
    let (x, y, w, _) = lapce.node_bounds(the_box);
    turn_wheel(&lapce, x + w + 100.0, y + 60.0, 0.0, -1.0);
    assert!(!is_open(&mut lapce, COLOR_THEME));
    let scrolled = lapce.node_bounds(the_box).1;
    assert!(scrolled < y - 30.0, "{y} to {scrolled}");
    assert_focused(&mut lapce, the_box);
    lapce.press_key("Space", &[]);
    assert!(is_open(&mut lapce, COLOR_THEME), "Space on the box");
}

/// The title of a group that has no match is not shown.
pub fn a_search_of_the_settings_shows_the_titles_of_its_matches_alone() {
    let mut lapce = start(Fixture::new());
    // Once in the list of the groups at the left, and once as a title.
    let shown = |lapce: &mut Lapce| {
        let outline = lapce.snapshot();
        ["Core", "Editor", "UI", "Terminal"]
            .map(|kind| count_nodes(&outline, &format!("Label value=\"{kind}\"")))
    };
    let all = shown(&mut lapce);
    let outline = lapce.snapshot();
    let search = nodes(&outline).find(|node| node.contains("Search Settings"));
    lapce.click(search.and_then(node_id).unwrap());
    lapce.settle();
    lapce.type_text("autosave");
    lapce.settle();
    let [core, editor, ui, terminal] = all;
    assert_eq!(shown(&mut lapce), [core - 1, editor, ui - 1, terminal - 1]);
    for _ in 0..8 {
        lapce.press_key("Backspace", &[]);
    }
    lapce.settle();
    assert_eq!(shown(&mut lapce), all);
    lapce.type_text("no such setting");
    lapce.settle();
    assert_eq!(shown(&mut lapce), all.map(|n| n - 1));
}

/// Its title keeps the place that it had when it was shown last.
pub fn a_click_on_a_group_without_a_match_scrolls_nowhere() {
    let mut lapce = start(Fixture::new());
    let outline = lapce.snapshot();
    let search = nodes(&outline).find(|node| node.contains("Search Settings"));
    lapce.click(search.and_then(node_id).unwrap());
    lapce.settle();
    lapce.type_text("editor: ");
    lapce.settle();
    let tops = |lapce: &mut Lapce| {
        let outline = lapce.snapshot();
        let titles = nodes(&outline).filter(|n| n.contains("value=\"Editor"));
        titles
            .filter_map(bounds)
            .map(|(_, y, ..)| y)
            .collect::<Vec<_>>()
    };
    let before = tops(&mut lapce);
    assert!(before.len() > 2, "{before:?}");
    lapce.click_node("Label value=\"Terminal\"");
    lapce.settle();
    assert_eq!(tops(&mut lapce), before);
    // The title of one with a match is gone to, over the list's first rows.
    turn_wheel(&lapce, 700.0, 500.0, 0.0, -20.0);
    lapce.settle();
    assert!(tops(&mut lapce) != before);
    lapce.click_node("Label value=\"Editor\"");
    lapce.settle();
    assert_eq!(tops(&mut lapce), before);
}
