//! The comments of a review sent into a terminal, and the way back.

use std::{
    fs,
    io::{Read, Write as _},
    os::fd::FromRawFd as _,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use alacritty_terminal::grid::Scroll;
use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
use lapce_app::{
    app::AppCommand,
    caret_note::Why,
    command::{InternalCommand, LapceWorkbenchCommand, WindowCommand},
    editor::{diff_rows::Side, unified::DiffView},
    panel::kind::PanelKind,
    review::send_to::NotSent,
    window_tab::{Focus, WindowTabData},
    workspace::LapceWorkspace,
};
use lapce_core::mode::Mode;
use lapce_rpc::{
    buffer::BufferId,
    proxy::ProxyResponse,
    terminal::{InFront, ProgramKind, TermId},
};

use crate::{
    comment_box::{in_review, is_open, press, put, wait_for_the_work},
    comment_list::{caret, menu, rows, wait_for_numbers, write},
    driver::{Lapce, has_node, nodes},
    edit_menu::{clipboard, set_clipboard},
    review_files::{files, go_to, path_of, turn_off, wait_for_kind},
    tests::{git_in, move_pointer, pass_time},
};

/// The argument that has this program be an agent.
pub const AGENT: &str = "--as-an-agent";

/// What ends the agent, as ctrl-d does.
const END: u8 = 4;

/// What has the agent take pastes no longer.
const NO_PASTES: u8 = 0x10;

/// Writes all that comes from its terminal into `out`, byte by byte.
pub fn agent(out: &Path) -> ! {
    // SAFETY: `modes` is filled before it is read, and 0 is the terminal.
    let before = unsafe {
        let mut modes = std::mem::zeroed::<libc::termios>();
        assert_eq!(libc::tcgetattr(0, &mut modes), 0);
        let before = modes;
        libc::cfmakeraw(&mut modes);
        assert_eq!(libc::tcsetattr(0, libc::TCSANOW, &modes), 0);
        before
    };
    // SAFETY: 0 is open, and it stays so.
    let mut terminal =
        std::mem::ManuallyDrop::new(unsafe { fs::File::from_raw_fd(0) });
    let mut file = fs::File::create(out).unwrap();
    if !out.ends_with("takes-none") {
        terminal.write_all(b"\x1b[?2004h").unwrap();
    }
    // The terminal can still show what the one before has said.
    let name = out.file_name().unwrap().to_str().unwrap();
    write!(terminal, "it reads {name}.").unwrap();
    let mut byte = [0];
    while terminal.read_exact(&mut byte).is_ok() && byte[0] != END {
        if byte[0] == NO_PASTES {
            terminal.write_all(b"\x1b[?2004l").unwrap();
            continue;
        }
        file.write_all(&byte).unwrap();
    }
    let _ = terminal.write_all(b"\x1b[?2004l");
    // SAFETY: these are the modes from before.
    unsafe { libc::tcsetattr(0, libc::TCSANOW, &before) };
    std::process::exit(0)
}

/// The window tab `index`, those of the first window first.
fn in_tab<T: Send + 'static>(
    lapce: &Lapce,
    index: usize,
    act: impl FnOnce(&Rc<WindowTabData>) -> T + Send + 'static,
) -> T {
    lapce.with_app(move |app| {
        let windows = app.windows.get_untracked();
        let mut windows: Vec<_> = windows.iter().collect();
        windows.sort_by_key(|(id, _)| id.into_raw());
        let tabs = windows
            .iter()
            .flat_map(|(_, window)| window.window_tabs.get_untracked());
        let tabs: Vec<_> = tabs.map(|(_, tab)| tab).collect();
        act(&tabs[index])
    })
}

fn terminals(lapce: &Lapce, tab: usize) -> Vec<TermId> {
    in_tab(lapce, tab, |tab| {
        tab.terminal.tab_info.with_untracked(|info| {
            let groups = info.tabs.iter();
            let all = groups.flat_map(|(_, of)| of.terminals.get_untracked());
            all.map(|(_, terminal)| terminal.term_id).collect()
        })
    })
}

fn type_into(lapce: &Lapce, tab: usize, id: TermId, text: &str) {
    let text = text.to_string();
    in_tab(lapce, tab, move |tab| {
        tab.common.proxy.terminal_write(id, text)
    });
}

/// Starts an agent in the terminal `id` of a window tab, and gives the file of what it gets.
fn start_agent(lapce: &mut Lapce, tab: usize, id: TermId, name: &str) -> PathBuf {
    start(lapce, tab, id, "agent", name)
}

/// As [`start_agent`], for a program of the name `program`.
fn start(
    lapce: &mut Lapce,
    tab: usize,
    id: TermId,
    program: &str,
    name: &str,
) -> PathBuf {
    let folder = lapce.fixture.profile().to_path_buf();
    let agent = folder.join(program);
    if !agent.exists() {
        std::os::unix::fs::symlink(std::env::current_exe().unwrap(), &agent)
            .unwrap();
    }
    let out = folder.join(name);
    let line = format!("{} {AGENT} {}\r", agent.display(), out.display());
    type_into(lapce, tab, id, &line);
    let reads = format!("it reads {name}.");
    let is_there = move |lapce: &Lapce| text(lapce, tab, id).contains(&reads);
    let tell = move |lapce: &Lapce| how_it_stands(lapce, tab, id);
    lapce.wait_until_app_or_tell(&format!("{program} reads {name}"), is_there, tell);
    lapce.settle();
    out
}

fn text(lapce: &Lapce, tab: usize, id: TermId) -> String {
    in_tab(lapce, tab, move |tab| {
        let terminal = tab.terminal.get_terminal(&id).unwrap();
        let raw = terminal.raw.get_untracked();
        let raw = raw.read();
        let cells = raw.term.renderable_content().display_iter;
        cells.map(|cell| cell.cell.c).collect()
    })
}

/// None if the proxy does not answer.
fn in_front(lapce: &Lapce, tab: usize, id: TermId) -> Option<InFront> {
    let (send, answer) = std::sync::mpsc::channel();
    in_tab(lapce, tab, move |tab| {
        tab.common.proxy.terminal_in_front(id, move |answer| {
            let _ = send.send(answer);
        });
    });
    match answer.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(ProxyResponse::TerminalInFront { in_front })) => Some(in_front),
        _ => None,
    }
}

fn how_it_stands(lapce: &Lapce, tab: usize, id: TermId) -> String {
    let in_front = in_front(lapce, tab, id);
    let text = text(lapce, tab, id);
    format!(
        "; in front: {in_front:?}; on the screen: {:?}",
        text.trim_end()
    )
}

/// Ends the agent, and waits for the shell. The Enter of a line that comes while the terminal is
/// still as the agent had it does not end the line for dash on Linux.
fn end_agent(lapce: &mut Lapce, tab: usize, id: TermId) {
    type_into(lapce, tab, id, "\x04");
    let is_shell = move |lapce: &Lapce| {
        matches!(
            in_front(lapce, tab, id),
            Some(InFront::Program(of)) if of.kind == ProgramKind::Shell
        )
    };
    let tell = move |lapce: &Lapce| how_it_stands(lapce, tab, id);
    lapce.wait_until_app_or_tell("the shell is back", is_shell, tell);
}

fn got(out: &Path) -> String {
    fs::read_to_string(out).unwrap()
}

/// What it got since `before` as one paste.
#[track_caller]
fn one_paste(lapce: &mut Lapce, out: &Path, before: &str) -> String {
    let file = out.to_path_buf();
    lapce.wait_until("the end of a paste", move || {
        got(&file).ends_with("\x1b[201~")
    });
    let all = got(out);
    let paste = all.strip_prefix(before).unwrap();
    let text = paste.strip_prefix("\x1b[200~").unwrap();
    let text = text.strip_suffix("\x1b[201~").unwrap();
    assert!(!text.contains(char::is_control), "{text:?}");
    assert!(text.starts_with("Review comments. "), "{text:?}");
    text.to_string()
}

fn send(lapce: &mut Lapce, tab: usize, command: LapceWorkbenchCommand) {
    in_tab(lapce, tab, |tab| tab.common.workbench_command.send(command));
    lapce.settle();
}

fn shift_p(lapce: &mut Lapce) {
    lapce.press_key("p", &["shift"]);
    lapce.settle();
}

fn back(lapce: &mut Lapce) {
    lapce.press_key("`", &["ctrl"]);
    lapce.settle();
}

/// The rows of the palette, with "-" before one that cannot be chosen, and ">" before the one that
/// the keys are at.
fn choices(lapce: &mut Lapce) -> Vec<String> {
    let o = lapce.wait_for("the palette", |o| {
        has_node(o, &format!("ListBoxOption \"{}", std::env::consts::OS))
    });
    let row = |node: &str| {
        let name = node.strip_prefix("ListBoxOption \"")?.split('"').next()?;
        // The title of each terminal of the tests, which is not in the other lists.
        if !name.starts_with(std::env::consts::OS) {
            return None;
        }
        let sign = match (node.contains(" disabled"), node.contains(" selected")) {
            (true, _) => "-",
            (_, true) => ">",
            _ => " ",
        };
        Some(format!("{sign} {name}"))
    };
    nodes(&o).filter_map(row).collect()
}

fn note(lapce: &Lapce, tab: usize) -> Option<Why> {
    in_tab(lapce, tab, |tab| {
        let note = tab.common.caret_note.get_untracked();
        note.map(|note| note.why)
    })
}

fn focus(lapce: &Lapce, tab: usize) -> Focus {
    in_tab(lapce, tab, |tab| tab.common.focus.get_untracked())
}

const IN_TERMINAL: Focus = Focus::Panel(PanelKind::Terminal);

fn has_terminal_panel(lapce: &Lapce, tab: usize) -> bool {
    in_tab(lapce, tab, |tab| {
        tab.panel.is_panel_visible(&PanelKind::Terminal)
    })
}

fn split(lapce: &mut Lapce, tab: usize, of: TermId) {
    in_tab(lapce, tab, move |tab| tab.terminal.split(of));
    lapce.settle();
}

/// a.txt in Review with a comment on line 18, and the caret there.
fn with_a_comment() -> Lapce {
    let mut lapce = in_review(files(&["a.txt"], &["b.txt"]));
    write(&mut lapce, Side::Right, 18, "Why?");
    assert!(!is_open(&lapce));
    wait_for_numbers(&mut lapce);
    bring_forward(&lapce, 0);
    lapce
}

/// As the system tells it of the window that gets the keys, the first one or another.
fn bring_forward(lapce: &Lapce, index: usize) {
    lapce.with_app(move |app| {
        let windows = app.windows.get_untracked();
        let mut ids: Vec<_> = windows.keys().copied().collect();
        ids.sort_by_key(|id| id.into_raw());
        app.active_window.set(ids[index]);
    });
}

/// One paste and no Enter, and the way back once.
pub fn comments_go_to_an_agent_and_ctrl_backtick_leads_back() {
    let mut lapce = with_a_comment();
    let id = terminals(&lapce, 0)[0];
    let out = start_agent(&mut lapce, 0, id, "got");
    set_clipboard(&lapce, "as it was");
    put(&mut lapce, DiffView::SideBySide, Side::Right, 20);
    assert!(has_node(&lapce.snapshot(), "Button \"Send\""));

    shift_p(&mut lapce);
    let rows = choices(&mut lapce);
    assert_eq!(rows.len(), 1, "it asks with one too: {rows:?}");
    assert!(
        rows[0].starts_with("> ") && rows[0].contains("agent"),
        "{rows:?}"
    );
    assert_eq!(got(&out), "");
    press(&mut lapce, "Enter");
    let text = one_paste(&mut lapce, &out, "");
    assert!(text.contains(" 1) a.txt:18 “"), "{text}");
    assert!(
        text.ends_with("” Why? End of 1 comment, the last is 1)."),
        "{text}"
    );
    lapce.wait_until_app("the terminal has the keys", |lapce| {
        focus(lapce, 0) == IN_TERMINAL
    });
    assert_eq!(clipboard(&lapce), "as it was");
    lapce.settle();
    let o = lapce.snapshot();
    assert!(has_node(&o, "Button \"Send Again\""), "{o}");

    back(&mut lapce);
    assert_eq!(focus(&lapce, 0), Focus::Workbench);
    assert_eq!(caret(&lapce), (Side::Right, 20));
    assert!(has_terminal_panel(&lapce, 0), "it stays open");
    // One that a person has gone to hides.
    back(&mut lapce);
    assert_eq!(focus(&lapce, 0), IN_TERMINAL);
    back(&mut lapce);
    assert_eq!(focus(&lapce, 0), Focus::Workbench);
    assert!(!has_terminal_panel(&lapce, 0));

    // It is not asked again, and the new one goes alone.
    write(&mut lapce, Side::Right, 22, "And this?");
    wait_for_numbers(&mut lapce);
    let o = lapce.wait_for("one is new", |o| has_node(o, "Button \"Send 1 New\""));
    assert!(!has_node(&o, "ListBoxOption \"agent"));
    let before = got(&out);
    shift_p(&mut lapce);
    let file = out.clone();
    let len = before.len();
    lapce.wait_until("more", move || got(&file).len() > len);
    let text = one_paste(&mut lapce, &out, &before);
    assert!(
        text.contains("And this?") && !text.contains("Why?"),
        "{text}"
    );
    lapce.wait_until_app("the terminal has the keys", |lapce| {
        focus(lapce, 0) == IN_TERMINAL
    });
    // The keys are the agent's.
    let before = got(&out);
    lapce.type_keys("x");
    let file = out.clone();
    lapce.wait_until("the letter", move || got(&file) == format!("{before}x"));
}

/// It is as high as the window for the agent's answer to be read, and in the way of the text then.
pub fn the_way_back_ends_a_maximized_terminal() {
    let mut lapce = with_a_comment();
    let id = terminals(&lapce, 0)[0];
    let out = start_agent(&mut lapce, 0, id, "got");
    shift_p(&mut lapce);
    choices(&mut lapce);
    press(&mut lapce, "Enter");
    one_paste(&mut lapce, &out, "");
    lapce.wait_until_app("the terminal has the keys", |lapce| {
        focus(lapce, 0) == IN_TERMINAL
    });
    let is_text_there = |lapce: &mut Lapce| lapce.snapshot().contains("a.txt 18");
    assert!(is_text_there(&mut lapce));
    send(&mut lapce, 0, LapceWorkbenchCommand::ToggleMaximizedPanel);
    assert!(!is_text_there(&mut lapce));
    back(&mut lapce);
    assert_eq!(focus(&lapce, 0), Focus::Workbench);
    assert!(is_text_there(&mut lapce), "{}", lapce.snapshot());
    assert!(has_terminal_panel(&lapce, 0), "it stays open");
}

/// What was the agent's terminal a moment ago is a shell's.
pub fn a_shell_gets_none_of_the_comments() {
    let mut lapce = with_a_comment();
    let id = terminals(&lapce, 0)[0];
    let not_sent = |name: &str| Some(Why::NotSent(NotSent::Shell(name.to_string())));
    let assert_copied = |lapce: &mut Lapce, after: &str| {
        lapce.wait_until_app(after, move |lapce| note(lapce, 0) == not_sent("sh"));
        let copied = clipboard(lapce);
        assert!(copied.contains("Why?") && copied.contains('\n'), "{copied}");
        assert_eq!(focus(lapce, 0), Focus::Workbench, "{after}");
        assert_eq!(
            note(lapce, 0).unwrap().words(),
            "Copied, not sent: sh would run the lines. Start an agent in that \
             terminal."
        );
        let shown = crate::terminal::text(lapce, id);
        assert!(!shown.contains("Why?"), "{shown}");
        press(lapce, "Escape");
        set_clipboard(lapce, "nothing of it");
    };
    shift_p(&mut lapce);
    assert_copied(&mut lapce, "a shell alone");

    let out = start_agent(&mut lapce, 0, id, "got");
    shift_p(&mut lapce);
    choices(&mut lapce);
    press(&mut lapce, "Enter");
    one_paste(&mut lapce, &out, "");
    lapce.wait_until_app("the terminal has the keys", |lapce| {
        focus(lapce, 0) == IN_TERMINAL
    });
    back(&mut lapce);
    let before = got(&out);
    end_agent(&mut lapce, 0, id);
    shift_p(&mut lapce);
    assert_copied(&mut lapce, "the agent has ended");
    assert_eq!(got(&out), before);

    // One that has not asked for pastes in one piece could take a line for an answer.
    let out = start_agent(&mut lapce, 0, id, "takes-none");
    shift_p(&mut lapce);
    let why = Why::NotSent(NotSent::NoPastes("agent".to_string()));
    lapce.wait_until_app("why", move |lapce| note(lapce, 0) == Some(why.clone()));
    assert_eq!(got(&out), "");
    press(&mut lapce, "Escape");
    end_agent(&mut lapce, 0, id);

    // Nobody can tell what is in front inside this one.
    let out = start(&mut lapce, 0, id, "tmux", "inside");
    shift_p(&mut lapce);
    let why = Why::NotSent(NotSent::LeadsElsewhere("tmux".to_string()));
    lapce.wait_until_app("why", move |lapce| note(lapce, 0) == Some(why.clone()));
    assert_eq!(
        note(&lapce, 0).unwrap().words(),
        "Copied, not sent: what runs inside tmux cannot be seen. Paste them to your \
         agent."
    );
    assert_eq!(got(&out), "");
}

/// The tip of the button with this name.
#[track_caller]
fn assert_tip(lapce: &mut Lapce, button: &str, tip: &str) {
    lapce.settle();
    let (x, y, w, h) = lapce.node_bounds(&format!("Button \"{button}\""));
    move_pointer(lapce, 1.0, 1.0);
    pass_time(lapce, 1000);
    move_pointer(lapce, x + w / 2.0, y + h / 2.0);
    pass_time(lapce, 1000);
    let tip = format!("Label value={tip:?}");
    lapce.wait_for(&tip, |o| has_node(o, &tip));
    move_pointer(lapce, 1.0, 1.0);
    pass_time(lapce, 1000);
}

/// It is scrolled up in a tab behind another too, and comes to the front at its input.
pub fn the_button_and_its_menu_tell_where_the_comments_go() {
    let mut lapce = with_a_comment();
    let id = terminals(&lapce, 0)[0];
    for n in 0..60 {
        type_into(&lapce, 0, id, &format!("echo {n}\r"));
    }
    let out = start_agent(&mut lapce, 0, id, "got");
    assert_eq!(
        menu(&mut lapce),
        ["Send 1 Comment", "Send To...", "Copy 1 Comment"]
    );
    assert_tip(&mut lapce, "Send", "To a terminal of your choice");
    let offset = |lapce: &Lapce| {
        in_tab(lapce, 0, move |tab| {
            let raw = tab.terminal.get_terminal(&id).unwrap().raw;
            let raw = raw.get_untracked();
            let raw = raw.read();
            raw.term.grid().display_offset()
        })
    };
    in_tab(&lapce, 0, move |tab| {
        let raw = tab.terminal.get_terminal(&id).unwrap().raw;
        let raw = raw.get_untracked();
        raw.write().term.scroll_display(Scroll::Top);
        tab.terminal.new_tab(None);
    });
    lapce.settle();
    assert!(offset(&lapce) > 0);
    lapce.focus_editor();
    shift_p(&mut lapce);
    choices(&mut lapce);
    press(&mut lapce, "Enter");
    one_paste(&mut lapce, &out, "");
    lapce.wait_until_app("the terminal has the keys", move |lapce| {
        focus(lapce, 0) == IN_TERMINAL
            && in_tab(lapce, 0, |tab| {
                let group = tab.terminal.active_tab(false).unwrap();
                group.active_terminal(false).unwrap().term_id
            }) == id
    });
    assert_eq!(offset(&lapce), 0);
    assert_tip(&mut lapce, "Send Again", "To agent on main");
    assert_eq!(menu(&mut lapce), ["Send Again", "Send To...", "Copy Again"]);
    write(&mut lapce, Side::Right, 22, "And this?");
    wait_for_numbers(&mut lapce);
    let all = [
        "Send 1 New",
        "Send All 2",
        "Send To...",
        "Copy 1 New",
        "Copy All 2",
    ];
    assert_eq!(menu(&mut lapce), all);
}

pub fn a_terminal_that_gets_none_is_dim_and_last_and_passed_over() {
    let mut lapce = with_a_comment();
    let first = terminals(&lapce, 0)[0];
    split(&mut lapce, 0, first);
    split(&mut lapce, 0, first);
    let ids = terminals(&lapce, 0);
    let outs =
        [1, 2].map(|at| start_agent(&mut lapce, 0, ids[at], &format!("got-{at}")));
    shift_p(&mut lapce);
    let rows = choices(&mut lapce);
    let signs: Vec<_> = rows.iter().map(|row| &row[..2]).collect();
    assert_eq!(signs, ["> ", "  ", "- "], "{rows:?}");
    assert!(rows[2].ends_with("sh would run the lines"), "{rows:?}");
    let at = |lapce: &mut Lapce| {
        choices(lapce).iter().position(|row| row.starts_with('>'))
    };
    for expected in [1, 0, 1] {
        press(&mut lapce, "ArrowDown");
        assert_eq!(at(&mut lapce), Some(expected));
    }
    press(&mut lapce, "ArrowUp");
    press(&mut lapce, "ArrowUp");
    assert_eq!(at(&mut lapce), Some(1));
    // A shell alone fits, and Enter on it does nothing.
    lapce.type_text("sh would");
    lapce.wait_until_app("one row", |lapce| {
        in_tab(lapce, 0, |tab| {
            tab.palette.filtered_items.with_untracked(|all| all.len()) == 1
        })
    });
    lapce.settle();
    press(&mut lapce, "Enter");
    assert_eq!(focus(&lapce, 0), Focus::Palette);
    press(&mut lapce, "Escape");
    assert_eq!(note(&lapce, 0), None);

    // The second, and then it goes there unasked.
    shift_p(&mut lapce);
    choices(&mut lapce);
    press(&mut lapce, "ArrowDown");
    press(&mut lapce, "Enter");
    one_paste(&mut lapce, &outs[1], "");
    lapce.wait_until_app("its split has the keys", |lapce| {
        in_tab(lapce, 0, |tab| {
            let active = tab.terminal.active_tab(false).unwrap();
            let active = active.active.get_untracked();
            active == 2 && tab.common.focus.get_untracked() == IN_TERMINAL
        })
    });
    back(&mut lapce);
    // It is asked if a person wants to, and the last one is first.
    send(&mut lapce, 0, LapceWorkbenchCommand::SendCommentsTo);
    choices(&mut lapce);
    press(&mut lapce, "ArrowDown");
    press(&mut lapce, "Enter");
    one_paste(&mut lapce, &outs[0], "");
}

pub fn without_a_terminal_the_button_copies() {
    let mut lapce = with_a_comment();
    let id = terminals(&lapce, 0)[0];
    in_tab(&lapce, 0, move |tab| tab.terminal.close_terminal(&id));
    lapce.settle();
    let o = lapce.snapshot();
    assert!(has_node(&o, "Button \"Copy\"") && !has_node(&o, "Button \"Send\""));
    lapce.focus_editor();
    shift_p(&mut lapce);
    assert_eq!(note(&lapce, 0), Some(Why::NoTerminal));
    let o = lapce.snapshot();
    assert!(o.contains("No terminal is open."), "{o}");
    // Where the panel has the keys, its list says it.
    in_tab(&lapce, 0, |tab| tab.show_panel(PanelKind::Review));
    lapce.settle();
    press(&mut lapce, "Escape");
    let said = |lapce: &mut Lapce| lapce.snapshot().contains("No terminal is open.");
    assert!(!said(&mut lapce));
    shift_p(&mut lapce);
    assert!(said(&mut lapce));
    press(&mut lapce, "Escape");
    assert!(!said(&mut lapce));
}

fn new_tab(lapce: &mut Lapce) {
    let workspace = LapceWorkspace {
        path: Some(lapce.fixture.workspace().to_path_buf()),
        ..Default::default()
    };
    lapce.with_app(move |app| {
        let windows = app.windows.get_untracked();
        let window = windows.values().next().unwrap();
        let end = true;
        window.run_window_command(WindowCommand::NewWorkspaceTab { workspace, end });
        window.active.set(0);
    });
    lapce.settle();
}

fn active_tab(lapce: &Lapce) -> usize {
    lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        windows.values().next().unwrap().active.get_untracked()
    })
}

/// Its panel is hidden and it is in vim's normal mode. It leads back though the file was closed.
pub fn a_terminal_of_another_window_tab_comes_to_the_front() {
    let mut lapce = with_a_comment();
    new_tab(&mut lapce);
    let id = terminals(&lapce, 1)[0];
    let out = start_agent(&mut lapce, 1, id, "got");
    in_tab(&lapce, 1, move |tab| {
        let terminal = tab.terminal.get_terminal(&id).unwrap();
        terminal.mode.set(Mode::Normal);
        tab.panel.hide_panel(&PanelKind::Terminal);
    });
    lapce.settle();
    put(&mut lapce, DiffView::SideBySide, Side::Right, 20);
    shift_p(&mut lapce);
    let rows = choices(&mut lapce);
    assert!(rows[0].contains("agent"), "{rows:?}");
    assert!(rows[0].ends_with("another window tab"), "{rows:?}");
    press(&mut lapce, "Enter");
    one_paste(&mut lapce, &out, "");
    lapce.wait_until_app("the other tab", |lapce| active_tab(lapce) == 1);
    lapce.settle();
    assert_eq!(focus(&lapce, 1), IN_TERMINAL);
    assert!(has_terminal_panel(&lapce, 1));
    in_tab(&lapce, 1, move |tab| {
        let terminal = tab.terminal.get_terminal(&id).unwrap();
        assert_eq!(terminal.mode.get_untracked(), Mode::Terminal);
    });
    in_tab(&lapce, 0, |tab| {
        tab.main_split.editor_tab_child_close_active();
    });
    lapce.settle();
    back(&mut lapce);
    assert_eq!(active_tab(&lapce), 0);
    lapce.wait_until_app("the file is open again", |lapce| {
        in_tab(lapce, 0, |tab| tab.main_split.active_diff().is_some())
    });
    lapce.settle();
    assert_eq!(caret(&lapce), (Side::Right, 20));
    assert!(has_terminal_panel(&lapce, 1), "it stays there");

    // It leads back once: then it hides, as it always did.
    lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        windows.values().next().unwrap().active.set(1);
    });
    lapce.settle();
    back(&mut lapce);
    assert_eq!(active_tab(&lapce), 1);
    assert!(!has_terminal_panel(&lapce, 1));
}

pub fn a_terminal_that_was_left_leads_back_no_more() {
    let mut lapce = with_a_comment();
    go_to(&mut lapce, "b.txt", Some(5), true);
    wait_for_kind(&mut lapce, "b.txt", false);
    let id = terminals(&lapce, 0)[0];
    let out = start_agent(&mut lapce, 0, id, "got");
    in_tab(&lapce, 0, |tab| tab.show_panel(PanelKind::Review));
    lapce.settle();
    shift_p(&mut lapce);
    choices(&mut lapce);
    press(&mut lapce, "Enter");
    one_paste(&mut lapce, &out, "");
    lapce.wait_until_app("the terminal has the keys", |lapce| {
        focus(lapce, 0) == IN_TERMINAL
    });
    lapce.settle();
    // From the panel it leads to the panel.
    back(&mut lapce);
    assert_eq!(focus(&lapce, 0), Focus::Panel(PanelKind::Review));
    assert!(has_terminal_panel(&lapce, 0), "it stays open");
    let before = got(&out);
    shift_p(&mut lapce);
    let (file, len) = (out.clone(), before.len());
    lapce.wait_until("more", move || got(&file).len() > len);
    one_paste(&mut lapce, &out, &before);
    lapce.wait_until_app("the terminal has the keys", |lapce| {
        focus(lapce, 0) == IN_TERMINAL
    });
    lapce.settle();
    lapce.focus_editor();
    lapce.settle();
    in_tab(&lapce, 0, |tab| tab.show_panel(PanelKind::Terminal));
    lapce.settle();
    back(&mut lapce);
    assert_eq!(focus(&lapce, 0), Focus::Workbench);
    assert!(!has_terminal_panel(&lapce, 0));
}

/// The other window has the same work, and knows where it went.
pub fn each_window_sends_to_the_terminal_of_the_work() {
    let mut lapce = with_a_comment();
    let first = lapce.windows()[0];
    let folder = Some(lapce.fixture.workspace().to_path_buf());
    lapce.with_app(|app| app.run_app_command(AppCommand::NewWindow { folder }));
    lapce.wait_until_app("the window", |lapce| {
        lapce.with_app(|app| app.windows.with_untracked(|all| all.len())) == 2
    });
    lapce.settle();
    let windows = lapce.windows();
    let other = *windows.iter().find(|of| **of != first).unwrap();
    lapce.wait_until_app("its work", |lapce| {
        in_tab(lapce, 1, |tab| tab.review.work().is_some())
    });
    lapce.settle();
    let id = terminals(&lapce, 1)[0];
    let out = start_agent(&mut lapce, 1, id, "got");
    lapce.switch_to_window(first);
    lapce.focus_editor();
    shift_p(&mut lapce);
    choices(&mut lapce);
    press(&mut lapce, "Enter");
    one_paste(&mut lapce, &out, "");
    lapce.wait_until_app("the terminal has the keys", |lapce| {
        focus(lapce, 1) == IN_TERMINAL
    });
    bring_forward(&lapce, 1);
    in_tab(&lapce, 0, |tab| tab.show_panel(PanelKind::FileExplorer));
    lapce.settle();
    lapce.switch_to_window(other);
    back(&mut lapce);
    assert_eq!(focus(&lapce, 0), Focus::Workbench);
    assert_eq!(focus(&lapce, 1), IN_TERMINAL);

    let before = got(&out);
    in_tab(&lapce, 1, |tab| {
        tab.common.focus.set(Focus::Workbench);
        tab.common
            .workbench_command
            .send(LapceWorkbenchCommand::SendAllComments);
    });
    let (file, len) = (out.clone(), before.len());
    lapce.wait_until("more", move || got(&file).len() > len);
    one_paste(&mut lapce, &out, &before);
}

/// Two in one go are one.
pub fn a_second_send_while_one_is_on_its_way_does_nothing() {
    let mut lapce = with_a_comment();
    let id = terminals(&lapce, 0)[0];
    let out = start_agent(&mut lapce, 0, id, "got");
    shift_p(&mut lapce);
    choices(&mut lapce);
    press(&mut lapce, "Enter");
    one_paste(&mut lapce, &out, "");
    lapce.settle();
    let before = got(&out);
    in_tab(&lapce, 0, |tab| {
        for _ in 0..3 {
            tab.review.send_comments(true, false);
        }
    });
    let (file, len) = (out.clone(), before.len());
    lapce.wait_until("more", move || got(&file).len() > len);
    lapce.settle();
    let more = got(&out)[before.len()..].matches("\x1b[200~").count();
    assert_eq!(more, 1);
}

/// A file whose reader waits till the end of it, which holds the proxy up.
struct Held {
    path: PathBuf,
    end: fs::File,
}

impl Held {
    /// The proxy of the window tab `tab`.
    fn new(lapce: &Lapce, tab: usize) -> Held {
        let path = lapce.fixture.profile().join("held");
        let name = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        // SAFETY: `name` ends with a 0 and lives until after the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let of = path.clone();
        in_tab(lapce, tab, move |tab| {
            let proxy = &tab.common.proxy;
            proxy.new_buffer(BufferId::next(), of, |_| {});
        });
        // It opens once the proxy reads.
        let end = fs::File::options().write(true).open(&path).unwrap();
        Held { path, end }
    }

    fn let_go(self) {
        drop(self.end);
        fs::remove_file(self.path).unwrap();
    }
}

/// Lapce does not settle while its proxy is held up.
fn pass_held(lapce: &mut Lapce, millis: u64) {
    let step = Duration::from_millis(300);
    let _ = lapce.settle_within(step);
    lapce.with_headless(move |lapce| {
        lapce.app.advance_clock(Duration::from_millis(millis))
    });
    let _ = lapce.settle_within(step);
}

/// What comes after the time is over changes nothing in Lapce.
pub fn a_terminal_that_does_not_answer_in_time_is_not_waited_for() {
    let mut lapce = with_a_comment();
    let id = terminals(&lapce, 0)[0];
    let out = start_agent(&mut lapce, 0, id, "got");
    set_clipboard(&lapce, "as it was");

    let held = Held::new(&lapce, 0);
    lapce.press_key("p", &["shift"]);
    pass_held(&mut lapce, 900);
    assert_eq!(note(&lapce, 0), None);
    pass_held(&mut lapce, 200);
    assert_eq!(note(&lapce, 0), Some(Why::NotSent(NotSent::NotKnown)));
    assert!(clipboard(&lapce).contains("Why?"));
    held.let_go();
    lapce.settle();
    assert_eq!(note(&lapce, 0), Some(Why::NotSent(NotSent::NotKnown)));
    assert_eq!(got(&out), "");
    press(&mut lapce, "Escape");

    set_clipboard(&lapce, "as it was");
    shift_p(&mut lapce);
    choices(&mut lapce);
    let held = Held::new(&lapce, 0);
    lapce.press_key("Enter", &[]);
    pass_held(&mut lapce, 4900);
    assert_eq!(note(&lapce, 0), None);
    assert_eq!(clipboard(&lapce), "as it was");
    pass_held(&mut lapce, 200);
    assert_eq!(note(&lapce, 0), Some(Why::NoAnswer));
    assert!(clipboard(&lapce).contains("Why?"));
    held.let_go();
    one_paste(&mut lapce, &out, "");
    lapce.settle();
    assert_eq!(focus(&lapce, 0), Focus::Workbench);
    assert_eq!(note(&lapce, 0), Some(Why::NoAnswer));
}

fn windows_and_tabs(lapce: &Lapce) -> Vec<usize> {
    lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        let tabs = windows.values().map(|of| of.window_tabs);
        tabs.map(|tabs| tabs.with_untracked(|tabs| tabs.len()))
            .collect()
    })
}

fn close_first_tab(lapce: &Lapce) {
    lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        let window = windows.values().next().unwrap();
        let index = Some(0);
        window.run_window_command(WindowCommand::CloseWorkspaceTab { index });
    });
}

fn close_first_window(lapce: &Lapce) {
    lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        let id = *windows.keys().min_by_key(|id| id.into_raw()).unwrap();
        app.run_app_command(AppCommand::CloseWindow(id));
    });
}

/// Closes what sent the comments in the look or the paste, with the agent in the window tab 1 and
/// `left` there after it.
#[track_caller]
fn close_on_the_way(
    mut lapce: Lapce,
    close: fn(&Lapce),
    is_in_the_paste: bool,
    left: &[usize],
) {
    let id = terminals(&lapce, 1)[0];
    let out = start_agent(&mut lapce, 1, id, "got");
    set_clipboard(&lapce, "as it was");
    let held = if is_in_the_paste {
        shift_p(&mut lapce);
        choices(&mut lapce);
        let held = Held::new(&lapce, 1);
        lapce.press_key("Enter", &[]);
        held
    } else {
        let held = Held::new(&lapce, 1);
        lapce.press_key("p", &["shift"]);
        held
    };
    pass_held(&mut lapce, 100);
    close(&lapce);
    pass_held(&mut lapce, 100);
    assert_eq!(windows_and_tabs(&lapce), left);
    let left_window = lapce.windows()[0];
    lapce.switch_to_window(left_window);
    pass_held(&mut lapce, 6000);
    held.let_go();
    lapce.settle();
    assert_eq!(windows_and_tabs(&lapce), left);
    assert_eq!(clipboard(&lapce), "as it was");
    if is_in_the_paste {
        one_paste(&mut lapce, &out, "");
    } else {
        assert_eq!(got(&out), "");
    }
}

fn with_two_tabs() -> Lapce {
    let mut lapce = with_a_comment();
    new_tab(&mut lapce);
    lapce
}

fn with_two_windows() -> Lapce {
    let mut lapce = with_a_comment();
    let first = lapce.windows()[0];
    let folder = Some(lapce.fixture.workspace().to_path_buf());
    lapce.with_app(|app| app.run_app_command(AppCommand::NewWindow { folder }));
    lapce.wait_until_app("the window", |lapce| windows_and_tabs(lapce).len() == 2);
    lapce.settle();
    lapce.switch_to_window(first);
    lapce.focus_editor();
    lapce
}

pub fn a_window_tab_closes_while_it_looks_for_a_terminal() {
    close_on_the_way(with_two_tabs(), close_first_tab, false, &[1]);
}

pub fn a_window_tab_closes_while_its_comments_are_pasted() {
    close_on_the_way(with_two_tabs(), close_first_tab, true, &[1]);
}

pub fn a_window_closes_while_it_looks_for_a_terminal() {
    close_on_the_way(with_two_windows(), close_first_window, false, &[1]);
}

pub fn a_window_closes_while_its_comments_are_pasted() {
    close_on_the_way(with_two_windows(), close_first_window, true, &[1]);
}

/// It ends so too where the program in it is the agent alone and that ends.
pub fn a_split_closes_while_it_gets_the_comments() {
    let mut lapce = with_a_comment();
    let first = terminals(&lapce, 0)[0];
    split(&mut lapce, 0, first);
    let id = terminals(&lapce, 0)[1];
    start_agent(&mut lapce, 0, id, "got");
    shift_p(&mut lapce);
    choices(&mut lapce);
    let held = Held::new(&lapce, 0);
    lapce.press_key("Enter", &[]);
    pass_held(&mut lapce, 100);
    in_tab(&lapce, 0, move |tab| tab.terminal.close_terminal(&id));
    pass_held(&mut lapce, 100);
    held.let_go();
    lapce.wait_until_app("what is left is a shell", |lapce| {
        note(lapce, 0) == Some(Why::NotSent(NotSent::Shell("sh".to_string())))
    });
    assert_eq!(terminals(&lapce, 0), [first]);
    assert!(clipboard(&lapce).contains("Why?"));
}

pub fn the_comments_of_another_branch_are_asked_for() {
    let mut lapce = with_a_comment();
    let id = terminals(&lapce, 0)[0];
    let out = start_agent(&mut lapce, 0, id, "got");
    shift_p(&mut lapce);
    choices(&mut lapce);
    press(&mut lapce, "Enter");
    one_paste(&mut lapce, &out, "");
    lapce.settle();
    back(&mut lapce);
    let folder = lapce.fixture.workspace().to_path_buf();
    git_in(&folder, &["checkout", "-q", "-b", "elsewhere"]);
    lapce.wait_until_app("the other work", |lapce| {
        let work = in_tab(lapce, 0, |tab| format!("{:?}", tab.review.work()));
        work.contains("elsewhere")
    });
    wait_for_the_work(&mut lapce);
    lapce.settle();
    write(&mut lapce, Side::Right, 22, "And this?");
    wait_for_numbers(&mut lapce);
    let before = got(&out);
    shift_p(&mut lapce);
    assert_eq!(choices(&mut lapce).len(), 1);
    assert_eq!(got(&out), before);
}

/// The agent has them, and there is no terminal to go to.
pub fn the_tab_of_the_terminal_closes_while_it_gets_the_comments() {
    let mut lapce = with_two_tabs();
    let id = terminals(&lapce, 1)[0];
    let out = start_agent(&mut lapce, 1, id, "got");
    shift_p(&mut lapce);
    choices(&mut lapce);
    let held = Held::new(&lapce, 1);
    lapce.press_key("Enter", &[]);
    pass_held(&mut lapce, 100);
    lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        let window = windows.values().next().unwrap();
        let index = Some(1);
        window.run_window_command(WindowCommand::CloseWorkspaceTab { index });
    });
    pass_held(&mut lapce, 100);
    held.let_go();
    pass_held(&mut lapce, 6000);
    lapce.settle();
    assert_eq!(windows_and_tabs(&lapce), [1]);
    assert_eq!(focus(&lapce, 0), Focus::Workbench);
    assert!(got(&out).matches("\x1b[200~").count() <= 1);
}

/// Each terminal, whether it is dim, and whether the keys are at it.
fn signs(lapce: &Lapce) -> Vec<(TermId, bool, bool)> {
    in_tab(lapce, 0, |tab| {
        let index = tab.palette.index.get_untracked();
        let all = tab.palette.filtered_items.get_untracked();
        let all = all.iter().enumerate();
        all.map(|(at, of)| (of.terminal().unwrap(), of.is_out(), at == index))
            .collect()
    })
}

/// Only the program in the terminal that had them last is asked for.
pub fn a_proxy_that_does_not_answer_holds_up_no_other_terminal() {
    let mut lapce = with_two_tabs();
    let id = terminals(&lapce, 0)[0];
    let out = start_agent(&mut lapce, 0, id, "got");
    let other = terminals(&lapce, 1)[0];
    start_agent(&mut lapce, 1, other, "other");

    // The first time it asks, with those that are known soon, and fills the row of the other.
    let held = Held::new(&lapce, 1);
    lapce.press_key("p", &["shift"]);
    pass_held(&mut lapce, 100);
    assert_ne!(focus(&lapce, 0), Focus::Palette);
    pass_held(&mut lapce, 150);
    assert_eq!(focus(&lapce, 0), Focus::Palette);
    assert_eq!(signs(&lapce), [(id, false, true), (other, true, false)]);
    held.let_go();
    lapce.wait_until_app("the other row", move |lapce| {
        signs(lapce) == [(id, false, true), (other, false, false)]
    });
    press(&mut lapce, "Enter");
    one_paste(&mut lapce, &out, "");
    lapce.wait_until_app("the terminal has the keys", |lapce| {
        focus(lapce, 0) == IN_TERMINAL
    });
    back(&mut lapce);

    let before = got(&out);
    let held = Held::new(&lapce, 1);
    lapce.press_key("p", &["shift"]);
    let (file, len) = (out.clone(), before.len());
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while got(&file).len() == len {
        assert!(std::time::Instant::now() < end, "it waits for the other");
        // The clock stands still.
        let _ = lapce.settle_within(Duration::from_millis(100));
    }
    held.let_go();
    one_paste(&mut lapce, &out, &before);
}

pub fn a_comment_that_is_changed_on_the_way_is_new_again() {
    let mut lapce = with_a_comment();
    let id = terminals(&lapce, 0)[0];
    let out = start_agent(&mut lapce, 0, id, "got");
    shift_p(&mut lapce);
    choices(&mut lapce);
    let held = Held::new(&lapce, 0);
    lapce.press_key("Enter", &[]);
    pass_held(&mut lapce, 100);
    let comment = crate::comment_box::kept(&lapce)[0].id.clone();
    in_tab(&lapce, 0, move |tab| {
        let text = "Why now?".to_string();
        let commented = tab.common.commented;
        commented.change(&comment, |comment| comment.set_text(text));
    });
    held.let_go();
    let text = one_paste(&mut lapce, &out, "");
    assert!(text.contains("Why?"), "{text}");
    lapce.wait_until_app("the terminal has the keys", |lapce| {
        focus(lapce, 0) == IN_TERMINAL
    });
    lapce.settle();
    let o = lapce.snapshot();
    assert!(has_node(&o, "Button \"Send\""), "{o}");
}

/// Sends to a split in the window tab 1, and gives it and the one beside it.
fn send_to_a_split(lapce: &mut Lapce) -> [TermId; 2] {
    let id = terminals(lapce, 1)[0];
    split(lapce, 1, id);
    let ids = terminals(lapce, 1);
    let out = start_agent(lapce, 1, ids[0], "got");
    lapce.focus_editor();
    shift_p(lapce);
    choices(lapce);
    press(lapce, "Enter");
    one_paste(lapce, &out, "");
    lapce.wait_until_app("the terminal has the keys", |lapce| {
        focus(lapce, 1) == IN_TERMINAL
    });
    lapce.settle();
    [ids[0], ids[1]]
}

pub fn a_terminal_that_was_left_for_another_leads_back_no_more() {
    let mut lapce = with_two_tabs();
    let [first, other] = send_to_a_split(&mut lapce);
    assert_eq!(active_tab(&lapce), 1);
    for id in [other, first] {
        in_tab(&lapce, 1, move |tab| tab.terminal.focus_terminal(id));
        lapce.settle();
    }
    back(&mut lapce);
    assert_eq!(active_tab(&lapce), 1);
    assert_eq!(focus(&lapce, 1), Focus::Workbench);
}

pub fn a_terminal_whose_window_was_left_leads_back_no_more() {
    let mut lapce = with_two_windows();
    let other = lapce.windows().into_iter().max().unwrap();
    send_to_a_split(&mut lapce);
    for index in [1, 0, 1] {
        bring_forward(&lapce, index);
        lapce.settle();
    }
    lapce.switch_to_window(other);
    back(&mut lapce);
    assert_eq!(focus(&lapce, 1), Focus::Workbench);
}

pub fn another_agent_in_the_chosen_terminal_is_asked_for() {
    let mut lapce = with_a_comment();
    let id = terminals(&lapce, 0)[0];
    let first = start_agent(&mut lapce, 0, id, "first");
    set_clipboard(&lapce, "as it was");
    shift_p(&mut lapce);
    choices(&mut lapce);
    end_agent(&mut lapce, 0, id);
    let second = start_agent(&mut lapce, 0, id, "second");
    press(&mut lapce, "Enter");
    lapce.wait_until_app("it asks again", |lapce| focus(lapce, 0) == Focus::Palette);
    assert_eq!(choices(&mut lapce).len(), 1);
    assert_eq!([got(&first), got(&second)], ["", ""]);
    press(&mut lapce, "Enter");
    one_paste(&mut lapce, &second, "");
    assert_eq!(got(&first), "");
    assert_eq!(clipboard(&lapce), "as it was");
}

pub fn an_agent_that_takes_pastes_no_longer_gets_none() {
    let mut lapce = with_a_comment();
    let id = terminals(&lapce, 0)[0];
    let out = start_agent(&mut lapce, 0, id, "got");
    shift_p(&mut lapce);
    choices(&mut lapce);
    type_into(&lapce, 0, id, "\x10");
    lapce.wait_until_app("no pastes", move |lapce| {
        in_tab(lapce, 0, move |tab| {
            !tab.terminal.get_terminal(&id).unwrap().takes_pastes()
        })
    });
    press(&mut lapce, "Enter");
    let why = Why::NotSent(NotSent::NoPastes("agent".to_string()));
    lapce.wait_until_app("why", move |lapce| note(lapce, 0) == Some(why.clone()));
    assert_eq!(got(&out), "");
    assert!(clipboard(&lapce).contains("Why?"));
}

/// The one of last time answers late, and comes over it.
pub fn the_row_that_the_keys_are_at_stays_at_its_terminal() {
    let mut lapce = with_two_tabs();
    let id = terminals(&lapce, 0)[0];
    let out = start_agent(&mut lapce, 0, id, "got");
    let last = terminals(&lapce, 1)[0];
    let other = start_agent(&mut lapce, 1, last, "other");
    shift_p(&mut lapce);
    choices(&mut lapce);
    press(&mut lapce, "ArrowDown");
    press(&mut lapce, "Enter");
    one_paste(&mut lapce, &other, "");
    lapce.wait_until_app("the other tab", |lapce| active_tab(lapce) == 1);
    lapce.settle();
    back(&mut lapce);

    let held = Held::new(&lapce, 1);
    in_tab(&lapce, 0, |tab| tab.review.send_comments(true, true));
    pass_held(&mut lapce, 250);
    assert_eq!(signs(&lapce), [(id, false, true), (last, true, false)]);
    held.let_go();
    lapce.wait_until_app("the other row", move |lapce| {
        signs(lapce) == [(last, false, false), (id, false, true)]
    });
    press(&mut lapce, "Enter");
    one_paste(&mut lapce, &out, "");
}

pub fn a_shell_where_the_agent_was_has_another_agent_asked_for() {
    let mut lapce = with_a_comment();
    let first = terminals(&lapce, 0)[0];
    let out = start_agent(&mut lapce, 0, first, "first");
    shift_p(&mut lapce);
    choices(&mut lapce);
    press(&mut lapce, "Enter");
    one_paste(&mut lapce, &out, "");
    lapce.wait_until_app("the terminal has the keys", |lapce| {
        focus(lapce, 0) == IN_TERMINAL
    });
    back(&mut lapce);
    split(&mut lapce, 0, first);
    let second = terminals(&lapce, 0)[1];
    start_agent(&mut lapce, 0, second, "second");
    end_agent(&mut lapce, 0, first);
    set_clipboard(&lapce, "as it was");
    lapce.focus_editor();
    shift_p(&mut lapce);
    choices(&mut lapce);
    assert_eq!(signs(&lapce), [(second, false, true), (first, true, false)]);
    assert_eq!(clipboard(&lapce), "as it was");
}

/// Sends to an agent of another window tab, whose proxy answers after `meanwhile`.
fn answer_late(meanwhile: impl FnOnce(&mut Lapce)) -> (Lapce, PathBuf) {
    let mut lapce = with_a_comment();
    new_tab(&mut lapce);
    answer_late_in(lapce, meanwhile)
}

fn answer_late_in(
    mut lapce: Lapce,
    meanwhile: impl FnOnce(&mut Lapce),
) -> (Lapce, PathBuf) {
    let id = terminals(&lapce, 1)[0];
    let out = start_agent(&mut lapce, 1, id, "got");
    send(&mut lapce, 0, LapceWorkbenchCommand::SendCommentsTo);
    choices(&mut lapce);
    let held = Held::new(&lapce, 1);
    lapce.press_key("Enter", &[]);
    pass_held(&mut lapce, 900);
    meanwhile(&mut lapce);
    pass_held(&mut lapce, 100);
    held.let_go();
    one_paste(&mut lapce, &out, "");
    lapce.settle();
    (lapce, out)
}

fn messages(lapce: &Lapce, tab: usize) -> Vec<String> {
    in_tab(lapce, tab, |tab| {
        let all = tab.messages.get_untracked();
        all.iter().map(|of| of.message.message.clone()).collect()
    })
}

const SENT: &str = "Sent 1 comment to agent.";

/// Whether the window came forward after a late answer, with another program in front or not.
fn is_brought_forward(is_lapce_in_front: bool) -> (Lapce, bool) {
    let brought = Arc::new(AtomicBool::new(false));
    let (lapce, _) = answer_late(|lapce| {
        let brought = brought.clone();
        lapce.with_app(move |app| {
            app.app_command.listen(move |command| {
                if matches!(command, AppCommand::BringForward(_)) {
                    brought.store(true, Ordering::Relaxed);
                }
            })
        });
        in_tab(lapce, 0, move |tab| {
            let is_in_front = tab.common.window_common.is_in_front;
            is_in_front.set(is_lapce_in_front);
        });
    });
    assert_eq!(active_tab(&lapce), 1);
    assert_eq!(focus(&lapce, 1), IN_TERMINAL);
    assert_eq!(messages(&lapce, 0), [""; 0]);
    (lapce, brought.load(Ordering::Relaxed))
}

pub fn a_late_answer_brings_the_terminal_to_the_front() {
    assert!(is_brought_forward(true).1);
}

/// The terminal is seen once the person comes back, and the way back leads from there.
pub fn a_late_answer_leaves_the_keys_to_another_program() {
    let (mut lapce, is_brought) = is_brought_forward(false);
    assert!(!is_brought);
    in_tab(&lapce, 0, |tab| {
        tab.common.window_common.is_in_front.set(true)
    });
    lapce.settle();
    back(&mut lapce);
    assert_eq!(active_tab(&lapce), 0);
    assert_eq!(caret(&lapce), (Side::Right, 18));
}

pub fn a_late_answer_takes_no_keys_from_a_box() {
    // It has no letter yet.
    let (mut lapce, out) = answer_late(|lapce| {
        in_tab(lapce, 0, |tab| tab.comment());
    });
    assert!(is_open(&lapce));
    assert_eq!(active_tab(&lapce), 0);
    assert_eq!(focus(&lapce, 0), Focus::Workbench);
    assert_eq!(messages(&lapce, 0), [SENT]);
    let before = got(&out);
    lapce.type_keys("x");
    lapce.settle();
    assert_eq!(got(&out), before);
    press(&mut lapce, "Escape");
    // The next one goes there without a question.
    lapce.focus_editor();
    shift_p(&mut lapce);
    let (file, len) = (out.clone(), before.len());
    lapce.wait_until("more", move || got(&file).len() > len);
    one_paste(&mut lapce, &out, &before);
    lapce.wait_until_app("the other tab", |lapce| active_tab(lapce) == 1);
}

pub fn a_late_answer_takes_no_keys_from_another_file() {
    let (lapce, _) = answer_late(|lapce| {
        in_tab(lapce, 0, |tab| {
            let path = tab.workspace.path.as_ref().unwrap().join("b.txt");
            let command = tab.common.internal_command;
            command.send(InternalCommand::OpenFile { path });
        });
    });
    assert_eq!(active_tab(&lapce), 0);
    assert_eq!(focus(&lapce, 0), Focus::Workbench);
    assert_eq!(messages(&lapce, 0), [SENT]);
}

/// Nothing moves, and a message says where they are.
#[track_caller]
fn assert_stays(lapce: &Lapce, at: Focus) {
    assert_eq!(active_tab(lapce), 0);
    assert_eq!(focus(lapce, 0), at);
    assert_eq!(messages(lapce, 0), [SENT]);
}

pub fn a_late_answer_takes_no_keys_from_another_terminal() {
    let (lapce, _) = answer_late(|lapce| {
        in_tab(lapce, 0, |tab| tab.show_panel(PanelKind::Terminal));
    });
    assert_stays(&lapce, IN_TERMINAL);
}

pub fn a_late_answer_takes_no_keys_from_a_dialog() {
    let (lapce, _) = answer_late(|lapce| {
        in_tab(lapce, 0, |tab| tab.alert_data.active.set(true));
    });
    assert_stays(&lapce, Focus::Workbench);
}

pub fn a_late_answer_takes_no_keys_from_the_find_bar() {
    let (lapce, _) = answer_late(|lapce| {
        in_tab(lapce, 0, |tab| {
            tab.common.find.visual.set(true);
            let editor = tab.main_split.key_editor().unwrap();
            editor.find_focus.set(true);
        });
    });
    assert_stays(&lapce, Focus::Workbench);
}

/// The window that the person comes back to does not show the terminal.
pub fn a_late_answer_in_a_window_behind_is_told_in_the_one_in_front() {
    let (lapce, _) = answer_late_in(with_two_windows(), |lapce| {
        for tab in [0, 1] {
            in_tab(lapce, tab, |tab| {
                tab.common.window_common.is_in_front.set(false)
            });
        }
    });
    assert_eq!(focus(&lapce, 0), Focus::Workbench);
    assert_eq!(messages(&lapce, 0), [SENT]);
    assert_eq!(focus(&lapce, 1), IN_TERMINAL);
    assert_eq!(messages(&lapce, 1), [""; 0]);
}

/// With review off the text can be typed in.
pub fn a_late_answer_takes_no_keys_from_a_text_that_is_typed_in() {
    let mut lapce = with_a_comment();
    new_tab(&mut lapce);
    turn_off(&mut lapce);
    lapce.focus_editor();
    let (lapce, _) = answer_late_in(lapce, |lapce| lapce.type_keys("abc"));
    assert_stays(&lapce, Focus::Workbench);
    let text = in_tab(&lapce, 0, |tab| {
        tab.main_split.key_editor().unwrap().text().to_string()
    });
    assert!(text.contains("abc"));
}

/// As an agent does while it is told of the comments.
pub fn a_late_answer_leads_there_though_the_file_is_written() {
    let (lapce, _) = answer_late(|lapce| {
        let path = path_of(lapce, "a.txt");
        let rev = |lapce: &Lapce| {
            in_tab(lapce, 0, |tab| {
                tab.main_split.key_editor().unwrap().doc().rev()
            })
        };
        let before = rev(lapce);
        let doc = fs::read_to_string(&path).unwrap() + "more\n";
        in_tab(lapce, 0, move |tab| {
            let doc_in_front = tab.main_split.key_editor().unwrap().doc();
            doc_in_front.reload(doc.into(), true);
        });
        assert_ne!(rev(lapce), before);
    });
    assert_eq!(active_tab(&lapce), 1);
    assert_eq!(focus(&lapce, 1), IN_TERMINAL);
}

pub fn a_late_answer_takes_no_keys_from_another_window_tab() {
    let (lapce, _) = answer_late(|lapce| {
        lapce.with_app(|app| {
            let windows = app.windows.get_untracked();
            windows.values().next().unwrap().active.set(1);
        });
        in_tab(lapce, 1, |tab| tab.common.focus.set(Focus::Workbench));
    });
    assert_eq!(active_tab(&lapce), 1);
    assert_eq!(focus(&lapce, 1), Focus::Workbench);
    assert_eq!(messages(&lapce, 1), [SENT]);
}

/// The last terminal is of another window tab, whose proxy is held up.
pub fn the_words_are_of_the_terminal_that_the_last_went_to() {
    let mut lapce = with_a_comment();
    new_tab(&mut lapce);
    let id = terminals(&lapce, 1)[0];
    let out = start_agent(&mut lapce, 1, id, "got");
    shift_p(&mut lapce);
    choices(&mut lapce);
    press(&mut lapce, "Enter");
    one_paste(&mut lapce, &out, "");
    lapce.wait_until_app("the other tab", |lapce| active_tab(lapce) == 1);
    lapce.settle();
    back(&mut lapce);
    let held = Held::new(&lapce, 1);
    lapce.press_key("p", &["shift"]);
    pass_held(&mut lapce, 1100);
    pass_held(&mut lapce, 1100);
    assert_eq!(note(&lapce, 0), Some(Why::NotSent(NotSent::NotKnown)));
    held.let_go();
}

/// How each comment is told of in the list, and the button's word.
fn told(lapce: &mut Lapce) -> (Vec<String>, String) {
    // The button says for a moment that something was copied.
    pass_time(lapce, 3000);
    let rows = rows(lapce).into_iter().map(|row| {
        let given = row.split(", ").nth(3).unwrap();
        given.to_string()
    });
    let rows = rows.collect();
    let outline = lapce.snapshot();
    let mut names = nodes(&outline).filter_map(|node| {
        let name = node.strip_prefix("Button \"")?.split('"').next()?;
        let is_it = name.starts_with("Send") || name.starts_with("Cop");
        is_it.then(|| name.to_string())
    });
    (rows, names.next().unwrap())
}

const NEW: &str = "not sent or copied yet";

/// Nobody knows whether they were pasted.
pub fn what_ends_on_the_clipboard_leaves_the_comments_new() {
    let mut lapce = with_a_comment();
    write(&mut lapce, Side::Right, 22, "And this?");
    wait_for_numbers(&mut lapce);
    let new = (vec![NEW.to_string(); 2], "Send".to_string());
    assert_eq!(told(&mut lapce), new);
    let id = terminals(&lapce, 0)[0];
    let assert_copied = |lapce: &mut Lapce, why: NotSent| {
        shift_p(lapce);
        let why = Why::NotSent(why);
        lapce
            .wait_until_app("why", move |lapce| note(lapce, 0) == Some(why.clone()));
        let text = clipboard(lapce);
        assert!(
            text.contains("Why?") && text.contains("And this?"),
            "{text}"
        );
        assert_eq!(told(lapce), new);
        press(lapce, "Escape");
        set_clipboard(lapce, "nothing of it");
    };
    assert_copied(&mut lapce, NotSent::Shell("sh".into()));
    for (program, out, why) in [
        ("agent", "takes-none", NotSent::NoPastes("agent".into())),
        ("tmux", "inside", NotSent::LeadsElsewhere("tmux".into())),
    ] {
        start(&mut lapce, 0, id, program, out);
        assert_copied(&mut lapce, why);
        end_agent(&mut lapce, 0, id);
    }

    let out = start_agent(&mut lapce, 0, id, "got");
    shift_p(&mut lapce);
    choices(&mut lapce);
    let held = Held::new(&lapce, 0);
    lapce.press_key("Enter", &[]);
    pass_held(&mut lapce, 5100);
    assert_eq!(note(&lapce, 0), Some(Why::NoAnswer));
    held.let_go();
    one_paste(&mut lapce, &out, "");
    lapce.settle();
    assert_eq!(told(&mut lapce), new);

    let before = got(&out);
    lapce.focus_editor();
    shift_p(&mut lapce);
    choices(&mut lapce);
    press(&mut lapce, "Enter");
    let text = one_paste(&mut lapce, &out, &before);
    assert!(
        text.contains("Why?") && text.contains("And this?"),
        "{text}"
    );
    lapce.wait_until_app("the terminal has the keys", |lapce| {
        focus(lapce, 0) == IN_TERMINAL
    });
    let sent = (vec!["sent".to_string(); 2], "Send Again".to_string());
    assert_eq!(told(&mut lapce), sent);
}

/// The button sends all of them then, and does not say "again".
pub fn what_was_only_copied_was_not_sent() {
    let mut lapce = with_a_comment();
    write(&mut lapce, Side::Right, 22, "And this?");
    wait_for_numbers(&mut lapce);
    let copy = |lapce: &mut Lapce| {
        lapce.press_key("y", &["shift"]);
        lapce.settle();
    };
    copy(&mut lapce);
    let copied = "copied".to_string();
    let both = vec![copied.clone(); 2];
    assert_eq!(told(&mut lapce), (both, "Send".to_string()));
    let items = ["Send 2 Comments", "Send To...", "Copy Again"];
    assert_eq!(menu(&mut lapce), items);

    let id = terminals(&lapce, 0)[0];
    let out = start_agent(&mut lapce, 0, id, "got");
    shift_p(&mut lapce);
    choices(&mut lapce);
    press(&mut lapce, "Enter");
    let text = one_paste(&mut lapce, &out, "");
    assert!(
        text.contains("Why?") && text.contains("And this?"),
        "{text}"
    );
    lapce.wait_until_app("the terminal has the keys", |lapce| {
        focus(lapce, 0) == IN_TERMINAL
    });
    back(&mut lapce);
    write(&mut lapce, Side::Right, 150, "And that?");
    wait_for_numbers(&mut lapce);
    copy(&mut lapce);
    let sent = "sent".to_string();
    let rows = vec![sent.clone(), sent, copied];
    assert_eq!(told(&mut lapce), (rows, "Send Again".to_string()));
}
