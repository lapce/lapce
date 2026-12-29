//! Quit asks once about the unsaved text of all windows.

#[cfg(target_os = "macos")]
use floem::menu::items::PredefinedKind::{self, Hide, HideOthers, ShowAll};
use floem::{
    menu::items::MenuItemKind,
    reactive::{SignalGet, SignalUpdate, SignalWith},
};
use lapce_app::{
    app::{AppCommand, AppData},
    command::{InternalCommand, LapceWorkbenchCommand, WindowCommand},
    doc::DocContent,
    editor::EditorData,
    main_split::SplitDirection,
    workspace::LapceWorkspace,
};
use lapce_core::{cursor::CursorAffinity, editor::EditType, selection::Selection};

#[cfg(target_os = "macos")]
use crate::no_folder::{change_keymaps, close_all};
use crate::{
    driver::{Fixture, Lapce, has_node, nodes},
    tests::{
        assert_nothing_asked, editors_on, give_answer, messages, on_disk,
        open_an_untitled_file, open_confirmed, replace_with_a_folder, restart,
        two_files, type_unsaved, wait_saved, with_first_tab,
    },
};

pub const KEPT: &str = "What you don't save is kept for the next start.";
pub const LOST: &str = "What you don't save will be lost.";

pub fn ended(lapce: &Lapce) -> bool {
    lapce.with_headless(|lapce| lapce.app.exited())
}

/// Quits as the command and the menu do, from the window in front.
pub fn quit(lapce: &mut Lapce) {
    lapce.with_app(|app| {
        let tab = app.active_window_tab().expect("a window tab");
        tab.common
            .workbench_command
            .send(LapceWorkbenchCommand::Quit);
    });
    if !ended(lapce) {
        lapce.settle();
    }
}

#[track_caller]
pub fn wait_ended(lapce: &mut Lapce) {
    lapce.wait_until_app("Lapce ends", ended);
}

/// The title and the text of the question in each window tab that shows one.
fn questions(lapce: &Lapce) -> Vec<(String, String)> {
    lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        let tabs = windows.values().flat_map(|w| w.window_tabs.get_untracked());
        tabs.filter(|(_, tab)| tab.alert_data.active.get_untracked())
            .map(|(_, tab)| {
                let alert = &tab.alert_data;
                (alert.title.get_untracked(), alert.msg.get_untracked())
            })
            .collect()
    })
}

#[track_caller]
pub fn assert_question(lapce: &Lapce, what: &str, message: &str) {
    let title = format!("Do you want to save the changes you made to {what}?");
    assert_eq!(questions(lapce), [(title, message.to_string())]);
}

/// Gives `answer` where the question is, in whichever window.
pub fn answer(lapce: &Lapce, answer: &'static str) {
    lapce.with_app(move |app| {
        let windows = app.windows.get_untracked();
        let mut tabs = windows.values().flat_map(|w| w.window_tabs.get_untracked());
        let (_, tab) = tabs
            .find(|(_, tab)| tab.alert_data.active.get_untracked())
            .expect("a question");
        let buttons = tab.alert_data.buttons.get_untracked();
        let texts: Vec<_> = buttons.iter().map(|b| b.text.clone()).collect();
        let button = buttons.iter().find(|button| button.text == answer);
        (button.unwrap_or_else(|| panic!("{texts:?}")).action)();
    });
}

/// a.txt with "MINE " typed.
fn one_unsaved() -> Lapce {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "MINE ");
    lapce
}

/// The editors of every window that a tab has, by `read`.
fn in_editors<T: Send + 'static>(
    lapce: &Lapce,
    read: impl Fn(&AppData, &EditorData) -> T + Send + 'static,
) -> Vec<T> {
    lapce.with_app(move |app| {
        let windows = app.windows.get_untracked();
        let tabs = windows.values().flat_map(|w| w.window_tabs.get_untracked());
        tabs.flat_map(|(_, tab)| tab.main_split.editors.in_tabs())
            .map(|editor| read(app, &editor))
            .collect()
    })
}

/// Opens a window on `folder` of the workspace, with `name` in a tab and "OURS " typed in it.
pub fn second_window(lapce: &mut Lapce, folder: &str, name: &'static str) {
    let folder = lapce.fixture.workspace().join(folder);
    let path = folder.join(name);
    let before = lapce.with_app(|app| app.windows.with_untracked(|w| w.len()));
    lapce.with_app(move |app| {
        // A new window is as large as the one in front, which the system tells the size of.
        for window in app.windows.get_untracked().values() {
            window.common.size.set((800.0, 600.0).into());
        }
        let folder = Some(folder);
        app.run_app_command(AppCommand::NewWindow { folder });
    });
    lapce.wait_until_app("the window opens", move |lapce| {
        lapce.with_app(move |app| {
            app.windows.with_untracked(|w| w.len()) == before + 1
        })
    });
    lapce.settle();
    lapce.with_app(move |app| {
        let windows = app.windows.get_untracked();
        let newest = windows.keys().max_by_key(|id| id.into_raw());
        let window = &windows[newest.unwrap()];
        let tab = window.active_window_tab().unwrap();
        let command = InternalCommand::OpenFile { path };
        tab.common.internal_command.send(command);
    });
    let is_read = move |lapce: &Lapce| {
        in_editors(lapce, move |_, editor| {
            let doc = editor.doc();
            let is_it = doc.content.with_untracked(|content| {
                content.path().is_some_and(|p| p.ends_with(name))
            });
            is_it && doc.loaded()
        })
        .contains(&true)
    };
    lapce.wait_until_app("the file is read", is_read);
    lapce.settle();
    type_in(lapce, name, "OURS ");
}

/// Types `text` at the start of the file `name` in whichever windows have it unchanged.
fn type_in(lapce: &mut Lapce, name: &'static str, text: &'static str) {
    in_editors(lapce, move |_, editor| {
        let doc = editor.doc();
        let is_it = doc.content.with_untracked(|content| {
            content.path().is_some_and(|p| p.ends_with(name))
        });
        if is_it && doc.is_pristine() {
            let start = Selection::region(0, 0, CursorAffinity::Backward);
            doc.do_raw_edit(&[(start, text)], EditType::InsertChars);
        }
    });
    lapce.settle();
}

pub fn quit_with_nothing_unsaved_ends_at_once() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    quit(&mut lapce);
    wait_ended(&mut lapce);
}

pub fn quit_asks_about_an_unsaved_file_and_can_be_cancelled() {
    let mut lapce = one_unsaved();
    quit(&mut lapce);
    assert!(!ended(&lapce));
    assert_question(&lapce, "a.txt", KEPT);
    let outline = lapce.snapshot();
    for text in ["Save", "Quit Without Saving", "Cancel"] {
        let label = format!("Label value=\"{text}\"");
        assert!(nodes(&outline).any(|node| node.starts_with(&label)));
    }
    give_answer(&mut lapce, "Cancel");
    assert_nothing_asked(&mut lapce);
    assert!(!ended(&lapce));
    assert_eq!(editors_on(&lapce, "a.txt")[0].text, "MINE alpha\n");
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("alpha\n"));
}

pub fn quit_can_save_the_file() {
    let mut lapce = one_unsaved();
    quit(&mut lapce);
    answer(&lapce, "Save");
    wait_ended(&mut lapce);
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("MINE alpha\n"));
}

pub fn quit_without_saving_keeps_the_text_for_the_next_start() {
    let mut lapce = one_unsaved();
    quit(&mut lapce);
    assert_question(&lapce, "a.txt", KEPT);
    answer(&lapce, "Quit Without Saving");
    wait_ended(&mut lapce);
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("alpha\n"));
    let lapce = restart(lapce);
    assert_eq!(editors_on(&lapce, "a.txt")[0].text, "MINE alpha\n");
}

pub fn quit_asks_once_about_a_file_a_diff_and_a_second_window() {
    let fixture = two_files().file("other/c.txt", "gamma\n");
    let mut lapce = Lapce::start(fixture);
    let root = lapce.fixture.workspace().to_path_buf();
    with_first_tab(&mut lapce, move |tab| {
        let command = InternalCommand::OpenDiffFiles {
            left_path: root.join("a.txt"),
            right_path: root.join("b.txt"),
        };
        tab.common.internal_command.send(command);
    });
    lapce.settle();
    type_in(&mut lapce, "b.txt", "MINE ");
    // Its text is in two tabs and a side of the diff.
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "MINE ");
    with_first_tab(&mut lapce, |tab| {
        tab.main_split.split_active(SplitDirection::Vertical);
    });
    second_window(&mut lapce, "other", "c.txt");
    quit(&mut lapce);
    let message = format!("a.txt\nb.txt\nc.txt\n\n{KEPT}");
    assert_question(&lapce, "3 files", &message);
    answer(&lapce, "Save All");
    wait_ended(&mut lapce);
    let saved =
        ["a.txt", "b.txt", "other/c.txt"].map(|name| on_disk(&lapce, name).unwrap());
    assert_eq!(saved, ["MINE alpha\n", "MINE beta\n", "OURS gamma\n"]);
}

pub fn quit_tells_two_files_of_one_name_apart() {
    let fixture = two_files().file("other/a.txt", "gamma\n");
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "MINE ");
    let path = lapce.fixture.workspace().join("other").join("a.txt");
    with_first_tab(&mut lapce, move |tab| {
        let command = InternalCommand::OpenFile { path };
        tab.common.internal_command.send(command);
    });
    lapce.wait_until_app("other/a.txt is read", |lapce| {
        let loaded = in_editors(lapce, |_, editor| editor.doc().loaded());
        loaded == [true, true]
    });
    type_in(&mut lapce, "a.txt", "MINE ");
    quit(&mut lapce);
    let other = std::path::Path::new("other").join("a.txt");
    let message = format!("a.txt\n{}\n\n{KEPT}", other.display());
    assert_question(&lapce, "2 files", &message);
}

pub fn quit_tells_files_of_one_name_in_two_folders_apart() {
    let fixture = two_files().file("other/a.txt", "gamma\n");
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "b.txt");
    type_unsaved(&mut lapce, "MINE ");
    second_window(&mut lapce, "other", "a.txt");
    let third = lapce.fixture.workspace().join("third");
    std::fs::create_dir(&third).unwrap();
    std::fs::write(third.join("a.txt"), "delta\n").unwrap();
    second_window(&mut lapce, "third", "a.txt");
    quit(&mut lapce);
    let [one, two] =
        ["other", "third"].map(|folder| std::path::Path::new(folder).join("a.txt"));
    let names = format!("{}\n{}\nb.txt", one.display(), two.display());
    assert_question(&lapce, "3 files", &format!("{names}\n\n{KEPT}"));
}

pub fn quit_says_what_is_lost_of_a_folder_open_in_two_windows() {
    let mut lapce = one_unsaved();
    second_window(&mut lapce, ".", "b.txt");
    quit(&mut lapce);
    let message = format!("a.txt\nb.txt\n\n{LOST}");
    assert_question(&lapce, "2 files", &message);
}

pub fn quit_says_lost_if_one_of_the_files_is() {
    let fixture = two_files()
        .file("other/c.txt", "gamma\n")
        .file("other/d.txt", "delta\n");
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "MINE ");
    second_window(&mut lapce, "other", "c.txt");
    second_window(&mut lapce, "other", "d.txt");
    quit(&mut lapce);
    let message = format!("a.txt\nc.txt\nd.txt\n\n{LOST}");
    assert_question(&lapce, "3 files", &message);
}

pub fn quit_stays_open_when_a_save_fails() {
    let mut lapce = one_unsaved();
    replace_with_a_folder(&mut lapce, "a.txt");
    quit(&mut lapce);
    answer(&lapce, "Save");
    lapce.wait_until_app("a message", |lapce| !messages(lapce).is_empty());
    lapce.settle();
    assert!(messages(&lapce)[0].contains("Can't save"));
    assert!(!ended(&lapce));
    assert_eq!(editors_on(&lapce, "a.txt")[0].text, "MINE alpha\n");
}

pub fn quit_asks_about_a_file_that_changed_on_disk_and_goes_on() {
    let mut lapce = one_unsaved();
    let path = lapce.fixture.workspace().join("a.txt");
    std::fs::write(path, "theirs\n").unwrap();
    quit(&mut lapce);
    answer(&lapce, "Save");
    lapce.wait_until_app("the question of the file", |lapce| {
        questions(lapce)
            .iter()
            .any(|(title, _)| !title.contains("you made"))
    });
    assert!(!ended(&lapce));
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("theirs\n"));
    answer(&lapce, "Overwrite");
    wait_ended(&mut lapce);
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("MINE alpha\n"));
}

pub fn quit_shows_the_window_tab_whose_save_asks() {
    let mut lapce = Lapce::start(two_files().file("other/c.txt", "gamma\n"));
    lapce.settle();
    let folder = lapce.fixture.workspace().join("other");
    let path = folder.join("c.txt");
    lapce.with_app(move |app| {
        let workspace = LapceWorkspace {
            path: Some(folder),
            ..Default::default()
        };
        let command = WindowCommand::NewWorkspaceTab {
            workspace,
            end: true,
        };
        let windows = app.windows.get_untracked();
        let window = windows.values().next().unwrap();
        window.common.window_command.send(command);
    });
    lapce.settle();
    let to_open = path.clone();
    lapce.with_app(move |app| {
        let command = InternalCommand::OpenFile { path: to_open };
        let tab = app.active_window_tab().unwrap();
        tab.common.internal_command.send(command);
    });
    lapce.wait_until_app("c.txt is read", |lapce| {
        in_editors(lapce, |_, editor| editor.doc().loaded()) == [true]
    });
    type_in(&mut lapce, "c.txt", "MINE ");
    std::fs::write(path, "theirs\n").unwrap();
    lapce.run_command("Go To Previous Window Tab");
    lapce.settle();
    let active = |lapce: &Lapce| {
        lapce.with_app(|app| {
            let windows = app.windows.get_untracked();
            windows.values().next().unwrap().active.get_untracked()
        })
    };
    assert_eq!(active(&lapce), 0);
    quit(&mut lapce);
    answer(&lapce, "Save");
    lapce.wait_until_app("the question of the file", |lapce| {
        questions(lapce)
            .iter()
            .any(|(title, _)| !title.contains("you made"))
    });
    assert_eq!(active(&lapce), 1);
}

/// Gives the untitled file `path`, as the system's dialog does.
pub fn name_the_untitled(lapce: &Lapce, path: Option<&'static str>) {
    let path = path.map(|name| lapce.fixture.workspace().join(name));
    in_editors(lapce, move |app, editor| {
        let content = editor.doc().content.get_untracked();
        if matches!(content, DocContent::Scratch { .. }) {
            let leave = app.leaving.borrow().upgrade().expect("one leaves");
            app.save_untitled_and_leave(editor, path.clone(), &leave);
        }
    });
}

pub fn quit_saves_an_untitled_file_by_its_new_name() {
    let mut lapce = Lapce::start(two_files());
    open_an_untitled_file(&mut lapce);
    lapce.focus_editor();
    lapce.type_text("NEW");
    quit(&mut lapce);
    assert_question(&lapce, "Untitled-1", KEPT);
    name_the_untitled(&lapce, Some("new.txt"));
    wait_ended(&mut lapce);
    assert_eq!(on_disk(&lapce, "new.txt").as_deref(), Some("NEW"));
}

pub fn quit_names_an_untitled_file_in_two_groups_once() {
    let mut lapce = Lapce::start(two_files());
    open_an_untitled_file(&mut lapce);
    lapce.focus_editor();
    lapce.type_text("NEW");
    with_first_tab(&mut lapce, |tab| {
        tab.main_split.split_active(SplitDirection::Vertical);
    });
    let texts = in_editors(&lapce, |_, editor| {
        editor.doc().buffer.with_untracked(|b| b.to_string())
    });
    assert_eq!(texts, ["NEW", "NEW"]);
    quit(&mut lapce);
    assert_question(&lapce, "Untitled-1", KEPT);
}

pub fn quit_stays_open_when_an_untitled_file_gets_no_name() {
    let mut lapce = Lapce::start(two_files());
    open_an_untitled_file(&mut lapce);
    lapce.focus_editor();
    lapce.type_text("NEW");
    quit(&mut lapce);
    name_the_untitled(&lapce, None);
    lapce.settle();
    assert!(!ended(&lapce));
    assert_eq!(
        messages(&lapce),
        ["Lapce stays open, Untitled-1 is not saved"]
    );
}

pub fn a_second_quit_asks_no_second_time() {
    let mut lapce = one_unsaved();
    quit(&mut lapce);
    lapce.press_command_key("q", &[]);
    lapce.settle();
    quit(&mut lapce);
    assert_question(&lapce, "a.txt", KEPT);
    assert!(!ended(&lapce));
    lapce.press_key_closing_window("Enter", &[]);
    wait_ended(&mut lapce);
}

pub fn the_question_goes_to_the_window_that_quits() {
    let fixture = two_files().file("other/c.txt", "gamma\n");
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "MINE ");
    quit(&mut lapce);
    second_window(&mut lapce, "other", "c.txt");
    let newest = lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        let id = *windows.keys().max_by_key(|id| id.into_raw()).unwrap();
        app.active_window.set(id);
        id
    });
    quit(&mut lapce);
    let message = format!("a.txt\nc.txt\n\n{KEPT}");
    assert_question(&lapce, "2 files", &message);
    let asks = lapce.with_app(move |app| {
        let tab = app.windows.get_untracked()[&newest].active_window_tab();
        tab.unwrap().alert_data.active.get_untracked()
    });
    assert!(asks, "the second window has the question");
}

pub fn a_quit_cancelled_while_it_saves_does_not_end_lapce() {
    let mut lapce = one_unsaved();
    quit(&mut lapce);
    // The save is on its way as the second quit comes.
    lapce.with_app(|app| {
        let tab = app.active_window_tab().unwrap();
        let save = tab.alert_data.buttons.get_untracked()[0].action.clone();
        save();
        app.quit();
    });
    lapce.settle();
    wait_saved(&mut lapce, "a.txt", "MINE alpha\n");
    lapce.settle();
    assert!(!ended(&lapce));
}

pub fn escape_cancels_a_question() {
    let mut lapce = one_unsaved();
    quit(&mut lapce);
    lapce.press_key("Escape", &[]);
    lapce.settle();
    assert_nothing_asked(&mut lapce);
    assert!(!ended(&lapce));
    lapce.press_command_key("w", &[]);
    lapce.settle();
    assert!(has_node(&lapce.snapshot(), "AlertDialog"), "a tab's close");
    // Enter answers there only on the button that has the focus.
    lapce.press_key("Enter", &[]);
    lapce.settle();
    assert!(has_node(&lapce.snapshot(), "AlertDialog"), "Enter");
    lapce.press_key("Escape", &[]);
    lapce.settle();
    assert_nothing_asked(&mut lapce);
    assert_eq!(editors_on(&lapce, "a.txt")[0].text, "MINE alpha\n");
}

pub fn enter_saves_and_quits() {
    let mut lapce = one_unsaved();
    quit(&mut lapce);
    lapce.press_key_closing_window("Enter", &[]);
    wait_ended(&mut lapce);
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("MINE alpha\n"));
}

pub fn enter_on_another_answer_gives_that_one() {
    let mut lapce = one_unsaved();
    quit(&mut lapce);
    let is_on_cancel = |lapce: &mut Lapce| {
        let outline = lapce.snapshot();
        nodes(&outline)
            .any(|n| n.contains("value=\"Cancel\"") && n.contains("focused"))
    };
    for _ in 0..3 {
        if !is_on_cancel(&mut lapce) {
            lapce.press_key("Tab", &[]);
            lapce.settle();
        }
    }
    assert!(is_on_cancel(&mut lapce));
    lapce.press_key("Enter", &[]);
    lapce.settle();
    assert_nothing_asked(&mut lapce);
    assert!(!ended(&lapce));
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("alpha\n"));
}

pub fn a_question_about_many_files_names_as_many_as_fit() {
    let names: Vec<String> = (10..60).map(|n| format!("f{n}.txt")).collect();
    let add = |fixture: Fixture, name: &String| fixture.file(name, "x\n");
    let mut lapce = Lapce::start(names.iter().fold(Fixture::new(), add));
    for name in names.clone() {
        let path = lapce.fixture.workspace().join(name);
        with_first_tab(&mut lapce, move |tab| {
            let command = InternalCommand::OpenFile { path };
            tab.common.internal_command.send(command);
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            editor.confirmed.set(true);
        });
    }
    lapce.settle();
    in_editors(&lapce, |_, editor| {
        let start = Selection::region(0, 0, CursorAffinity::Backward);
        let doc = editor.doc();
        doc.do_raw_edit(&[(start, "MINE ")], EditType::InsertChars);
    });
    lapce.settle();
    quit(&mut lapce);
    let found = questions(&lapce);
    let lines: Vec<&str> = found[0].1.lines().collect();
    assert!(found[0].0.ends_with("50 files?"), "{found:?}");
    let shown = lines.iter().filter(|line| line.starts_with('f')).count();
    assert!((3..50).contains(&shown), "{found:?}");
    assert!(lines.contains(&format!("and {} more", 50 - shown).as_str()));
    let (_, y0, _, y1) = lapce.node_bounds("AlertDialog");
    let height = lapce.with_app(|app| {
        let tab = app.active_window_tab().unwrap();
        tab.layout_rect.get_untracked().height()
    });
    assert!(y0 >= 0.0 && y1 <= height, "{y0} to {y1} of {height}");
}

/// The key of "Quit Lapce" in the menu bar with `keymaps`.
#[cfg(target_os = "macos")]
fn quit_key(keymaps: &str) -> Option<String> {
    let mut lapce = Lapce::start(two_files().keymaps(keymaps));
    lapce.settle();
    lapce.with_headless(|lapce| {
        let window = lapce.app.windows()[0];
        let menu = lapce.app.window_menu(window).expect("a menu");
        let items = menu.items().into_iter().flat_map(|item| match item {
            MenuItemKind::Submenu(menu) => menu.items(),
            _ => Vec::new(),
        });
        let quit = items.filter_map(|item| match item {
            MenuItemKind::MenuItem(item) if item.text() == "Quit Lapce" => {
                Some(item.accelerator().map(|key| format!("{key:?}")))
            }
            _ => None,
        });
        quit.collect::<Vec<_>>().remove(0)
    })
}

/// An entry of Lapce's own would do nothing.
#[cfg(target_os = "macos")]
pub fn the_menu_bar_has_the_systems_entries_that_hide_apps() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    assert_eq!(hide_entries(&lapce), [Hide, HideOthers, ShowAll]);
}

/// The system's entries can't be without their keys.
#[cfg(target_os = "macos")]
pub fn the_menu_bar_leaves_the_keys_of_hiding_to_the_commands_that_have_them() {
    const TAKES: &str = "command = \"toggle_panel_left_visual\"";
    let hide = format!("[[keymaps]]\n{TAKES}\nkey = \"Meta+h\"\n");
    let others = format!(
        "[[keymaps]]\n{TAKES}\nkey = \"Meta+Alt+h\"\nwhen = \"editor_focus\"\n"
    );
    let mut lapce = Lapce::start(two_files().keymaps(&hide));
    lapce.settle();
    assert_eq!(hide_entries(&lapce), [HideOthers, ShowAll]);
    for (keymaps, entries) in [
        (others.clone(), &[Hide, ShowAll][..]),
        (hide + &others, &[ShowAll]),
        (String::new(), &[Hide, HideOthers, ShowAll]),
    ] {
        change_keymaps(&lapce, keymaps);
        lapce.settle();
        assert_eq!(hide_entries(&lapce), entries);
    }
}

#[cfg(target_os = "macos")]
pub fn the_menu_bar_without_a_window_leaves_the_key_of_hiding_too() {
    let hide = "[[keymaps]]\ncommand = \"quit\"\nkey = \"Meta+h\"\n";
    let mut lapce = Lapce::start(two_files().keymaps(hide));
    lapce.settle();
    close_all(&lapce);
    assert_eq!(hide_entries(&lapce), [HideOthers, ShowAll]);
    change_keymaps(&lapce, String::new());
    lapce.with_headless(|lapce| lapce.app.settle().unwrap());
    assert_eq!(hide_entries(&lapce), [Hide, HideOthers, ShowAll]);
}

#[cfg(target_os = "macos")]
fn hide_entries(lapce: &Lapce) -> Vec<PredefinedKind> {
    lapce.with_headless(|lapce| {
        let window = lapce.app.windows().first().copied();
        let menu = match window {
            Some(window) => lapce.app.window_menu(window),
            None => lapce.app.app_menu(),
        };
        let menu = menu.expect("a menu");
        let items = menu.items().into_iter().flat_map(|item| match item {
            MenuItemKind::Submenu(menu) => menu.items(),
            _ => Vec::new(),
        });
        let kinds = items.filter_map(|item| match item {
            MenuItemKind::Predefined(item) => Some(item.kind()),
            _ => None,
        });
        kinds
            .filter(|kind| [Hide, HideOthers, ShowAll].contains(kind))
            .collect()
    })
}

#[cfg(target_os = "macos")]
pub fn the_menu_bar_has_the_key_of_quit() {
    let key = quit_key("").expect("a key");
    assert!(key.contains("META") && key.contains("KeyQ"), "{key}");
}

#[cfg(target_os = "macos")]
pub fn the_menu_bar_has_the_key_that_quit_was_given() {
    let key = quit_key(
        "[[keymaps]]\ncommand = \"-quit\"\nkey = \"Meta+q\"\n\
         [[keymaps]]\ncommand = \"quit\"\nkey = \"Meta+Shift+x\"\n",
    )
    .expect("a key");
    assert!(key.contains("KeyX") && key.contains("SHIFT"), "{key}");
}

/// The menu bar would take the key before the keymap sees it.
#[cfg(target_os = "macos")]
#[track_caller]
fn assert_left_to_another(key: &str) {
    let command = "command = \"toggle_panel_left_visual\"";
    let keymaps = format!("[[keymaps]]\n{command}\n{key}\n");
    assert_eq!(quit_key(&keymaps), None);
}

#[cfg(target_os = "macos")]
pub fn the_menu_bar_leaves_the_key_to_the_command_it_was_given_to() {
    assert_left_to_another("key = \"Meta+q\"");
}

#[cfg(target_os = "macos")]
pub fn the_menu_bar_leaves_the_key_to_a_command_under_a_condition() {
    assert_left_to_another("key = \"Meta+q\"\nwhen = \"editor_focus\"");
}

#[cfg(target_os = "macos")]
pub fn the_menu_bar_leaves_the_key_to_a_command_of_two_presses() {
    assert_left_to_another("key = \"Meta+q x\"");
}

/// The menu bar's key works whatever has the focus.
#[cfg(target_os = "macos")]
#[track_caller]
fn assert_no_key_under(condition: &str) {
    let quit = format!("command = \"quit\"\nkey = \"Meta+q\"\n{condition}");
    let without = "command = \"-quit\"\nkey = \"Meta+q\"";
    let keymaps = format!("[[keymaps]]\n{without}\n[[keymaps]]\n{quit}\n");
    assert_eq!(quit_key(&keymaps), None);
}

#[cfg(target_os = "macos")]
pub fn the_menu_bar_has_no_key_that_quit_has_under_a_condition() {
    assert_no_key_under("when = \"editor_focus\"");
}

#[cfg(target_os = "macos")]
pub fn the_menu_bar_has_no_key_that_quit_has_in_one_mode() {
    assert_no_key_under("mode = \"i\"");
}
