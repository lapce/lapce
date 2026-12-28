//! The terminal panel moved to another side, and terminals that are closed.

use std::{collections::HashMap, rc::Rc};

use alacritty_terminal::grid::Dimensions;
use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
use lapce_app::{
    command::{CommandKind, InternalCommand, LapceCommand},
    debug::{DapData, RunDebugConfigs, RunDebugMode, RunDebugProcess},
    keypress::KeyPressFocus,
    panel::{kind::PanelKind, position::PanelPosition},
    terminal::data::TerminalData,
    window_tab::Focus,
};
use lapce_core::command::EditCommand;
use lapce_rpc::{
    dap_types::{StackFrame, Stopped, ThreadId},
    proxy::{ProxyNotification, ProxyRpc, ProxyRpcHandler},
    terminal::TermId,
};
use winit::event::Ime;

use crate::{
    driver::{Fixture, Lapce, bounds, has_node, nodes},
    tests::{
        Screenshot, close, drag, hold, move_pointer, open_confirmed, pass_time,
        read_first_tab, still_alive, terminal_buttons, terminals, theme_colour_over,
        turn_wheel, two_files, with_first_tab,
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
    // Without what a shell runs as it starts, and without a git of Lapce's own: a terminal's shell
    // leads a session.
    let of_lapce = |(pid, parent): (u32, u32)| {
        // SAFETY: getsid only reads, and gives -1 for a process that is gone.
        let session = unsafe { libc::getsid(pid as libc::pid_t) };
        (parent == std::process::id() && session == pid as libc::pid_t)
            .then_some(pid)
    };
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

pub fn what_an_input_method_commits_goes_to_a_terminals_program() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    let id = terminals(&lapce).0[0][0];
    answers(&mut lapce, id, "ready");
    if !cfg!(windows) {
        // It leaves the letters to the terminal, which writes them back as they are.
        lapce.type_keys("cat");
        lapce.press_key("Enter", &[]);
    }
    lapce.type_keys("a");
    lapce.send_ime(Ime::Preedit("ni hao".to_string(), Some((6, 6))));
    lapce.settle();
    lapce.send_ime(Ime::Preedit(String::new(), None));
    lapce.send_ime(Ime::Commit("\u{4f60}\u{597d}".to_string()));
    lapce.type_keys("z");
    // Each takes two cells.
    lapce.wait_until_app("what is committed comes back", move |lapce| {
        text(lapce, id).contains("a\u{4f60} \u{597d} z")
    });
    assert!(!text(&lapce, id).contains("ni hao"));
}

/// A terminal that shows a text, with nothing in it that the shell wrote.
struct Shown {
    lapce: Lapce,
    id: TermId,
    /// Where the terminal is, and the size of one of its cells.
    at: floem::kurbo::Rect,
    cell: floem::kurbo::Size,
}

const FIRST_LINES: &str = "alpha beta(gamma) delta\r\nsecond line\r\n\
    \x1b[41mthird \x1b[7m1st\x1b[0m\r\nlast";

impl Shown {
    fn new(fixture: Fixture, text: &str) -> Self {
        let mut lapce = Lapce::start(fixture);
        lapce.settle();
        let id = terminals(&lapce).0[0][0];
        answers(&mut lapce, id, "ready");
        let text = format!("\x1b[H\x1b[2J\x1b[3J{text}");
        let target = lapce_app::focus_target::FocusTarget::Terminal(id);
        let (at, cell) = read_first_tab(&lapce, move |tab| {
            let data = tab.terminal.get_terminal(&id).unwrap();
            data.raw.get_untracked().write().update_content(text.into());
            let config = tab.common.config.get_untracked();
            let family: Vec<_> =
                floem::text::FamilyOwned::parse_list(config.terminal_font_family())
                    .collect();
            let attrs = floem::text::Attrs::new()
                .family(&family)
                .font_size(config.terminal_font_size() as f32);
            let mut letter = floem::text::TextLayout::new();
            letter.set_text("W", floem::text::AttrsList::new(attrs), None);
            let view = tab.common.focus_targets.view(&target).expect("its view");
            let height = config.terminal_line_height() as f64;
            let cell = floem::kurbo::Size::new(letter.size().width, height);
            (view.visual_rect(), cell)
        });
        Self {
            lapce,
            id,
            at,
            cell,
        }
    }

    /// A place in the window by its column, of which a half is a letter's middle, and its row.
    fn place(&self, column: f64, row: f64) -> (f64, f64) {
        let x = self.at.x0 + column * self.cell.width;
        (x, self.at.y0 + (row + 0.5) * self.cell.height)
    }

    fn press(&mut self, column: f64, row: f64) {
        let (x, y) = self.place(column, row);
        move_pointer(&self.lapce, x, y);
        self.lapce.pointer_down("primary", x, y);
        self.lapce.settle();
    }

    fn move_to(&mut self, column: f64, row: f64) {
        let (x, y) = self.place(column, row);
        move_pointer(&self.lapce, x, y);
        self.lapce.settle();
    }

    fn release(&mut self, column: f64, row: f64) {
        let (x, y) = self.place(column, row);
        self.lapce.pointer_up("primary", x, y);
        self.lapce.settle();
    }

    fn click(&mut self, column: f64, row: f64) {
        self.press(column, row);
        self.release(column, row);
    }

    fn selected(&self) -> Option<String> {
        read_terminal(&self.lapce, self.id, |terminal| {
            let raw = terminal.raw.get_untracked();
            let raw = raw.read();
            raw.term.selection_to_string()
        })
    }

    /// Whether the cell is painted as selected, by its lower left corner, where no letter is.
    fn is_painted(&mut self, column: f64, row: f64) -> bool {
        let (x, y) = self.place(column, row);
        let image = Screenshot::take(&mut self.lapce);
        let at = image.at(x + 1.0, y + self.cell.height / 2.0 - 2.0).unwrap();
        let under =
            theme_colour_over(&self.lapce, "terminal.background", 1.0, [0; 3]);
        let color = theme_colour_over(&self.lapce, "editor.selection", 1.0, under);
        assert!(
            close(at, color) || close(at, under),
            "{at:?} at {column}, {row}"
        );
        close(at, color)
    }

    fn copied(&mut self) -> String {
        read_first_tab(&self.lapce, |_| {
            floem::Clipboard::set_contents("before".to_string()).unwrap()
        });
        let others: &[&str] = if cfg!(target_os = "macos") {
            &[]
        } else {
            &["shift"]
        };
        self.lapce.press_command_key("c", others);
        self.lapce.settle();
        read_first_tab(&self.lapce, |_| floem::Clipboard::get_contents().unwrap())
    }
}

fn some(text: &str) -> Option<String> {
    Some(text.to_string())
}

pub fn a_drag_selects_in_a_terminal() {
    let mut shown = Shown::new(two_files(), FIRST_LINES);
    shown.press(6.1, 0.0);
    assert_eq!(shown.selected(), None);
    shown.move_to(5.9, 1.0);
    assert_eq!(
        shown.selected(),
        some("beta(gamma) delta\nsecond"),
        "with the button down"
    );
    for (column, row, painted) in [
        (5.0, 0.0, false),
        (6.0, 0.0, true),
        (40.0, 0.0, true),
        (0.0, 1.0, true),
        (5.0, 1.0, true),
        (6.0, 1.0, false),
        (0.0, 3.0, false),
    ] {
        assert_eq!(shown.is_painted(column, row), painted, "{column}, {row}");
    }
    let columns = (shown.at.width() / shown.cell.width).floor();
    assert!(shown.is_painted(columns - 1.0, 0.0), "the last column");
    shown.move_to(0.1, 0.0);
    assert_eq!(shown.selected(), some("alpha "), "back over where it began");
    shown.move_to(4.9, 2.0);
    shown.release(4.9, 2.0);
    let all = "beta(gamma) delta\nsecond line\nthird";
    assert_eq!(shown.selected(), some(all));
    shown.move_to(1.0, 0.0);
    assert_eq!(shown.selected(), some(all), "with the button up");
    assert!(shown.is_painted(0.0, 2.0), "over a colour");
    assert_eq!(shown.copied(), all);
    assert_eq!(shown.selected(), some(all), "after the copy");
    shown.click(1.0, 0.0);
    assert_eq!(shown.selected(), None, "after a click");
    assert!(!shown.is_painted(6.0, 0.0));
}

pub fn two_clicks_select_a_word_in_a_terminal_and_three_a_line() {
    let mut shown = Shown::new(two_files(), FIRST_LINES);
    shown.click(8.3, 0.0);
    shown.click(8.3, 0.0);
    assert_eq!(shown.selected(), some("beta"));
    assert!(shown.is_painted(6.0, 0.0) && !shown.is_painted(10.0, 0.0));
    assert_eq!(shown.copied(), "beta");
    shown.click(8.3, 0.0);
    assert_eq!(shown.selected(), some("alpha beta(gamma) delta\n"));
    shown.click(1.3, 2.0);
    assert_eq!(shown.selected(), None);
    shown.press(1.3, 2.0);
    shown.move_to(6.5, 2.0);
    shown.release(6.5, 2.0);
    assert_eq!(shown.selected(), some("third 1st"), "by words");
    assert!(shown.is_painted(6.0, 2.0), "over swapped colours");
    shown.lapce.type_keys("x");
    assert_eq!(shown.selected(), None, "after a letter");
}

pub fn a_drag_past_the_edge_of_a_terminal_scrolls_it() {
    let lines: Vec<_> = (0..100).map(|n| format!("line {n}")).collect();
    let mut shown = Shown::new(two_files(), &lines.join("\r\n"));
    shown.press(0.1, 2.0);
    shown.move_to(0.1, -2.0);
    for _ in 0..200 {
        pass_time(&mut shown.lapce, 50);
    }
    let selected = shown.selected().unwrap();
    assert!(selected.starts_with("line 0\nline 1\n"), "{selected}");
    shown.release(0.1, -2.0);
    let offset = |shown: &Shown| {
        read_terminal(&shown.lapce, shown.id, |terminal| {
            let raw = terminal.raw.get_untracked();
            let raw = raw.read();
            raw.term.renderable_content().display_offset
        })
    };
    let top = offset(&shown);
    assert!(top > 50, "{top}");
    let rows = shown.at.height() / shown.cell.height;
    shown.press(3.1, 1.0);
    shown.move_to(0.1, rows + 2.0);
    pass_time(&mut shown.lapce, 50);
    assert!(offset(&shown) < top - 1);
    assert!(shown.is_painted(0.0, 0.0), "it began above");
    shown.release(0.1, rows + 2.0);
    let left = offset(&shown);
    pass_time(&mut shown.lapce, 500);
    assert_eq!(offset(&shown), left, "with the button up");
}

/// The key that opens a file with a click: Cmd on macOS, as in the editor.
const OPENS: &str = if cfg!(target_os = "macos") {
    "meta"
} else {
    "ctrl"
};

fn hold_the_key_that_opens(lapce: &Lapce, held: bool) {
    use winit::keyboard::ModifiersState;
    lapce.with_headless(move |lapce| {
        let window = lapce.app.windows()[0];
        let state = match held {
            false => ModifiersState::empty(),
            true if cfg!(target_os = "macos") => ModifiersState::META,
            true => ModifiersState::CONTROL,
        };
        let event = winit::event::WindowEvent::ModifiersChanged(state.into());
        lapce.app.send_window_event(window, event);
    });
}

pub fn ctrl_and_a_click_in_a_terminal_open_the_file_named_there() {
    let fixture = Fixture::new().file("src/a.rs", "one\ntwo\nthree\n");
    let mut shown = Shown::new(fixture, "error at src/a.rs:2:2 here");
    let is_open =
        |shown: &mut Shown| has_node(&shown.lapce.snapshot(), "Tab \"a.rs\"");
    shown.click(12.5, 0.0);
    assert!(!is_open(&mut shown), "a click alone");
    pass_time(&mut shown.lapce, 2000);

    hold_the_key_that_opens(&shown.lapce, true);
    shown.press(12.5, -1.0);
    shown.move_to(12.5, 0.0);
    shown.release(12.5, 0.0);
    assert!(!is_open(&mut shown), "a press beside the terminal");
    pass_time(&mut shown.lapce, 2000);

    shown.press(9.1, 0.0);
    shown.move_to(14.9, 0.0);
    shown.release(14.9, 0.0);
    assert_eq!(shown.selected(), some("src/a."));
    assert!(!is_open(&mut shown), "a drag");
    hold_the_key_that_opens(&shown.lapce, false);
    pass_time(&mut shown.lapce, 2000);

    let (x, y) = shown.place(12.5, 0.0);
    shown.lapce.click_at_holding("primary", &[OPENS], x, y);
    shown
        .lapce
        .wait_for("a.rs", |o| has_node(o, "Tab \"a.rs\""));
}

/// A program that asks for it gets the cursor keys as the application keys of a terminal.
pub fn the_cursor_keys_go_by_what_the_terminals_program_asks_for() {
    if cfg!(windows) {
        // Its console reads the keys, and says them in its own way.
        return;
    }
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    let id = terminals(&lapce).0[0][0];
    answers(&mut lapce, id, "ready");
    // It leaves the keys to the terminal, which writes back what is typed.
    lapce.type_keys("cat >/dev/null");
    lapce.press_key("Enter", &[]);
    lapce.type_keys("typed");
    lapce.wait_until_app("what is typed comes back", move |lapce| {
        text(lapce, id).trim_end().ends_with("typed")
    });
    for (mode, plain) in [("\x1b[?1h", 'O'), ("\x1b[?1l", '[')] {
        read_terminal(&lapce, id, move |terminal| {
            let raw = terminal.raw.get_untracked();
            raw.write().update_content(mode.into());
        });
        for (key, letter) in [
            ("ArrowUp", 'A'),
            ("ArrowDown", 'B'),
            ("ArrowRight", 'C'),
            ("ArrowLeft", 'D'),
            ("Home", 'H'),
            ("End", 'F'),
        ] {
            for (modifiers, sent) in [
                (&[][..], format!("^[{plain}{letter}")),
                (&["shift"][..], format!("^[[1;2{letter}")),
            ] {
                lapce.press_key(key, modifiers);
                let what = format!("{sent} for {key}");
                lapce.wait_until_app(&what, move |lapce| {
                    text(lapce, id).trim_end().ends_with(&sent)
                });
            }
        }
    }
}

/// The wheel over a program that fills the screen, as `less`, is the up and down keys.
pub fn the_wheel_is_the_cursor_keys_of_a_program_on_the_other_screen() {
    if cfg!(windows) {
        // Its console reads the keys, and says them in its own way.
        return;
    }
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    let id = terminals(&lapce).0[0][0];
    answers(&mut lapce, id, "ready");
    // It leaves the keys to the terminal, which writes back what is typed.
    lapce.type_keys("cat >/dev/null");
    lapce.press_key("Enter", &[]);
    lapce.type_keys("typed");
    lapce.wait_until_app("what is typed comes back", move |lapce| {
        text(lapce, id).trim_end().ends_with("typed")
    });
    let target = lapce_app::focus_target::FocusTarget::Terminal(id);
    let at = read_first_tab(&lapce, move |tab| {
        let view = tab.common.focus_targets.view(&target).expect("its view");
        view.visual_rect().center()
    });
    // What a turn sends stands before a letter that is typed after it.
    for (number, (asks, turn, sent)) in [
        ("", 2.0, ""),
        ("\x1b[?1049h", 2.0, "^[[A^[[A"),
        ("", -1.0, "^[[B"),
        ("\x1b[?1h", 1.0, "^[OA"),
        ("\x1b[?1007l", 1.0, ""),
        ("\x1b[?1007h\x1b[?1000h", 1.0, ""),
        ("\x1b[?1000l\x1b[?1049l", 1.0, ""),
    ]
    .into_iter()
    .enumerate()
    {
        read_terminal(&lapce, id, move |terminal| {
            let raw = terminal.raw.get_untracked();
            raw.write().update_content(asks.into());
        });
        lapce.type_keys("<");
        crate::tests::turn_wheel(&lapce, at.x, at.y, 0.0, turn);
        lapce.type_keys(&number.to_string());
        let all = format!("<{sent}{number}");
        let what = format!("{all} after {asks:?}");
        lapce.wait_until_app(&what, move |lapce| {
            text(lapce, id).trim_end().ends_with(&all)
        });
    }
}

pub fn a_right_click_on_what_is_selected_in_a_terminal_copies_it() {
    let mut shown = Shown::new(two_files(), FIRST_LINES);
    let copied = |shown: &Shown| {
        read_first_tab(&shown.lapce, |_| floem::Clipboard::get_contents().unwrap())
    };
    for (column, expected) in [(8.5, "beta"), (20.5, "before")] {
        read_first_tab(&shown.lapce, |_| {
            floem::Clipboard::set_contents("before".to_string()).unwrap()
        });
        shown.click(8.3, 0.0);
        shown.click(8.3, 0.0);
        assert_eq!(shown.selected(), some("beta"));
        let (x, y) = shown.place(column, 0.0);
        shown.lapce.click_at_with("secondary", x, y);
        shown.lapce.settle();
        assert_eq!(copied(&shown), expected);
        assert_eq!(shown.selected(), None);
        pass_time(&mut shown.lapce, 2000);
    }
}

pub fn a_single_line_field_is_edited_by_the_pointer() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    lapce.press_command_key("p", &[]);
    lapce.settle();
    lapce.type_text("alpha beta");
    lapce.settle();
    let written = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            tab.palette
                .input_editor
                .doc()
                .buffer
                .with_untracked(|b| b.to_string())
        })
    };
    let outline = lapce.snapshot();
    let field = nodes(&outline)
        .find(|node| node.starts_with("TextInput") && node.contains(" focused "))
        .and_then(bounds)
        .expect("the field");
    let (left, row) = (field.0 + 10.0, field.1 + field.3 / 2.0);
    lapce.click_at(left + 1.0, row);
    lapce.settle();
    lapce.type_text(">");
    lapce.settle();
    assert_eq!(written(&lapce), ">alpha beta");
    lapce.pointer_down("primary", left + 1.0, row);
    move_pointer(&lapce, left + field.2 / 2.0, row);
    lapce.pointer_up("primary", left + field.2 / 2.0, row);
    lapce.type_text("x");
    lapce.settle();
    assert_eq!(written(&lapce), "x");
}

pub fn two_clicks_select_a_word_in_a_single_line_field_and_three_all() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    lapce.press_command_key("p", &[]);
    lapce.settle();
    lapce.type_text("alpha beta gamma");
    lapce.settle();
    let selected = |lapce: &mut Lapce| {
        lapce.settle();
        read_first_tab(lapce, |tab| {
            let editor = &tab.palette.input_editor;
            let cursor = editor.cursor().get_untracked();
            editor.doc().buffer.with_untracked(|buffer| {
                let region = cursor.edit_selection(buffer);
                let text = buffer.to_string();
                let region = region.min_offset()..region.max_offset();
                (cursor.offset(), text[region].to_string())
            })
        })
    };
    let outline = lapce.snapshot();
    let field = nodes(&outline)
        .find(|node| node.starts_with("TextInput") && node.contains(" focused "))
        .and_then(bounds)
        .expect("the field");
    let row = field.1 + field.3 / 2.0;
    // Where the caret goes to each offset.
    let mut places = vec![0.0; 17];
    lapce.pointer_down("primary", field.0 + 10.0, row);
    for x in (0..300).rev().map(|x| field.0 + 10.0 + f64::from(x)) {
        move_pointer(&lapce, x, row);
        let offset = selected(&mut lapce).0;
        places[offset] = x;
    }
    lapce.pointer_up("primary", field.0 + 10.0, row);
    pass_time(&mut lapce, 2000);
    let click = |lapce: &mut Lapce, at: f64| {
        lapce.click_at(at, row);
        lapce.settle();
    };
    let press = |lapce: &mut Lapce, at: f64| {
        lapce.pointer_down("primary", at, row);
        move_pointer(lapce, at, row);
        lapce.settle();
    };

    let beta = places[8] + 1.0;
    click(&mut lapce, beta);
    press(&mut lapce, beta);
    assert_eq!(selected(&mut lapce).1, "beta", "a move at the same place");
    move_pointer(&lapce, beta + 2.0, row);
    assert_eq!(selected(&mut lapce).1, "beta", "a small move");
    for (offset, expected) in [
        (13, "beta gamma"),
        (2, "alpha beta"),
        (10, "beta"),
        (6, "beta"),
    ] {
        move_pointer(&lapce, places[offset] + 1.0, row);
        assert_eq!(selected(&mut lapce).1, expected, "at {offset}");
    }
    lapce.pointer_up("primary", beta, row);
    press(&mut lapce, beta);
    assert_eq!(selected(&mut lapce).1, "alpha beta gamma");
    move_pointer(&lapce, places[2], row);
    assert_eq!(selected(&mut lapce).1, "alpha beta gamma", "a drag");
    lapce.pointer_up("primary", places[2], row);
}

/// The composed text that a terminal holds, and where its input method's window goes round, from
/// the terminal's corner: the first and the last column, and the row.
fn composing(lapce: &Lapce, id: TermId) -> (Option<String>, Option<[f64; 3]>) {
    read_first_tab(lapce, move |tab| {
        let terminal = tab.terminal.get_terminal(&id).unwrap();
        let text = terminal.composed.get_untracked().map(|c| c.text);
        let target = lapce_app::focus_target::FocusTarget::Terminal(id);
        let at = tab.common.focus_targets.view(&target).unwrap();
        let at = at.visual_rect();
        let config = tab.common.config.get_untracked();
        let height = config.terminal_line_height() as f64;
        let family: Vec<_> =
            floem::text::FamilyOwned::parse_list(config.terminal_font_family())
                .collect();
        let attrs = floem::text::Attrs::new()
            .family(&family)
            .font_size(config.terminal_font_size() as f32);
        let mut letter = floem::text::TextLayout::new();
        letter.set_text("W", floem::text::AttrsList::new(attrs), None);
        let width = letter.size().width;
        let area = terminal.input_method_area.get().map(|area| {
            assert!((area.height() - height).abs() < 0.01, "{area:?}");
            let cells = area - at.origin().to_vec2();
            [cells.x0 / width, cells.x1 / width, cells.y0 / height]
                .map(|cells| (cells * 100.0).round() / 100.0)
        });
        (text, area)
    })
}

fn compose(lapce: &mut Lapce, text: &str) {
    let end = text.len();
    let cursor = (end > 0).then_some((end, end));
    lapce.send_ime(Ime::Preedit(text.to_string(), cursor));
    lapce.settle();
}

pub fn what_is_composed_shows_at_a_terminals_caret() {
    let mut shown = Shown::new(two_files(), FIRST_LINES);
    let id = shown.id;
    // It paints what `Shown` has put there.
    compose(&mut shown.lapce, "");
    let nothing = (None, Some([4.0, 4.0, 3.0]));
    assert_eq!(composing(&shown.lapce, id), nothing);
    let before = text(&shown.lapce, id);
    let line = |shown: &mut Shown, column: f64| {
        let (x, y) = shown.place(column + 0.5, 3.0);
        let image = Screenshot::take(&mut shown.lapce);
        let at = image.at(x, y + shown.cell.height / 2.0 - 1.0).unwrap();
        let under =
            theme_colour_over(&shown.lapce, "terminal.background", 1.0, [0; 3]);
        !close(at, under)
    };
    // Letters of one cell, and of two.
    for (composed, end) in [("n", 5.0), ("ni hao", 10.0), ("\u{4f60}hao", 9.0)] {
        compose(&mut shown.lapce, composed);
        let area = Some([4.0, end, 3.0]);
        assert_eq!(composing(&shown.lapce, id), (some(composed), area));
        let last = end - 1.0;
        for (column, is_there) in [(3.0, false), (4.0, true), (last, true)] {
            assert_eq!(line(&mut shown, column), is_there, "{composed}, {column}");
        }
        assert!(!line(&mut shown, end + 1.0), "{composed}, behind it");
    }
    compose(&mut shown.lapce, "");
    assert_eq!(composing(&shown.lapce, id), nothing);
    assert!(!line(&mut shown, 5.0), "after Escape");
    assert_eq!(text(&shown.lapce, id), before);
}

pub fn what_is_composed_fits_a_terminals_row() {
    let mut shown = Shown::new(two_files(), "");
    let id = shown.id;
    let columns = read_terminal(&shown.lapce, id, |terminal| {
        terminal.raw.get_untracked().read().term.columns()
    });
    let line = "x".repeat(columns - 2);
    read_terminal(&shown.lapce, id, |terminal| {
        let raw = terminal.raw.get_untracked();
        raw.write().update_content(line.into());
    });
    let end = columns as f64;
    for (letters, area) in [
        (2, [end - 2.0, end, 0.0]),
        (6, [end - 6.0, end, 0.0]),
        (columns + 20, [0.0, end, 0.0]),
    ] {
        compose(&mut shown.lapce, &"n".repeat(letters));
        assert_eq!(composing(&shown.lapce, id).1, Some(area), "{letters}");
    }
}

pub fn a_terminal_scrolled_up_shows_its_caret_for_what_is_composed() {
    let lines: String = (0..200).map(|n| format!("line {n}\r\n")).collect();
    // The caret is above the last row.
    let mut shown = Shown::new(two_files(), &format!("{lines}\x1b[4A"));
    let id = shown.id;
    let (x, y) = shown.place(3.0, 1.0);
    turn_wheel(&shown.lapce, x, y, 0.0, 5.0);
    shown.lapce.settle();
    let look = |shown: &Shown| {
        read_terminal(&shown.lapce, id, |terminal| {
            let raw = terminal.raw.get_untracked();
            let raw = raw.read();
            let rows = raw.term.screen_lines() as f64;
            (raw.term.grid().display_offset(), rows)
        })
    };
    let (offset, rows) = look(&shown);
    assert!(offset > 0, "it is scrolled");
    // The input method asks for the place with the first letter, before a paint.
    let row = rows - 5.0;
    assert_eq!(composing(&shown.lapce, id), (None, Some([0.0, 0.0, row])));
    compose(&mut shown.lapce, "ni");
    assert_eq!(look(&shown).0, 0);
    let area = Some([0.0, 2.0, row]);
    assert_eq!(composing(&shown.lapce, id), (some("ni"), area));
}

pub fn what_is_composed_is_in_the_terminal_that_has_the_focus() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    let first = terminals(&lapce).0[0][0];
    split(&mut lapce);
    lapce.settle();
    let second = terminals(&lapce).0[0][1];
    for (id, other) in [(first, second), (second, first)] {
        answers(&mut lapce, id, "ready");
        compose(&mut lapce, "ni");
        let (text, area) = composing(&lapce, id);
        assert_eq!(text, some("ni"));
        assert!(area.is_some_and(|[x0, x1, _]| x0 >= 0.0 && x1 - x0 == 2.0));
        assert_eq!(composing(&lapce, other), (None, None));
    }
    // It goes with the focus, and is not given to the shell.
    open_confirmed(&mut lapce, "a.txt");
    assert_eq!(composing(&lapce, second), (None, None));
    assert!(!text(&lapce, second).trim_end().ends_with("ni"));
}

pub fn nothing_is_composed_in_a_terminal_in_vims_normal_mode() {
    let fixture = two_files().settings("[core]\nmodal = true\n");
    let mut shown = Shown::new(fixture, FIRST_LINES);
    let id = shown.id;
    compose(&mut shown.lapce, "ni");
    assert_eq!(composing(&shown.lapce, id).0, some("ni"));
    let before = text(&shown.lapce, id);
    read_terminal(&shown.lapce, id, |terminal| {
        let kind = CommandKind::Edit(EditCommand::NormalMode);
        let command = LapceCommand { kind, data: None };
        terminal.run_command(&command, None, Default::default());
    });
    shown.lapce.settle();
    assert_eq!(composing(&shown.lapce, id).0, None);
    compose(&mut shown.lapce, "ni");
    assert_eq!(composing(&shown.lapce, id).0, None);
    shown.lapce.send_ime(Ime::Commit("ni".to_string()));
    shown.lapce.settle();
    assert_eq!(text(&shown.lapce, id), before);
}
