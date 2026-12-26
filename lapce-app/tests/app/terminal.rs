//! The terminal panel moved to another side, and terminals that are closed.

use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
use lapce_app::{
    command::InternalCommand,
    debug::{RunDebugConfigs, RunDebugMode},
    panel::{kind::PanelKind, position::PanelPosition},
    terminal::data::TerminalData,
};
use lapce_rpc::terminal::TermId;

use crate::{
    driver::{Fixture, Lapce, bounds, nodes},
    tests::{
        drag, hold, read_first_tab, still_alive, terminal_buttons, terminals,
        two_files, with_first_tab,
    },
};

/// Drags the button of the panel `title` onto the half of a container that is `place`.
fn move_panel(lapce: &mut Lapce, title: &str, place: PanelPosition) {
    let button = format!("Button \"{title}\"");
    let outline = lapce.snapshot();
    let from = nodes(&outline)
        .find(|node| node.starts_with(&button) && !node.contains(" value="))
        .and_then(bounds)
        .unwrap_or_else(|| panic!("no {button}; outline:\n{outline}"));
    // Of the window of 800x600.
    let to = match place {
        PanelPosition::LeftTop => (150.0, 150.0),
        PanelPosition::LeftBottom => (150.0, 480.0),
        PanelPosition::BottomLeft => (400.0, 450.0),
        PanelPosition::BottomRight => (700.0, 450.0),
        _ => panic!("the right container is hidden"),
    };
    drag(lapce, from, (to.0, to.1, 0.0, 0.0), 0.0);
}

fn place_of(lapce: &Lapce, kind: PanelKind) -> PanelPosition {
    read_first_tab(lapce, move |tab| tab.panel.panel_position(&kind).unwrap().1)
}

fn read_terminal<T: Send + 'static>(
    lapce: &Lapce,
    id: TermId,
    read: impl FnOnce(&TerminalData) -> T + Send + 'static,
) -> T {
    read_first_tab(lapce, move |tab| {
        read(&tab.terminal.get_terminal(&id).expect("the terminal"))
    })
}

fn text(lapce: &Lapce, id: TermId) -> String {
    read_terminal(lapce, id, |terminal| {
        let raw = terminal.raw.get_untracked();
        let raw = raw.read();
        let cells = raw.term.renderable_content().display_iter;
        cells.map(|cell| cell.cell.c).collect()
    })
}

/// Clicks into the terminal `id`, types a command, and waits for what the shell writes for it.
fn answers(lapce: &mut Lapce, id: TermId, word: &str) {
    let target = lapce_app::focus_target::FocusTarget::Terminal(id);
    let at = read_first_tab(lapce, move |tab| {
        let view = tab.common.focus_targets.view(&target).expect("its view");
        view.visual_rect().center()
    });
    lapce.click_at(at.x, at.y);
    lapce.settle();
    lapce.type_keys(&format!("echo {word}"));
    lapce.press_key("Enter", &[]);
    // The line typed has the word too.
    lapce.wait_until_app(&format!("{word} from the shell"), move |lapce| {
        text(lapce, id).matches(word).count() == 2
    });
    lapce.settle();
}

/// What the shell writes with nobody at the keyboard is painted.
fn paints_what_comes_later(lapce: &mut Lapce, id: TermId, word: &str) {
    lapce.settle();
    lapce.counts();
    let command = format!("echo {word}\n");
    read_first_tab(lapce, move |tab| {
        tab.common.proxy.terminal_write(id, command)
    });
    lapce.wait_until_app(&format!("{word} from the shell"), move |lapce| {
        text(lapce, id).matches(word).count() == 2
    });
    lapce.settle();
    assert!(lapce.counts()["paints"].as_u64().unwrap() > 0, "{word}");
}

#[cfg(unix)]
fn shells() -> Vec<u32> {
    let mut shells = crate::descendants(std::process::id());
    shells.sort();
    shells
}

#[cfg(not(unix))]
fn shells() -> Vec<u32> {
    Vec::new()
}

/// Waits for as many shells as there are terminals.
fn wait_for_shells(lapce: &mut Lapce, count: usize) -> Vec<u32> {
    if cfg!(unix) {
        lapce.wait_until(&format!("{count} shells"), || shells().len() == count);
    }
    shells()
}

/// Another terminal in the first tab, with the shell of the tests: a split command starts the
/// user's.
fn split(lapce: &mut Lapce) {
    with_first_tab(lapce, |tab| {
        let common = tab.common.clone();
        let profile = common.config.get_untracked().terminal.get_default_profile();
        let (_, group) = tab
            .terminal
            .tab_info
            .with_untracked(|info| info.tabs[0].clone());
        let terminal =
            TerminalData::new(group.scope, tab.workspace.clone(), profile, common);
        let index = terminal.scope.create_rw_signal(0);
        group
            .terminals
            .update(|terminals| terminals.push_back((index, terminal)));
    });
}

pub fn a_terminal_goes_on_where_its_panel_is_moved_to() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    let ids = terminals(&lapce).0;
    let id = ids[0][0];
    answers(&mut lapce, id, "before");
    let shells = wait_for_shells(&mut lapce, 1);
    let mut last = "before";
    for (place, word) in [
        (PanelPosition::BottomRight, "second"),
        (PanelPosition::LeftBottom, "third"),
        (PanelPosition::LeftTop, "fourth"),
        (PanelPosition::BottomLeft, "fifth"),
    ] {
        move_panel(&mut lapce, "Terminal", place);
        assert_eq!(place_of(&lapce, PanelKind::Terminal), place);
        assert_eq!(terminals(&lapce).0, ids, "the terminals at {place:?}");
        assert!(text(&lapce, id).contains(last), "at {place:?}");
        answers(&mut lapce, id, word);
        paints_what_comes_later(&mut lapce, id, &format!("{word}late"));
        assert_eq!(self::shells(), shells, "the shell at {place:?}");
        last = word;
    }
    let (x, y) = terminal_buttons(&mut lapce, "Close")[0];
    lapce.click_at(x, y);
    lapce.settle();
    assert!(terminals(&lapce).0.is_empty());
    wait_for_shells(&mut lapce, 0);
}

pub fn two_split_terminals_go_on_where_their_panel_is_moved_to() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    let first = terminals(&lapce).0[0][0];
    split(&mut lapce);
    let ids = terminals(&lapce).0;
    let second = ids[0][1];
    let shells = wait_for_shells(&mut lapce, 2);
    move_panel(&mut lapce, "Terminal", PanelPosition::LeftBottom);
    assert_eq!(terminals(&lapce).0, ids);
    answers(&mut lapce, first, "one");
    answers(&mut lapce, second, "two");
    assert_eq!(self::shells(), shells);
    lapce.type_keys("exit");
    lapce.press_key("Enter", &[]);
    lapce.wait_until_app("the second is gone", move |lapce| {
        terminals(lapce).0 == [[first]]
    });
    lapce.settle();
    wait_for_shells(&mut lapce, 1);
    answers(&mut lapce, first, "alone");
}

/// Starts a program that waits for its input, as a run or before a debug session.
fn start(lapce: &mut Lapce, mode: RunDebugMode) -> TermId {
    let program = if cfg!(windows) { "cmd" } else { "cat" };
    let toml = format!(
        "[[configs]]\nname = \"waits\"\nprogram = \"{program}\"\n\
         [configs.prelaunch]\nprogram = \"{program}\"\n"
    );
    let configs: RunDebugConfigs = toml::from_str(&toml).unwrap();
    let config = configs.configs[0].clone();
    with_first_tab(lapce, move |tab| {
        tab.common
            .internal_command
            .send(InternalCommand::RunAndDebug { mode, config });
    });
    read_first_tab(lapce, |tab| {
        tab.terminal.debug.active_term.get_untracked().unwrap()
    })
}

pub fn a_run_and_a_debug_go_on_where_the_terminal_panel_is_moved_to() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    let run = start(&mut lapce, RunDebugMode::Run);
    let debug = start(&mut lapce, RunDebugMode::Debug);
    let ids = terminals(&lapce).0;
    assert_eq!(ids.concat().len(), 3, "{ids:?}");
    let shells = wait_for_shells(&mut lapce, 3);
    for place in [PanelPosition::LeftBottom, PanelPosition::BottomRight] {
        move_panel(&mut lapce, "Terminal", place);
        assert_eq!(terminals(&lapce).0, ids, "at {place:?}");
        assert_eq!(self::shells(), shells, "at {place:?}");
        for id in [run, debug] {
            let stopped = read_terminal(&lapce, id, |terminal| {
                terminal
                    .run_debug
                    .with_untracked(|run| run.as_ref().unwrap().stopped)
            });
            assert!(!stopped, "at {place:?}");
        }
    }
    for (left, id) in [(2, run), (1, debug)] {
        with_first_tab(&mut lapce, move |tab| tab.terminal.close_terminal(&id));
        wait_for_shells(&mut lapce, left);
    }
}

fn hold_terminal(
    lapce: &mut Lapce,
    id: TermId,
    title: &'static str,
    raw: &'static str,
) {
    with_first_tab(lapce, move |tab| {
        let terminal = tab.terminal.get_terminal(&id).unwrap();
        hold(title, terminal.title);
        hold(raw, terminal.raw);
    });
}

fn hold_tab(lapce: &mut Lapce, index: usize, name: &'static str) {
    with_first_tab(lapce, move |tab| {
        let tabs = tab
            .terminal
            .tab_info
            .with_untracked(|info| info.tabs.clone());
        hold(name, tabs[index].1.terminals);
    });
}

pub fn a_closed_terminal_ends_its_state_and_its_shell() {
    close_each_way(false);
}

pub fn a_terminal_closed_after_a_move_ends_its_state_and_its_shell() {
    close_each_way(true);
}

fn close_each_way(moved: bool) {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    split(&mut lapce);
    split(&mut lapce);
    let ids = terminals(&lapce).0[0].clone();
    lapce.run_command("Create New Terminal Tab");
    lapce.run_command("Create New Terminal Tab");
    wait_for_shells(&mut lapce, 5);
    if moved {
        move_panel(&mut lapce, "Terminal", PanelPosition::LeftBottom);
    }
    hold_terminal(&mut lapce, ids[0], "first title", "first text");
    hold_terminal(&mut lapce, ids[1], "second title", "second text");
    hold_terminal(&mut lapce, ids[2], "third title", "third text");
    hold_tab(&mut lapce, 0, "first tab");
    hold_tab(&mut lapce, 1, "second tab");
    hold_tab(&mut lapce, 2, "third tab");

    // The active tab, by the command.
    lapce.run_command("Close Terminal Tab");
    wait_for_shells(&mut lapce, 4);
    let tabs = ["first tab", "second tab", "third tab"];
    let left = |lapce: &Lapce| {
        still_alive(lapce)
            .into_iter()
            .filter(|name| tabs.contains(name))
            .count()
    };
    assert_eq!(left(&lapce), 2, "moved: {moved}");

    // One of a split, by the X of the debug panel.
    let id = ids[1];
    with_first_tab(&mut lapce, move |tab| tab.terminal.close_terminal(&id));
    wait_for_shells(&mut lapce, 3);
    let alive = still_alive(&lapce);
    assert!(!alive.contains(&"second title"), "{alive:?}");
    assert!(!alive.contains(&"second text"), "{alive:?}");
    assert!(alive.contains(&"first title"), "{alive:?}");
    assert!(alive.contains(&"third title"), "{alive:?}");

    // The rest by their X.
    while let Some((x, y)) = terminals(&lapce)
        .0
        .first()
        .map(|_| terminal_buttons(&mut lapce, "Close")[0])
    {
        lapce.click_at(x, y);
        lapce.settle();
    }
    wait_for_shells(&mut lapce, 0);
    assert_eq!(still_alive(&lapce), Vec::<&str>::new(), "moved: {moved}");
}

pub fn a_restarted_run_ends_the_state_of_the_one_before() {
    let mut lapce = Lapce::start(Fixture::new().file(
        ".lapce/run.toml",
        "[[configs]]\nname = \"waits\"\nprogram = \"cat\"\n",
    ));
    lapce.settle();
    let run = start(&mut lapce, RunDebugMode::Run);
    wait_for_shells(&mut lapce, 2);
    hold_terminal(&mut lapce, run, "title", "text");
    with_first_tab(&mut lapce, move |tab| {
        assert_eq!(tab.terminal.restart_run_debug(run), Some(false));
    });
    lapce.wait_until_app("another terminal", move |lapce| {
        !terminals(lapce).0.concat().contains(&run)
    });
    lapce.settle();
    assert_eq!(still_alive(&lapce), Vec::<&str>::new());
    wait_for_shells(&mut lapce, 2);
}

pub fn every_panel_can_be_moved() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    for kind in [
        PanelKind::Terminal,
        PanelKind::Search,
        PanelKind::Problem,
        PanelKind::CallHierarchy,
        PanelKind::References,
        PanelKind::Implementation,
        PanelKind::FileExplorer,
        PanelKind::Plugin,
        PanelKind::SourceControl,
        PanelKind::Debug,
    ] {
        let title: &'static str = kind.title();
        for place in [PanelPosition::LeftBottom, PanelPosition::BottomRight] {
            move_panel(&mut lapce, title, place);
            assert_eq!(place_of(&lapce, kind), place, "{title}");
            let (_, shown) = read_first_tab(&lapce, move |tab| {
                tab.panel.active_panel_at_position(&place, false).unwrap()
            });
            assert!(shown, "{title} at {place:?}");
        }
    }
}
