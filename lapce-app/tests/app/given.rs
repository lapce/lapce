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

/// macOS gives a name with its accents apart, whatever they are in on the disk.
#[cfg(target_os = "macos")]
pub fn a_file_from_the_system_is_the_one_that_is_open_already() {
    let fixture = fixture().file("\u{e9}t\u{e9}/r\u{e9}sum\u{e9}.txt", "un\n");
    let folder = fixture.workspace().to_path_buf();
    std::os::unix::fs::symlink(folder.join("\u{e9}t\u{e9}"), folder.join("link"))
        .unwrap();
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    let file = folder.join("link/r\u{e9}sum\u{e9}.txt");
    lapce.with_app(move |app| {
        let tab = app.active_window_tab().unwrap();
        tab.open_paths(&[PathObject::from_path(file, false)]);
    });
    lapce.wait_until_app("the file", |lapce| !files(lapce)[0].is_empty());
    give(&mut lapce, &["link/re\u{301}sume\u{301}.txt"]);
    lapce.settle();
    let window = in_windows(&lapce, |window| window.window_id)[0];
    let dropped = folder.join("link/re\u{301}sume\u{301}.txt");
    lapce.with_headless(move |lapce| {
        let at = floem::peniko::kurbo::Point::new(200.0, 200.0);
        lapce.app.drop_files(window, at, [dropped]);
    });
    lapce.settle();
    give(&mut lapce, &["a.txt"]);
    lapce.wait_until_app("a.txt", |lapce| {
        files(lapce)[0].contains(&"a.txt".to_string())
    });
    let docs = lapce.with_app(|app| {
        let tab = app.active_window_tab().unwrap();
        tab.main_split.docs.with_untracked(|docs| docs.len())
    });
    assert_eq!(docs, 2, "{:?}", files(&lapce));
}

pub fn a_folder_from_the_system_opens_as_a_tab() {
    let mut lapce = Lapce::start(fixture());
    lapce.settle();
    let own = folders(&lapce)[0][0].clone();
    let other = lapce.fixture.workspace().join("other");
    give(&mut lapce, &["other"]);
    lapce.wait_until_app("the folder", |lapce| folders(lapce)[0].len() == 2);
    let mut tabs = folders(&lapce).remove(0);
    let own = tabs.iter().position(|tab| *tab == own);
    tabs.remove(own.expect("the first folder stays"));
    // Windows can have the folder of the fixture by a short name.
    let given = tabs[0].as_ref().unwrap().canonicalize().unwrap();
    assert_eq!(given, other.canonicalize().unwrap());
}

/// The names of the files that are open in the tab in front of the oldest window, and its folder.
fn in_front(lapce: &Lapce) -> (Option<String>, Vec<String>) {
    lapce.with_app(|app| {
        let tab = app.active_window_tab().unwrap();
        let name = |path: &Path| -> String {
            path.file_name().unwrap().to_string_lossy().into()
        };
        let mut names = Vec::new();
        for editor in tab.main_split.editors.in_tabs() {
            let doc = editor.doc();
            doc.content.with_untracked(|content| {
                names.extend(content.path().map(|path| name(path)));
            });
        }
        (tab.workspace.path.as_deref().map(name), names)
    })
}

pub fn a_file_that_is_given_with_its_folder_opens_in_the_tab_of_that() {
    let mut lapce = Lapce::start(fixture());
    lapce.settle();
    give(&mut lapce, &["other/c.txt", "a.txt", "other"]);
    lapce.wait_until_app("both files", |lapce| {
        files(lapce) == [["a.txt", "c.txt"]] && folders(lapce)[0].len() == 2
    });
    let expected = (Some("other".to_string()), vec!["c.txt".to_string()]);
    assert_eq!(in_front(&lapce), expected);
}

#[cfg(target_os = "macos")]
pub fn a_new_window_has_the_folder_of_the_given_file_in_front() {
    let fixture = fixture().file("folder/d.txt", "delta\n");
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    crate::no_folder::close_all(&lapce);
    give(&mut lapce, &["folder", "other", "other/c.txt"]);
    lapce.wait_until_app("the file", |lapce| files(lapce) == [["c.txt"]]);
    assert_eq!(folders(&lapce)[0].len(), 2);
    let expected = (Some("other".to_string()), vec!["c.txt".to_string()]);
    assert_eq!(in_front(&lapce), expected);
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

/// Starts Lapce again with no path, while a window of another machine is in front.
#[track_caller]
fn start_again_with_nothing(lapce: &mut Lapce) {
    let before = folders(lapce);
    lapce.with_app(|app| {
        let front = app.active_window.get_untracked();
        let window = app.open_paths_of_another_start(Vec::new());
        assert_eq!(window, Some(front));
    });
    lapce.with_headless(|lapce| {
        let _ = lapce.app.settle_within(Duration::from_millis(500));
    });
    assert_eq!(folders(lapce), before);
}

pub fn a_second_start_with_no_path_leaves_the_window_in_front() {
    let mut lapce = Lapce::start(fixture());
    lapce.settle();
    show_another_machine(&mut lapce);
    start_again_with_nothing(&mut lapce);
}

pub fn a_second_start_with_no_path_leaves_a_window_behind_where_it_is() {
    let mut lapce = Lapce::start(fixture());
    second_window(&mut lapce, "other", "c.txt");
    show_another_machine(&mut lapce);
    start_again_with_nothing(&mut lapce);
}
