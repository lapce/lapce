//! A window without a folder keeps its unsaved text for the next such window.

#[cfg(target_os = "macos")]
use floem::menu::items::{MenuId, MenuItemKind};
use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
use lapce_app::{
    app::AppCommand,
    command::{InternalCommand, LapceWorkbenchCommand, WindowCommand},
    doc::DocContent,
    main_split::{SplitContentInfo, SplitDirection},
    window_tab::WindowTabData,
    workspace::LapceWorkspace,
};
use lapce_core::{cursor::CursorAffinity, editor::EditType, selection::Selection};

use crate::{
    driver::Lapce,
    quit::{KEPT, answer, assert_question, quit, wait_ended},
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

/// Runs `act` with the window tab of the newest such window.
fn in_newest(lapce: &mut Lapce, act: impl Fn(&WindowTabData) + Send + 'static) {
    let last = in_tabs(lapce, |_| ()).len() - 1;
    let number = std::sync::atomic::AtomicUsize::new(0);
    in_tabs(lapce, move |tab| {
        if number.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == last {
            act(tab);
        }
    });
    lapce.settle();
}

/// Opens an untitled file, or `name`, in the newest such window, in a tab that stays.
fn open_in_new(lapce: &mut Lapce, name: Option<&str>) {
    let path = name.map(|name| lapce.fixture.workspace().join(name));
    let last = in_tabs(lapce, |_| ()).len() - 1;
    in_newest(lapce, move |tab| match path.clone() {
        Some(path) => tab
            .common
            .internal_command
            .send(InternalCommand::OpenFile { path }),
        None => tab
            .common
            .workbench_command
            .send(LapceWorkbenchCommand::NewFile),
    });
    lapce.wait_until_app("the file is read", move |lapce| {
        in_tabs(lapce, |tab| {
            let editor = tab.main_split.active_editor.get_untracked();
            editor.is_some_and(|editor| editor.doc().loaded())
        })[last]
    });
    in_newest(lapce, |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor.confirmed.set(true);
    });
}

/// Types `text` at the start of an untitled file, or of `name`, in the newest such window.
fn type_in_new(lapce: &mut Lapce, name: Option<&str>, text: &'static str) {
    open_in_new(lapce, name);
    in_newest(lapce, move |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        let start = Selection::region(0, 0, CursorAffinity::Backward);
        editor
            .doc()
            .do_raw_edit(&[(start, text)], EditType::InsertChars);
    });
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
    let files = lapce.fixture.profile().join("config/db/unsaved");
    let files = std::fs::read_dir(files).into_iter().flatten();
    let texts = files.map(|file| std::fs::read_to_string(file.unwrap().path()));
    texts.map(Result::unwrap_or_default).collect()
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

pub fn a_window_without_a_folder_has_nothing_but_unsaved_text_after_a_restart() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "THE FOLDER'S ");
    new_window(&mut lapce);
    open_in_new(&mut lapce, Some("b.txt"));
    type_in_new(&mut lapce, None, "NEW");
    let tabs =
        |lapce: &Lapce| in_tabs(lapce, |tab| tab.main_split.editors.in_tabs().len());
    assert_eq!(tabs(&lapce), [2]);
    quit_unsaved(&mut lapce);
    let mut lapce = restart(lapce);
    new_window(&mut lapce);
    assert_eq!(unsaved(&lapce), [texts(&[("Untitled-1", "NEW")])]);
    assert_eq!(tabs(&lapce), [1]);
}

/// A diff in a split inside a split.
pub fn unsaved_text_of_a_diff_in_a_nested_split_is_there_after_a_restart() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    new_window(&mut lapce);
    open_in_new(&mut lapce, None);
    for direction in [SplitDirection::Vertical, SplitDirection::Horizontal] {
        in_newest(&mut lapce, move |tab| {
            tab.main_split.split_active(direction);
        });
    }
    let root = lapce.fixture.workspace().to_path_buf();
    in_newest(&mut lapce, move |tab| {
        let command = InternalCommand::OpenDiffFiles {
            left_path: root.join("a.txt"),
            right_path: root.join("b.txt"),
        };
        tab.common.internal_command.send(command);
    });
    let sides = |tab: &WindowTabData| {
        let diffs = tab.main_split.diff_editors.get_untracked();
        let sides = diffs.values().map(|diff| diff.right.doc());
        sides.collect::<Vec<_>>()
    };
    lapce.wait_until_app("the diff is read", move |lapce| {
        in_tabs(lapce, move |tab| sides(tab).iter().any(|doc| doc.loaded()))[0]
    });
    let depth = in_tabs(&lapce, |tab| {
        let split = tab.workspace_info().split;
        split.children.iter().any(|child| {
            let SplitContentInfo::Split(split) = child else {
                return false;
            };
            let mut children = split.children.iter();
            children.any(|child| matches!(child, SplitContentInfo::EditorTab(_)))
        })
    });
    assert_eq!(depth, [true], "a split inside the split");
    in_newest(&mut lapce, move |tab| {
        let start = Selection::region(0, 0, CursorAffinity::Backward);
        sides(tab)[0].do_raw_edit(&[(start, "MINE ")], EditType::InsertChars);
    });
    let b = [texts(&[("b.txt", "MINE beta\n")])];
    assert_eq!(unsaved(&lapce), b);
    quit_unsaved(&mut lapce);
    let mut lapce = restart(lapce);
    new_window(&mut lapce);
    assert_eq!(unsaved(&lapce), b);
    assert_eq!(in_tabs(&lapce, move |tab| sides(tab).len()), [1], "diffs");
}

pub fn a_window_tab_closed_leaves_its_unsaved_text_to_the_next_window() {
    let mut lapce = two_unsaved();
    let folder = lapce.fixture.workspace().join("other");
    in_newest(&mut lapce, move |tab| {
        let workspace = LapceWorkspace {
            path: Some(folder.clone()),
            ..Default::default()
        };
        let command = WindowCommand::NewWorkspaceTab {
            workspace,
            end: true,
        };
        tab.common.window_common.window_command.send(command);
    });
    assert_eq!(unsaved(&lapce), [texts(&BOTH)]);
    in_newest(&mut lapce, |tab| {
        let command = WindowCommand::CloseWorkspaceTab { index: Some(0) };
        tab.common.window_common.window_command.send(command);
    });
    assert_eq!(unsaved(&lapce).len(), 0, "the window tab is closed");
    new_window(&mut lapce);
    assert_eq!(unsaved(&lapce), [texts(&BOTH)]);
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
    lapce.wait_until_app("they are stored", |lapce| {
        let now = stored(lapce);
        ["MINE alpha", "NEW", "MORE"]
            .iter()
            .all(|text| now.contains(text))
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
    let both = [("Untitled-1", "TWO"), ("Untitled-2", "ONE")];
    assert_eq!(unsaved(&lapce), [texts(&both)]);
}

pub fn quit_keeps_both_of_two_texts_of_a_file() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    for text in ["ONE ", "TWO "] {
        new_window(&mut lapce);
        type_in_new(&mut lapce, Some("a.txt"), text);
    }
    quit(&mut lapce);
    assert_question(&lapce, "a.txt", KEPT);
    answer(&lapce, "Quit Without Saving");
    wait_ended(&mut lapce);
    let mut lapce = restart(lapce);
    new_window(&mut lapce);
    let both = [("a.txt", "TWO alpha\n"), ("a.txt (2)", "ONE alpha\n")];
    assert_eq!(unsaved(&lapce), [texts(&both)]);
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

pub fn quit_keeps_the_text_that_waits_too() {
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
    assert_question(&lapce, "a.txt", KEPT);
    answer(&lapce, "Quit Without Saving");
    wait_ended(&mut lapce);
    let mut lapce = restart(lapce);
    new_window(&mut lapce);
    let both = [("a.txt", "TWO alpha\n"), ("a.txt (2)", "ONE alpha\n")];
    assert_eq!(unsaved(&lapce), [texts(&both)]);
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
    lapce.wait_until_app("the text is stored", |lapce| {
        stored(lapce).contains("MINE")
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
                doc.unsaved_text()
                    .is_some_and(|u| u.text.to_string() == "MINE alpha\n")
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

/// The entries of the app's own menu in the menu bar: name, key, and what chooses it.
#[cfg(target_os = "macos")]
fn app_menu(lapce: &Lapce) -> Vec<(String, Option<String>, MenuId)> {
    lapce.with_headless(|lapce| {
        let menu = lapce.app.app_menu().expect("the app's menu");
        let items = menu.items().into_iter().flat_map(|item| match item {
            MenuItemKind::Submenu(menu) => menu.items(),
            other => panic!("{other:?}"),
        });
        let entry = |item| match item {
            MenuItemKind::MenuItem(item) => {
                let key = item.accelerator().map(|key| format!("{key:?}"));
                Some((item.text(), key, item.id().clone()))
            }
            _ => None,
        };
        items.filter_map(entry).collect()
    })
}

#[cfg(target_os = "macos")]
fn choose_in_app_menu(lapce: &Lapce, name: &str) {
    let entries = app_menu(lapce);
    let entry = entries.into_iter().find(|entry| entry.0 == name);
    let (_, _, id) = entry.unwrap_or_else(|| panic!("no {name}"));
    lapce.with_headless(move |lapce| lapce.app.choose_menu_item(&id));
}

#[cfg(target_os = "macos")]
pub fn change_keymaps(lapce: &Lapce, keymaps: String) {
    lapce.with_app(move |app| {
        let file = lapce_app::config::LapceConfig::keymaps_file().unwrap();
        std::fs::write(file, keymaps).unwrap();
        app.reload_config();
    });
}

#[cfg(target_os = "macos")]
pub fn close_all(lapce: &Lapce) {
    lapce.with_headless(|lapce| {
        for window in lapce.app.windows() {
            let close = winit::event::WindowEvent::CloseRequested;
            lapce.app.send_window_event(window, close);
        }
        lapce.app.settle().unwrap();
        assert!(lapce.app.windows().is_empty());
    });
}

#[cfg(target_os = "macos")]
pub fn the_menu_bar_opens_a_window_when_there_is_none() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    close_all(&lapce);
    let names: Vec<_> = app_menu(&lapce).into_iter().map(|entry| entry.0).collect();
    assert_eq!(names, ["Quit Lapce", "New Window", "Open Folder"]);
    choose_in_app_menu(&lapce, "New Window");
    lapce.wait_until_app("the window", |lapce| in_tabs(lapce, |_| ()).len() == 1);
}

#[cfg(target_os = "macos")]
pub fn the_menu_bar_quits_when_there_is_no_window() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    close_all(&lapce);
    choose_in_app_menu(&lapce, "Quit Lapce");
    wait_ended(&mut lapce);
}

#[cfg(target_os = "macos")]
pub fn the_menu_bar_without_a_window_has_the_keys_of_the_keymap() {
    let new_window = |key: &str| {
        format!("[[keymaps]]\ncommand = \"new_window\"\nkey = \"{key}\"\n")
    };
    let mut lapce = Lapce::start(two_files().keymaps(&new_window("Meta+Alt+y")));
    lapce.settle();
    close_all(&lapce);
    let key = |lapce: &Lapce, name: &str| {
        let entries = app_menu(lapce);
        let entry = entries.into_iter().find(|entry| entry.0 == name);
        entry.unwrap().1.unwrap_or_default()
    };
    assert!(key(&lapce, "Quit Lapce").contains("KeyQ"));
    let first = key(&lapce, "New Window");
    assert!(first.contains("KeyY") && first.contains("ALT"), "{first}");
    change_keymaps(&lapce, new_window("Meta+Alt+u"));
    // The driver settles a window, and there is none.
    lapce.with_headless(|lapce| lapce.app.settle().unwrap());
    let then = key(&lapce, "New Window");
    assert!(then.contains("KeyU"), "{then}");
}

pub fn the_explorer_of_a_window_without_a_folder_has_no_row() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    let rows = |lapce: &mut Lapce| {
        let outline = lapce.snapshot();
        let tree = crate::driver::subtree(&outline, "Tree").unwrap();
        (tree.len(), outline)
    };
    let (len, outline) = rows(&mut lapce);
    assert!(len > 3, "{outline}");
    lapce.run_command("Close Folder");
    lapce.wait_until_app("no folder", |lapce| in_tabs(lapce, |_| ()).len() == 1);
    lapce.settle();
    let (len, outline) = rows(&mut lapce);
    assert_eq!(len, 0, "{outline}");
}
