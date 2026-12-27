//! A window without a folder keeps its unsaved text for the next such window.

use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
use lapce_app::{
    app::AppCommand,
    command::{InternalCommand, LapceWorkbenchCommand, WindowCommand},
    doc::DocContent,
    window_tab::WindowTabData,
    workspace::LapceWorkspace,
};
use lapce_core::{cursor::CursorAffinity, editor::EditType, selection::Selection};

use crate::{
    driver::Lapce,
    quit::{KEPT, LOST, answer, assert_question, quit, wait_ended},
    tests::{open_confirmed, restart, two_files, type_unsaved},
};

/// The window tabs without a folder, the oldest window's first.
fn in_tabs<T: Send + 'static>(
    lapce: &Lapce,
    read: impl Fn(&WindowTabData) -> T + Send + 'static,
) -> Vec<T> {
    lapce.with_app(move |app| {
        let windows = app.windows.get_untracked();
        let mut windows: Vec<_> = windows.iter().collect();
        windows.sort_by_key(|(id, _)| id.into_raw());
        let tabs = windows
            .iter()
            .flat_map(|(_, w)| w.window_tabs.get_untracked());
        tabs.filter(|(_, tab)| tab.workspace.path.is_none())
            .map(|(_, tab)| read(&tab))
            .collect()
    })
}

/// Name and text of each document with unsaved text, for each window without a folder.
fn unsaved(lapce: &Lapce) -> Vec<Vec<(String, String)>> {
    in_tabs(lapce, |tab| {
        let mut all: Vec<_> = tab
            .main_split
            .editors
            .in_tabs()
            .iter()
            .filter_map(|editor| {
                let doc = editor.doc();
                let name = match doc.content.get_untracked() {
                    DocContent::File { path, .. } => {
                        path.file_name().unwrap().to_string_lossy().into_owned()
                    }
                    DocContent::Scratch { name, .. } => name,
                    _ => return None,
                };
                let text = doc.buffer.with_untracked(|buffer| buffer.to_string());
                (!doc.is_pristine()).then_some((name, text))
            })
            .collect();
        all.sort();
        all
    })
}

fn texts(all: &[(&str, &str)]) -> Vec<(String, String)> {
    let owned = |(name, text): &(&str, &str)| (name.to_string(), text.to_string());
    all.iter().map(owned).collect()
}

/// Opens a window without a folder, and waits for its files to be read.
fn new_window(lapce: &mut Lapce) {
    let before = in_tabs(lapce, |_| ()).len();
    lapce.with_app(|app| {
        // A new window is as large as the one in front, which the system tells the size of.
        for window in app.windows.get_untracked().values() {
            window.common.size.set((800.0, 600.0).into());
        }
        app.run_app_command(AppCommand::NewWindow { folder: None });
    });
    lapce.wait_until_app("the window opens", move |lapce| {
        let read = in_tabs(lapce, |tab| {
            tab.main_split
                .editors
                .in_tabs()
                .iter()
                .all(|e| e.doc().loaded())
        });
        read.len() == before + 1 && read.into_iter().all(|read| read)
    });
    lapce.settle();
}

/// Types `text` at the start of an untitled file, or of `name`, in the newest such window.
fn type_in_new(lapce: &mut Lapce, name: Option<&str>, text: &'static str) {
    let path = name.map(|name| lapce.fixture.workspace().join(name));
    let last = in_tabs(lapce, |_| ()).len() - 1;
    let number = std::sync::atomic::AtomicUsize::new(0);
    in_tabs(lapce, move |tab| {
        if number.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == last {
            match path.clone() {
                Some(path) => tab
                    .common
                    .internal_command
                    .send(InternalCommand::OpenFile { path }),
                None => tab
                    .common
                    .workbench_command
                    .send(LapceWorkbenchCommand::NewFile),
            }
        }
    });
    lapce.wait_until_app("the file is read", move |lapce| {
        in_tabs(lapce, |tab| {
            let editor = tab.main_split.active_editor.get_untracked();
            editor.is_some_and(|editor| editor.doc().loaded())
        })[last]
    });
    lapce.settle();
    let number = std::sync::atomic::AtomicUsize::new(0);
    in_tabs(lapce, move |tab| {
        if number.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == last {
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            let start = Selection::region(0, 0, CursorAffinity::Backward);
            editor
                .doc()
                .do_raw_edit(&[(start, text)], EditType::InsertChars);
        }
    });
    lapce.settle();
}

fn quit_unsaved(lapce: &mut Lapce) {
    quit(lapce);
    answer(lapce, "Quit Without Saving");
    wait_ended(lapce);
}

/// Lapce with a folder, and a window without one that has a.txt and an untitled file unsaved.
fn two_unsaved() -> Lapce {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    new_window(&mut lapce);
    type_in_new(&mut lapce, Some("a.txt"), "MINE ");
    type_in_new(&mut lapce, None, "NEW");
    lapce
}

const BOTH: [(&str, &str); 2] = [("Untitled-1", "NEW"), ("a.txt", "MINE alpha\n")];

fn stored(lapce: &Lapce) -> String {
    let list = lapce.fixture.profile().join("config/db/unsaved_tabs");
    std::fs::read_to_string(list).unwrap_or_default()
}

pub fn a_window_without_a_folder_has_its_unsaved_text_after_a_restart() {
    let mut lapce = two_unsaved();
    assert_eq!(unsaved(&lapce), [texts(&BOTH)]);
    quit(&mut lapce);
    let message = format!("Untitled-1\na.txt\n\n{KEPT}");
    assert_question(&lapce, "2 files", &message);
    answer(&lapce, "Quit Without Saving");
    wait_ended(&mut lapce);
    let mut lapce = restart(lapce);
    new_window(&mut lapce);
    assert_eq!(unsaved(&lapce), [texts(&BOTH)]);
    new_window(&mut lapce);
    assert_eq!(unsaved(&lapce), [texts(&BOTH), vec![]], "the next is empty");
}

pub fn unsaved_text_waits_for_a_window_without_a_folder() {
    let mut lapce = two_unsaved();
    quit_unsaved(&mut lapce);
    let mut lapce = restart(lapce);
    quit(&mut lapce);
    wait_ended(&mut lapce);
    let mut lapce = restart(lapce);
    new_window(&mut lapce);
    assert_eq!(unsaved(&lapce), [texts(&BOTH)]);
}

pub fn a_crash_after_the_unsaved_text_is_taken_does_not_lose_it() {
    let mut lapce = two_unsaved();
    quit_unsaved(&mut lapce);
    let mut lapce = restart(lapce);
    let before = stored(&lapce);
    assert!(before.contains("MINE alpha") && before.contains("NEW"));
    new_window(&mut lapce);
    let now = stored(&lapce);
    assert!(now.contains("MINE alpha") && now.contains("NEW"), "{now}");
    // Whatever stores the session next has what the window has.
    type_in_new(&mut lapce, None, "MORE");
    lapce.with_app(|app| app.run_app_command(AppCommand::SaveApp));
    let profile = lapce.fixture.profile().join("config/db/unsaved_tabs");
    lapce.wait_until("the list is stored", move || {
        let list = std::fs::read_to_string(&profile).unwrap();
        ["MINE alpha", "NEW", "MORE"]
            .iter()
            .all(|text| list.contains(text))
    });
}

pub fn untitled_files_of_two_windows_come_back_in_one() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    for text in ["ONE", "TWO"] {
        new_window(&mut lapce);
        type_in_new(&mut lapce, None, text);
    }
    quit_unsaved(&mut lapce);
    let mut lapce = restart(lapce);
    new_window(&mut lapce);
    let both = [("Untitled-1", "ONE"), ("Untitled-2", "TWO")];
    assert_eq!(unsaved(&lapce), [texts(&both)]);
}

pub fn quit_says_that_one_of_two_texts_of_a_file_is_lost() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    for text in ["ONE ", "TWO "] {
        new_window(&mut lapce);
        type_in_new(&mut lapce, Some("a.txt"), text);
    }
    quit(&mut lapce);
    assert_question(&lapce, "a.txt", LOST);
}

pub fn a_folder_opened_in_the_window_leaves_its_unsaved_text_to_the_next() {
    let mut lapce = two_unsaved();
    let folder = lapce.fixture.workspace().to_path_buf();
    in_tabs(&lapce, move |tab| {
        let workspace = LapceWorkspace {
            path: Some(folder.clone()),
            ..Default::default()
        };
        let command = WindowCommand::SetWorkspace { workspace };
        tab.common.window_common.window_command.send(command);
    });
    lapce.settle();
    assert_eq!(unsaved(&lapce).len(), 0, "the window has a folder now");
    new_window(&mut lapce);
    assert_eq!(unsaved(&lapce), [texts(&BOTH)]);
}

pub fn quit_counts_the_text_that_waits() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    new_window(&mut lapce);
    type_in_new(&mut lapce, Some("a.txt"), "ONE ");
    new_window(&mut lapce);
    type_in_new(&mut lapce, Some("a.txt"), "TWO ");
    let folder = lapce.fixture.workspace().to_path_buf();
    // The first text waits then, for a window without a folder.
    lapce.with_app(move |app| {
        let windows = app.windows.get_untracked();
        let mut windows: Vec<_> = windows.iter().collect();
        windows.sort_by_key(|(id, _)| id.into_raw());
        let workspace = LapceWorkspace {
            path: Some(folder.join("two")),
            ..Default::default()
        };
        windows[1]
            .1
            .run_window_command(WindowCommand::SetWorkspace { workspace });
    });
    lapce.settle();
    assert_eq!(unsaved(&lapce), [texts(&[("a.txt", "TWO alpha\n")])]);
    quit(&mut lapce);
    assert_question(&lapce, "a.txt", LOST);
}

/// Closes the oldest window as its button does, while others are open.
fn close_the_first(lapce: &mut Lapce) {
    lapce.with_headless(|lapce| {
        let window = lapce.app.windows().into_iter().min_by_key(|w| w.into_raw());
        let close = winit::event::WindowEvent::CloseRequested;
        lapce.app.send_window_event(window.unwrap(), close);
        lapce.app.settle().unwrap();
        assert!(!lapce.app.windows().is_empty());
    });
}

pub fn a_folders_window_closed_beside_another_keeps_its_unsaved_text() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "MINE ");
    lapce.with_app(|app| {
        app.run_app_command(AppCommand::NewWindow { folder: None });
    });
    lapce.settle();
    let folder = lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        let mut windows = windows.values().map(|w| w.active_window_tab().unwrap());
        windows.find_map(|tab| tab.workspace.path.clone()).unwrap()
    });
    close_the_first(&mut lapce);
    let sessions = lapce.fixture.profile().join("config/db/workspaces");
    lapce.wait_until("the session is stored", || {
        let folders = std::fs::read_dir(&sessions).unwrap();
        let mut sessions = folders.map(|f| f.unwrap().path().join("workspace_info"));
        sessions.any(|info| {
            std::fs::read_to_string(info).is_ok_and(|info| info.contains("MINE"))
        })
    });
    lapce.with_headless(|lapce| {
        let folder = Some(folder);
        let app = &lapce.app_data;
        app.run_app_command(AppCommand::NewWindow { folder });
    });
    lapce.wait_until_app("the text is there", |lapce| {
        lapce.with_app(|app| {
            let windows = app.windows.get_untracked();
            let tabs = windows.values().flat_map(|w| w.window_tabs.get_untracked());
            let docs = tabs.flat_map(|(_, tab)| tab.main_split.editors.in_tabs());
            docs.map(|editor| editor.doc()).any(|doc| {
                doc.unsaved_text().is_some_and(|u| u.text == "MINE alpha\n")
            })
        })
    });
}

pub fn a_window_without_a_folder_closed_beside_another_leaves_its_unsaved_text() {
    let mut lapce = two_unsaved();
    new_window(&mut lapce);
    let first = lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        let mut windows: Vec<_> = windows.iter().collect();
        windows.sort_by_key(|(id, _)| id.into_raw());
        *windows[1].0
    });
    lapce.close_by_request(first);
    lapce.wait_until_app("the window closes", |lapce| {
        in_tabs(lapce, |_| ()).len() == 1
    });
    new_window(&mut lapce);
    assert_eq!(unsaved(&lapce), [vec![], texts(&BOTH)]);
}

/// Lapce goes on without a window on macOS.
#[cfg(target_os = "macos")]
pub fn the_last_window_closed_leaves_its_unsaved_text_to_the_next() {
    let mut lapce = two_unsaved();
    lapce.with_headless(|lapce| {
        for window in lapce.app.windows() {
            let close = winit::event::WindowEvent::CloseRequested;
            lapce.app.send_window_event(window, close);
        }
        lapce.app.settle().unwrap();
        assert!(lapce.app.windows().is_empty());
        let app = &lapce.app_data;
        app.run_app_command(AppCommand::NewWindow { folder: None });
    });
    lapce.wait_until_app("a.txt is read", |lapce| unsaved(lapce) == [texts(&BOTH)]);
}
