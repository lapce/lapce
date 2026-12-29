//! Files and tabs: where a view and the keys are after a restart, a menu's command and a rename.

use std::{collections::HashMap, path::PathBuf};

use floem::{
    kurbo::Vec2,
    reactive::{SignalGet, SignalUpdate, SignalWith},
};
use lapce_app::{
    command::{CommandKind, LapceCommand, LapceWorkbenchCommand},
    db::LapceDb,
    editor::{
        EditorData,
        location::{EditorLocation, EditorPosition},
    },
    keypress::KeyPressFocus,
    panel::kind::PanelKind,
    window_tab::{Focus, WindowTabData},
};
use lapce_core::{
    buffer::{Buffer, rope_text::RopeText},
    command::EditCommand,
    cursor::CursorAffinity,
    editor::EditType,
    mode::Mode,
    selection::Selection,
};
use lsp_types::{Position, Range, TextEdit, Url, WorkspaceEdit};

use crate::{
    driver::{Fixture, Lapce, has_node},
    first_line::{Top, top_of},
    tests::{
        lapce_focus, open_confirmed, read_first_tab, resized_window_layout, restart,
        turn_wheel, with_first_tab,
    },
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

/// What stands at the top of each editor of a.txt, from left to right, and where its caret is.
fn tops(lapce: &Lapce) -> Vec<(Top, usize)> {
    read_first_tab(lapce, |tab| {
        let mut all: Vec<_> = tab.main_split.editors.with_editors_untracked(|all| {
            all.values()
                .filter(|editor| {
                    editor.doc().content.with_untracked(|content| {
                        content.path().is_some_and(|path| path.ends_with("a.txt"))
                    })
                })
                .cloned()
                .collect()
        });
        all.sort_by(|a: &EditorData, b| {
            let x = |editor: &EditorData| editor.window_origin().get_untracked().x;
            x(a).total_cmp(&x(b))
        });
        let caret = |editor: &EditorData| {
            editor.cursor().with_untracked(|cursor| cursor.offset())
        };
        all.iter().map(|e| (top_of(e), caret(e))).collect()
    })
}

/// Lines of which each other is wrapped, if lines wrap.
fn long_and_short() -> String {
    let line = |n: usize| match n % 2 {
        0 => format!("line {n} {}\n", "and more words ".repeat(20)),
        _ => format!("line {n}\n"),
    };
    (0..200).map(line).collect()
}

/// Opens a.txt with the caret at the start of line `caret`, and scrolls by `turns` of the wheel.
fn scrolled(wrap: &str, caret: usize, turns: usize) -> Lapce {
    let text = long_and_short();
    let settings = format!("[editor]\nwrap-style = \"{wrap}\"\n");
    let fixture = Fixture::new().file("a.txt", &text).settings(&settings);
    let mut lapce = Lapce::start(fixture.file("b.txt", "b\n"));
    resized_window_layout(&mut lapce, 1300, 800);
    open_confirmed(&mut lapce, "a.txt");
    let offset = text.split_inclusive('\n').take(caret).map(str::len).sum();
    with_first_tab(&mut lapce, move |tab| {
        active_editor(tab).cursor().update(|cursor| {
            cursor.set_insert(Selection::caret(offset, CursorAffinity::Backward))
        });
    });
    lapce.settle();
    turn_wheel(&lapce, 600.0, 180.0, 0.0, 1000.0);
    lapce.settle();
    for _ in 0..turns {
        turn_wheel(&lapce, 600.0, 180.0, 0.0, -3.0);
        lapce.settle();
    }
    lapce
}

fn restarted(mut lapce: Lapce) -> Lapce {
    lapce.close_the_last_window_by_request();
    restart(lapce)
}

/// Claims that a.txt, in front with its caret at line `caret`, shows the same after a restart.
fn a_file_in_front(wrap: &str, caret: usize, turns: usize) {
    let lapce = scrolled(wrap, caret, turns);
    let before = tops(&lapce);
    let is_at_the_top = before[0].0.line == "line 0 and";
    assert_eq!(is_at_the_top, turns == 0, "{before:?}");
    assert_eq!(tops(&restarted(lapce)), before);
}

pub fn a_file_in_front_with_its_caret_above_is_where_it_was_after_a_restart() {
    a_file_in_front("none", 44, 13);
}

pub fn a_file_in_front_with_its_caret_in_view_is_where_it_was_after_a_restart() {
    a_file_in_front("none", 80, 13);
}

pub fn a_file_in_front_with_its_caret_below_is_where_it_was_after_a_restart() {
    a_file_in_front("none", 190, 13);
}

pub fn a_wrapped_file_with_its_caret_above_is_where_it_was_after_a_restart() {
    a_file_in_front("editor-width", 0, 13);
}

pub fn a_wrapped_file_with_its_caret_in_view_is_where_it_was_after_a_restart() {
    a_file_in_front("editor-width", 44, 13);
}

pub fn a_wrapped_file_with_its_caret_below_is_where_it_was_after_a_restart() {
    a_file_in_front("editor-width", 190, 13);
}

pub fn a_wrapped_file_at_its_top_is_there_after_a_restart() {
    a_file_in_front("editor-width", 190, 0);
}

pub fn a_wrapped_file_in_a_split_is_where_it_was_after_a_restart() {
    let mut lapce = scrolled("editor-width", 0, 13);
    lapce.run_command("Split Vertical");
    lapce.settle();
    turn_wheel(&lapce, 400.0, 180.0, 0.0, -3.0);
    lapce.settle();
    let before = tops(&lapce);
    assert_eq!(before.len(), 2);
    assert_ne!(before[0].0, before[1].0);
    assert_eq!(tops(&restarted(lapce)), before);
}

pub fn a_wrapped_file_behind_another_is_where_it_was_after_two_restarts() {
    let mut lapce = scrolled("editor-width", 0, 13);
    let before = tops(&lapce);
    open_confirmed(&mut lapce, "b.txt");
    lapce.settle();
    let mut lapce = restarted(restarted(lapce));
    // The window has its first size again.
    resized_window_layout(&mut lapce, 1300, 800);
    lapce.run_command("Previous Editor Tab");
    lapce.settle();
    assert_eq!(tops(&lapce)[..], before);
}

/// The height that was kept with the place to go back to is another line's by then.
pub fn a_jump_back_shows_its_caret_after_lines_came_in_above() {
    let mut lapce = scrolled("none", 82, 13);
    let start = long_and_short()
        .split_inclusive('\n')
        .take(180)
        .map(str::len)
        .sum();
    let path = lapce.fixture.workspace().join("a.txt");
    with_first_tab(&mut lapce, move |tab| {
        let location = EditorLocation {
            path,
            position: Some(EditorPosition::Offset(start)),
            scroll_offset: None,
            ignore_unconfirmed: false,
            same_editor_tab: false,
        };
        tab.main_split.jump_to_location(location, None);
    });
    lapce.settle();
    with_first_tab(&mut lapce, |tab| {
        let doc = active_editor(tab).doc();
        let at = Selection::caret(0, CursorAffinity::Backward);
        doc.do_raw_edit(&[(at, &"new\n".repeat(80))], EditType::Other);
    });
    lapce.settle();
    with_first_tab(&mut lapce, |tab| {
        tab.main_split.jump_location_backward(false);
    });
    lapce.settle();
    let (line, top, view) = read_first_tab(&lapce, |tab| {
        let editor = active_editor(tab);
        let offset = editor.cursor().with_untracked(|cursor| cursor.offset());
        let config = editor.common.config.get_untracked();
        let line = editor.editor.line_of_offset(offset);
        let top = (line * config.editor.line_height()) as f64;
        (line, top, editor.viewport().get_untracked())
    });
    assert!((150..170).contains(&line), "it went back to line {line}");
    assert!(view.y0 <= top && top < view.y1, "{top} in {view:?}");
}

pub fn a_jump_back_and_forward_leads_to_the_same_lines_after_edits() {
    back_and_forward_over_edits(false);
}

pub fn a_jump_back_and_forward_in_a_tab_group_leads_to_the_same_lines_after_edits() {
    back_and_forward_over_edits(true);
}

fn back_and_forward_over_edits(in_the_group: bool) {
    let mut lapce = scrolled("none", 82, 13);
    let caret = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let editor = active_editor(tab);
            let offset = editor.cursor().with_untracked(|cursor| cursor.offset());
            editor.editor.line_of_offset(offset)
        })
    };
    let first = caret(&lapce);
    let path = lapce.fixture.workspace().join("a.txt");
    with_first_tab(&mut lapce, move |tab| {
        let location = EditorLocation {
            path,
            position: Some(EditorPosition::Line(180)),
            scroll_offset: None,
            ignore_unconfirmed: false,
            same_editor_tab: false,
        };
        tab.main_split.jump_to_location(location, None);
    });
    lapce.settle();
    assert_eq!([first, caret(&lapce)], [82, 180]);
    // How far below the top of the view the line was.
    let below_the_top = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let place = tab
                .main_split
                .locations
                .get_untracked()
                .last()
                .unwrap()
                .clone();
            let Some(EditorPosition::Offset(offset)) = place.position else {
                panic!("{place:?}");
            };
            let editor = active_editor(tab);
            let config = editor.common.config.get_untracked();
            let line = editor.editor.line_of_offset(offset);
            let top = (line * config.editor.line_height()) as f64;
            top - place.scroll_offset.unwrap().y
        })
    };
    let before = below_the_top(&lapce);
    let put_in = |lapce: &mut Lapce, lines: usize| {
        with_first_tab(lapce, move |tab| {
            let doc = active_editor(tab).doc();
            let at = Selection::caret(0, CursorAffinity::Backward);
            doc.do_raw_edit(&[(at, &"new\n".repeat(lines))], EditType::Other);
        });
        lapce.settle();
    };
    let go = |lapce: &mut Lapce, back: bool| {
        with_first_tab(lapce, move |tab| match back {
            true => tab.main_split.jump_location_backward(in_the_group),
            false => tab.main_split.jump_location_forward(in_the_group),
        });
        lapce.settle();
    };
    put_in(&mut lapce, 80);
    assert_eq!(below_the_top(&lapce), before);
    go(&mut lapce, true);
    assert_eq!(caret(&lapce), 162);
    put_in(&mut lapce, 3);
    go(&mut lapce, false);
    assert_eq!(caret(&lapce), 263);
}

/// An undo, a redo or a paste that brings a text back, with the places in it.
pub fn the_places_to_go_back_to_return_with_a_text_that_was_taken_away() {
    let mut lapce = scrolled("none", 82, 13);
    let path = lapce.fixture.workspace().join("a.txt");
    let stand = [50, 100, 105, 190];
    with_first_tab(&mut lapce, move |tab| {
        let doc = active_editor(tab).doc();
        for line in stand {
            let at = doc
                .buffer
                .with_untracked(|text| text.offset_of_line(line) + 3);
            let scroll = Some(Vec2::new(0.0, line as f64));
            tab.main_split.save_jump_location(path.clone(), at, scroll);
        }
    });
    let lines = |lapce: &mut Lapce| {
        lapce.settle();
        read_first_tab(lapce, |tab| {
            let doc = active_editor(tab).doc();
            let places = tab.main_split.locations.get_untracked();
            let places = places.iter().skip(places.len() - 4);
            let place = |place: &EditorLocation| {
                let Some(EditorPosition::Offset(at)) = place.position else {
                    panic!("{place:?}");
                };
                let line = |text: &Buffer| {
                    let line = text.line_of_offset(at);
                    (line, at - text.offset_of_line(line))
                };
                let (line, column) = doc.buffer.with_untracked(line);
                (line, column, place.scroll_offset.unwrap().y)
            };
            places.map(place).collect::<Vec<_>>()
        })
    };
    let edit = |lapce: &mut Lapce, from: usize, to: usize, new: &str, kind| {
        let new = new.to_string();
        with_first_tab(lapce, move |tab| {
            let doc = active_editor(tab).doc();
            let (from, to) = doc.buffer.with_untracked(|text| {
                (text.offset_of_line(from), text.offset_of_line(to))
            });
            let taken = Selection::region(from, to, CursorAffinity::Backward);
            doc.do_raw_edit(&[(taken, &new)], kind);
        });
    };
    let run = |lapce: &mut Lapce, command: EditCommand| {
        with_first_tab(lapce, move |tab| {
            let command = LapceCommand {
                kind: CommandKind::Edit(command),
                data: None,
            };
            active_editor(tab).run_command(&command, None, Default::default());
        });
    };
    let other = EditType::Other;
    let before = lines(&mut lapce);
    let text = read_first_tab(&lapce, |tab| {
        let doc = active_editor(tab).doc();
        doc.buffer.with_untracked(|text| {
            let taken = text.offset_of_line(90)..text.offset_of_line(110);
            text.slice_to_cow(taken).to_string()
        })
    });
    assert_eq!(before.iter().map(|it| it.0).collect::<Vec<_>>(), stand);
    assert!(before.iter().all(|it| it.1 == 3), "{before:?}");

    for (name, to, new) in [
        ("deleted", 110, ""),
        ("replaced", 110, "one\ntwo\n"),
        ("all replaced", 200, "one\n"),
    ] {
        let from = if to == 200 { 0 } else { 90 };
        edit(&mut lapce, from, to, new, other);
        let gone = lines(&mut lapce);
        assert_ne!(gone, before, "{name}");
        run(&mut lapce, EditCommand::Undo);
        assert_eq!(lines(&mut lapce), before, "{name}, undone");
        run(&mut lapce, EditCommand::Redo);
        assert_eq!(lines(&mut lapce), gone, "{name}, done again");
        run(&mut lapce, EditCommand::Undo);
        assert_eq!(lines(&mut lapce), before, "{name}, undone again");
    }

    edit(&mut lapce, 101, 104, "", EditType::Delete);
    edit(&mut lapce, 95, 103, "", EditType::Delete);
    run(&mut lapce, EditCommand::Undo);
    assert_eq!(lines(&mut lapce), before, "two deletions undone as one");

    with_first_tab(&mut lapce, |tab| {
        let doc = active_editor(tab).doc();
        let end = doc
            .buffer
            .with_untracked(|text| text.offset_of_line(100) + 9);
        for end in (end - 150..=end).rev() {
            let at = doc
                .buffer
                .with_untracked(|text| text.move_left(end, Mode::Insert, 1));
            let letter = Selection::region(at, end, CursorAffinity::Backward);
            doc.do_raw_edit(&[(letter, "")], EditType::Delete);
        }
    });
    assert_ne!(lines(&mut lapce), before, "letters deleted");
    run(&mut lapce, EditCommand::Undo);
    assert_eq!(
        lines(&mut lapce),
        before,
        "letters deleted in a row, undone"
    );

    edit(&mut lapce, 90, 110, "", other);
    edit(&mut lapce, 10, 10, "above\n", other);
    run(&mut lapce, EditCommand::Undo);
    run(&mut lapce, EditCommand::Undo);
    assert_eq!(lines(&mut lapce), before, "undone with a later edit");

    edit(&mut lapce, 90, 110, "", other);
    edit(&mut lapce, 90, 90, &text, other);
    assert_eq!(lines(&mut lapce), before, "cut and pasted");
}

/// The place that was kept is within a letter of one of the new texts, whatever it is.
pub fn a_file_changed_while_lapce_was_closed_opens_near_where_it_was() {
    let mut lapce = scrolled("editor-width", 0, 13);
    let old = lapce.fixture.workspace().join("a.txt");
    for start in ["", "x"] {
        lapce.close_the_last_window_by_request();
        let line = format!("{}\n", "\u{e9}".repeat(20));
        std::fs::write(&old, format!("{start}{}", line.repeat(400))).unwrap();
        lapce = restart(lapce);
        let (top, _) = tops(&lapce).remove(0);
        assert!(top.line.starts_with('\u{e9}'), "{start:?}: {top:?}");
        let y = place(&lapce).2;
        assert!(y > 1000.0, "{start:?}: {y}");
    }
}

/// Closes a.txt, whose tab is behind another then if `behind`, and opens it again.
fn a_wrapped_file_closed_and_opened(caret: usize, behind: bool) {
    let mut lapce = scrolled("editor-width", caret, 13);
    let before = tops(&lapce);
    if behind {
        open_confirmed(&mut lapce, "b.txt");
        lapce.settle();
    }
    let (x, y, w, h) = lapce.node_bounds("Tab \"a.txt\"");
    lapce.click_at_with("middle", x + w / 2.0, y + h / 2.0);
    lapce.settle();
    assert_eq!(tops(&lapce).len(), 0, "a.txt is closed");
    // It opens at the place on disk: https://github.com/lapce/lapce/issues/4283
    lapce.with_app(|_| lapce_app::test_support::wait_until_stored());
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    assert_eq!(tops(&lapce), before);
}

pub fn a_wrapped_file_closed_with_its_caret_above_opens_where_it_was() {
    a_wrapped_file_closed_and_opened(0, false);
}

pub fn a_wrapped_file_closed_with_its_caret_below_opens_where_it_was() {
    a_wrapped_file_closed_and_opened(190, false);
}

pub fn a_wrapped_file_closed_behind_another_opens_where_it_was() {
    a_wrapped_file_closed_and_opened(0, true);
}

/// Its place is stored for the next start, and the next window opens beside it.
pub fn a_new_window_knows_its_place_before_it_is_moved() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "a\n"));
    lapce.settle();
    lapce.with_app(|app| {
        for window in app.windows.get_untracked().values() {
            window.position.set((300.0, 200.0).into());
        }
    });
    for number in 2..=3 {
        lapce.with_app(|app| {
            let windows = app.windows.get_untracked();
            app.active_window
                .set(*windows.keys().max_by_key(|id| id.into_raw()).unwrap());
            app.new_window(None);
        });
        lapce.wait_until_app("the window opens", move |lapce| {
            lapce.with_app(move |app| {
                app.windows.with_untracked(|it| it.len()) == number
            })
        });
    }
    let places = lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        let mut windows: Vec<_> = windows.iter().collect();
        windows.sort_by_key(|(id, _)| id.into_raw());
        let places = windows.iter().map(|(_, window)| window.info().pos);
        places.map(|pos| (pos.x, pos.y)).collect::<Vec<_>>()
    });
    assert_eq!(places, [(300.0, 200.0), (350.0, 250.0), (400.0, 300.0)]);
}
