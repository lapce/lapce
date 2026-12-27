//! The terminal panel moved to another side, and terminals that are closed.

use std::{collections::HashMap, rc::Rc};

use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
use lapce_app::{
    command::InternalCommand,
    debug::{DapData, RunDebugConfigs, RunDebugMode, RunDebugProcess},
    panel::{kind::PanelKind, position::PanelPosition},
    terminal::data::TerminalData,
    window_tab::Focus,
};
use lapce_rpc::{
    dap_types::{StackFrame, Stopped, ThreadId},
    proxy::{ProxyNotification, ProxyRpc, ProxyRpcHandler},
    terminal::TermId,
};

use crate::{
    driver::{Fixture, Lapce, bounds, has_node, nodes},
    tests::{
        drag, hold, open_confirmed, read_first_tab, still_alive, terminal_buttons,
        terminals, two_files, with_first_tab,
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

pub fn text(lapce: &Lapce, id: TermId) -> String {
    read_terminal(lapce, id, |terminal| {
        let raw = terminal.raw.get_untracked();
        let raw = raw.read();
        let cells = raw.term.renderable_content().display_iter;
        cells.map(|cell| cell.cell.c).collect()
    })
}

/// A command that has the shell write `word`, which is not in what is typed. That can stand there
/// twice: a shell that starts late writes it again.
fn echo(word: &str) -> String {
    let (first, rest) = word.split_at(1);
    // It says that the next letter is no sign of the shell's, and is not written.
    let escape = if cfg!(windows) { '^' } else { '\\' };
    format!("echo {first}{escape}{rest}")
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
    lapce.type_keys(&echo(word));
    lapce.press_key("Enter", &[]);
    lapce.wait_until_app(&format!("{word} from the shell"), move |lapce| {
        text(lapce, id).contains(word)
    });
    lapce.settle();
}

/// What the shell writes with nobody at the keyboard is painted.
fn paints_what_comes_later(lapce: &mut Lapce, id: TermId, word: &str) {
    lapce.settle();
    lapce.counts();
    let command = format!("{}\r", echo(word));
    read_first_tab(lapce, move |tab| {
        tab.common.proxy.terminal_write(id, command)
    });
    lapce.wait_until_app(&format!("{word} from the shell"), move |lapce| {
        text(lapce, id).contains(word)
    });
    lapce.settle();
    assert!(lapce.counts()["paints"].as_u64().unwrap() > 0, "{word}");
}

#[cfg(unix)]
fn shells() -> Vec<u32> {
    // Without what a shell runs as it starts.
    let of_lapce = |(pid, parent)| (parent == std::process::id()).then_some(pid);
    let mut shells: Vec<u32> = crate::processes()
        .into_iter()
        .filter_map(of_lapce)
        .collect();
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

/// Another terminal in the first tab.
fn split(lapce: &mut Lapce) {
    let first = terminals(lapce).0[0][0];
    with_first_tab(lapce, move |tab| tab.terminal.split(first));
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

/// With a terminal in front Ctrl+W is the shell's, which takes a word away, and with the file
/// explorer in front it is nobody's.
pub fn ctrl_w_in_a_panel_closes_no_file() {
    let keymaps =
        "[[keymaps]]\nkey = \"ctrl+w\"\ncommand = \"split_close\"\nmode = \"i\"\n";
    let mut lapce = Lapce::start(two_files().keymaps(keymaps));
    open_confirmed(&mut lapce, "a.txt");
    lapce.settle();
    let id = terminals(&lapce).0[0][0];
    lapce.focus_terminal();
    lapce.type_keys(&format!("{} gone", echo("kept")));
    lapce.press_key("w", &["ctrl"]);
    lapce.press_key("Enter", &[]);
    lapce.wait_until_app("the shell's answer", move |lapce| {
        text(lapce, id).contains("kept")
    });
    // The shell of Windows takes the key as a letter.
    if cfg!(unix) {
        assert!(!text(&lapce, id).contains("gone"), "{}", text(&lapce, id));
    }
    assert_eq!(terminals(&lapce).0, [[id]]);
    let has_a_txt = |lapce: &mut Lapce| has_node(&lapce.snapshot(), "Tab \"a.txt\"");
    assert!(has_a_txt(&mut lapce), "after the terminal's");
    lapce.run_command("Toggle File Explorer Focus");
    lapce.press_key("w", &["ctrl"]);
    lapce.settle();
    assert!(has_a_txt(&mut lapce), "after the explorer's");
    lapce.focus_editor();
    lapce.press_key("w", &["ctrl"]);
    lapce.settle();
    assert!(!has_a_txt(&mut lapce), "after the editor's");
}

/// The titles tell nothing: they are the shells' to set.
fn wait_for_the_default_profile(lapce: &mut Lapce, id: TermId) {
    lapce.wait_until_app("the default profile's word", move |lapce| {
        text(lapce, id).contains("ofthedefault")
    });
}

pub fn a_split_terminal_starts_the_default_profile() {
    let mut lapce = Lapce::start(two_files().shell_says("ofthedefault"));
    lapce.settle();
    let first = terminals(&lapce).0[0][0];
    wait_for_the_default_profile(&mut lapce, first);
    split(&mut lapce);
    let second = terminals(&lapce).0[0][1];
    wait_for_the_default_profile(&mut lapce, second);
}

pub fn a_key_in_an_empty_terminal_panel_starts_the_default_profile() {
    let mut lapce = Lapce::start(two_files().shell_says("ofthedefault"));
    lapce.settle();
    with_first_tab(&mut lapce, |tab| tab.terminal.close_tab(None));
    assert!(terminals(&lapce).0.is_empty());
    // As the last shell has ended, which Windows is slow to tell, the panel goes, and the
    // keyboard to the editors.
    lapce.wait_until_app("the shell's end", |lapce| {
        let terminal = PanelKind::Terminal;
        !read_first_tab(lapce, move |tab| tab.panel.is_panel_visible(&terminal))
    });
    with_first_tab(&mut lapce, |tab| {
        tab.panel.show_panel(&PanelKind::Terminal);
        tab.common.focus.set(Focus::Panel(PanelKind::Terminal));
    });
    lapce.press_key("a", &[]);
    lapce.settle();
    let ids = terminals(&lapce).0;
    assert_eq!(ids.concat().len(), 1, "{ids:?}");
    wait_for_the_default_profile(&mut lapce, ids[0][0]);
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
    assert_eq!(
        terminals(&lapce).1,
        1,
        "the last one that is left is active"
    );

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

/// The debug terminal is the first of a split and has a proxy of its own, which nobody reads but
/// the test. The other is the tests' shell.
pub fn a_closed_debug_terminal_of_a_split_ends_its_session() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    let path = lapce.fixture.workspace().join("a.txt");
    let proxy = ProxyRpcHandler::new();
    let sent = proxy.clone();
    let (id, dap_id) = read_first_tab(&lapce, move |tab| {
        let toml = "[[configs]]\nname = \"stands\"\nprogram = \"cat\"\n";
        let configs: RunDebugConfigs = toml::from_str(toml).unwrap();
        let config = configs.configs[0].clone();
        let dap_id = config.dap_id;
        let run = RunDebugProcess {
            mode: RunDebugMode::Debug,
            config,
            stopped: false,
            created: std::time::Instant::now(),
            is_prelaunch: false,
        };
        let mut common = (*tab.common).clone();
        common.proxy = proxy;
        let group = tab.terminal.active_tab(false).unwrap();
        let terminal = TerminalData::new_run_debug(
            group.scope,
            tab.workspace.clone(),
            Some(run),
            None,
            Rc::new(common),
        );
        let id = terminal.term_id;
        let index = terminal.scope.create_rw_signal(0);
        group
            .terminals
            .update(|terminals| terminals.push_front((index, terminal)));
        let debug = &tab.terminal.debug;
        let dap = DapData::new(tab.scope, dap_id, id, tab.common.clone());
        debug.daps.update(|daps| {
            daps.insert(dap_id, dap.clone());
        });
        tab.terminal.focus_terminal(id);
        let thread = ThreadId::default();
        let frame = serde_json::json!({
            "id": 1, "name": "main", "line": 1, "column": 1, "source": { "path": path },
        });
        let frame: StackFrame = serde_json::from_value(frame).unwrap();
        let stopped = serde_json::json!({ "reason": "step", "threadId": thread });
        let stopped: Stopped = serde_json::from_value(stopped).unwrap();
        let frames = HashMap::from([(thread, vec![frame])]);
        dap.stopped(tab.scope, &stopped, &frames, &[]);
        (id, dap_id)
    });
    lapce.settle();
    let marker =
        |lapce: &Lapce| read_first_tab(lapce, |tab| tab.terminal.breakline.get());
    assert!(marker(&lapce).is_some(), "the debugger stands at a line");
    assert_eq!(terminals(&lapce).2, 0, "the debug terminal is active");

    with_first_tab(&mut lapce, move |tab| tab.terminal.close_terminal(&id));
    assert_eq!(terminals(&lapce).0[0].len(), 1);
    assert_eq!(marker(&lapce), None, "the marker goes with the session");
    let active =
        read_first_tab(&lapce, |tab| tab.terminal.debug.active_term.get_untracked());
    assert_eq!(active, None);
    let stops = sent.rx().try_iter().filter(|message| {
        matches!(message, ProxyRpc::Notification(ProxyNotification::DapStop { dap_id: stopped }) if *stopped == dap_id)
    });
    assert_eq!(stops.count(), 1);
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
        PanelKind::Review,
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
