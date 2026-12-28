//! Files and tabs: where a view and the keys are after a restart, a menu's command and a rename.

use std::{collections::HashMap, path::PathBuf};

use floem::{
    kurbo::Vec2,
    reactive::{SignalGet, SignalUpdate, SignalWith},
};
use lapce_app::{
    command::LapceWorkbenchCommand,
    db::LapceDb,
    editor::EditorData,
    panel::kind::PanelKind,
    window_tab::{Focus, WindowTabData},
};
use lapce_core::{cursor::CursorAffinity, selection::Selection};
use lsp_types::{Position, Range, TextEdit, Url, WorkspaceEdit};

use crate::{
    driver::{Fixture, Lapce, has_node},
    tests::{lapce_focus, open_confirmed, read_first_tab, restart, with_first_tab},
};

fn active_editor(tab: &WindowTabData) -> EditorData {
    tab.main_split.active_editor.get_untracked().unwrap()
}

/// The active file's name, its caret and how far it is scrolled.
fn place(lapce: &Lapce) -> (String, usize, f64) {
    read_first_tab(lapce, |tab| {
        let editor = active_editor(tab);
        let path = editor.doc().content.get_untracked().path_now().cloned();
        let name = path.unwrap().file_name().unwrap().to_str().unwrap().into();
        let caret = editor.cursor().with_untracked(|cursor| cursor.offset());
        (name, caret, editor.viewport().get_untracked().y0)
    })
}

fn put(lapce: &mut Lapce, caret: usize, y: f64) {
    with_first_tab(lapce, move |tab| {
        active_editor(tab).cursor().update(|cursor| {
            cursor.set_insert(Selection::caret(caret, CursorAffinity::Backward))
        });
    });
    with_first_tab(lapce, move |tab| {
        let to = Some(Vec2::new(0.0, y));
        active_editor(tab).editor.scroll_to.set(to);
    });
}

fn a_tab_behind_another(restarts: usize) {
    let text: String = (0..300).map(|n| format!("line {n}\n")).collect();
    let fixture = Fixture::new().file("a.txt", &text).file("b.txt", "b\n");
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    // The caret is out of sight, above the lines in view.
    put(&mut lapce, 20, 2000.0);
    let before = place(&lapce);
    assert_eq!((before.1, before.2), (20, 2000.0));
    open_confirmed(&mut lapce, "b.txt");
    for _ in 0..restarts {
        lapce.close_the_last_window_by_request();
        lapce = restart(lapce);
        assert_eq!(place(&lapce).0, "b.txt");
    }
    lapce.run_command("Previous Editor Tab");
    lapce.settle();
    assert_eq!(place(&lapce), before);
}

pub fn a_tab_behind_another_is_where_it_was_after_a_restart() {
    a_tab_behind_another(1);
}

pub fn a_tab_that_was_not_looked_at_is_where_it_was_after_two_restarts() {
    a_tab_behind_another(2);
}

/// What a menu opens has the keys, wherever they were.
pub fn what_a_menu_opens_has_the_keys() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "a\n"));
    open_confirmed(&mut lapce, "a.txt");
    let opened = [
        LapceWorkbenchCommand::OpenSettings,
        LapceWorkbenchCommand::OpenKeyboardShortcuts,
        LapceWorkbenchCommand::OpenThemeColorSettings,
        LapceWorkbenchCommand::OpenSettingsFile,
        LapceWorkbenchCommand::OpenKeyboardShortcutsFile,
        LapceWorkbenchCommand::NewFile,
    ];
    // The second time its tab is there already.
    for command in opened
        .into_iter()
        .flat_map(|command| [command.clone(), command])
    {
        lapce.run_command("Toggle Terminal Focus");
        lapce.settle();
        let terminal = Focus::Panel(PanelKind::Terminal);
        assert_eq!(lapce_focus(&lapce), terminal, "{command:?}");
        let run = command.clone();
        with_first_tab(&mut lapce, move |tab| {
            tab.common.workbench_command.send(run);
        });
        lapce.settle();
        assert_eq!(lapce_focus(&lapce), Focus::Workbench, "{command:?}");
    }
    lapce.type_text("typed");
    lapce.settle();
    let text = read_first_tab(&lapce, |tab| {
        let doc = active_editor(tab).doc();
        doc.buffer.with_untracked(|buffer| buffer.to_string())
    });
    assert_eq!(text, "typed");
}

pub fn a_rename_over_files_leaves_you_where_you_were() {
    let names = ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"];
    let fixture = names
        .iter()
        .fold(Fixture::new(), |all, name| all.file(name, "one old\n"));
    let mut lapce = Lapce::start(fixture);
    // One of the others is open already.
    open_confirmed(&mut lapce, "b.txt");
    open_confirmed(&mut lapce, "a.txt");
    put(&mut lapce, 2, 0.0);
    let before = place(&lapce);
    let folder = lapce.fixture.workspace().to_path_buf();
    with_first_tab(&mut lapce, move |tab| {
        let edit = TextEdit {
            range: Range::new(Position::new(0, 4), Position::new(0, 7)),
            new_text: "new".to_string(),
        };
        let url = |name: &str| Url::from_file_path(folder.join(name)).unwrap();
        let changes: HashMap<_, _> = names
            .iter()
            .map(|name| (url(name), vec![edit.clone()]))
            .collect();
        tab.main_split
            .apply_workspace_edit(&WorkspaceEdit::new(changes));
    });
    lapce.wait_until_app("the edits of all", move |lapce| {
        names
            .iter()
            .all(|name| lapce.document_text(name).as_deref() == Some("one new\n"))
    });
    assert_eq!(place(&lapce), before);
    let outline = lapce.snapshot();
    for name in names {
        let tab = format!("Label value=\"{name}\"");
        assert!(has_node(&outline, &tab), "{name} has a tab");
    }
}

/// The files of the session that is kept of the workspace, named with "/" at its end.
fn session_with_a_slash(lapce: &Lapce) -> Option<usize> {
    read_first_tab(lapce, |tab| {
        let mut workspace = (*tab.workspace).clone();
        let path = workspace.path.take().unwrap();
        let mut path = path.components().collect::<PathBuf>().into_os_string();
        path.push("/");
        workspace.path = Some(path.into());
        let info = LapceDb::global().get_workspace_info(&workspace);
        info.ok().map(|info| info.split.children.len())
    })
}

pub fn a_folder_with_a_slash_at_its_end_is_the_same_folder() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "a\n"));
    open_confirmed(&mut lapce, "a.txt");
    lapce.close_the_last_window_by_request();
    let mut lapce = restart(lapce);
    assert_eq!(session_with_a_slash(&lapce), Some(1));

    // One that was kept by the other name is found too.
    let db = lapce.fixture.profile().join("config").join("db");
    let sessions = std::fs::read_dir(db.join("workspaces")).unwrap();
    let sessions: Vec<_> = sessions.map(|entry| entry.unwrap().path()).collect();
    let name = lapce.fixture.workspace().file_name().unwrap();
    let name = name.to_str().unwrap().to_string();
    let session = sessions
        .iter()
        .find(|path| path.to_str().unwrap().ends_with(&name));
    let session = session.expect("a session");
    let mut before = session.clone().into_os_string();
    before.push("%2F");
    std::fs::rename(session, &before).unwrap();
    assert_eq!(session_with_a_slash(&lapce), Some(1));
    assert!(session.exists());

    // With both there, the plain one is read, and the other stays.
    std::fs::create_dir(&before).unwrap();
    std::fs::write(PathBuf::from(&before).join("workspace_info"), "{}").unwrap();
    assert_eq!(session_with_a_slash(&lapce), Some(1));
    assert!(session.exists() && PathBuf::from(&before).exists());
    lapce.settle();
}
