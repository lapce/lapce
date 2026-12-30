//! Unsaved text in a diff: no close and no restart loses it without a question.

use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
use lapce_app::{
    command::InternalCommand,
    doc::DocContent,
    editor::{
        EditorInfo,
        diff::{DiffEditorData, DiffEditorInfo},
    },
    editor_tab::EditorTabChild,
    id::EditorTabId,
    main_split::{SplitDirection, SplitMoveDirection, TabCloseKind, UnsavedText},
};
use lapce_core::{cursor::CursorAffinity, editor::EditType, selection::Selection};
use lapce_rpc::buffer::BufferId;

use crate::{
    driver::{Lapce, has_node, nodes},
    review_panel,
    tests::{
        assert_nothing_asked, close_focused_editor, editors_on, give_answer,
        on_disk, open_a_diff_editor, open_confirmed, read_first_tab, repository,
        restart, save, two_files, type_unsaved, wait_saved, with_first_tab,
    },
};

fn diffs<T: Send + 'static>(
    lapce: &Lapce,
    read: impl Fn(&DiffEditorData) -> T + Send + 'static,
) -> Vec<T> {
    read_first_tab(lapce, move |tab| {
        let diffs = tab.main_split.diff_editors.get_untracked();
        diffs.values().map(&read).collect()
    })
}

/// The texts of the only diff, and whether each is unsaved.
fn texts(lapce: &Lapce) -> [(String, bool); 2] {
    let mut all = diffs(lapce, |diff| {
        [&diff.left, &diff.right].map(|side| {
            let doc = side.doc();
            let text = doc.buffer.with_untracked(|buffer| buffer.to_string());
            (text, !doc.is_pristine())
        })
    });
    assert_eq!(all.len(), 1, "diffs");
    all.remove(0)
}

fn compare(lapce: &mut Lapce, left: &str, right: &str) {
    lapce.settle();
    let root = lapce.fixture.workspace();
    let (left_path, right_path) = (root.join(left), root.join(right));
    with_first_tab(lapce, |tab| {
        let command = InternalCommand::OpenDiffFiles {
            left_path,
            right_path,
        };
        tab.common.internal_command.send(command);
    });
    wait_loaded(lapce);
}

fn wait_loaded(lapce: &mut Lapce) {
    lapce.wait_until_app("the texts come", |lapce| {
        let loaded = |diff: &DiffEditorData| {
            diff.left.doc().loaded() && diff.right.doc().loaded()
        };
        diffs(lapce, loaded).into_iter().all(|loaded| loaded)
    });
    lapce.settle();
}

/// Types `text` at the start of a side of the only diff.
fn type_in(lapce: &mut Lapce, right: bool, text: &'static str) {
    diffs(lapce, move |diff| {
        let side = if right { &diff.right } else { &diff.left };
        let start = Selection::region(0, 0, CursorAffinity::Backward);
        side.doc()
            .do_raw_edit(&[(start, text)], EditType::InsertChars);
    });
    lapce.settle();
}

/// a.txt compared with b.txt, both with unsaved text.
fn both_unsaved() -> Lapce {
    let mut lapce = Lapce::start(two_files());
    compare(&mut lapce, "a.txt", "b.txt");
    type_in(&mut lapce, false, "MINE ");
    type_in(&mut lapce, true, "OURS ");
    lapce
}

fn close_the_diff(lapce: &mut Lapce) {
    diffs(lapce, |diff| {
        let close = InternalCommand::EditorTabChildClose {
            editor_tab_id: diff.editor_tab_id.get_untracked(),
            child: EditorTabChild::DiffEditor(diff.id),
        };
        diff.left.common.internal_command.send(close);
    });
    lapce.settle();
}

fn close_the_file(lapce: &mut Lapce) {
    with_first_tab(lapce, |tab| {
        for (editor_tab_id, tabs) in tab.main_split.editor_tabs.get_untracked() {
            for (_, _, child) in tabs.get_untracked().children {
                if matches!(child, EditorTabChild::Editor(_)) {
                    let close = InternalCommand::EditorTabChildClose {
                        editor_tab_id,
                        child,
                    };
                    tab.common.internal_command.send(close);
                }
            }
        }
    });
}

fn count(lapce: &Lapce) -> usize {
    diffs(lapce, |_| ()).len()
}

#[track_caller]
fn assert_asked(lapce: &mut Lapce, name: &str) {
    let outline = lapce.snapshot();
    let alert = format!(
        "AlertDialog \"Do you want to save the changes you made to {name}?\""
    );
    assert!(
        has_node(&outline, &alert),
        "{name} is asked about; {outline}"
    );
    let labels = |text: &str| {
        let label = format!("Label value=\"{text}\"");
        nodes(&outline).any(|node| node.starts_with(&label))
    };
    assert!(["Save", "Don't Save", "Cancel"].into_iter().all(labels));
}

/// Closes a changed file's diff with unsaved text and gives `answer`. What is then on disk is
/// `is_saved`, and the diff is open if it `stays`.
#[track_caller]
fn close_and_answer(answer: &str, is_saved: bool, stays: bool) {
    let mut lapce = Lapce::start(repository(true));
    open_a_diff_editor(&mut lapce);
    wait_loaded(&mut lapce);
    let before = on_disk(&lapce, "changed.txt").unwrap();
    type_unsaved(&mut lapce, "MINE ");
    let mine = format!("MINE {before}");
    assert_eq!(texts(&lapce)[1], (mine.clone(), true));
    close_focused_editor(&mut lapce);
    assert_asked(&mut lapce, "changed.txt");
    assert_eq!(count(&lapce), 1, "open till the answer");
    give_answer(&mut lapce, answer);
    if is_saved {
        wait_saved(&mut lapce, "changed.txt", &mine);
    }
    let left = usize::from(stays);
    lapce.wait_until_app("the tab goes, or stays", |lapce| count(lapce) == left);
    lapce.settle();
    assert_nothing_asked(&mut lapce);
    let expected = if is_saved { mine } else { before };
    assert_eq!(on_disk(&lapce, "changed.txt"), Some(expected));
    assert_eq!(count(&lapce), left);
}

pub fn closing_a_diff_with_unsaved_text_can_save_it() {
    close_and_answer("Save", true, false);
}

pub fn closing_a_diff_with_unsaved_text_can_give_it_up() {
    close_and_answer("Don't Save", false, false);
}

pub fn closing_a_diff_with_unsaved_text_can_be_cancelled() {
    close_and_answer("Cancel", false, true);
}

pub fn a_diff_with_no_unsaved_text_closes_unasked() {
    let mut lapce = both_unsaved();
    diffs(&lapce, |diff| {
        for side in [&diff.left, &diff.right] {
            side.doc().buffer.update(|buffer| buffer.set_pristine());
        }
    });
    close_the_diff(&mut lapce);
    assert_nothing_asked(&mut lapce);
    assert_eq!(count(&lapce), 0);
}

/// Closes a.txt's diff with b.txt and gives `answers`, each for one file. `disk` is what the files
/// are then. The tab goes after the last answer, if that `closes` it.
#[track_caller]
fn answer_for_both(answers: [&str; 2], disk: [&str; 2], closes: bool) {
    let mut lapce = both_unsaved();
    close_the_diff(&mut lapce);
    for (name, answer) in ["a.txt", "b.txt"].into_iter().zip(answers) {
        let question = format!("made to {name}?");
        lapce.wait_for(&format!("{name}'s question"), |o| o.contains(&question));
        assert_asked(&mut lapce, name);
        assert_eq!(count(&lapce), 1, "open till the last answer");
        give_answer(&mut lapce, answer);
    }
    let left = usize::from(!closes);
    lapce.wait_until_app("the tab goes, or stays", |lapce| count(lapce) == left);
    lapce.settle();
    assert_nothing_asked(&mut lapce);
    let found = ["a.txt", "b.txt"].map(|name| on_disk(&lapce, name).unwrap());
    assert_eq!(found, disk);
    if !closes {
        let unsaved = ["MINE alpha\n", "OURS beta\n"];
        assert_eq!(texts(&lapce), unsaved.map(|text| (text.to_string(), true)));
    }
}

pub fn both_files_of_a_diff_can_be_saved_at_its_close() {
    answer_for_both(["Save", "Save"], ["MINE alpha\n", "OURS beta\n"], true);
}

pub fn the_first_file_of_a_diff_alone_can_be_saved_at_its_close() {
    answer_for_both(["Save", "Don't Save"], ["MINE alpha\n", "beta\n"], true);
}

pub fn the_second_file_of_a_diff_alone_can_be_saved_at_its_close() {
    answer_for_both(["Don't Save", "Save"], ["alpha\n", "OURS beta\n"], true);
}

pub fn neither_file_of_a_diff_has_to_be_saved_at_its_close() {
    let answers = ["Don't Save", "Don't Save"];
    answer_for_both(answers, ["alpha\n", "beta\n"], true);
}

pub fn a_diffs_close_cancelled_at_the_second_file_loses_nothing() {
    answer_for_both(["Don't Save", "Cancel"], ["alpha\n", "beta\n"], false);
}

pub fn a_file_typed_in_after_its_answer_is_asked_about_again() {
    let mut lapce = both_unsaved();
    close_the_diff(&mut lapce);
    assert_asked(&mut lapce, "a.txt");
    give_answer(&mut lapce, "Don't Save");
    assert_asked(&mut lapce, "b.txt");
    type_in(&mut lapce, false, "MORE ");
    give_answer(&mut lapce, "Don't Save");
    assert_asked(&mut lapce, "a.txt");
    assert_eq!(texts(&lapce)[0], ("MORE MINE alpha\n".to_string(), true));
}

pub fn a_diff_moved_while_it_is_asked_about_closes_from_its_new_group() {
    let mut lapce = both_unsaved();
    close_the_diff(&mut lapce);
    assert_asked(&mut lapce, "a.txt");
    read_first_tab(&lapce, |tab| {
        let main_split = &tab.main_split;
        let diffs = main_split.diff_editors.get_untracked();
        let diff = diffs.values().next().unwrap();
        let group = diff.editor_tab_id.get_untracked();
        main_split.move_editor_tab_child_to_new_split(
            &EditorTabChild::DiffEditor(diff.id),
            group,
            group,
            SplitMoveDirection::Right,
        );
        assert_ne!(diff.editor_tab_id.get_untracked(), group);
    });
    lapce.settle();
    give_answer(&mut lapce, "Save");
    lapce.wait_for("b.txt's question", |o| o.contains("made to b.txt?"));
    give_answer(&mut lapce, "Save");
    lapce.wait_until_app("the tab goes", |lapce| count(lapce) == 0);
    assert_eq!(on_disk(&lapce, "a.txt").unwrap(), "MINE alpha\n");
    assert_eq!(on_disk(&lapce, "b.txt").unwrap(), "OURS beta\n");
}

pub fn a_file_compared_with_itself_is_asked_about_once() {
    let mut lapce = Lapce::start(two_files());
    compare(&mut lapce, "a.txt", "a.txt");
    type_in(&mut lapce, true, "MINE ");
    close_the_diff(&mut lapce);
    assert_asked(&mut lapce, "a.txt");
    give_answer(&mut lapce, "Don't Save");
    assert_nothing_asked(&mut lapce);
    assert_eq!(count(&lapce), 0);
}

/// A file in a tab with unsaved text, and in a diff behind it.
fn a_tab_and_a_diff() -> Lapce {
    let mut lapce = Lapce::start(two_files());
    compare(&mut lapce, "b.txt", "a.txt");
    diffs(&lapce, |diff| diff.confirmed.set(true));
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "MINE ");
    lapce
}

pub fn a_diff_closed_after_its_files_tab_asks() {
    let mut lapce = a_tab_and_a_diff();
    close_the_file(&mut lapce);
    assert_nothing_asked(&mut lapce);
    close_the_diff(&mut lapce);
    assert_asked(&mut lapce, "a.txt");
}

pub fn a_files_tab_closed_after_its_diff_asks() {
    let mut lapce = a_tab_and_a_diff();
    close_the_diff(&mut lapce);
    assert_nothing_asked(&mut lapce);
    close_the_file(&mut lapce);
    assert_asked(&mut lapce, "a.txt");
}

pub fn closing_the_other_tabs_asks_about_a_diff() {
    let mut lapce = both_unsaved();
    diffs(&lapce, |diff| diff.confirmed.set(true));
    lapce.run_command("New File");
    with_first_tab(&mut lapce, |tab| {
        let main_split = &tab.main_split;
        let id = main_split.active_editor_tab.get_untracked().unwrap();
        let tabs = main_split.editor_tabs.get_untracked()[&id].get_untracked();
        assert_eq!(tabs.children.len(), 2);
        let (_, _, last) = tabs.children.last().cloned().unwrap();
        main_split.editor_tab_child_close_by_kind(
            id,
            last,
            TabCloseKind::CloseOther,
        );
    });
    assert_asked(&mut lapce, "a.txt");
    assert_eq!(count(&lapce), 1);
}

/// Such a tab gives way to the next file that is opened, and nobody asks. Nobody has asked at the
/// close of the file's own tab either, since the diff had the text too.
pub fn a_tab_in_italics_with_unsaved_text_does_not_give_way() {
    let mut lapce = Lapce::start(two_files().file("c.txt", "gamma\n"));
    open_confirmed(&mut lapce, "a.txt");
    compare(&mut lapce, "b.txt", "a.txt");
    assert_eq!(
        diffs(&lapce, |diff| diff.confirmed.get_untracked()),
        [false]
    );
    type_in(&mut lapce, true, "MINE ");
    close_the_file(&mut lapce);
    assert_nothing_asked(&mut lapce);
    lapce.click_node("Label value=\"c.txt\"");
    lapce.settle();
    assert_eq!(editors_on(&lapce, "c.txt").len(), 1, "c.txt is open");
    assert_eq!(texts(&lapce)[1], ("MINE alpha\n".to_string(), true));
}

pub fn a_diff_in_italics_whose_text_is_kept_is_no_preview_after_a_restart() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    compare(&mut lapce, "b.txt", "a.txt");
    let is_confirmed =
        |lapce: &Lapce| diffs(lapce, |diff| diff.confirmed.get_untracked());
    assert_eq!(is_confirmed(&lapce), [false]);
    type_in(&mut lapce, true, "MINE ");
    let lapce = restart(lapce);
    assert_eq!(is_confirmed(&lapce), [true]);
}

/// The diff the text was typed in closed unasked, since the file's tab had the text too.
pub fn a_files_tab_in_italics_with_unsaved_text_does_not_give_way() {
    let mut lapce = Lapce::start(two_files().file("c.txt", "gamma\n"));
    compare(&mut lapce, "b.txt", "a.txt");
    diffs(&lapce, |diff| diff.confirmed.set(true));
    lapce.click_node("Label value=\"a.txt\"");
    lapce.settle();
    assert_eq!(editors_on(&lapce, "a.txt").len(), 1, "a.txt is open");
    type_in(&mut lapce, true, "MINE ");
    close_the_diff(&mut lapce);
    assert_nothing_asked(&mut lapce);
    assert_eq!(count(&lapce), 0);
    lapce.click_node("Label value=\"c.txt\"");
    lapce.settle();
    assert_eq!(editors_on(&lapce, "c.txt").len(), 1, "c.txt is open");
    let kept: Vec<String> = editors_on(&lapce, "a.txt")
        .into_iter()
        .map(|e| e.text)
        .collect();
    assert_eq!(kept, ["MINE alpha\n"]);
}

/// The document of each tab of an untitled file: its text, and whether it is unsaved.
fn untitled(lapce: &Lapce) -> Vec<(BufferId, String, bool)> {
    read_first_tab(lapce, |tab| {
        let main_split = &tab.main_split;
        let mut found = Vec::new();
        for tabs in main_split.editor_tabs.get_untracked().values() {
            for (_, _, child) in tabs.get_untracked().children {
                let EditorTabChild::Editor(id) = child else {
                    continue;
                };
                let editor = main_split.editors.editor_untracked(id).unwrap();
                let doc = editor.doc();
                if matches!(doc.content.get_untracked(), DocContent::Scratch { .. })
                {
                    let text = doc.buffer.with_untracked(|b| b.to_string());
                    found.push((doc.buffer_id, text, !doc.is_pristine()));
                }
            }
        }
        found
    })
}

pub fn an_untitled_files_text_is_there_after_a_restart_in_both_its_tabs() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    lapce.run_command("New File");
    lapce.focus_editor();
    lapce.type_text("MINE");
    with_first_tab(&mut lapce, |tab| {
        tab.main_split.split_active(SplitDirection::Vertical);
    });
    lapce.settle();
    assert_eq!(untitled(&lapce).len(), 2);
    let lapce = restart(lapce);
    let found = untitled(&lapce);
    let [(one, text, unsaved), (other, ..)] = &found[..] else {
        panic!("two tabs: {found:?}");
    };
    assert_eq!((text.as_str(), *unsaved), ("MINE", true));
    assert_eq!(one, other, "both have one document");
}

pub fn a_diffs_unsaved_text_is_there_after_a_restart() {
    let lapce = both_unsaved();
    let before = texts(&lapce);
    let mut lapce = restart(lapce);
    wait_loaded(&mut lapce);
    assert_eq!(texts(&lapce), before);
    close_the_diff(&mut lapce);
    assert_asked(&mut lapce, "a.txt");
}

/// a.txt with "MINE " typed before a restart, and read from disk since.
fn unsaved_and_read_again() -> Lapce {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "MINE ");
    let mut lapce = restart(lapce);
    wait_for_a_txt(&mut lapce, "MINE alpha\n");
    lapce
}

fn wait_for_a_txt(lapce: &mut Lapce, text: &str) {
    lapce.wait_until_app("a.txt is read", |lapce| {
        read_first_tab(lapce, |tab| {
            let docs = tab.main_split.docs.get_untracked();
            !docs.is_empty() && docs.values().all(|doc| doc.loaded())
        })
    });
    lapce.settle();
    assert_eq!(editors_on(lapce, "a.txt")[0].text, text);
}

pub fn what_is_typed_after_a_restart_is_there_after_the_next() {
    let mut lapce = unsaved_and_read_again();
    type_unsaved(&mut lapce, "MORE ");
    let mut lapce = restart(lapce);
    wait_for_a_txt(&mut lapce, "MORE MINE alpha\n");
}

pub fn a_text_saved_after_a_restart_is_not_unsaved_after_the_next() {
    let mut lapce = unsaved_and_read_again();
    save(&mut lapce);
    wait_saved(&mut lapce, "a.txt", "MINE alpha\n");
    let fixture = lapce.fixture.clone();
    drop(lapce);
    std::fs::write(fixture.workspace().join("a.txt"), "theirs\n").unwrap();
    let mut lapce = Lapce::start(fixture);
    wait_for_a_txt(&mut lapce, "theirs\n");
    close_the_file(&mut lapce);
    assert_nothing_asked(&mut lapce);
}

pub fn a_diffs_file_that_changed_while_lapce_was_closed_is_marked() {
    let lapce = both_unsaved();
    let fixture = lapce.fixture.clone();
    drop(lapce);
    let write = |name: &str| fixture.workspace().join(name);
    std::fs::write(write("a.txt"), "theirs\n").unwrap();
    std::fs::remove_file(write("b.txt")).unwrap();
    let mut lapce = Lapce::start(fixture);
    wait_loaded(&mut lapce);
    assert_eq!(
        texts(&lapce),
        ["MINE alpha\n", "OURS beta\n"].map(|text| (text.to_string(), true))
    );
    let marks = diffs(&lapce, |diff| {
        let [left, right] = [&diff.left, &diff.right].map(|side| side.doc());
        [
            left.changed_on_disk.get_untracked(),
            right.deleted.get_untracked(),
        ]
    });
    assert_eq!(marks, [[true, true]]);
}

/// The diff comes first in the session, and brings the text for both.
pub fn a_tab_behind_a_diff_of_its_file_keeps_its_text_over_a_restart() {
    let lapce = a_tab_and_a_diff();
    let mut lapce = restart(lapce);
    wait_loaded(&mut lapce);
    assert_eq!(editors_on(&lapce, "a.txt")[0].text, "MINE alpha\n");
    assert_eq!(texts(&lapce)[1], ("MINE alpha\n".to_string(), true));
    close_the_file(&mut lapce);
    assert_nothing_asked(&mut lapce);
    close_the_diff(&mut lapce);
    assert_asked(&mut lapce, "a.txt");
}

pub fn a_session_of_an_older_lapce_has_no_text_of_a_diff() {
    let file =
        |path| serde_json::json!({ "File": { "path": path, "read_only": false } });
    let saved = serde_json::json!({
        "left_content": file("/a.txt"),
        "right_content": file("/b.txt"),
    });
    let info: DiffEditorInfo = serde_json::from_value(saved).unwrap();
    assert!(info.left_unsaved.is_none() && info.right_unsaved.is_none());
}

/// An older Lapce kept the text with the file's tab alone, which stands after the diff here.
pub fn a_diff_of_an_older_session_leaves_the_tab_behind_it_its_text() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    let root = lapce.fixture.workspace().to_path_buf();
    with_first_tab(&mut lapce, move |tab| {
        let file = |name: &str| serde_json::json!({ "File": { "path": root.join(name), "read_only": false } });
        let diff = serde_json::json!({
            "left_content": file("b.txt"),
            "right_content": file("a.txt"),
        });
        let tab_of_a = serde_json::json!({
            "content": file("a.txt"),
            "unsaved": "MINE alpha\n",
            "was_on_disk": true,
            "text_from": { "bytes": "00ff" },
            "offset": 0,
            "scroll_offset": [0.0, 0.0],
            "confirmed": true,
        });
        let id = EditorTabId::next();
        let diff: DiffEditorInfo = serde_json::from_value(diff).unwrap();
        let diff = diff.to_data(tab.main_split.clone(), id);
        let file: EditorInfo = serde_json::from_value(tab_of_a).unwrap();
        let file = file.to_data(tab.main_split.clone(), id);
        // Lapce can be closed again before the files are read.
        let kept = diff.diff_editor_info().right_unsaved.unwrap();
        assert_eq!(kept.text.to_string(), "MINE alpha\n");
        let file = tab.main_split.editors.editor_untracked(file).unwrap();
        let kept = file.editor_info(tab);
        let text = kept.unsaved.as_ref().map(|text| text.to_string());
        assert_eq!(text.as_deref(), Some("MINE alpha\n"));
        assert!(kept.was_on_disk, "a.txt was on disk");
    });
    wait_loaded(&mut lapce);
    assert_eq!(texts(&lapce)[1], ("MINE alpha\n".to_string(), true));
    let marks = diffs(&lapce, |diff| {
        [&diff.left, &diff.right]
            .map(|side| side.doc().changed_on_disk.get_untracked())
    });
    assert_eq!(marks, [[false, true]], "the text comes from other bytes");
}

/// Looks at the open file in the palette, which goes on to have it in its preview.
fn look_in_the_palette(lapce: &mut Lapce) {
    lapce.run_command("Go To Line");
    lapce.press_key("ArrowDown", &[]);
    lapce.settle();
    lapce.press_key("Escape", &[]);
    lapce.settle();
}

pub fn a_file_looked_at_in_the_palette_is_asked_about() {
    let mut lapce = Lapce::start(two_files());
    open_confirmed(&mut lapce, "a.txt");
    type_unsaved(&mut lapce, "MINE ");
    look_in_the_palette(&mut lapce);
    close_the_file(&mut lapce);
    assert_asked(&mut lapce, "a.txt");
}

pub fn a_diffs_file_looked_at_in_the_palette_is_asked_about() {
    let mut lapce = Lapce::start(two_files());
    compare(&mut lapce, "b.txt", "a.txt");
    lapce.focus_editor();
    type_in(&mut lapce, true, "MINE ");
    look_in_the_palette(&mut lapce);
    close_the_diff(&mut lapce);
    assert_asked(&mut lapce, "a.txt");
}

pub fn a_diff_of_the_review_with_unsaved_text_asks_and_keeps_it_over_a_restart() {
    let mut lapce = review_panel::start(review_panel::a_branch());
    review_panel::open_panel(&mut lapce);
    let row = "ListBoxOption \"a.rs\"";
    lapce.wait_for("the row", |o| has_node(o, row));
    lapce.click_node(row);
    review_panel::wait_for_active(&mut lapce, "src/a.rs");
    wait_loaded(&mut lapce);
    let right = diffs(&lapce, |diff| diff.right.window_origin().get_untracked());
    lapce.click_at(right[0].x + 1.0, right[0].y + 5.0);
    lapce.settle();
    lapce.type_text("MINE ");
    lapce.settle();
    let typed = texts(&lapce);
    let new = ("MINE one\n2\nthree\n".to_string(), true);
    assert_eq!(typed, [("one\ntwo\nthree\n".to_string(), false), new]);
    lapce.press_command_key("w", &[]);
    lapce.settle();
    assert_asked(&mut lapce, "a.rs");
    give_answer(&mut lapce, "Cancel");
    let mut lapce = restart(lapce);
    wait_loaded(&mut lapce);
    assert_eq!(texts(&lapce), typed);
    close_the_diff(&mut lapce);
    assert_asked(&mut lapce, "a.rs");
}

/// Without tabs a difference takes the place of one that has nothing to lose.
pub fn a_text_that_waits_for_its_file_keeps_a_diff_without_tabs() {
    let settings = "[editor]\nshow-tab = false\n";
    let mut lapce =
        Lapce::start(two_files().file("c.txt", "c\n").settings(settings));
    compare(&mut lapce, "a.txt", "b.txt");
    // As the last session left it, till the file is read.
    diffs(&lapce, |diff| {
        let doc = diff.left.doc();
        doc.kept.replace(Some(UnsavedText {
            text: "MINE alpha\n".into(),
            was_on_disk: true,
            text_from: None,
        }));
    });
    compare(&mut lapce, "c.txt", "b.txt");
    let mut texts = diffs(&lapce, |diff| {
        let text = diff.left.doc().unsaved_text();
        text.map(|unsaved| unsaved.text.to_string())
    });
    texts.sort();
    assert_eq!(texts, [None, Some("MINE alpha\n".to_string())]);
}
