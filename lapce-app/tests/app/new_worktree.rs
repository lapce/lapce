//! A worktree that is made from the list of branches, by git itself.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use floem::reactive::{SignalGet, SignalUpdate};
use lapce_app::{
    app::AppCommand,
    command::{InternalCommand, WindowCommand},
    panel::kind::PanelKind,
    window_tab::{Focus, WindowTabData},
};

use winit::{
    event::{ElementState, KeyEvent, WindowEvent},
    keyboard::{Key, KeyCode, KeyLocation, NamedKey, PhysicalKey},
};

use crate::{
    branches_panel::{
        KEYS, LOOSE, PANEL, WORK, beside, folders, give_keys_to_the_panel,
        open_panel, reviewing, wait_for_rows, work_of_each_kind,
    },
    driver::{Fixture, Lapce, bounds, has_node, nodes},
    review_panel::{rows, start},
    tests::{git_in, has_warning, read_first_tab, with_first_tab},
};

const SOON: Duration = Duration::from_secs(20);

const ASKED: &str = "Label value=\"Make a worktree for review-panel?\"";
const BY_GIT: &str = "review-panel: Making a worktree..., 1 added, 0 removed, \
                      3 hours ago";
const TITLE: &str = "ListBoxOption \"review-panel\"";

/// The work of each kind, whose worktrees are made beside the others.
fn fixture() -> Fixture {
    let fixture = work_of_each_kind();
    let folder = beside(&fixture, "made").display().to_string();
    let folder = folder.replace('\\', "/");
    fixture.settings(&format!("[core]\nworktrees-folder = \"{folder}\"\n"))
}

fn made(lapce: &Lapce) -> PathBuf {
    beside(&lapce.fixture, "made").join("review-panel")
}

/// Has git wait at the first file that it writes till [`let_git_go_on`].
fn hold_git(fixture: &Fixture) {
    hold_git_till(fixture, &beside(fixture, "go-on"));
}

/// Has git wait at the first file that it writes till `word` is there.
pub fn hold_git_till(fixture: &Fixture, word: &Path) {
    let folder = fixture.workspace();
    let word = word.display().to_string();
    let word = word.replace('\\', "/");
    let filter = format!("while [ ! -e '{word}' ]; do sleep 0.02; done; cat");
    git_in(folder, &["config", "filter.slow.smudge", &filter]);
    let attributes = folder.join(".git/info/attributes");
    std::fs::create_dir_all(attributes.parent().unwrap()).unwrap();
    std::fs::write(attributes, "*.txt filter=slow\n").unwrap();
}

fn let_git_go_on(lapce: &Lapce) {
    std::fs::write(beside(&lapce.fixture, "go-on"), "").unwrap();
}

/// The panel with the keys on the branch that has no worktree.
fn at_the_branch(fixture: Fixture) -> Lapce {
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &[LOOSE, KEYS, PANEL, WORK]);
    give_keys_to_the_panel(&mut lapce);
    for key in ["Home", "ArrowDown", "ArrowDown"] {
        lapce.press_key(key, &[]);
    }
    lapce.settle();
    lapce
}

fn send_keys(lapce: &Lapce, keys: &'static [NamedKey], repeat: bool) {
    lapce.with_headless(move |lapce| {
        let window = lapce.app.windows()[0];
        for named in keys {
            lapce
                .app
                .send_window_event(window, key_down(*named, repeat));
        }
    });
}

fn key_down(named: NamedKey, repeat: bool) -> WindowEvent {
    let code = match named {
        NamedKey::Enter => KeyCode::Enter,
        NamedKey::ArrowUp => KeyCode::ArrowUp,
        _ => unimplemented!("{named:?}"),
    };
    key(code, Key::Named(named), ElementState::Pressed, repeat)
}

pub fn key(
    code: KeyCode,
    logical_key: Key,
    state: ElementState,
    repeat: bool,
) -> WindowEvent {
    let event = KeyEvent {
        physical_key: PhysicalKey::Code(code),
        key_without_modifiers: logical_key.clone(),
        logical_key,
        text: None,
        location: KeyLocation::Standard,
        state,
        repeat,
        text_with_all_modifiers: None,
    };
    WindowEvent::KeyboardInput {
        device_id: None,
        event,
        is_synthetic: false,
    }
}

fn ask(lapce: &mut Lapce) -> String {
    lapce.press_key("Enter", &[]);
    let o = lapce.wait_for("the question", |o| has_node(o, ASKED));
    assert!(!has_warning(&o), "nothing is lost: {o}");
    o
}

/// Says yes, and waits till git is at its first file.
fn have_git_begin(lapce: &mut Lapce) {
    ask(lapce);
    lapce.press_key("Enter", &[]);
    settle_but_for_git(lapce);
    assert_eq!(rows(&lapce.snapshot()), [LOOSE, KEYS, BY_GIT, WORK]);
    let folder = made(lapce);
    let begun = Instant::now();
    while !folder.join(".git").exists() {
        assert!(begun.elapsed() < SOON, "git has not begun");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// As `with_first_tab`, which waits for git too.
fn in_the_tab(lapce: &Lapce, act: impl FnOnce(&WindowTabData) + Send + 'static) {
    lapce.with_app(move |app| act(&app.active_window_tab().unwrap()));
}

/// Waits till nothing is left to be done but what git does.
pub fn settle_but_for_git(lapce: &mut Lapce) {
    let begun = Instant::now();
    loop {
        let Err(pending) = lapce.settle_within(Duration::from_millis(100)) else {
            return;
        };
        let mut left = pending.lines().skip(1);
        if left.all(|what| what.contains("MakeWorktree")) {
            return;
        }
        assert!(begun.elapsed() < SOON, "{pending}");
    }
}

fn wait_until_made(lapce: &mut Lapce) {
    let has_it = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let rows = tab.all_work.rows.get_untracked();
            let mut rows = rows.into_iter();
            rows.any(|row| {
                let git = row.git.unwrap();
                git.short == "review-panel"
                    && git.worktree.is_some()
                    && !row.makes_worktree
            })
        })
    };
    lapce.wait_until_app("the worktree in the list", has_it);
    lapce.settle();
}

fn tabs(lapce: &Lapce) -> usize {
    folders(lapce).iter().map(Vec::len).sum()
}

fn messages(lapce: &Lapce) -> Vec<(String, String)> {
    read_first_tab(lapce, |tab| {
        let messages = tab.messages.get_untracked().into_iter();
        messages
            .map(|told| (told.title, told.message.message))
            .collect()
    })
}

pub fn a_branch_gets_a_worktree_once_a_person_says_yes() {
    let mut lapce = at_the_branch(fixture());
    let outline = ask(&mut lapce);
    let place = made(&lapce);
    let labels: Vec<_> = nodes(&outline)
        .filter(|node| node.contains("The branch gets a folder"))
        .collect();
    assert_eq!(labels.len(), 1, "{outline}");
    assert!(labels[0].contains("review-panel, which opens in a window tab."));
    for button in ["Make a Worktree", "Cancel"] {
        let named = format!("Label value=\"{button}\"");
        assert!(has_node(&outline, &named), "{button}: {outline}");
    }
    send_keys(&lapce, &[NamedKey::Enter; 3], true);
    lapce.settle();
    assert!(has_node(&lapce.snapshot(), ASKED), "the Enter that asked");
    lapce.press_key("Escape", &[]);
    lapce.settle();
    assert!(!has_node(&lapce.snapshot(), ASKED));
    assert!(!place.exists(), "Escape makes nothing");
    wait_for_rows(&mut lapce, "as before", &[LOOSE, KEYS, PANEL, WORK]);

    lapce.click_node(TITLE);
    lapce.wait_for("a click asks too", |o| has_node(o, ASKED));
    lapce.press_key("Enter", &[]);
    lapce.wait_until_app("a new tab", |lapce| tabs(lapce) == 2);
    lapce.settle();
    let own = lapce.fixture.workspace().file_name().unwrap();
    let own = own.to_str().unwrap().to_string();
    assert_eq!(folders(&lapce), [[own.as_str(), "*review-panel"]]);
    let review = [("review-panel".to_string(), PanelKind::Review)];
    assert_eq!(reviewing(&lapce), review);
    let head = git_in(&place, &["symbolic-ref", "HEAD"]);
    assert_eq!(head.trim(), "refs/heads/review-panel");
    assert!(place.join("a.txt").exists());
    assert_eq!(messages(&lapce), []);
}

pub fn a_second_enter_does_nothing_while_git_makes_a_worktree() {
    let fixture = fixture();
    hold_git(&fixture);
    let mut lapce = at_the_branch(fixture);
    have_git_begin(&mut lapce);
    let outline = lapce.snapshot();
    let words = "Label value=\"Making a worktree...\"";
    assert!(has_node(&outline, words), "{outline}");
    lapce.press_key("Enter", &[]);
    settle_but_for_git(&mut lapce);
    assert!(!has_node(&lapce.snapshot(), ASKED));
    // Git has the folder before all files are in it.
    let folder = lapce.fixture.workspace();
    git_in(folder, &["branch", "another", "review-panel"]);
    let is_listed = |tab: &WindowTabData| {
        let rows = tab.all_work.rows.get_untracked().into_iter();
        rows.filter_map(|row| row.git)
            .any(|git| git.short == "another")
    };
    let begun = Instant::now();
    while !lapce.with_app(move |app| is_listed(&app.active_window_tab().unwrap())) {
        assert!(begun.elapsed() < SOON, "no look since");
        std::thread::sleep(Duration::from_millis(10));
    }
    lapce.press_key("Enter", &[]);
    settle_but_for_git(&mut lapce);
    assert_eq!(tabs(&lapce), 1);
    let listed = rows(&lapce.snapshot());
    assert!(listed.iter().any(|row| row == BY_GIT), "{listed:?}");
    // Those in the list are not taken as something else that one does.
    lapce.press_key("ArrowUp", &[]);
    let node = bounds(nodes(&outline).find(|n| n.starts_with(TITLE)).unwrap());
    let (x, y, _, _) = node.unwrap();
    lapce.click_at(x + 20.0, y + 5.0);
    for _ in 0..2 {
        lapce.click_at(x + 20.0, 700.0);
    }
    settle_but_for_git(&mut lapce);
    assert_eq!(tabs(&lapce), 1);
    let_git_go_on(&lapce);
    lapce.wait_until_app("a new tab", |lapce| tabs(lapce) == 2);
    lapce.settle();
    assert_eq!(messages(&lapce), []);
}

fn stays_in_the_back(act: impl FnOnce(&mut Lapce)) {
    let fixture = fixture();
    hold_git(&fixture);
    let mut lapce = at_the_branch(fixture);
    let path = lapce.fixture.workspace().join("kept.txt");
    with_first_tab(&mut lapce, move |tab| {
        let open = InternalCommand::OpenFile { path };
        tab.common.internal_command.send(open);
    });
    lapce.settle();
    give_keys_to_the_panel(&mut lapce);
    have_git_begin(&mut lapce);
    act(&mut lapce);
    let_git_go_on(&lapce);
    wait_until_made(&mut lapce);
    assert_eq!(tabs(&lapce), 1);
    assert_eq!(messages(&lapce), []);
    // Enter opens it.
    give_keys_to_the_panel(&mut lapce);
    lapce.click_node(TITLE);
    lapce.wait_until_app("a new tab", |lapce| tabs(lapce) == 2);
}

pub fn a_worktree_does_not_open_over_a_text_that_is_typed() {
    stays_in_the_back(|lapce| {
        in_the_tab(lapce, |tab| tab.common.focus.set(Focus::Workbench));
        settle_but_for_git(lapce);
        lapce.press_key("x", &[]);
        settle_but_for_git(lapce);
        assert_eq!(lapce.document_text("kept.txt").unwrap(), "xkept\n");
    });
}

pub fn a_worktree_does_not_open_over_a_terminal_that_is_typed_in() {
    stays_in_the_back(|lapce| {
        in_the_tab(lapce, |tab| tab.show_panel(PanelKind::Terminal));
        settle_but_for_git(lapce);
        lapce.press_key("x", &[]);
        settle_but_for_git(lapce);
    });
}

pub fn a_worktree_does_not_open_over_a_click_elsewhere() {
    stays_in_the_back(|lapce| {
        lapce.click_at(600.0, 300.0);
        settle_but_for_git(lapce);
    });
}

/// Its second press is counted nowhere, so it takes nothing off what was done elsewhere.
pub fn a_worktree_does_not_open_after_a_double_click_under_the_list() {
    stays_in_the_back(|lapce| {
        lapce.click_at(600.0, 300.0);
        settle_but_for_git(lapce);
        let outline = lapce.snapshot();
        let all = nodes(&outline).filter(|node| node.starts_with("ListBoxOption"));
        let rows = all.filter_map(bounds);
        let end = rows.map(|(_, y, _, h)| y + h).fold(0.0, f64::max);
        for _ in 0..2 {
            lapce.click_at(60.0, end + 40.0);
        }
        settle_but_for_git(lapce);
    });
}

pub fn a_worktree_is_made_to_its_end_without_its_tab() {
    let fixture = fixture();
    hold_git(&fixture);
    let mut lapce = at_the_branch(fixture);
    let other = beside(&lapce.fixture, "loose");
    lapce.with_app(move |app| {
        for window in app.windows.get_untracked().values() {
            let workspace = window.active_window_tab().unwrap().workspace.clone();
            let workspace = workspace.with_folder(other.clone());
            window.run_window_command(WindowCommand::NewWorkspaceTab {
                workspace,
                end: true,
            });
            window.active.set(0);
        }
    });
    lapce.settle();
    give_keys_to_the_panel(&mut lapce);
    have_git_begin(&mut lapce);
    lapce.with_app(|app| {
        for window in app.windows.get_untracked().values() {
            let index = Some(0);
            window.run_window_command(WindowCommand::CloseWorkspaceTab { index });
        }
    });
    settle_but_for_git(&mut lapce);
    assert_eq!(folders(&lapce), [["*loose"]]);
    let_git_go_on(&lapce);
    let folder = made(&lapce);
    lapce.wait_until("it is whole", || is_whole(&folder));
    lapce.settle();
    assert_eq!(folders(&lapce), [["*loose"]]);
}

fn is_whole(folder: &Path) -> bool {
    // The file goes last, once git is done with all others.
    let names = ["a.txt", "in.txt", "kept.txt"];
    names.iter().all(|name| {
        std::fs::read(folder.join(name)).is_ok_and(|text| !text.is_empty())
    }) && git_in(folder, &["status", "--porcelain"]).is_empty()
}

pub fn a_worktree_is_made_to_its_end_after_a_quit() {
    let fixture = fixture();
    hold_git(&fixture);
    let mut lapce = at_the_branch(fixture);
    have_git_begin(&mut lapce);
    lapce.with_app(|app| app.run_app_command(AppCommand::Quit));
    crate::quit::wait_ended(&mut lapce);
    let folder = made(&lapce);
    assert!(!is_whole(&folder));
    let_git_go_on(&lapce);
    // Before the end of the test ends all that it has started.
    let begun = Instant::now();
    while !is_whole(&folder) {
        assert!(begun.elapsed() < SOON, "it is not whole");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The messages of the tab in front.
fn messages_in_front(lapce: &Lapce) -> Vec<String> {
    lapce.with_app(|app| {
        let messages = app.active_window_tab().unwrap().messages;
        let messages = messages.get_untracked().into_iter();
        messages.map(|told| told.message.message).collect()
    })
}

/// git makes it, and the hook that it runs then fails.
fn with_a_hook_that_fails() -> Fixture {
    let fixture = fixture();
    let hook = fixture.workspace().join(".git/hooks/post-checkout");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\necho nothing installed\nexit 3\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let all = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&hook, all).unwrap();
    }
    fixture
}

pub fn a_hook_that_failed_is_told_of_in_the_new_tab() {
    let mut lapce = at_the_branch(with_a_hook_that_fails());
    ask(&mut lapce);
    lapce.press_key("Enter", &[]);
    lapce.wait_until_app("a new tab", |lapce| tabs(lapce) == 2);
    lapce.settle();
    assert_eq!(messages_in_front(&lapce), ["nothing installed"]);
    assert_eq!(messages(&lapce), [], "it is told once");
}

pub fn a_hook_that_failed_is_told_of_where_one_asked_if_that_stays_in_front() {
    let fixture = with_a_hook_that_fails();
    hold_git(&fixture);
    let mut lapce = at_the_branch(fixture);
    have_git_begin(&mut lapce);
    lapce.click_at(600.0, 300.0);
    settle_but_for_git(&mut lapce);
    let_git_go_on(&lapce);
    wait_until_made(&mut lapce);
    assert_eq!(tabs(&lapce), 1);
    assert_eq!(messages_in_front(&lapce), ["nothing installed"]);
}

pub fn a_double_click_on_the_button_opens_the_worktree() {
    let fixture = fixture();
    hold_git(&fixture);
    let mut lapce = at_the_branch(fixture);
    ask(&mut lapce);
    let (x, y, w, h) = lapce.node_bounds("Label value=\"Make a Worktree\"");
    for _ in 0..2 {
        lapce.click_at(x + w / 2.0, y + h / 2.0);
    }
    settle_but_for_git(&mut lapce);
    assert_eq!(rows(&lapce.snapshot()), [LOOSE, KEYS, BY_GIT, WORK]);
    let_git_go_on(&lapce);
    lapce.wait_until_app("a new tab", |lapce| tabs(lapce) == 2);
}

pub fn what_git_refuses_is_said() {
    let fixture = fixture();
    let folder = beside(&fixture, "made").join("review-panel");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("mine"), "mine").unwrap();
    let mut lapce = at_the_branch(fixture);
    ask(&mut lapce);
    lapce.press_key("Enter", &[]);
    lapce.wait_until_app("a message", |lapce| !messages(lapce).is_empty());
    lapce.settle();
    let told = messages(&lapce);
    assert_eq!(told[0].0, "Can't make a worktree for review-panel");
    assert!(told[0].1.contains("already exists"), "{told:?}");
    assert_eq!((told.len(), tabs(&lapce)), (1, 1));
    wait_for_rows(&mut lapce, "as before", &[LOOSE, KEYS, PANEL, WORK]);
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
}

/// Enter would say yes to a question that comes under somebody's hands.
pub fn no_question_comes_after_something_else_was_typed() {
    let mut lapce = at_the_branch(fixture());
    // The keys of the list count too: the next Enter is for another row. The key comes before
    // the answer, which nothing takes till then.
    lapce.with_headless(|lapce| {
        let tab = lapce.app_data.active_window_tab().unwrap();
        let work = tab.all_work.rows.get_untracked();
        let mut work = work.into_iter().filter_map(|row| row.git);
        let work = work.find(|work| work.short == "review-panel").unwrap();
        tab.open_work(&work, false);
        let window = lapce.app.windows()[0];
        let key = key_down(NamedKey::ArrowUp, false);
        lapce.app.send_window_event(window, key);
    });
    lapce.settle();
    assert!(!has_node(&lapce.snapshot(), ASKED));
    lapce.press_key("ArrowDown", &[]);
    send_keys(&lapce, &[NamedKey::Enter], false);
    send_keys(&lapce, &[NamedKey::Enter; 2], true);
    lapce.wait_for("the question", |o| has_node(o, ASKED));
}
