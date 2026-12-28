//! The files and folders that Lapce is given while it runs: by the system, as the Finder does, and
//! by a second start.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
use lapce_app::{
    window::WindowData,
    workspace::{LapceWorkspace, LapceWorkspaceType, SshHost},
};
use lapce_rpc::file::PathObject;

use crate::{
    driver::{Fixture, Lapce},
    quit::second_window,
    tests::two_files,
};

fn fixture() -> Fixture {
    two_files()
        .file("other/c.txt", "gamma\n")
        .file("文 1.txt", "one\n")
}

/// As the Finder, the Dock and `open -a` do.
fn give(lapce: &mut Lapce, names: &[&str]) {
    let workspace = lapce.fixture.workspace();
    let paths: Vec<_> = names.iter().map(|name| workspace.join(name)).collect();
    lapce.with_headless(move |lapce| lapce.app.open_files(paths));
}

/// Reads each window, from the oldest on.
fn in_windows<T: Send + 'static>(
    lapce: &Lapce,
    read: impl Fn(&WindowData) -> T + Send + 'static,
) -> Vec<T> {
    lapce.with_app(move |app| {
        let windows = app.windows.get_untracked();
        let mut windows: Vec<_> = windows.iter().collect();
        windows.sort_by_key(|(id, _)| id.into_raw());
        windows.iter().map(|(_, window)| read(window)).collect()
    })
}

/// The folder of each tab in each window.
fn folders(lapce: &Lapce) -> Vec<Vec<Option<PathBuf>>> {
    in_windows(lapce, |window| {
        let tabs = window.window_tabs.get_untracked();
        let folders = tabs.iter().map(|(_, tab)| tab.workspace.path.clone());
        folders.collect()
    })
}

/// The names of the files that are open in each window.
fn files(lapce: &Lapce) -> Vec<Vec<String>> {
    in_windows(lapce, |window| {
        let name = |path: &Path| path.file_name().unwrap().to_string_lossy().into();
        let mut names = Vec::new();
        for (_, tab) in window.window_tabs.get_untracked() {
            for editor in tab.main_split.editors.in_tabs() {
                let doc = editor.doc();
                doc.content.with_untracked(|content| {
                    names.extend(content.path().map(|path| name(path)));
                });
            }
        }
        names.sort();
        names
    })
}

/// Waits for `done` while a window waits for another machine for good, so that Lapce never settles.
#[track_caller]
fn wait_beside_another_machine(lapce: &Lapce, done: impl Fn(&Lapce) -> bool) {
    let started = Instant::now();
    while !done(lapce) {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{:?}",
            files(lapce)
        );
        lapce.with_headless(|lapce| {
            let _ = lapce.app.settle_within(Duration::from_millis(50));
        });
    }
}

/// Has the oldest window show a folder of another machine, which is never reached.
fn show_another_machine(lapce: &mut Lapce) {
    lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        let oldest = windows.keys().min_by_key(|id| id.into_raw()).unwrap();
        let host = SshHost {
            user: None,
            host: "no.machine.invalid".to_string(),
            port: None,
        };
        let workspace = LapceWorkspace {
            kind: LapceWorkspaceType::RemoteSSH(host),
            path: Some("/remote".into()),
            last_open: 0,
        };
        let command = lapce_app::command::WindowCommand::NewWorkspaceTab {
            workspace,
            end: true,
        };
        windows[oldest].common.window_command.send(command);
        app.active_window.set(*oldest);
        let front = app.active_window_tab().unwrap();
        assert!(front.workspace.kind.is_remote());
    });
}

pub fn files_from_the_system_open_in_the_window_in_front() {
    let mut lapce = Lapce::start(fixture());
    lapce.settle();
    let before = folders(&lapce);
    give(&mut lapce, &["a.txt", "文 1.txt"]);
    let open = [["a.txt", "文 1.txt"]];
    lapce.wait_until_app("both files", move |lapce| files(lapce) == open);
    assert_eq!(folders(&lapce), before);
}

pub fn a_folder_from_the_system_opens_as_a_tab() {
    let mut lapce = Lapce::start(fixture());
    lapce.settle();
    let own = folders(&lapce)[0][0].clone();
    let other = Some(lapce.fixture.workspace().join("other"));
    give(&mut lapce, &["other"]);
    lapce.wait_until_app("the folder", |lapce| folders(lapce)[0].len() == 2);
    let tabs = folders(&lapce).remove(0);
    assert!(tabs.contains(&own) && tabs.contains(&other), "{tabs:?}");
}

#[cfg(target_os = "macos")]
pub fn files_from_the_system_open_a_window_when_there_is_none() {
    let mut lapce = Lapce::start(fixture());
    lapce.settle();
    crate::no_folder::close_all(&lapce);
    give(&mut lapce, &["a.txt", "other"]);
    let other = lapce.fixture.workspace().join("other");
    lapce.wait_until_app("the file", |lapce| files(lapce) == [["a.txt"]]);
    assert_eq!(folders(&lapce), [[Some(other)]]);
}

pub fn a_file_of_this_machine_opens_beside_a_window_of_another() {
    let mut lapce = Lapce::start(fixture());
    lapce.settle();
    show_another_machine(&mut lapce);
    let before = folders(&lapce);
    give(&mut lapce, &["a.txt"]);
    let open = [vec![], vec!["a.txt".to_string()]];
    wait_beside_another_machine(&lapce, |lapce| files(lapce) == open);
    let now = folders(&lapce);
    assert_eq!(now[..1], before);
    assert_eq!(now[1..], [[None]]);
}

pub fn a_file_of_this_machine_opens_in_a_window_of_it_behind_one_of_another() {
    let mut lapce = Lapce::start(fixture());
    second_window(&mut lapce, "other", "c.txt");
    show_another_machine(&mut lapce);
    let before = folders(&lapce);
    let file = lapce.fixture.workspace().join("a.txt");
    lapce.with_app(move |app| {
        let file = PathObject::from_path(file, false);
        app.open_paths_of_another_start(vec![file]);
    });
    wait_beside_another_machine(&lapce, |lapce| {
        files(lapce)[1] == ["a.txt", "c.txt"]
    });
    assert_eq!(folders(&lapce), before);
}
