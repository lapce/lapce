//! The panel that lists the branches and the worktrees of the repository.

use std::{
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    time::{Duration, Instant},
};

use floem::{
    menu::items::MenuItemKind,
    reactive::{SignalGet, SignalUpdate},
};
use lapce_app::{
    all_work::RowId,
    app::AppCommand,
    command::{LapceWorkbenchCommand, WindowCommand},
    config::color::LapceColor,
    panel::kind::PanelKind,
    window::WindowData,
    window_tab::{Focus, WindowTabData},
    workspace::{LapceWorkspace, LapceWorkspaceType, SshHost},
};
use lapce_core::process::Start as _;
use lapce_rpc::source_control::{ListedWork, ReviewBase, WorkId};
use winit::event::WindowEvent;

use crate::{
    driver::{Fixture, Lapce, bounds, find_node, has_node, nodes, subtree},
    review_panel::{rows, set_panel_width, start},
    tests::{
        Screenshot, git_in, move_pointer, pass_time, read_first_tab, with_first_tab,
    },
};

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;

/// Commits a line more in `file` as if that was `ago` seconds ago.
pub fn commit(folder: &Path, file: &str, title: &str, ago: i64) {
    let path = folder.join(file);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    std::fs::write(&path, format!("{text}{title}\n")).unwrap();
    git_in(folder, &["add", "-A"]);
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs() as i64;
    let output = Command::new("git")
        .args(["-c", "user.name=Fixture"])
        .args(["-c", "user.email=fixture@example.invalid"])
        .args(["commit", "-q", "-m", title])
        .current_dir(folder)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_COMMITTER_DATE", format!("{} +0000", now - ago))
        .start_for_output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

fn branch(folder: &Path, name: &str, from: &str) {
    git_in(folder, &["checkout", "-q", "-b", name, from]);
}

/// A folder for a worktree, which goes with the fixture.
pub fn beside(fixture: &Fixture, name: &str) -> PathBuf {
    fixture.profile().join("worktrees").join(name)
}

/// Work of each kind: a branch on another, one that is merged, a worktree on no branch, and the
/// branch of the window.
pub fn work_of_each_kind() -> Fixture {
    let fixture = Fixture::new().file("kept.txt", "kept\n").git("main", &[]);
    let folder = fixture.workspace().to_path_buf();
    branch(&folder, "went-in", "main");
    commit(&folder, "in.txt", "What went in", 5 * HOUR);
    git_in(&folder, &["checkout", "-q", "main"]);
    git_in(
        &folder,
        &["merge", "-q", "--no-ff", "-m", "merge", "went-in"],
    );
    branch(&folder, "review-panel", "main");
    commit(&folder, "a.txt", "List the files", 3 * HOUR + 60);
    branch(&folder, "review-keys", "review-panel");
    commit(
        &folder,
        "b.txt",
        "Go through the list by keys",
        2 * HOUR + 60,
    );
    branch(&folder, "work", "main");
    commit(&folder, "c.txt", "Work of the window", 50 * HOUR);
    let loose = beside(&fixture, "loose");
    let loose_path = loose.to_str().unwrap();
    git_in(
        &folder,
        &["worktree", "add", "-q", "--detach", loose_path, "main"],
    );
    std::fs::write(loose.join("kept.txt"), "kept\nand more\n").unwrap();
    // It stays "now" however long the test takes.
    let mut options = std::fs::File::options();
    let kept = options.write(true).open(loose.join("kept.txt")).unwrap();
    let later = std::time::SystemTime::now() + Duration::from_secs(600);
    kept.set_modified(later).unwrap();
    fixture
}

pub const LOOSE: &str =
    "loose: no branch, uncommitted changes, 1 added, 0 removed, now";
pub const KEYS: &str = "review-keys: on review-panel, Go through the list by keys, \
                    1 added, 0 removed, 2 hours ago";
pub const PANEL: &str =
    "review-panel: List the files, 1 added, 0 removed, 3 hours ago";
pub const WORK: &str = "*work: Work of the window, This window, 1 added, 0 removed, \
                    2 days ago";
pub const WENT_IN: &str =
    "went-in: What went in, merged, 1 added, 0 removed, 5 hours ago";
const MERGED: &str = "ListBoxOption \"1 merged\"";

pub fn open_panel(lapce: &mut Lapce) {
    lapce.click_panel_switcher("Branches and Pull Requests");
    lapce.settle();
}

#[track_caller]
pub fn wait_for_rows(lapce: &mut Lapce, what: &str, expected: &[&str]) {
    let is_so = |o: &str| rows(o) == expected;
    lapce.wait_for(&format!("{what}: {expected:?}"), is_so);
}

/// The row that has the bar of the keys.
pub fn at(lapce: &mut Lapce) -> Option<String> {
    let caret = read_first_tab(lapce, |tab| {
        let config = tab.common.config.get_untracked();
        let color = config.color(LapceColor::EDITOR_CARET).to_rgba8();
        [color.r, color.g, color.b]
    });
    let outline = lapce.snapshot();
    let shown = Screenshot::take(lapce);
    let mut with_bar = nodes(&outline).filter(|node| {
        let (x, y, _, height) = bounds(node).unwrap_or_default();
        node.starts_with("ListBoxOption ")
            && shown.at(x + 1.0, y + height / 2.0) == Some(caret)
    });
    let name = with_bar.next()?.split('"').nth(1)?.to_string();
    assert_eq!(with_bar.next(), None);
    Some(name)
}

pub fn give_keys_to_the_panel(lapce: &mut Lapce) {
    with_first_tab(lapce, |tab| {
        tab.common.focus.set(Focus::Panel(PanelKind::Branches));
    });
    lapce.settle();
}

/// The folders of the tabs of each window, the oldest window's first, with "*" before the one that
/// it shows.
pub fn folders(lapce: &Lapce) -> Vec<Vec<String>> {
    lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        let mut windows: Vec<_> = windows.iter().collect();
        windows.sort_by_key(|(id, _)| id.into_raw());
        let of = |window: &WindowData| {
            let active = window.active.get_untracked();
            let tabs = window.window_tabs.get_untracked();
            let name = |(index, (_, tab)): (usize, &(_, Rc<WindowTabData>))| {
                let path = tab.workspace.path.as_ref().unwrap();
                let name = path.file_name().unwrap().to_str().unwrap();
                format!("{}{name}", if index == active { "*" } else { "" })
            };
            tabs.iter().enumerate().map(name).collect()
        };
        windows.into_iter().map(|(_, window)| of(window)).collect()
    })
}

pub fn the_panel_lists_branches_and_worktrees() {
    let mut lapce = start(work_of_each_kind());
    set_panel_width(&mut lapce, 420.0);
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &[LOOSE, KEYS, PANEL, WORK]);
    let o = lapce.wait_for("what is merged", |o| has_node(o, MERGED));
    for text in ["2h", "3h", "2d", "on review-panel", "here", "no branch"] {
        let label = format!("Label value=\"{text}\"");
        assert!(has_node(&o, &label), "{text}: {o}");
    }
    let place = |text: &str| {
        let label = format!("Label value=\"{text}\"");
        let (x, y, ..) = bounds(find_node(&o, &label).unwrap()).unwrap();
        (x, y)
    };
    for (name, under) in [
        ("review-keys", "Go through the list by keys"),
        ("work", "Work of the window"),
        ("loose", "uncommitted"),
    ] {
        let ((x, y), (under_x, under_y)) = (place(name), place(under));
        assert_eq!((x, under_x), (38.0, 38.0), "{name}");
        assert!((under_y - y - 18.0).abs() < 0.01, "{name}");
    }
    assert_eq!(place("on review-panel").1, place("review-keys").1);
    assert_eq!(place("here").1, place("Work of the window").1);

    lapce.click_node(MERGED);
    wait_for_rows(&mut lapce, "opened", &[LOOSE, KEYS, PANEL, WORK, WENT_IN]);
    let o = lapce.snapshot();
    assert!(
        !has_node(&o, "Label value=\"merged\""),
        "its place says it: {o}"
    );
    lapce.click_node(MERGED);
    wait_for_rows(&mut lapce, "closed", &[LOOSE, KEYS, PANEL, WORK]);
}

pub fn the_keys_go_through_the_work_and_open_what_is_merged() {
    let mut lapce = start(work_of_each_kind());
    open_panel(&mut lapce);
    lapce.wait_for("what is merged", |o| has_node(o, MERGED));
    wait_for_rows(&mut lapce, "all", &[LOOSE, KEYS, PANEL, WORK]);
    with_first_tab(&mut lapce, |tab| tab.common.focus.set(Focus::Workbench));
    lapce.settle();
    assert_eq!(at(&mut lapce), None);
    give_keys_to_the_panel(&mut lapce);
    let [loose, keys] = ["loose", "review-keys"];
    let [own, merged] = ["work", "1 merged"];
    assert_eq!(at(&mut lapce).as_deref(), Some(own), "at the window's own");
    for (key, name) in [
        ("ArrowDown", merged),
        ("ArrowDown", merged),
        ("ArrowRight", merged),
        ("ArrowDown", "went-in"),
        ("End", "went-in"),
        ("ArrowLeft", merged),
        ("ArrowLeft", merged),
        ("ArrowDown", merged),
        ("Home", loose),
        ("ArrowDown", keys),
        ("ArrowLeft", keys),
        ("End", merged),
        ("Enter", merged),
        ("ArrowDown", "went-in"),
    ] {
        lapce.press_key(key, &[]);
        lapce.settle();
        assert_eq!(at(&mut lapce).as_deref(), Some(name), "after {key}");
    }
    for (letter, name) in [("k", merged), ("k", own), ("j", merged), ("gg", loose)] {
        lapce.type_keys(letter);
        lapce.settle();
        assert_eq!(at(&mut lapce).as_deref(), Some(name), "after {letter}");
    }
    let focus = read_first_tab(&lapce, |tab| tab.common.focus.get_untracked());
    assert_eq!(focus, Focus::Panel(PanelKind::Branches));
}

pub fn the_order_stands_still_under_the_pointer_and_with_the_keys() {
    let fixture = work_of_each_kind();
    let folder = fixture.workspace().to_path_buf();
    let [panel, keys] = ["panel", "keys"].map(|name| {
        let to = beside(&fixture, name);
        let branch = format!("review-{name}");
        let path = to.to_str().unwrap();
        git_in(&folder, &["worktree", "add", "-q", path, &branch]);
        to
    });
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &[LOOSE, KEYS, PANEL, WORK]);
    let names = |o: &str| -> Vec<String> {
        let name = |row: String| row.split(':').next().unwrap().to_string();
        rows(o).into_iter().map(name).collect()
    };
    let has = |o: &str, title: &str| {
        let row = |row: &String| row.contains(title) && row.contains(", now");
        rows(o).iter().any(row)
    };
    let [panel_row, keys_row, own] = ["review-panel", "review-keys", "*work"];

    move_pointer(&lapce, 100.0, 600.0);
    lapce.settle();
    // Later than what is there, as the file of the first row.
    commit(&panel, "a.txt", "More files", -1200);
    let o = lapce.wait_for("a title of now", |o| has(o, "More files"));
    assert_eq!(names(&o), ["loose", keys_row, panel_row, own]);
    move_pointer(&lapce, 700.0, 600.0);
    lapce.settle();
    let o = lapce.wait_for("its place", |o| names(o)[0] == panel_row);
    assert_eq!(names(&o), [panel_row, "loose", keys_row, own]);

    give_keys_to_the_panel(&mut lapce);
    lapce.press_key("ArrowDown", &[]);
    commit(&keys, "b.txt", "More keys", -2400);
    let o = lapce.wait_for("a title of now", |o| has(o, "More keys"));
    assert_eq!(names(&o), [panel_row, "loose", keys_row, own]);
    with_first_tab(&mut lapce, |tab| tab.common.focus.set(Focus::Workbench));
    let o = lapce.wait_for("its place", |o| names(o)[0] == keys_row);
    assert_eq!(names(&o), [keys_row, panel_row, "loose", own]);
}

pub fn a_worktree_opens_in_a_tab_or_comes_to_the_front() {
    let fixture = work_of_each_kind();
    let folder = fixture.workspace().to_path_buf();
    let panel = beside(&fixture, "panel");
    let path = panel.to_str().unwrap();
    git_in(&folder, &["worktree", "add", "-q", path, "review-panel"]);
    let own = folder.file_name().unwrap().to_str().unwrap().to_string();
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &[LOOSE, KEYS, PANEL, WORK]);
    give_keys_to_the_panel(&mut lapce);
    let front = format!("*{own}");
    let focus = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| tab.common.focus.get_untracked())
    };
    assert_eq!(focus(&lapce), Focus::Panel(PanelKind::Branches));
    lapce.click_node("ListBoxOption \"work\"");
    lapce.settle();
    assert_eq!(
        focus(&lapce),
        Focus::Panel(PanelKind::Review),
        "its own work"
    );
    assert_eq!(folders(&lapce), [[front.as_str()]]);

    open_panel(&mut lapce);
    give_keys_to_the_panel(&mut lapce);
    lapce.press_key("Home", &[]);
    lapce.press_key("Enter", &[]);
    lapce.wait_until_app("a new tab", |lapce| folders(lapce)[0].len() == 2);
    lapce.settle();
    assert_eq!(folders(&lapce), [[own.as_str(), "*loose"]]);
    assert_eq!(
        reviewing(&lapce),
        [("loose".to_string(), PanelKind::Review)]
    );
    let begun = Instant::now();
    while at(&mut lapce).as_deref() != Some("kept.txt") {
        let o = lapce.snapshot();
        assert!(
            begun.elapsed() < Duration::from_secs(20),
            "the first file: {o}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    lapce.wait_until_app("it is open", |lapce| {
        file_in_front(lapce).as_deref() == Some("kept.txt")
    });
    lapce.settle();
    let o = lapce.snapshot();
    assert!(has_node(&o, "ListBox \"Changed files\" focused"), "{o}");
    open_panel(&mut lapce);
    let is_there = |o: &str| rows(o).iter().any(|row| row.starts_with("*loose"));
    lapce.wait_for("the work of the new tab", is_there);

    let send = |lapce: &mut Lapce, folder: &Path| {
        let workspace = LapceWorkspace {
            path: Some(folder.to_path_buf()),
            ..Default::default()
        };
        lapce.with_app(|app| {
            let windows = app.windows.get_untracked();
            let first = windows.keys().min_by_key(|id| id.into_raw()).unwrap();
            let go = WindowCommand::GoToWorkspace {
                workspace,
                in_new_window: false,
                message: None,
            };
            windows[first].run_window_command(go);
        });
        lapce.settle();
    };
    send(&mut lapce, &folder.join("..").join(&own));
    assert_eq!(folders(&lapce), [[front.as_str(), "loose"]], "one it has");

    // In another window, behind another tab there.
    lapce.with_app({
        let panel = panel.clone();
        move |app| {
            for window in app.windows.get_untracked().values() {
                window.common.size.set((800.0, 600.0).into());
            }
            let folder = Some(panel);
            app.run_app_command(AppCommand::NewWindow { folder });
        }
    });
    lapce.wait_until_app("the window", |lapce| folders(lapce).len() == 2);
    lapce.settle();
    lapce.with_app(move |app| {
        let windows = app.windows.get_untracked();
        let last = windows.keys().max_by_key(|id| id.into_raw()).unwrap();
        let workspace = LapceWorkspace {
            path: Some(folder),
            ..Default::default()
        };
        let end = true;
        let new = WindowCommand::NewWorkspaceTab { workspace, end };
        windows[last].run_window_command(new);
    });
    lapce.settle();
    let first = [front.as_str(), "loose"];
    assert_eq!(folders(&lapce), [first, ["panel", front.as_str()]]);
    send(&mut lapce, &panel);
    assert_eq!(folders(&lapce), [first, ["*panel", own.as_str()]]);
    let on = [("loose".to_string(), PanelKind::Branches)];
    assert_eq!(reviewing(&lapce), on, "one that was there is as it was");
}

/// The name of the file that is open in the window tab in front.
fn file_in_front(lapce: &Lapce) -> Option<String> {
    lapce.with_app(|app| {
        let tab = app.active_window_tab().unwrap();
        let path = tab.main_split.active_path()?;
        Some(path.file_name()?.to_string_lossy().into_owned())
    })
}

pub fn a_double_click_opens_a_worktree_and_nothing_in_it() {
    let fixture = work_of_each_kind();
    let loose = beside(&fixture, "loose");
    // Wherever the row is, a file is there in the new tab.
    for n in 0..60 {
        std::fs::write(loose.join(format!("new-{n:02}.txt")), "x\n").unwrap();
    }
    std::fs::write(loose.join("a-first.txt"), "x\n").unwrap();
    // The fourth row, as over the files are other things in the new tab, and the first file opens by
    // itself.
    let folder = fixture.workspace().to_path_buf();
    for (name, ago) in [("later", -1200), ("latest", -2400), ("last", -3600)] {
        branch(&folder, name, "main");
        commit(&folder, &format!("{name}.txt"), name, ago);
    }
    git_in(&folder, &["checkout", "-q", "work"]);
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    let is_loose = |row: &String| {
        row.starts_with("loose: no branch, uncommitted changes, 62 added")
    };
    let o = lapce.wait_for("all", |o| rows(o).get(3).is_some_and(is_loose));
    let row = nodes(&o).find(|node| node.starts_with("ListBoxOption \"loose\""));
    let (x, y, w, h) = bounds(row.unwrap()).unwrap();
    let click = |lapce: &mut Lapce| lapce.click_at(x + w / 2.0, y + h / 2.0);
    click(&mut lapce);
    lapce.wait_until_app("a new tab", |lapce| folders(lapce)[0].len() == 2);
    let is_in_a_row = |o: &str| {
        let mut rows = nodes(o).filter(|node| node.starts_with("ListBoxOption "));
        rows.any(|row| {
            let (_, top, _, height) = bounds(row).unwrap();
            row.contains(".txt") && (top..top + height).contains(&(y + h / 2.0))
        })
    };
    let o = lapce.wait_for("the files", |o| o.contains("new-00.txt"));
    assert!(is_in_a_row(&o), "{y}: {o}");
    click(&mut lapce);
    lapce.settle();
    lapce.wait_until_app("the first file", |lapce| {
        file_in_front(lapce).as_deref() == Some("a-first.txt")
    });
    // A click of its own there opens the one that it is at.
    pass_time(&mut lapce, 1000);
    click(&mut lapce);
    lapce.wait_until_app("the file", |lapce| {
        file_in_front(lapce).is_some_and(|name| name != "a-first.txt")
    });

    // The tab is there now, with a file open and the keys on the list.
    let has_keys = "ListBox \"Changed files\" focused";
    let go_back = |lapce: &mut Lapce| {
        lapce.with_app(|app| {
            let windows = app.windows.get_untracked();
            windows.values().next().unwrap().active.set(0);
        });
        lapce.settle();
        pass_time(lapce, 1000);
    };
    let review_has_keys = |lapce: &Lapce| {
        lapce.with_app(|app| {
            let tab = app.active_window_tab().unwrap();
            tab.common.focus.set(Focus::Panel(PanelKind::Review));
        });
    };
    for what in ["another file", "the file that is open"] {
        review_has_keys(&lapce);
        lapce.wait_for("the list has the keys", |o| has_node(o, has_keys));
        go_back(&mut lapce);
        let o = lapce.snapshot();
        let row = nodes(&o).find(|node| node.starts_with("ListBoxOption \"loose\""));
        let (_, now, _, _) = bounds(row.unwrap()).unwrap();
        let click = |lapce: &mut Lapce| lapce.click_at(x + w / 2.0, now + h / 2.0);
        click(&mut lapce);
        let in_front = |lapce: &Lapce| folders(lapce)[0][1] == "*loose";
        lapce.wait_until_app("the tab again", in_front);
        click(&mut lapce);
        lapce.settle();
        let o = lapce.snapshot();
        assert!(has_node(&o, has_keys), "over {what}: {o}");
        let focus = lapce.with_app(|app| {
            let tab = app.active_window_tab().unwrap();
            tab.common.focus.get_untracked()
        });
        assert_eq!(focus, Focus::Panel(PanelKind::Review), "over {what}");
        // The file there is the one that is open in the next round.
        pass_time(&mut lapce, 1000);
        click(&mut lapce);
        lapce.settle();
    }
}

pub fn enter_presses_a_button_after_a_double_click() {
    let mut lapce = start(work_of_each_kind());
    open_panel(&mut lapce);
    lapce.wait_for("the row", |o| has_node(o, "ListBoxOption \"loose\""));
    let (x, y, w, h) = lapce.node_bounds("ListBoxOption \"loose\"");
    for _ in 0..2 {
        lapce.click_at(x + w / 2.0, y + h / 2.0);
    }
    lapce.wait_until_app("a new tab", |lapce| folders(lapce)[0].len() == 2);
    lapce.settle();
    let editors = |lapce: &Lapce| {
        lapce.with_app(|app| {
            let tab = app.active_window_tab().unwrap();
            tab.main_split.editors.in_tabs().len()
        })
    };
    // By keys alone, as the next press of the mouse is another matter.
    lapce.with_app(|app| {
        let tab = app.active_window_tab().unwrap();
        // Nothing can be typed in review.
        for command in [
            LapceWorkbenchCommand::ToggleReview,
            LapceWorkbenchCommand::NewFile,
        ] {
            tab.common.workbench_command.send(command);
        }
    });
    lapce.settle();
    lapce.type_text("x");
    lapce.settle();
    assert_eq!(editors(&lapce), 1);
    lapce.press_command_key("w", &[]);
    let is_at_it = |lapce: &mut Lapce| {
        let o = lapce.snapshot();
        let mut nodes = nodes(&o);
        nodes.any(|n| n.contains("value=\"Don't Save\"") && n.contains(" focused"))
    };
    for _ in 0..5 {
        lapce.press_key("Tab", &[]);
        lapce.settle();
        if is_at_it(&mut lapce) {
            break;
        }
    }
    assert!(is_at_it(&mut lapce), "{}", lapce.snapshot());
    lapce.press_key("Enter", &[]);
    lapce.settle();
    assert_eq!(editors(&lapce), 0);
}

pub fn the_menu_of_a_worktree_opens_it_here_or_in_a_window() {
    let mut lapce = start(work_of_each_kind());
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &[LOOSE, KEYS, PANEL, WORK]);
    let [open, window] = ["Open", "Open in New Window"];
    let grey = |name: &str| format!("({name})");
    let of_own = menu_of(&mut lapce, "work");
    assert_eq!(of_own, [open.to_string(), grey(window)]);
    let of_branch = menu_of(&mut lapce, "review-panel");
    assert_eq!(of_branch, [open.to_string(), grey(window)]);
    assert_eq!(menu_of(&mut lapce, "loose"), [open, window]);

    lapce.with_app(|app| {
        for window in app.windows.get_untracked().values() {
            window.common.size.set((800.0, 600.0).into());
        }
    });
    // Headless no item of such a menu can be chosen.
    let work = work_named(&lapce, "loose");
    with_first_tab(&mut lapce, move |tab| tab.open_work(&work, true));
    lapce.wait_until_app("a window", |lapce| folders(lapce).len() == 2);
    lapce.settle();
    let own = lapce.fixture.workspace().file_name().unwrap();
    let own = format!("*{}", own.to_str().unwrap());
    assert_eq!(folders(&lapce), [[own.as_str()], ["*loose"]]);
    assert_eq!(
        reviewing(&lapce),
        [("loose".to_string(), PanelKind::Review)]
    );
}

pub fn a_worktree_that_has_gone_is_told_of() {
    let fixture = work_of_each_kind();
    let loose = beside(&fixture, "loose");
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &[LOOSE, KEYS, PANEL, WORK]);
    let work = work_named(&lapce, "loose");
    std::fs::remove_dir_all(&loose).unwrap();
    let folder = work.worktree.clone().unwrap();
    // The list can have been looked at again by now.
    with_first_tab(&mut lapce, move |tab| tab.open_work(&work, false));
    let told = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let messages = tab.messages.get_untracked();
            messages
                .into_iter()
                .map(|told| told.message.message)
                .collect()
        })
    };
    lapce.wait_until_app("a message", |lapce| {
        let told: Vec<String> = told(lapce);
        !told.is_empty()
    });
    let words = format!("The folder {} is not there.", folder.display());
    assert_eq!(told(&lapce), [words]);
    assert_eq!(folders(&lapce)[0].len(), 1);
    wait_for_rows(&mut lapce, "without it", &[KEYS, PANEL, WORK]);
}

pub fn a_worktree_of_another_machine_opens_there() {
    let mut lapce = start(work_of_each_kind());
    lapce.settle();
    lapce.with_app(|app| {
        let host = SshHost::parse("no.machine.invalid").unwrap();
        let there = LapceWorkspace {
            kind: LapceWorkspaceType::RemoteSSH(host),
            path: Some("/remote/main".into()),
            last_open: 0,
        };
        for window in app.windows.get_untracked().values() {
            window.run_window_command(WindowCommand::GoToWorkspace {
                workspace: there.with_folder("/remote/loose".into()),
                in_new_window: false,
                message: None,
            });
        }
    });
    // It does not settle, as nothing answers there.
    let begun = Instant::now();
    while folders(&lapce)[0].len() == 1 {
        assert!(begun.elapsed() < Duration::from_secs(20), "no tab");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(folders(&lapce)[0].last().unwrap(), "*loose");
    lapce.with_app(|app| {
        let tab = app.active_window_tab().unwrap();
        assert!(tab.workspace.kind.is_remote());
        assert!(tab.common.reviewing.get_untracked().is_some());
    });
}

/// The folders of the tabs with review on, each with the panel at the left.
pub fn reviewing(lapce: &Lapce) -> Vec<(String, PanelKind)> {
    lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        let tabs = windows.values().flat_map(|w| w.window_tabs.get_untracked());
        let of = |(_, tab): (_, Rc<WindowTabData>)| {
            tab.common.reviewing.get_untracked()?;
            let path = tab.workspace.path.as_ref()?;
            let review = PanelKind::Review;
            let front = match tab.panel.is_panel_visible(&review) {
                true => review,
                false => PanelKind::Branches,
            };
            Some((path.file_name()?.to_str()?.to_string(), front))
        };
        tabs.filter_map(of).collect()
    })
}

fn work_named(lapce: &Lapce, short: &'static str) -> ListedWork {
    read_first_tab(lapce, move |tab| {
        let rows = tab.all_work.rows.get_untracked();
        let mut listed = rows.into_iter().filter_map(|row| row.git);
        listed.find(|work| work.short == short).unwrap()
    })
}

/// The items of a row's menu, those that cannot be chosen in brackets.
pub fn menu_of(lapce: &mut Lapce, title: &str) -> Vec<String> {
    let row = format!("ListBoxOption \"{title}\"");
    let (x, y, w, h) = lapce.node_bounds(&row);
    lapce.click_at_with("secondary", x + w / 2.0, y + h / 2.0);
    lapce.settle();
    let items = lapce.with_headless(|lapce| {
        let window = lapce.app.windows()[0];
        let menu = lapce.app.context_menu(window).expect("a menu");
        let name = |item| match item {
            MenuItemKind::MenuItem(item) if item.is_enabled() => item.text(),
            MenuItemKind::MenuItem(item) => format!("({})", item.text()),
            MenuItemKind::Predefined(_) => "-".to_string(),
            other => panic!("{other:?}"),
        };
        menu.items().into_iter().map(name).collect()
    });
    lapce.press_key("Escape", &[]);
    lapce.settle();
    items
}

pub fn a_changed_main_says_so_whole_in_a_panel_as_wide_as_at_first() {
    let mut lapce = start(Fixture::new().file("kept.txt", "one\n").git("main", &[]));
    let file = lapce.fixture.workspace().join("kept.txt");
    std::fs::write(file, "two\nthree\nfour\n").unwrap();
    open_panel(&mut lapce);
    let main = "*main: uncommitted changes, This window, 3 added, 1 removed, now";
    wait_for_rows(&mut lapce, "main", &[main]);
    let of = |lapce: &mut Lapce, text: &str| {
        lapce.node_bounds(&format!("Label value=\"{text}\""))
    };
    let at_first = of(&mut lapce, "uncommitted");
    let (here, ..) = of(&mut lapce, "here");
    assert!(at_first.0 + at_first.2 < here && here < 249.0);
    set_panel_width(&mut lapce, 420.0);
    let whole = of(&mut lapce, "uncommitted");
    assert_eq!(at_first.2, whole.2);
}

pub fn a_repository_without_work_says_so() {
    let mut lapce =
        start(Fixture::new().file("kept.txt", "kept\n").git("main", &[]));
    open_panel(&mut lapce);
    let o =
        lapce.wait_for("why", |o| has_node(o, "Label value=\"No branches yet.\""));
    let more = "A branch, a worktree or a pull request is listed here once it changes \
                something.";
    assert!(has_node(&o, &format!("Label value=\"{more}\"")), "{o}");
    let folder = lapce.fixture.workspace().to_path_buf();
    branch(&folder, "work", "main");
    commit(&folder, "kept.txt", "Work of the window", 50 * HOUR);
    wait_for_rows(&mut lapce, "once there is some", &[WORK]);
    let o = lapce.snapshot();
    assert!(!has_node(&o, "Label value=\"No branches yet.\""), "{o}");
}

pub fn a_folder_without_a_repository_says_so() {
    let mut lapce = start(Fixture::new().file("kept.txt", "kept\n"));
    open_panel(&mut lapce);
    let why = "Label value=\"This folder is not in a git repository.\"";
    lapce.wait_for("why", |o| has_node(o, why));
}

/// A hundred branches of `main`, each on the one before it.
fn a_hundred_branches() -> Fixture {
    let fixture = Fixture::new().file("kept.txt", "kept\n").git("main", &[]);
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
    let mut stream = String::new();
    for n in 0..100 {
        let name = |n: usize| format!("refs/heads/feature/with-a-name-{n:02}");
        let from = match n {
            0 => "refs/heads/main^0".to_string(),
            n => name(n - 1),
        };
        let title = format!("Title {n:02} which is longer than a panel is wide {n}");
        let time = now - 60 * (200 - n as u64);
        stream += &format!(
            "commit {}\ncommitter Fixture <fixture@example.invalid> {time} +0000\n\
             data {}\n{title}\nfrom {from}\nM 100644 inline {n}.txt\ndata 2\nx\n\n",
            name(n),
            title.len(),
        );
    }
    let mut git = Command::new("git")
        .args(["fast-import", "--quiet"])
        .current_dir(fixture.workspace())
        .stdin(std::process::Stdio::piped())
        .start()
        .unwrap();
    let mut stdin = git.stdin.take().unwrap();
    stdin.write_all(stream.as_bytes()).unwrap();
    drop(stdin);
    assert!(git.wait().unwrap().success());
    fixture
}

pub fn the_rows_of_the_work_give_way_in_a_narrow_panel() {
    let mut lapce = start(a_hundred_branches());
    open_panel(&mut lapce);
    let is_told = |o: &str| rows(o).first().is_some_and(|row| row.contains("added"));
    lapce.wait_for("the lines", is_told);
    // The letters are those of the system's font: at 600 there is room for any.
    for width in [180.0, 250.0, 600.0] {
        set_panel_width(&mut lapce, width);
        let o = lapce.snapshot();
        let of_list = subtree(&o, "ListBox ").unwrap();
        let labels: Vec<_> = of_list
            .into_iter()
            .filter(|node| node.starts_with("Label "))
            .collect();
        let made = rows(&o).len();
        assert!((10..30).contains(&made), "{width}: {made} rows");
        for label in &labels {
            let (x, _, taken, _) = bounds(label).unwrap();
            assert!(x >= 21.0 && x + taken <= width - 10.0, "{width}: {label}");
        }
        let left = |text: &str| {
            let of = |node: &&&str| {
                node.starts_with("Label ") && node.contains(&format!("\"{text}"))
            };
            labels.iter().find(of).map(|label| bounds(label).unwrap().0)
        };
        // After the room of the checks and the sign of the branch.
        let branch = left("feature/").or(left("with-a-name"));
        assert_eq!(branch, Some(38.0), "{width}");
        assert_eq!(left("Title "), Some(38.0), "{width}");
        for row in
            nodes(&o).filter(|node| node.starts_with("ListBoxOption \"feature"))
        {
            assert_eq!(bounds(row).unwrap().3, 42.0, "{width}: {row}");
        }
        let count = |text: &str| {
            let is_it =
                |node: &&&str| node.starts_with(&format!("Label value=\"{text}"));
            labels.iter().filter(is_it).count()
        };
        assert_eq!(count("Title "), made, "{width}");
        let without_front = count("with-a-name");
        assert_eq!(count("feature/") + without_front, made, "{width}");
        match width {
            180.0 => assert_eq!(without_front, made),
            600.0 => assert_eq!(without_front, 0),
            _ => {}
        }
        let wide = if width < 229.0 { 0 } else { made };
        assert_eq!(count("+1"), wide, "{width}");
        assert_eq!(count("1h") + count("2h"), wide, "{width}");
        let on = if width < 600.0 { 0 } else { made };
        assert_eq!(count("on feature/"), on, "{width}");
    }
    give_keys_to_the_panel(&mut lapce);
    lapce.press_key("End", &[]);
    lapce.settle();
    let o = lapce.snapshot();
    let last = rows(&o).pop().unwrap();
    assert!(
        last.contains(", Title 00") || last.contains(": Title 00"),
        "{last}"
    );
    assert_eq!(at(&mut lapce).unwrap(), "feature/with-a-name-00");
}

pub fn the_icons_of_the_panels_stand_closer_where_there_is_no_room() {
    let mut lapce = start(work_of_each_kind());
    let icons = |lapce: &mut Lapce, width: f64| {
        set_panel_width(lapce, width);
        let o = lapce.snapshot();
        let is_icon = |node: &&str| {
            node.starts_with("Button ")
                && bounds(node).is_some_and(|(x, y, _, _)| x < width && y < 80.0)
        };
        let all: Vec<_> = nodes(&o).filter(is_icon).map(str::to_string).collect();
        let mut lefts: Vec<_> = all.iter().map(|n| bounds(n).unwrap()).collect();
        lefts.sort_by(|a, b| a.0.total_cmp(&b.0));
        lefts
    };
    for (width, apart) in [(180.0, 29.0), (221.0, 29.0), (222.0, 37.0)] {
        let icons = icons(&mut lapce, width);
        assert_eq!(icons.len(), 6, "{width}");
        for pair in icons.windows(2) {
            assert_eq!(pair[1].0 - pair[0].0, apart, "{width}");
        }
        let (x, _, taken, _) = icons[5];
        assert!(
            x + taken <= width,
            "{width}: the last ends at {}",
            x + taken
        );
    }
}

pub fn the_work_is_looked_for_only_while_it_is_seen() {
    let mut lapce = start(work_of_each_kind());
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &[LOOSE, KEYS, PANEL, WORK]);
    let send = |lapce: &mut Lapce, event: WindowEvent| {
        lapce.with_headless(move |lapce| {
            let window = lapce.app.windows()[0];
            lapce.app.send_window_event(window, event);
        });
        lapce.settle();
    };
    let has = |lapce: &Lapce, name: &'static str| {
        read_first_tab(lapce, move |tab| {
            let id = WorkId::Branch(format!("refs/heads/{name}"));
            tab.all_work.rows.contains_key(&RowId::Work(id))
        })
    };
    let folder = lapce.fixture.workspace().to_path_buf();
    let on_review_keys = |name: &str| {
        let from = "went-in~1";
        let tree = git_in(&folder, &["rev-parse", "review-keys^{tree}"]);
        let made = git_in(
            &folder,
            &["commit-tree", "-p", from, "-m", name, tree.trim()],
        );
        git_in(&folder, &["branch", name, made.trim()]);
    };
    on_review_keys("seen");
    lapce.wait_until_app("one while it is seen", |lapce| has(lapce, "seen"));

    let unseen = |lapce: &mut Lapce, name: &'static str| {
        on_review_keys(name);
        let until = Instant::now() + Duration::from_millis(2500);
        while Instant::now() < until {
            assert!(!has(lapce, name), "{name}");
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    // Behind another app it can still be seen.
    send(&mut lapce, WindowEvent::Focused(false));
    for _ in 0..4 {
        pass_time(&mut lapce, 5_000);
    }
    on_review_keys("behind");
    lapce.wait_until_app("behind another app", |lapce| has(lapce, "behind"));
    send(&mut lapce, WindowEvent::Occluded(true));
    for _ in 0..2 {
        pass_time(&mut lapce, 5_000);
    }
    unseen(&mut lapce, "covered");
    send(&mut lapce, WindowEvent::Occluded(false));
    pass_time(&mut lapce, 100);
    lapce.wait_until_app("no more covered", |lapce| has(lapce, "covered"));
    send(&mut lapce, WindowEvent::Occluded(true));
    for _ in 0..2 {
        pass_time(&mut lapce, 5_000);
    }
    unseen(&mut lapce, "covered-again");
    send(&mut lapce, WindowEvent::Focused(true));
    lapce.wait_until_app("in front", |lapce| has(lapce, "covered-again"));
    send(&mut lapce, WindowEvent::Occluded(false));
    lapce.click_panel_switcher("File Explorer");
    lapce.settle();
    unseen(&mut lapce, "hidden");
    open_panel(&mut lapce);
    lapce.wait_until_app("shown again", |lapce| has(lapce, "hidden"));

    let loose = beside(&lapce.fixture, "loose");
    new_tab(&mut lapce, &loose);
    assert_eq!(folders(&lapce)[0][1], "*loose");
    unseen(&mut lapce, "of-a-tab-behind");
    lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        windows.values().next().unwrap().active.set(0);
    });
    lapce.wait_until_app("the tab in front again", |lapce| {
        has(lapce, "of-a-tab-behind")
    });
}

/// Opens `folder` in a tab at the end of the window, in front.
fn new_tab(lapce: &mut Lapce, folder: &Path) {
    let workspace = LapceWorkspace {
        path: Some(folder.to_path_buf()),
        ..Default::default()
    };
    lapce.with_app(move |app| {
        let windows = app.windows.get_untracked();
        let end = true;
        let new = WindowCommand::NewWorkspaceTab { workspace, end };
        windows.values().next().unwrap().run_window_command(new);
    });
    lapce.settle();
}

pub fn the_work_has_the_base_of_review_and_its_times_go_on() {
    let fixture = work_of_each_kind();
    let folder = fixture.workspace().to_path_buf();
    branch(&folder, "minutes", "main");
    commit(&folder, "m.txt", "Minutes", 12 * MINUTE);
    git_in(&folder, &["checkout", "-q", "work"]);
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    let minutes = |o: &str| {
        let mut all = rows(o).into_iter();
        all.find(|row| row.starts_with("minutes") && row.ends_with("minutes ago"))
    };
    lapce.wait_for("all", |o| minutes(o).is_some() && rows(o).len() == 5);
    assert_eq!(work_named(&lapce, "work").stands_on.short, "main");
    lapce.wait_until_app("the window's work", |lapce| {
        read_first_tab(lapce, |tab| tab.review.work().is_some())
    });
    with_first_tab(&mut lapce, |tab| {
        let panel = ReviewBase::Named("refs/heads/review-panel".into());
        tab.review.choose(panel);
    });
    lapce.wait_until_app("the base that was chosen", |lapce| {
        work_named(lapce, "work").stands_on.short == "review-panel"
    });

    let now = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| tab.all_work.now.get_untracked())
    };
    let first = now(&lapce);
    let as_it_was = minutes(&lapce.snapshot()).unwrap();
    for n in 1..=4 {
        pass_time(&mut lapce, 30_000);
        assert_eq!(now(&lapce), first + 30 * n);
    }
    let o = lapce.snapshot();
    assert!(minutes(&o).is_some_and(|row| row != as_it_was), "{o}");
    lapce.click_panel_switcher("File Explorer");
    lapce.settle();
    pass_time(&mut lapce, 90_000);
    assert_eq!(now(&lapce), first + 120, "nobody sees it");
}

/// Each window counts its clicks by itself.
pub fn a_double_click_that_brings_another_window_opens_nothing_in_it() {
    let fixture = work_of_each_kind();
    let loose = beside(&fixture, "loose");
    let mut lapce = start(fixture);
    let first = lapce.windows()[0];
    open_panel(&mut lapce);
    lapce.with_app(|app| {
        for window in app.windows.get_untracked().values() {
            window.common.size.set((800.0, 600.0).into());
        }
        let folder = Some(loose);
        app.run_app_command(AppCommand::NewWindow { folder });
    });
    lapce.wait_until_app("the window", |lapce| folders(lapce).len() == 2);
    lapce.settle();
    let mut both = lapce.windows().into_iter();
    let other = both.find(|window| *window != first).unwrap();

    let is_open = |lapce: &Lapce| {
        lapce.with_app(|app| {
            let windows = app.windows.get_untracked();
            let tabs = windows.values().filter_map(|of| of.active_window_tab());
            let mut others = tabs.filter(|tab| {
                tab.workspace
                    .path
                    .as_ref()
                    .is_some_and(|path| path.ends_with("loose"))
            });
            let tab = others.next().unwrap();
            tab.main_split.active_editor_tab.get_untracked().is_some()
        })
    };
    lapce.switch_to_window(first);
    lapce.click_node("ListBoxOption \"loose\"");
    lapce.settle();
    lapce.switch_to_window(other);
    let o = lapce.wait_for("the files", |o| o.contains("\"in.txt\""));
    let file = nodes(&o).find(|node| node.contains("\"in.txt\"")).unwrap();
    // The row is wider than the panel.
    let (x, y, _, h) = bounds(file).unwrap();
    let click_file = |lapce: &mut Lapce| lapce.click_at(x + 80.0, y + h / 2.0);
    for _ in 0..2 {
        click_file(&mut lapce);
        lapce.settle();
        assert!(!is_open(&lapce));
    }
    // A click of its own there opens it.
    pass_time(&mut lapce, 1000);
    click_file(&mut lapce);
    lapce.wait_until_app("the file", is_open);
}

pub fn a_worktree_comes_to_the_front_in_a_tab_on_a_folder_within() {
    let fixture = work_of_each_kind();
    let loose = beside(&fixture, "loose");
    let within = loose.join("within");
    std::fs::create_dir(&within).unwrap();
    let own = fixture.workspace().file_name().unwrap();
    let own = own.to_str().unwrap().to_string();
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    let go = |lapce: &mut Lapce| {
        lapce.with_app(|app| {
            let windows = app.windows.get_untracked();
            windows.values().next().unwrap().active.set(0);
        });
        lapce.settle();
        lapce.wait_for("the row", |o| has_node(o, "ListBoxOption \"loose\""));
        lapce.click_node("ListBoxOption \"loose\"");
        lapce.settle();
        // The next click is one of its own.
        pass_time(lapce, 1000);
    };
    new_tab(&mut lapce, &within);
    go(&mut lapce);
    assert_eq!(folders(&lapce), [[own.as_str(), "*within"]]);
    new_tab(&mut lapce, &loose);
    go(&mut lapce);
    let all = [own.as_str(), "within", "*loose"];
    assert_eq!(folders(&lapce), [all], "the one on it itself");
}
