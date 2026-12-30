//! A text that was typed and neither saved nor given up is there again, however Lapce ended.

use std::path::{Path, PathBuf};

use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
use lapce_app::{
    app::AppCommand,
    command::{InternalCommand, LapceWorkbenchCommand, WindowCommand},
    db::LapceDb,
    doc::DocContent,
    window_tab::WindowTabData,
    workspace::LapceWorkspace,
};
use lapce_core::{cursor::CursorAffinity, editor::EditType, selection::Selection};

use crate::{
    driver::{Lapce, has_node},
    quit::{KEPT, answer, assert_question, ended, quit, wait_ended},
    tests::{
        assert_nothing_asked, close_focused_editor, description_of, editors_on,
        give_answer, messages, node_line, on_disk, open_a_diff_editor,
        open_confirmed, pass_time, read_first_tab, replace_with_a_folder,
        repository, restart, save, two_files, type_unsaved, wait_saved,
        with_first_tab,
    },
};

/// Runs `act` with the window tab `index`, those of the oldest window first.
fn in_tab<T: Send + 'static>(
    lapce: &Lapce,
    index: usize,
    act: impl FnOnce(&WindowTabData) -> T + Send + 'static,
) -> T {
    lapce.with_app(move |app| act(&app.window_tabs()[index]))
}

/// Name and text of each document with unsaved text, for each window tab.
pub fn unsaved(lapce: &Lapce) -> Vec<Vec<(String, String)>> {
    lapce.with_app(|app| {
        let of = |tab: &WindowTabData| {
            let editors = tab.main_split.editors.in_tabs();
            let docs = editors.iter().map(|editor| editor.doc());
            let mut all: Vec<_> = docs
                .filter(|doc| doc.is_unsaved())
                .filter_map(|doc| {
                    let name = match doc.content.get_untracked() {
                        DocContent::File { path, .. } => {
                            path.file_name()?.to_str()?.to_string()
                        }
                        DocContent::Scratch { name, .. } => name,
                        _ => return None,
                    };
                    Some((name, doc.buffer.with_untracked(|b| b.to_string())))
                })
                .collect();
            all.sort();
            all.dedup();
            all
        };
        app.window_tabs().iter().map(|tab| of(tab)).collect()
    })
}

fn texts(all: &[(&str, &str)]) -> Vec<(String, String)> {
    let owned = |(name, text): &(&str, &str)| (name.to_string(), text.to_string());
    all.iter().map(owned).collect()
}

fn own_folder(lapce: &Lapce) -> LapceWorkspace {
    LapceWorkspace {
        path: Some(lapce.fixture.workspace().to_path_buf()),
        ..Default::default()
    }
}

/// Opens the folder of the first window tab in one more, at the end.
fn open_again(lapce: &mut Lapce) {
    let workspace = own_folder(lapce);
    in_tab(lapce, 0, move |tab| {
        let end = true;
        let new = WindowCommand::NewWorkspaceTab { workspace, end };
        tab.common.window_common.window_command.send(new);
    });
    wait_read(lapce);
}

fn close_tab(lapce: &mut Lapce, index: usize) {
    in_tab(lapce, 0, move |tab| {
        let close = WindowCommand::CloseWorkspaceTab { index: Some(index) };
        tab.common.window_common.window_command.send(close);
    });
    lapce.settle();
}

fn wait_read(lapce: &mut Lapce) {
    lapce.settle();
    lapce.wait_until_app("the files are read", |lapce| {
        lapce.with_app(|app| {
            let tabs = app.window_tabs();
            let editors = tabs.iter().flat_map(|t| t.main_split.editors.in_tabs());
            editors.into_iter().all(|editor| editor.doc().loaded())
        })
    });
    lapce.settle();
}

/// Types `text` at the start of the file `name`, or of a new one, in the window tab `index`.
fn type_in(lapce: &mut Lapce, index: usize, name: Option<&str>, text: &str) {
    let path = name.map(|name| lapce.fixture.workspace().join(name));
    let is_new = path.is_none();
    in_tab(lapce, index, move |tab| match path {
        Some(path) => tab
            .common
            .internal_command
            .send(InternalCommand::OpenFile { path }),
        None => tab
            .common
            .workbench_command
            .send(LapceWorkbenchCommand::NewFile),
    });
    wait_read(lapce);
    let text = text.to_string();
    in_tab(lapce, index, move |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        let doc = editor.doc();
        let is_scratch =
            matches!(doc.content.get_untracked(), DocContent::Scratch { .. });
        assert_eq!(is_scratch, is_new);
        editor.confirmed.set(true);
        let start = Selection::region(0, 0, CursorAffinity::Backward);
        doc.do_raw_edit(&[(start, &text)], EditType::InsertChars);
    });
    lapce.settle();
}

fn restart_unsaved(mut lapce: Lapce) -> Lapce {
    quit(&mut lapce);
    if !ended(&lapce) {
        answer(&lapce, "Quit Without Saving");
        wait_ended(&mut lapce);
    }
    let mut lapce = restart(lapce);
    wait_read(&mut lapce);
    lapce
}

fn set_message(lapce: &Lapce, index: usize, message: &'static str) {
    in_tab(lapce, index, move |tab| {
        tab.source_control.message.set(message.to_string());
    });
}

fn message(lapce: &Lapce, index: usize) -> String {
    in_tab(lapce, index, |tab| {
        tab.source_control.message.get_untracked()
    })
}

pub fn texts_of_two_tabs_on_a_folder_are_there_after_each_restart() {
    let mut lapce = Lapce::start(two_files());
    type_in(&mut lapce, 0, Some("a.txt"), "ONE ");
    type_in(&mut lapce, 0, None, "NEW");
    set_message(&lapce, 0, "first");
    lapce.with_app(|app| app.run_app_command(AppCommand::SaveApp));
    let kept = db(&lapce).join("unsaved");
    lapce.wait_until("they are on the disk", || {
        let files = std::fs::read_dir(&kept).into_iter().flatten().flatten();
        let mut names = files.map(|file| file.file_name());
        names.any(|name| name.to_str().unwrap().ends_with(".tabs"))
    });
    open_again(&mut lapce);
    let one = [("Untitled-1", "NEW"), ("a.txt", "ONE alpha\n")];
    assert_eq!(unsaved(&lapce), [texts(&one), vec![]], "another has them");
    assert_eq!(message(&lapce, 1), "");
    type_in(&mut lapce, 1, Some("a.txt"), "TWO ");
    type_in(&mut lapce, 1, Some("b.txt"), "OURS ");
    type_in(&mut lapce, 1, None, "MORE");
    set_message(&lapce, 1, "second");
    // What was written last has the name.
    let all = [
        ("Commit message", "first"),
        ("Untitled-1", "MORE"),
        ("Untitled-2", "NEW"),
        ("a.txt", "TWO alpha\n"),
        ("a.txt (2)", "ONE alpha\n"),
        ("b.txt", "OURS beta\n"),
    ];
    for start in 1..=3 {
        lapce = restart_unsaved(lapce);
        assert_eq!(unsaved(&lapce), [texts(&all)], "start {start}");
        assert_eq!(message(&lapce, 0), "second");
    }
    // It is saved beside the file that it is another text of.
    let folder = in_tab(&lapce, 0, |tab| {
        let editors = tab.main_split.editors.in_tabs();
        let mut contents = editors.iter().map(|e| e.doc().content.get_untracked());
        contents.find_map(|content| match content {
            DocContent::Scratch { name, folder, .. } if name == "a.txt (2)" => {
                folder
            }
            _ => None,
        })
    });
    assert_eq!(folder.as_deref(), Some(lapce.fixture.workspace()));
}

pub fn a_tab_that_is_closed_leaves_its_texts_to_the_next_on_its_folder() {
    let mut lapce = Lapce::start(two_files());
    type_in(&mut lapce, 0, Some("a.txt"), "ONE ");
    open_again(&mut lapce);
    type_in(&mut lapce, 1, Some("b.txt"), "TWO ");
    let (one, two) = (texts(&[("a.txt", "ONE alpha\n")]), "TWO beta\n");
    let two = texts(&[("b.txt", two)]);
    // Whether it is on the disk by then or not.
    for is_held in [true, false] {
        LapceDb::global().hold_writes(is_held);
        close_tab(&mut lapce, 1);
        assert_eq!(
            unsaved(&lapce),
            std::slice::from_ref(&one),
            "not to one that is open"
        );
        open_again(&mut lapce);
        assert_eq!(unsaved(&lapce), [one.clone(), two.clone()]);
        LapceDb::global().hold_writes(false);
    }
}

pub fn a_window_that_is_reloaded_has_its_texts() {
    let mut lapce = Lapce::start(two_files());
    type_in(&mut lapce, 0, Some("a.txt"), "MINE ");
    type_in(&mut lapce, 0, None, "NEW");
    set_message(&lapce, 0, "why");
    let all = [texts(&[("Untitled-1", "NEW"), ("a.txt", "MINE alpha\n")])];
    let id = |lapce: &Lapce| in_tab(lapce, 0, |tab| tab.window_tab_id);
    for _ in 0..3 {
        let before = id(&lapce);
        in_tab(&lapce, 0, |tab| {
            let reload = LapceWorkbenchCommand::ReloadWindow;
            tab.common.workbench_command.send(reload);
        });
        wait_read(&mut lapce);
        assert!(id(&lapce) != before);
        assert_eq!(unsaved(&lapce), all);
        assert_eq!(message(&lapce, 0), "why");
    }
}

pub fn a_file_that_is_opened_again_at_once_has_its_last_place() {
    let mut lapce = Lapce::start(two_files().file("c.txt", &"line\n".repeat(400)));
    open_confirmed(&mut lapce, "c.txt");
    LapceDb::global().hold_writes(true);
    for offset in [702, 37] {
        put_caret(&mut lapce, offset);
        lapce.press_command_key("w", &[]);
        lapce.settle();
        assert!(editors_on(&lapce, "c.txt").is_empty());
        let path = lapce.fixture.workspace().join("c.txt");
        in_tab(&lapce, 0, move |tab| {
            let command = InternalCommand::OpenFile { path };
            tab.common.internal_command.send(command);
        });
        wait_read(&mut lapce);
        let now = read_first_tab(&lapce, |tab| {
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            editor.cursor().with_untracked(|cursor| cursor.offset())
        });
        assert_eq!(now, offset);
    }
    LapceDb::global().hold_writes(false);
}

fn db(lapce: &Lapce) -> PathBuf {
    lapce.fixture.profile().join("config").join("db")
}

/// The session of the one folder there is.
fn session(db: &Path) -> PathBuf {
    let mut folders = std::fs::read_dir(db.join("workspaces")).unwrap();
    let files = folders.find_map(|folder| {
        let file = folder.unwrap().path().join("workspace_info");
        file.exists().then_some(file)
    });
    files.expect("a session")
}

pub fn a_session_that_was_cut_costs_no_text() {
    let mut lapce = Lapce::start(two_files());
    type_in(&mut lapce, 0, Some("a.txt"), "MINE ");
    quit(&mut lapce);
    answer(&lapce, "Quit Without Saving");
    wait_ended(&mut lapce);
    let file = session(&db(&lapce));
    let fixture = lapce.fixture.clone();
    drop(lapce);
    let whole = std::fs::read(&file).unwrap();
    let half = &whole[..whole.len() / 2];
    std::fs::write(&file, half).unwrap();
    let mut lapce = Lapce::start(fixture);
    wait_read(&mut lapce);
    let mine = [texts(&[("a.txt", "MINE alpha\n")])];
    assert_eq!(unsaved(&lapce), mine);
    let aside = file.with_file_name("workspace_info.unreadable-1");
    assert_eq!(
        std::fs::read(aside).unwrap(),
        half,
        "it is not written over"
    );
    let lapce = restart_unsaved(lapce);
    assert_eq!(unsaved(&lapce), mine);
}

/// An older Lapce had them in the session, and those of a window without a folder in a list.
pub fn the_texts_of_an_older_lapce_are_there() {
    let mut lapce = Lapce::start(two_files());
    type_in(&mut lapce, 0, Some("a.txt"), "OLD ");
    set_message(&lapce, 0, "why");
    let (of_session, of_list) = in_tab(&lapce, 0, |tab| {
        let session = tab.workspace_info();
        let mut split = session.split.clone();
        let list = vec![(tab.workspace.kind.clone(), split.take_unsaved())];
        let [session, list] = [
            serde_json::to_string(&session),
            serde_json::to_string(&list),
        ];
        (session.unwrap(), list.unwrap())
    });
    assert!(of_session.contains("OLD alpha") && of_session.contains("why"));
    quit(&mut lapce);
    answer(&lapce, "Quit Without Saving");
    wait_ended(&mut lapce);
    let mut fixture = lapce.fixture.clone();
    let db = db(&lapce);
    drop(lapce);
    std::fs::remove_dir_all(db.join("unsaved")).unwrap();
    // Twice, as where someone goes back to it for a day.
    for _ in 0..2 {
        std::fs::write(session(&db), &of_session).unwrap();
        std::fs::write(db.join("unsaved_tabs"), &of_list).unwrap();
        let mut lapce = Lapce::start(fixture);
        wait_read(&mut lapce);
        let old = texts(&[("a.txt", "OLD alpha\n")]);
        assert_eq!(unsaved(&lapce), std::slice::from_ref(&old));
        assert_eq!(message(&lapce, 0), "why");
        lapce.with_app(|app| {
            for window in app.windows.get_untracked().values() {
                window.common.size.set((800.0, 600.0).into());
            }
            app.run_app_command(AppCommand::NewWindow { folder: None });
        });
        lapce.wait_until_app("the window", |lapce| unsaved(lapce).len() == 2);
        wait_read(&mut lapce);
        assert_eq!(unsaved(&lapce)[1], old);
        quit(&mut lapce);
        answer(&lapce, "Quit Without Saving");
        wait_ended(&mut lapce);
        fixture = lapce.fixture.clone();
        drop(lapce);
        let now = std::fs::read_to_string(session(&db)).unwrap();
        assert!(!now.contains("OLD"), "it is in one place: {now}");
        assert!(!db.join("unsaved_tabs").exists());
    }
}

/// Starts Lapce with an unsaved text of a.txt, whose file is not read till [`Held::release`].
#[cfg(unix)]
struct Held {
    path: PathBuf,
}

#[cfg(unix)]
impl Held {
    fn start() -> (Lapce, Held) {
        use lapce_core::process::Start as _;
        let mut lapce = Lapce::start(two_files());
        type_in(&mut lapce, 0, Some("a.txt"), "MINE ");
        quit(&mut lapce);
        answer(&lapce, "Quit Without Saving");
        wait_ended(&mut lapce);
        let fixture = lapce.fixture.clone();
        drop(lapce);
        let path = fixture.workspace().join("a.txt");
        std::fs::remove_file(&path).unwrap();
        let mut mkfifo = std::process::Command::new("mkfifo");
        assert!(
            mkfifo
                .arg(&path)
                .start_for_output()
                .unwrap()
                .status
                .success()
        );
        let lapce = Lapce::start(fixture);
        let loaded = in_tab(&lapce, 0, |tab| {
            let editors = tab.main_split.editors.in_tabs();
            let loaded = editors.iter().map(|editor| editor.doc().loaded());
            loaded.collect::<Vec<_>>()
        });
        assert_eq!(loaded, [false]);
        (lapce, Held { path })
    }

    /// Has the file be read, with the text that it had.
    fn release(self, lapce: &mut Lapce) {
        use std::io::Write as _;
        let path = self.path.clone();
        let opens = std::thread::spawn(move || {
            std::fs::File::options().write(true).open(path)
        });
        wait("the proxy reads it", || opens.is_finished());
        let mut writer = opens.join().unwrap().unwrap();
        std::fs::remove_file(&self.path).unwrap();
        std::fs::write(&self.path, "alpha\n").unwrap();
        writer.write_all(b"alpha\n").unwrap();
        drop(writer);
        lapce.settle();
    }
}

/// Waits without a rest of Lapce, which there is none of while the proxy reads.
#[cfg(unix)]
fn wait(what: &str, done: impl Fn() -> bool) {
    let begun = std::time::Instant::now();
    while !done() {
        assert!(begun.elapsed().as_secs() < 60, "{what}");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[cfg(unix)]
fn is_asked(lapce: &Lapce) -> bool {
    in_tab(lapce, 0, |tab| tab.alert_data.active.get_untracked())
}

/// Closes the first tab of an editor, as its button does, and waits for the question.
#[cfg(unix)]
fn close_first_editor(lapce: &Lapce) {
    in_tab(lapce, 0, |tab| {
        let tabs = tab.main_split.editor_tabs.get_untracked();
        let (id, group) = tabs.iter().next().unwrap();
        let (_, _, child) = group.get_untracked().children[0].clone();
        tab.common
            .internal_command
            .send(InternalCommand::EditorTabChildClose {
                editor_tab_id: *id,
                child,
            });
    });
    wait("a question", || is_asked(lapce));
}

#[cfg(unix)]
pub fn a_text_that_waits_for_its_file_is_asked_about() {
    let (mut lapce, held) = Held::start();
    close_first_editor(&lapce);
    in_tab(&lapce, 0, |tab| tab.alert_data.active.set(false));
    held.release(&mut lapce);
    wait_read(&mut lapce);
    let mine = [texts(&[("a.txt", "MINE alpha\n")])];
    assert_eq!(unsaved(&lapce), mine);
}

#[cfg(unix)]
pub fn a_text_that_waits_for_its_file_stays_as_its_folder_is_deleted() {
    let (mut lapce, held) = Held::start();
    let folder = lapce.fixture.workspace().to_path_buf();
    in_tab(&lapce, 0, move |tab| {
        tab.main_split.close_unchanged_in(&folder)
    });
    held.release(&mut lapce);
    wait_read(&mut lapce);
    assert!(!is_asked(&lapce));
    let mine = [texts(&[("a.txt", "MINE alpha\n")])];
    assert_eq!(unsaved(&lapce), mine);
}

#[cfg(unix)]
pub fn a_text_that_is_given_up_while_it_waits_does_not_come() {
    let (mut lapce, held) = Held::start();
    close_first_editor(&lapce);
    answer(&lapce, "Don't Save");
    held.release(&mut lapce);
    assert!(editors_on(&lapce, "a.txt").is_empty());
    let lapce = restart_unsaved(lapce);
    assert_eq!(unsaved(&lapce), [vec![]]);
}

#[cfg(unix)]
pub fn a_text_that_waits_for_its_file_is_saved_once_that_is_read() {
    let (mut lapce, held) = Held::start();
    close_first_editor(&lapce);
    answer(&lapce, "Save");
    held.release(&mut lapce);
    let saved =
        |lapce: &Lapce| on_disk(lapce, "a.txt").as_deref() == Some("MINE alpha\n");
    lapce.wait_until_app("it is saved", saved);
    lapce.wait_until_app("its tab closes", |lapce| {
        editors_on(lapce, "a.txt").is_empty()
    });
}

#[cfg(unix)]
pub fn a_text_that_waits_for_its_file_is_kept_by_a_quit() {
    let (lapce, held) = Held::start();
    lapce.with_app(|app| app.quit());
    wait("Lapce ends", || ended(&lapce));
    // The proxy would read for ever.
    drop(std::fs::File::options().write(true).open(&held.path));
    std::fs::remove_file(&held.path).unwrap();
    std::fs::write(&held.path, "alpha\n").unwrap();
    let mut lapce = restart(lapce);
    wait_read(&mut lapce);
    let mine = [texts(&[("a.txt", "MINE alpha\n")])];
    assert_eq!(unsaved(&lapce), mine);
}

pub fn a_text_whose_file_cannot_be_read_is_shown_and_saved_elsewhere() {
    let settings = "[editor]\nautosave-interval = 100\n";
    let mut lapce = Lapce::start(two_files().settings(settings));
    type_in(&mut lapce, 0, Some("a.txt"), "MINE ");
    type_in(&mut lapce, 0, Some("b.txt"), "OURS ");
    quit(&mut lapce);
    answer(&lapce, "Quit Without Saving");
    wait_ended(&mut lapce);
    replace_with_a_folder(&mut lapce, "a.txt");
    let b = lapce.fixture.workspace().join("b.txt");
    std::fs::write(&b, b"\xff\xfe").unwrap();
    let mut lapce = restart(lapce);
    wait_read(&mut lapce);
    let both = [("a.txt", "MINE alpha\n"), ("b.txt", "OURS beta\n")];
    assert_eq!(unsaved(&lapce), [texts(&both)]);
    pass_time(&mut lapce, 1000);
    assert_eq!(messages(&lapce), [""; 0], "no autosave tries");
    assert_eq!(unsaved(&lapce), [texts(&both)]);
    for (name, new, text) in [
        ("a.txt", "c.txt", "MINE alpha\n"),
        ("b.txt", "d.txt", "OURS beta\n"),
    ] {
        let path = lapce.fixture.workspace().join(name);
        in_tab(&lapce, 0, move |tab| {
            let command = InternalCommand::OpenFile { path };
            tab.common.internal_command.send(command);
        });
        lapce.settle();
        save(&mut lapce);
        let said = messages(&lapce);
        let is_it = said
            .iter()
            .any(|said| said.contains("Can't save") && said.contains(name));
        assert!(is_it, "{said:?}");
        let path = lapce.fixture.workspace().join(new);
        in_tab(&lapce, 0, move |tab| {
            let editor = tab.main_split.active_editor.get_untracked().unwrap();
            tab.main_split.save_as(editor.doc(), path, || {});
        });
        lapce.wait_until_app("it is there", move |lapce| {
            on_disk(lapce, new).as_deref() == Some(text)
        });
        lapce.settle();
        assert_eq!(editors_on(&lapce, new).len(), 1);
        assert!(editors_on(&lapce, name).is_empty());
    }
    assert_eq!(std::fs::read(&b).unwrap(), b"\xff\xfe", "it is as it was");
    assert_eq!(unsaved(&lapce), [vec![]]);
    // And it can be saved from then on.
    type_unsaved(&mut lapce, "AND ");
    save(&mut lapce);
    wait_saved(&mut lapce, "d.txt", "AND OURS beta\n");
}

fn compose(lapce: &mut Lapce, text: &str) {
    let end = text.len();
    let preedit = winit::event::Ime::Preedit(text.to_string(), Some((end, end)));
    lapce.send_ime(preedit);
    lapce.settle();
}

fn put_caret(lapce: &mut Lapce, offset: usize) {
    lapce.focus_editor();
    with_first_tab(lapce, move |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor.cursor().update(|cursor| {
            cursor.set_offset(offset, CursorAffinity::Backward, false, false)
        });
    });
    lapce.settle();
}

/// a.txt with the letters "ni" that an input method composes before its text.
fn composing() -> Lapce {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    put_caret(&mut lapce, 0);
    compose(&mut lapce, "n");
    compose(&mut lapce, "ni");
    assert_eq!(unsaved(&lapce), [vec![]]);
    lapce
}

pub fn letters_that_are_composed_are_text_at_a_quit() {
    let mut lapce = composing();
    let ni = [texts(&[("a.txt", "nialpha\n")])];
    quit(&mut lapce);
    assert_question(&lapce, "a.txt", KEPT);
    give_answer(&mut lapce, "Cancel");
    assert_eq!(unsaved(&lapce), ni);
    // Once more, after what is there now.
    put_caret(&mut lapce, 2);
    compose(&mut lapce, "hao");
    let lapce = restart_unsaved(lapce);
    assert_eq!(unsaved(&lapce), [texts(&[("a.txt", "nihaoalpha\n")])]);
}

pub fn letters_that_are_composed_are_text_at_a_save_and_a_close() {
    let mut lapce = composing();
    // A click into the text would end the composition before the key.
    lapce.press_command_key("s", &[]);
    lapce.settle();
    wait_saved(&mut lapce, "a.txt", "nialpha\n");
    put_caret(&mut lapce, 2);
    compose(&mut lapce, "hao");
    lapce.press_command_key("w", &[]);
    lapce.settle();
    let o = lapce.snapshot();
    assert!(has_node(&o, "AlertDialog"), "{o}");
    give_answer(&mut lapce, "Save");
    wait_saved(&mut lapce, "a.txt", "nihaoalpha\n");
}

pub fn letters_that_are_composed_are_stored_as_the_system_ends_lapce() {
    let lapce = composing();
    lapce.with_app(|app| app.will_terminate());
    let kept = std::fs::read_dir(db(&lapce).join("unsaved")).unwrap();
    let mut texts = kept.map(|file| std::fs::read(file.unwrap().path()).unwrap());
    assert!(texts.any(|text| text == b"nialpha\n"));
}

pub fn letters_that_are_composed_are_text_as_their_window_tab_closes() {
    let mut lapce = composing();
    open_again(&mut lapce);
    close_tab(&mut lapce, 0);
    open_again(&mut lapce);
    let ni = texts(&[("a.txt", "nialpha\n")]);
    assert_eq!(unsaved(&lapce), [vec![], ni]);
}

pub fn an_autosave_leaves_what_is_composed_alone() {
    let settings = "[editor]\nautosave-interval = 100\n";
    let mut lapce = Lapce::start(two_files().settings(settings));
    open_confirmed(&mut lapce, "a.txt");
    put_caret(&mut lapce, 0);
    lapce.type_text("X");
    compose(&mut lapce, "ni");
    pass_time(&mut lapce, 1000);
    wait_saved(&mut lapce, "a.txt", "Xalpha\n");
    let composed = read_first_tab(&lapce, |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        let preedit = editor.doc().preedit.preedit.get_untracked();
        preedit.map(|preedit| preedit.text)
    });
    assert_eq!(composed.as_deref(), Some("ni"));
}

pub fn a_full_disk_keeps_lapce_open_at_a_quit() {
    let mut lapce = Lapce::start(two_files());
    type_in(&mut lapce, 0, Some("a.txt"), "MINE ");
    LapceDb::global().fail_writes(true);
    for time in 1..=2 {
        quit(&mut lapce);
        answer(&lapce, "Quit Without Saving");
        lapce.settle();
        assert!(!ended(&lapce));
        assert_nothing_asked(&mut lapce);
        let said = messages(&lapce);
        assert_eq!(said.len(), time, "{said:?}");
        assert!(said[0].contains("Lapce stays open"), "{said:?}");
        assert!(said[0].contains("No space left"), "{said:?}");
    }
    LapceDb::global().fail_writes(false);
    let lapce = restart_unsaved(lapce);
    assert_eq!(unsaved(&lapce), [texts(&[("a.txt", "MINE alpha\n")])]);
}

pub fn a_full_disk_does_not_hold_a_quit_with_nothing_unsaved() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    LapceDb::global().fail_writes(true);
    quit(&mut lapce);
    wait_ended(&mut lapce);
    LapceDb::global().fail_writes(false);
}

/// Nothing is saved or given up, so all that was typed is there at every start.
pub fn no_text_is_lost_over_many_steps() {
    // Always the same steps, by the generator of Knuth and Lewis.
    let mut state: u32 = 20_261_229;
    let mut any = |below: usize| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 16) as usize % below
    };
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    let mut typed: Vec<String> = Vec::new();
    let mut steps = Vec::new();
    for step in 0..60 {
        let tabs = lapce.with_app(|app| app.window_tabs().len());
        match any(10) {
            0..=4 => {
                let (tab, name) = (any(tabs), any(3));
                let name = [Some("a.txt"), Some("b.txt"), None][name];
                let word = format!("w{step}. ");
                steps.push(format!("{word} in {name:?} of {tab}"));
                type_in(&mut lapce, tab, name, &word);
                typed.push(word);
            }
            5 | 6 if tabs < 4 => {
                steps.push("open".to_string());
                open_again(&mut lapce);
            }
            7 | 8 if tabs > 1 => {
                let tab = any(tabs);
                steps.push(format!("close {tab}"));
                close_tab(&mut lapce, tab);
            }
            9 => {
                steps.push("restart".to_string());
                lapce = restart_unsaved(lapce);
                let all = unsaved(&lapce).concat();
                let is_there = |word: &&String| {
                    all.iter().filter(|(_, text)| text.contains(*word)).count() == 1
                };
                let lost: Vec<_> = typed.iter().filter(|w| !is_there(w)).collect();
                assert!(lost.is_empty(), "{lost:?} after {steps:#?}: {all:#?}");
            }
            _ => {}
        }
    }
    let restarts = steps.iter().filter(|step| *step == "restart").count();
    assert!(restarts > 2 && typed.len() > 15, "{steps:#?}");
}

/// A file that has gone is still written at its own place.
pub fn a_text_whose_file_has_gone_is_saved_there() {
    let mut lapce = Lapce::start(two_files());
    type_in(&mut lapce, 0, Some("a.txt"), "MINE ");
    quit(&mut lapce);
    answer(&lapce, "Quit Without Saving");
    wait_ended(&mut lapce);
    std::fs::remove_file(lapce.fixture.workspace().join("a.txt")).unwrap();
    let mut lapce = restart(lapce);
    wait_read(&mut lapce);
    assert_eq!(unsaved(&lapce), [texts(&[("a.txt", "MINE alpha\n")])]);
    lapce.focus_editor();
    save(&mut lapce);
    lapce.wait_until_app("it is there again", |lapce| {
        on_disk(lapce, "a.txt").as_deref() == Some("MINE alpha\n")
    });
}

/// The texts that are on the disk for the next start.
fn on_disk_unsaved(lapce: &Lapce) -> Vec<String> {
    let files = std::fs::read_dir(db(lapce).join("unsaved"));
    let paths = files.into_iter().flatten().map(|file| file.unwrap().path());
    let is_text = |path: &PathBuf| {
        let end = path.extension().and_then(|end| end.to_str());
        end.is_some_and(|end| end.len() == 64)
    };
    let mut texts: Vec<_> = paths
        .filter(is_text)
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .collect();
    texts.sort();
    texts
}

#[track_caller]
fn wait_on_disk(lapce: &mut Lapce, what: &str, all: &[&str]) {
    let db = db(lapce);
    let is_there = |lapce: &Lapce| {
        let has_list = std::fs::read_dir(db.join("unsaved"))
            .into_iter()
            .flatten()
            .any(|file| file.unwrap().path().extension() == Some("tabs".as_ref()));
        on_disk_unsaved(lapce) == all && has_list != all.is_empty()
    };
    lapce.wait_until_app(what, is_there);
}

/// As a person rests from typing.
fn rest(lapce: &mut Lapce) {
    for _ in 0..2 {
        pass_time(lapce, 1000);
    }
}

/// Windows lets nobody read a file that is locked. Such a one is made anew, as empty as a Lapce
/// leaves it that is killed before it has written its name there.
fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let from = entry.unwrap().path();
        let to = to.join(from.file_name().unwrap());
        if from.is_dir() {
            copy(&from, &to);
        } else if from.extension() == Some("lock".as_ref()) {
            std::fs::write(&to, "").unwrap();
        } else {
            std::fs::copy(&from, &to).unwrap();
        }
    }
}

/// Starts Lapce with what is on the disk now, as it is after a kill.
fn kill(lapce: Lapce) -> Lapce {
    let db = db(&lapce);
    let now = db.with_file_name("db-now");
    copy(&db, &now);
    let fixture = lapce.fixture.clone();
    drop(lapce);
    LapceDb::global().write_all();
    // Closes the locks: Windows can keep a folder in which a file is open.
    LapceDb::global().begin();
    std::fs::remove_dir_all(&db).unwrap();
    std::fs::rename(now, db).unwrap();
    let mut lapce = Lapce::start(fixture);
    wait_read(&mut lapce);
    lapce
}

pub fn what_is_typed_is_there_after_a_kill() {
    let mut lapce = Lapce::start(two_files());
    type_in(&mut lapce, 0, Some("a.txt"), "ONE ");
    type_in(&mut lapce, 0, None, "NEW");
    set_message(&lapce, 0, "why");
    rest(&mut lapce);
    wait_on_disk(&mut lapce, "both", &["NEW", "ONE alpha\n"]);
    type_in(&mut lapce, 0, Some("a.txt"), "LAST ");
    let lapce = kill(lapce);
    let all = [("Untitled-1", "NEW"), ("a.txt", "ONE alpha\n")];
    assert_eq!(unsaved(&lapce), [texts(&all)], "all but the last second's");
    assert_eq!(message(&lapce, 0), "why");
    // What came back is there once more, and a message alone is kept too.
    let mut lapce = kill(lapce);
    assert_eq!(unsaved(&lapce), [texts(&all)]);
    rest(&mut lapce);
    set_message(&lapce, 0, "why not");
    rest(&mut lapce);
    LapceDb::global().write_all();
    let lapce = kill(lapce);
    assert_eq!(message(&lapce, 0), "why not");
    assert_eq!(unsaved(&lapce), [texts(&all)]);
}

/// What a tab says of itself beside its name, as "preview", which stands in slanted type.
fn said_of(lapce: &mut Lapce, tab: &str) -> Option<String> {
    let line = node_line(&lapce.snapshot(), &format!("Tab \"{tab}\""));
    description_of(&line).map(str::to_string)
}

/// Neither is a preview once something was typed in it.
pub fn a_tab_whose_text_is_kept_is_no_preview_after_a_restart() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    type_in(&mut lapce, 0, Some("a.txt"), "ONE ");
    type_in(&mut lapce, 0, None, "NEW");
    let both =
        |lapce: &mut Lapce| ["a.txt", "Untitled-1"].map(|tab| said_of(lapce, tab));
    let modified = || Some("modified".to_string());
    assert_eq!(both(&mut lapce), [modified(), modified()]);
    let mut lapce = restart_unsaved(lapce);
    assert_eq!(both(&mut lapce), [modified(), modified()]);
}

/// The tabs are stored less often than the texts, here as the file was only looked at.
pub fn a_preview_that_was_typed_in_is_none_after_a_kill() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    assert_eq!(said_of(&mut lapce, "a.txt").as_deref(), Some("preview"));
    let mut lapce = restart(lapce);
    wait_read(&mut lapce);
    assert_eq!(said_of(&mut lapce, "a.txt").as_deref(), Some("preview"));
    type_in(&mut lapce, 0, Some("a.txt"), "ONE ");
    rest(&mut lapce);
    wait_on_disk(&mut lapce, "the text", &["ONE alpha\n"]);
    let mut lapce = kill(lapce);
    assert_eq!(said_of(&mut lapce, "a.txt").as_deref(), Some("modified"));
}

/// One that was only opened gives way to the next file, before a restart and after.
pub fn an_untitled_file_without_text_is_the_preview_it_was_after_a_restart() {
    let mut lapce = Lapce::start(two_files());
    lapce.run_command("New File");
    let before = said_of(&mut lapce, "Untitled-1");
    assert_eq!(before.as_deref(), Some("preview"));
    let mut lapce = restart(lapce);
    assert_eq!(said_of(&mut lapce, "Untitled-1"), before);
}

pub fn typing_on_is_kept_every_ten_seconds() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    wait_read(&mut lapce);
    rest(&mut lapce);
    let mut begun = None;
    for step in 1..=25 {
        type_in(&mut lapce, 0, Some("a.txt"), "x");
        pass_time(&mut lapce, 500);
        LapceDb::global().write_all();
        let kept = on_disk_unsaved(&lapce);
        assert!(kept.len() <= 1, "{kept:?}");
        if let Some(text) = kept.first() {
            begun.get_or_insert((step, text.clone()));
        }
    }
    let (step, text) = begun.expect("it was kept while typing went on");
    assert!((15..=21).contains(&step), "{step}");
    let letters = text.strip_suffix("alpha\n").unwrap().len();
    assert!(step - letters <= 1, "{letters} at {step}");
}

pub fn a_text_that_is_the_disks_is_given_up() {
    let mut lapce = Lapce::start(two_files());
    type_in(&mut lapce, 0, Some("a.txt"), "MINE ");
    rest(&mut lapce);
    wait_on_disk(&mut lapce, "the text", &["MINE alpha\n"]);
    std::fs::write(lapce.fixture.workspace().join("a.txt"), "MINE alpha\n").unwrap();
    let doc = |tab: &WindowTabData| tab.main_split.editors.in_tabs()[0].doc();
    lapce.wait_until_app("the mark", move |lapce| {
        in_tab(lapce, 0, move |tab| {
            doc(tab).changed_on_disk.get_untracked()
        })
    });
    rest(&mut lapce);
    in_tab(&lapce, 0, move |tab| {
        doc(tab).use_disk_text(Box::new(|| {}))
    });
    lapce.wait_until_app("it is the file's", |lapce| unsaved(lapce) == [vec![]]);
    rest(&mut lapce);
    wait_on_disk(&mut lapce, "nothing", &[]);
}

pub fn a_text_of_a_closed_difference_is_given_up() {
    let mut lapce = Lapce::start(repository(true));
    open_a_diff_editor(&mut lapce);
    let is_loaded = |lapce: &Lapce| {
        in_tab(lapce, 0, |tab| {
            let mut all = tab.main_split.editors.in_tabs().into_iter();
            all.all(|editor| editor.doc().loaded())
        })
    };
    lapce.wait_until_app("the texts come", is_loaded);
    lapce.settle();
    type_unsaved(&mut lapce, "MINE ");
    rest(&mut lapce);
    LapceDb::global().write_all();
    assert_eq!(on_disk_unsaved(&lapce).len(), 1);
    close_focused_editor(&mut lapce);
    give_answer(&mut lapce, "Don't Save");
    rest(&mut lapce);
    wait_on_disk(&mut lapce, "nothing", &[]);
}

pub fn letters_composed_in_the_commit_message_are_kept() {
    let mut lapce = Lapce::start(repository(true));
    lapce.open_source_control();
    lapce.click_node("MultilineTextInput \"Commit Message\"");
    lapce.settle();
    rest(&mut lapce);
    compose(&mut lapce, "ni");
    rest(&mut lapce);
    LapceDb::global().write_all();
    let lapce = kill(lapce);
    assert_eq!(message(&lapce, 0), "ni");
}

/// Whatever was typed after the last time it was kept.
pub fn a_text_is_given_up_as_soon_as_it_is_saved() {
    let mut lapce = Lapce::start(two_files());
    type_in(&mut lapce, 0, Some("a.txt"), "MINE ");
    rest(&mut lapce);
    wait_on_disk(&mut lapce, "the text", &["MINE alpha\n"]);
    type_in(&mut lapce, 0, Some("a.txt"), "MORE ");
    lapce.focus_editor();
    save(&mut lapce);
    wait_saved(&mut lapce, "a.txt", "MORE MINE alpha\n");
    wait_on_disk(&mut lapce, "nothing after the save", &[]);

    type_in(&mut lapce, 0, None, "NEW");
    rest(&mut lapce);
    wait_on_disk(&mut lapce, "the new text", &["NEW"]);
    let path = lapce.fixture.workspace().join("new.txt");
    in_tab(&lapce, 0, move |tab| {
        let doc = tab.main_split.active_editor.get_untracked().unwrap().doc();
        tab.main_split.save_as(doc, path, || {});
    });
    wait_on_disk(&mut lapce, "nothing after it has a name", &[]);
    let lapce = kill(lapce);
    assert_eq!(unsaved(&lapce), [vec![]]);
}

/// Before what was kept of it is gone.
pub fn a_text_that_was_saved_just_before_a_kill_is_saved() {
    let mut lapce = Lapce::start(two_files());
    type_in(&mut lapce, 0, Some("a.txt"), "MINE ");
    rest(&mut lapce);
    wait_on_disk(&mut lapce, "the text", &["MINE alpha\n"]);
    LapceDb::global().hold_writes(true);
    lapce.focus_editor();
    save(&mut lapce);
    wait_saved(&mut lapce, "a.txt", "MINE alpha\n");
    assert_eq!(
        on_disk_unsaved(&lapce),
        ["MINE alpha\n"],
        "it is not gone yet"
    );
    let mut lapce = kill(lapce);
    LapceDb::global().hold_writes(false);
    assert_eq!(unsaved(&lapce), [vec![]]);
    let is_changed = in_tab(&lapce, 0, |tab| {
        let editors = tab.main_split.editors.in_tabs();
        let mut docs = editors.iter().map(|editor| editor.doc());
        docs.any(|doc| doc.changed_on_disk.get_untracked())
    });
    assert!(!is_changed);
    rest(&mut lapce);
    wait_on_disk(&mut lapce, "nothing", &[]);
}

pub fn a_text_has_the_new_name_of_its_file_after_a_kill() {
    let mut lapce = Lapce::start(two_files());
    type_in(&mut lapce, 0, Some("a.txt"), "MINE ");
    rest(&mut lapce);
    wait_on_disk(&mut lapce, "the text", &["MINE alpha\n"]);
    crate::tests::rename(&mut lapce, "a.txt", "c.txt");
    lapce.settle();
    rest(&mut lapce);
    LapceDb::global().write_all();
    let lapce = kill(lapce);
    assert_eq!(unsaved(&lapce), [texts(&[("c.txt", "MINE alpha\n")])]);
}

pub fn a_text_that_was_saved_or_given_up_does_not_come_after_a_kill() {
    let mut lapce = Lapce::start(two_files());
    type_in(&mut lapce, 0, Some("a.txt"), "MINE ");
    rest(&mut lapce);
    wait_on_disk(&mut lapce, "the text", &["MINE alpha\n"]);
    lapce.focus_editor();
    save(&mut lapce);
    wait_saved(&mut lapce, "a.txt", "MINE alpha\n");
    rest(&mut lapce);
    wait_on_disk(&mut lapce, "nothing after a save", &[]);

    type_in(&mut lapce, 0, Some("a.txt"), "MORE ");
    rest(&mut lapce);
    wait_on_disk(&mut lapce, "the text", &["MORE MINE alpha\n"]);
    lapce.press_command_key("z", &[]);
    lapce.settle();
    assert_eq!(unsaved(&lapce), [vec![]]);
    rest(&mut lapce);
    wait_on_disk(&mut lapce, "nothing after an undo", &[]);

    type_in(&mut lapce, 0, None, "NEW");
    rest(&mut lapce);
    wait_on_disk(&mut lapce, "the new text", &["NEW"]);
    lapce.press_command_key("w", &[]);
    lapce.settle();
    give_answer(&mut lapce, "Don't Save");
    rest(&mut lapce);
    wait_on_disk(&mut lapce, "nothing after a close", &[]);
    let lapce = kill(lapce);
    assert_eq!(unsaved(&lapce), [vec![]]);
}

pub fn what_is_typed_on_a_full_disk_is_kept_once_there_is_room() {
    let mut lapce = Lapce::start(two_files());
    LapceDb::global().fail_writes(true);
    type_in(&mut lapce, 0, Some("a.txt"), "MINE ");
    for _ in 0..12 {
        pass_time(&mut lapce, 1000);
        LapceDb::global().write_all();
    }
    assert!(on_disk_unsaved(&lapce).is_empty());
    LapceDb::global().fail_writes(false);
    LapceDb::global().try_again_after(std::time::Duration::from_millis(50));
    wait_on_disk(&mut lapce, "the text", &["MINE alpha\n"]);
}

/// Of more than 20 MB, which rest for five seconds.
pub fn a_long_text_is_written_less_often() {
    let long = "a line of a long text\n".repeat(1_000_000);
    let mut lapce = Lapce::start(two_files().file("long.txt", &long));
    type_in(&mut lapce, 0, Some("long.txt"), "ONE ");
    rest(&mut lapce);
    let begins = |lapce: &Lapce| {
        LapceDb::global().write_all();
        let all = on_disk_unsaved(lapce);
        all.iter()
            .map(|text| text[..8].to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(begins(&lapce), ["ONE a li"]);
    type_in(&mut lapce, 0, Some("long.txt"), "TWO ");
    for _ in 0..4 {
        pass_time(&mut lapce, 1000);
    }
    assert_eq!(begins(&lapce), ["ONE a li"]);
    for _ in 0..2 {
        pass_time(&mut lapce, 1000);
    }
    assert_eq!(begins(&lapce), ["TWO ONE "]);
}

pub fn each_of_three_commit_messages_is_there() {
    let mut lapce = Lapce::start(two_files());
    set_message(&lapce, 0, "first");
    for (last, all) in [
        ("second", vec![("Commit message", "first")]),
        (
            "third",
            vec![
                ("Commit message", "first"),
                ("Commit message (2)", "second"),
            ],
        ),
    ] {
        open_again(&mut lapce);
        set_message(&lapce, 1, last);
        lapce = restart_unsaved(lapce);
        assert_eq!(message(&lapce, 0), last);
        assert_eq!(unsaved(&lapce), [texts(&all)]);
    }
}

/// Quits and starts with the windows there were.
fn restart_windows(mut lapce: Lapce) -> Lapce {
    quit(&mut lapce);
    answer(&lapce, "Quit Without Saving");
    wait_ended(&mut lapce);
    let fixture = lapce.fixture.clone().opens_the_last_windows();
    drop(lapce);
    let mut lapce = Lapce::start(fixture);
    wait_read(&mut lapce);
    lapce
}

pub fn each_window_tab_has_its_own_texts_after_a_restart() {
    let mut lapce = Lapce::start(two_files());
    open_again(&mut lapce);
    open_again(&mut lapce);
    type_in(&mut lapce, 0, Some("a.txt"), "ONE ");
    type_in(&mut lapce, 1, None, "NEW");
    type_in(&mut lapce, 2, Some("a.txt"), "TWO ");
    set_message(&lapce, 2, "why");
    let own = [
        texts(&[("a.txt", "ONE alpha\n")]),
        texts(&[("Untitled-1", "NEW")]),
        texts(&[("a.txt", "TWO alpha\n")]),
    ];
    for _ in 0..2 {
        lapce = restart_windows(lapce);
        assert_eq!(unsaved(&lapce), own);
        assert_eq!(message(&lapce, 0), "");
        assert_eq!(message(&lapce, 2), "why");
    }
    // That of a tab that was closed goes to the one in front.
    let front = lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        windows.values().next().unwrap().active.get_untracked()
    });
    assert_eq!(front, 2);
    close_tab(&mut lapce, 1);
    let lapce = restart_windows(lapce);
    let last = texts(&[("Untitled-1", "NEW"), ("a.txt", "TWO alpha\n")]);
    assert_eq!(unsaved(&lapce), [own[0].clone(), last]);
}
