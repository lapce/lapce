//! The names of a window's tabs.

use std::path::{Path, PathBuf};

use floem::reactive::SignalGet;
use lapce_app::{
    command::WindowCommand,
    workspace::{LapceWorkspace, LapceWorkspaceType, SshHost},
};

use crate::{
    driver::{Fixture, Lapce, bounds, has_node, nodes, subtree},
    tests::{git_in, move_pointer, node_line, pass_time},
};

pub fn open(lapce: &Lapce, workspace: LapceWorkspace) {
    lapce.with_app(move |app| {
        let windows = app.windows.get_untracked();
        let window = windows.values().next().unwrap();
        window.run_window_command(WindowCommand::NewWorkspaceTab {
            workspace,
            end: true,
        });
    });
}

fn local(path: &Path) -> LapceWorkspace {
    LapceWorkspace {
        path: Some(path.to_path_buf()),
        ..Default::default()
    }
}

/// The window's tabs as a screen reader has them, "*" before the one in front.
fn names(outline: &str) -> Vec<String> {
    let tabs = nodes(outline).filter(|node| node.starts_with("Tab "));
    let name = |tab: &str| {
        let front = if tab.contains(" selected") { "*" } else { "" };
        format!("{front}{}", tab.split('"').nth(1).unwrap())
    };
    tabs.map(name).collect()
}

#[track_caller]
fn wait_for_names(lapce: &mut Lapce, what: &str, expected: &[&str]) {
    let o = lapce.wait_for(what, |o| names(o) == expected);
    assert_eq!(names(&o), expected);
}

/// A repository beside the one of the window, which goes with the fixture.
fn repository(fixture: &Fixture, name: &str, branch: &str) -> PathBuf {
    let folder = fixture.profile().join("beside").join(name);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("kept.txt"), "kept\n").unwrap();
    git_in(&folder, &["init", "-q", "--initial-branch", branch]);
    git_in(&folder, &["add", "-A"]);
    git_in(
        &folder,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-q",
            "-m",
            "first",
        ],
    );
    folder
}

/// Rests the pointer on the `n`th tab till `lines` are under it, and takes it away again.
#[track_caller]
fn hover(lapce: &mut Lapce, n: usize, lines: &str) {
    let o = lapce.snapshot();
    let mut tabs = nodes(&o).filter(|node| node.starts_with("Tab "));
    let (x, y, _, height) = bounds(tabs.nth(n).unwrap()).unwrap();
    move_pointer(lapce, x + 30.0, y + height / 2.0);
    pass_time(lapce, 1000);
    // The path of the window's own folder ends with a slash.
    let told = format!("Label value={lines:?}");
    let told = told.trim_end_matches('"').to_string();
    lapce.wait_for(&told, |o| has_node(o, &told));
    move_pointer(lapce, 700.0, 600.0);
    lapce.wait_for("it goes", |o| !has_node(o, &told));
}

pub fn each_tab_has_the_name_of_its_folder() {
    let fixture = Fixture::new().file("kept.txt", "kept\n").git("main", &[]);
    let own = fixture.workspace().to_path_buf();
    let own_name = own.file_name().unwrap().to_str().unwrap().to_string();
    let other = repository(&fixture, "a/work", "a/long/branch");
    let same = repository(&fixture, "b/work", "main");
    let plain = fixture.profile().join("beside").join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    assert_eq!(names(&lapce.snapshot()), [""; 0], "one tab has no header");

    open(&lapce, local(&other));
    wait_for_names(&mut lapce, "two", &[&own_name, "*work"]);
    let o = lapce.snapshot();
    // As the outline writes it, with two "\\" for one of Windows.
    let path = format!("description={:?}", other.display().to_string());
    let has_path = |node: &str| node.starts_with("Tab ") && node.contains(&path);
    assert!(nodes(&o).any(has_path), "{path}: {o}");
    let tab = subtree(&o, "Tab \"work\"").unwrap();
    let is_shown = |node: &&str| node.starts_with("Label value=\"work\"");
    assert!(tab.iter().any(is_shown), "{tab:?}");

    // The branch is under the pointer alone, of the tab behind too.
    hover(
        &mut lapce,
        1,
        &format!("a/long/branch\n{}", other.display()),
    );
    git_in(&own, &["checkout", "-q", "-b", "fix"]);
    hover(&mut lapce, 0, &format!("fix\n{}", own.display()));
    git_in(&own, &["checkout", "-q", "--detach"]);
    hover(&mut lapce, 0, &own.display().to_string());
    assert_eq!(names(&lapce.snapshot()), [&own_name, "*work"]);

    open(&lapce, local(&same));
    wait_for_names(&mut lapce, "the same", &[&own_name, "work", "*work"]);
    hover(&mut lapce, 2, &format!("main\n{}", same.display()));
    open(&lapce, local(&plain));
    let all = [own_name.as_str(), "work", "work", "*plain"];
    wait_for_names(&mut lapce, "no repository", &all);
    open(&lapce, LapceWorkspace::default());
    let all = [own_name.as_str(), "work", "work", "plain", "*New Tab"];
    wait_for_names(&mut lapce, "no folder", &all);
}

pub fn a_long_name_of_a_folder_stays_in_its_tab() {
    let fixture = Fixture::new().file("kept.txt", "kept\n");
    let long = "a-name-of-a-folder-that-is-longer-than-a-tab-of-a-window-is-wide";
    let folder = fixture.profile().join("beside").join(long);
    std::fs::create_dir_all(&folder).unwrap();
    let own = fixture.workspace().file_name().unwrap().to_owned();
    let own = own.to_str().unwrap().to_string();
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    open(&lapce, local(&folder));
    wait_for_names(&mut lapce, "both", &[&own, &format!("*{long}")]);
    let o = lapce.snapshot();
    let (x, _, width, _) =
        bounds(&node_line(&o, &format!("Tab \"{long}\""))).unwrap();
    let tab = subtree(&o, &format!("Tab \"{long}\"")).unwrap();
    let label = format!("Label value=\"{long}\"");
    let label = tab.iter().find(|node| node.starts_with(&label));
    let (left, _, wide, _) = bounds(label.unwrap_or_else(|| panic!("{o}"))).unwrap();
    assert!(left >= x && wide > 50.0, "{o}");
    // The button that closes it is at its end.
    assert!(left + wide <= x + width - 20.0, "{o}");
}

pub fn a_tab_of_another_machine_has_the_name_of_it_too() {
    let fixture = Fixture::new().file("kept.txt", "kept\n").git("main", &[]);
    let own = fixture.workspace().file_name().unwrap().to_owned();
    let own = own.to_str().unwrap().to_string();
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    let kind = LapceWorkspaceType::RemoteSSH(
        SshHost::parse("me@no.machine.invalid").unwrap(),
    );
    open(
        &lapce,
        LapceWorkspace {
            kind,
            path: Some("/remote/work".into()),
            last_open: 0,
        },
    );
    // It does not settle, as nothing answers there.
    let begun = std::time::Instant::now();
    loop {
        let o = lapce.snapshot();
        if names(&o) == [&own, "*work [me@no.machine.invalid]"] {
            return;
        }
        assert!(begun.elapsed().as_secs() < 20, "{o}");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}
