//! The names of a window's tabs.

use std::path::{Path, PathBuf};

use floem::reactive::SignalGet;
use lapce_app::{
    command::WindowCommand,
    workspace::{LapceWorkspace, LapceWorkspaceType, SshHost},
};

use crate::{
    driver::{Fixture, Lapce, bounds, has_node, nodes, subtree},
    tests::{git_in, move_pointer, pass_time},
};

fn open(lapce: &Lapce, workspace: LapceWorkspace) {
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

pub fn each_tab_has_the_name_of_its_branch() {
    let fixture = Fixture::new().file("kept.txt", "kept\n").git("main", &[]);
    let own = fixture.workspace().to_path_buf();
    let own_name = own.file_name().unwrap().to_str().unwrap().to_string();
    let other = repository(&fixture, "other", "work");
    let plain = fixture.profile().join("beside").join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    assert_eq!(names(&lapce.snapshot()), [""; 0], "one tab has no header");

    open(&lapce, local(&other));
    wait_for_names(&mut lapce, "two", &["main", "*work"]);
    let o = lapce.snapshot();
    // As the outline writes it, with two "\\" for one of Windows.
    let path = format!("description={:?}", other.display().to_string());
    let has_path = |node: &str| node.starts_with("Tab ") && node.contains(&path);
    assert!(nodes(&o).any(has_path), "{path}: {o}");

    // Of the tab behind too.
    git_in(&own, &["checkout", "-q", "-b", "fix"]);
    wait_for_names(&mut lapce, "a switch", &["fix", "*work"]);
    git_in(&own, &["checkout", "-q", "--detach"]);
    wait_for_names(&mut lapce, "no branch", &[&own_name, "*work"]);

    git_in(&own, &["checkout", "-q", "main"]);
    git_in(&other, &["checkout", "-q", "-b", "main"]);
    let both = [format!("main, {own_name}"), "*main, other".to_string()];
    let both: Vec<&str> = both.iter().map(String::as_str).collect();
    wait_for_names(&mut lapce, "the same", &both);
    let o = lapce.snapshot();
    assert!(has_node(&o, "Label value=\"other\""), "{o}");

    git_in(&other, &["checkout", "-q", "work"]);
    open(&lapce, local(&plain));
    wait_for_names(&mut lapce, "no repository", &["main", "work", "*plain"]);
}

pub fn a_branch_in_parts_loses_its_front_in_its_tab() {
    let fixture = Fixture::new().file("kept.txt", "kept\n").git("main", &[]);
    let branch = "someone-with-a-long-name/of-a-team/the-scroll-place";
    let other = repository(&fixture, "other", branch);
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    open(&lapce, local(&other));
    wait_for_names(&mut lapce, "both", &["main", &format!("*{branch}")]);
    let ends = [
        "Label value=\"the-scroll-place\"",
        "Label value=\"of-a-team/the-scroll-place\"",
    ];
    // The status bar has the whole name.
    lapce.wait_for("the end", |o| {
        let tab = subtree(o, &format!("Tab \"{branch}\"")).unwrap_or_default();
        ends.iter()
            .any(|end| tab.iter().any(|node| node.starts_with(end)))
    });
    let o = lapce.snapshot();
    let tab = nodes(&o).find(|node| node.starts_with("Tab \"someone"));
    let (x, y, _, _) = bounds(tab.unwrap()).unwrap();
    move_pointer(&lapce, x + 30.0, y + 17.0);
    pass_time(&mut lapce, 1000);
    let whole = format!("{branch}\n{}", other.display());
    let whole = format!("Label value={whole:?}");
    lapce.wait_for("the whole name", |o| has_node(o, &whole));
}

pub fn a_long_name_of_a_branch_stays_in_its_tab() {
    let fixture = Fixture::new().file("kept.txt", "kept\n").git("main", &[]);
    let long = "feature/a-name-that-is-longer-than-a-tab-of-a-window-is-wide";
    let [one, two] = ["one", "two"].map(|name| repository(&fixture, name, long));
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    open(&lapce, local(&one));
    open(&lapce, local(&two));
    let said = ["one", "two"].map(|folder| format!("{long}, {folder}"));
    let front = format!("*{}", said[1]);
    wait_for_names(&mut lapce, "all", &["main", &said[0], &front]);
    let o = lapce.snapshot();
    let tab = |n: usize| {
        let mut tabs = nodes(&o).filter(|node| node.starts_with("Tab "));
        bounds(tabs.nth(n).unwrap()).unwrap()
    };
    let label = |name: &str, n: usize| {
        let of = format!("Label value=\"{name}\"");
        let mut labels = nodes(&o).filter(|node| node.starts_with(&of));
        bounds(labels.nth(n).unwrap_or_else(|| panic!("{name}: {o}"))).unwrap()
    };
    for (n, folder) in ["one", "two"].into_iter().enumerate() {
        let (x, _, width, _) = tab(n + 1);
        let (of_branch, _, wide, _) = label(&long["feature/".len()..], n);
        let (of_folder, _, beside, _) = label(folder, 0);
        assert!(of_branch >= x && wide > 50.0, "{o}");
        assert!(of_folder >= of_branch + wide, "{o}");
        // The button that closes it is at its end.
        assert!(beside > 15.0, "{folder} is there whole: {o}");
        assert!(of_folder + beside <= x + width - 20.0, "{o}");
    }
}

pub fn a_tab_of_another_machine_has_the_name_of_its_folder_till_it_is_reached() {
    let fixture = Fixture::new().file("kept.txt", "kept\n").git("main", &[]);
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
        if names(&o) == ["main", "*work [me@no.machine.invalid]"] {
            return;
        }
        assert!(begun.elapsed().as_secs() < 20, "{o}");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}
