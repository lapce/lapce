//! Review on: what a branch changes is read, and no command or key edits a file.

use std::time::Duration;

use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
use floem_rope::Rope;
use lapce_app::{
    caret_note::{ReadOnly, Why},
    command::{
        CommandKind, InternalCommand, LapceCommand, LapceWorkbenchCommand, OnText,
    },
    completion::CompletionStatus,
    config::color::LapceColor,
    editor::EditorData,
    keypress::KeyPressFocus,
    palette::kind::PaletteKind,
    panel::kind::PanelKind,
    window_tab::{Focus, WindowTabData},
};
use lapce_core::{
    buffer::rope_text::RopeText,
    command::{
        EditCommand, FocusCommand, MotionModeCommand, MoveCommand,
        MultiSelectionCommand, ScrollCommand,
    },
    cursor::{Cursor, CursorAffinity, CursorMode},
    language::LapceLanguage,
    line_ending::LineEnding,
    mode::{Mode, VisualMode},
    selection::Selection,
};
use lapce_rpc::{file::Naming, plugin::PluginId, source_control::ReviewBase};
use strum::IntoEnumIterator;

use crate::{
    diff::open_changes,
    driver::{Fixture, Lapce, bounds, count_nodes, find_node, has_node},
    find_bar::tabbed,
    tests::{
        Screenshot, active_editor_text, commit_and, commit_message, commits, git_in,
        lapce_focus, move_pointer, on_disk, open_confirmed, pass_autosaves,
        read_first_tab, repository_to_commit_in, resized_window_layout, restart,
        save, save_untitled_as, type_unsaved, unsaved_with_a_formatter,
        with_first_tab, write_from_outside,
    },
};

const IN_REVIEW: &str = ReadOnly::InReview.words();
const TEXT: &str = "  one\r\n  two words\n\tthree\n  four\n";

fn repository() -> Fixture {
    Fixture::new()
        .file("a.rs", "alpha\nbeta\n")
        .file("same.rs", "alpha\nbeta\n")
        .file("gone.txt", "was here\n")
        .git("main", &[("a.rs", "alpha\nchanged\n")])
}

pub fn start(fixture: Fixture) -> Lapce {
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, 1200, 900);
    lapce.wait_until_app("the head is told", |lapce| {
        read_first_tab(lapce, |tab| tab.can_review())
    });
    lapce.settle();
    lapce
}

pub fn is_on(lapce: &Lapce) -> bool {
    read_first_tab(lapce, |tab| tab.common.is_reviewing_untracked())
}

pub fn press_the_button(lapce: &mut Lapce) {
    lapce.click_node("Button \"Review Changes\"");
    lapce.settle();
}

pub fn press_the_key(lapce: &mut Lapce) {
    let key = if cfg!(target_os = "macos") {
        ["meta", "alt"]
    } else {
        ["ctrl", "alt"]
    };
    lapce.press_key("r", &key);
    lapce.settle();
}

/// Turns it on from an editor, which keeps the focus.
pub fn turn_on(lapce: &mut Lapce) {
    assert!(!is_on(lapce));
    press_the_key(lapce);
    assert!(is_on(lapce));
}

pub fn note(lapce: &Lapce) -> Option<ReadOnly> {
    read_first_tab(lapce, |tab| {
        match tab.common.caret_note.get_untracked()?.why {
            Why::ReadOnly(why) => Some(why),
            _ => None,
        }
    })
}

pub fn has_words(outline: &str, words: &str) -> bool {
    has_node(outline, &format!("Label value=\"{words}\""))
}

pub fn send(lapce: &mut Lapce, command: LapceWorkbenchCommand) {
    with_first_tab(lapce, |tab| tab.run_workbench_command(command, None));
}

pub fn active(tab: &WindowTabData) -> EditorData {
    tab.main_split.active_editor.get_untracked().unwrap()
}

/// The text of an editor and where its cursor is.
type State = (String, Cursor);

fn state(editor: &EditorData) -> State {
    let text = editor.doc().buffer.with_untracked(|b| b.text().to_string());
    (text, editor.cursor().get_untracked())
}

/// Every command an editor takes, but for those that take the editor itself away, save or go by
/// what is found meanwhile.
pub fn commands() -> Vec<CommandKind> {
    let is_left_out = |command: &FocusCommand| {
        matches!(
            command,
            // The differences are found while the commands run.
            FocusCommand::NextDiff
                | FocusCommand::PreviousDiff
                | FocusCommand::SplitVertical
                | FocusCommand::SplitHorizontal
                | FocusCommand::SplitExchange
                | FocusCommand::SplitClose
                | FocusCommand::SplitRight
                | FocusCommand::SplitLeft
                | FocusCommand::SplitUp
                | FocusCommand::SplitDown
                | FocusCommand::SaveAndExit
                | FocusCommand::ForceExit
                | FocusCommand::Save
                | FocusCommand::SaveWithoutFormatting
        )
    };
    let focus = FocusCommand::iter().filter(|command| !is_left_out(command));
    let mut all: Vec<_> = EditCommand::iter().map(CommandKind::Edit).collect();
    all.extend(focus.map(CommandKind::Focus));
    all.extend(MotionModeCommand::iter().map(CommandKind::MotionMode));
    all.extend(MoveCommand::iter().map(CommandKind::Move));
    all.extend(ScrollCommand::iter().map(CommandKind::Scroll));
    all.extend(MultiSelectionCommand::iter().map(CommandKind::MultiSelection));
    all
}

/// A caret in the second line, a selection over two lines, and the same caret in normal mode.
pub fn cursors() -> [Cursor; 3] {
    let at = TEXT.find("words").unwrap();
    let caret = Selection::caret(at, CursorAffinity::Backward);
    let region = Selection::region(at, at + 9, CursorAffinity::Backward);
    let normal = CursorMode::Normal {
        offset: at,
        affinity: CursorAffinity::Backward,
    };
    [
        CursorMode::Insert(caret),
        CursorMode::Insert(region),
        normal,
    ]
    .map(|mode| Cursor::new(mode, None, None))
}

pub fn run_on(editor: &EditorData, kind: &CommandKind) {
    let command = LapceCommand {
        kind: kind.clone(),
        data: None,
    };
    editor.run_command(&command, None, Default::default());
}

/// Puts the text there with one edit to undo and one to do again, and something to paste.
fn prepare(editor: &EditorData) {
    editor.doc().reload(Rope::from(TEXT), false);
    let edit = |command| run_on(editor, &CommandKind::Edit(command));
    editor.cursor().set(cursors()[1].clone());
    edit(EditCommand::ClipboardCopy);
    let visual = CursorMode::Visual {
        start: 2,
        end: 4,
        mode: VisualMode::Normal,
        affinity: CursorAffinity::Backward,
    };
    editor.cursor().set(Cursor::new(visual, None, None));
    edit(EditCommand::Yank);
    editor.cursor().set(cursors()[0].clone());
    editor.receive_char("x");
    edit(EditCommand::InsertNewLine);
    edit(EditCommand::Undo);
}

/// What each command does from each of the cursors.
fn outcomes(tab: &WindowTabData) -> Vec<(CommandKind, usize, State, State, bool)> {
    let editor = active(tab);
    let mut all = Vec::new();
    let is_on = tab.common.is_reviewing_untracked();
    // It takes far longer than a command does.
    let mut is_prepared = is_on;
    for kind in commands() {
        for (n, cursor) in cursors().into_iter().enumerate() {
            // The commands go to the find field while it has the focus.
            editor.find_focus.set(false);
            if !is_prepared {
                prepare(&editor);
            }
            let rev = editor.doc().rev();
            editor.cursor().set(cursor);
            tab.common.caret_note.set(None);
            let before = state(&editor);
            run_on(&editor, &kind);
            let has_note = tab.common.caret_note.get_untracked().is_some();
            all.push((kind.clone(), n, before, state(&editor), has_note));
            // Those of editing also change what there is to paste.
            let can_change = matches!(kind, CommandKind::Edit(_));
            is_prepared = is_on || !can_change && editor.doc().rev() == rev;
        }
    }
    all
}

fn no_command_edits(open: fn(&mut Lapce)) {
    let mut lapce = start(repository());
    open(&mut lapce);
    let off = read_first_tab(&lapce, outcomes);
    read_first_tab(&lapce, |tab| prepare(&active(tab)));
    let prepared = active_editor_text(&lapce);
    press_the_button(&mut lapce);
    assert!(is_on(&lapce));
    let on = read_first_tab(&lapce, outcomes);
    assert_eq!(active_editor_text(&lapce), prepared, "the whole of it");

    for (off, on) in off.chunks(3).zip(on.chunks(3)) {
        let kind = &off[0].0;
        let group = kind.on_text();
        let edits = off
            .iter()
            .any(|(_, _, before, after, _)| before.0 != after.0);
        // A motion or an answer comes after it, which edits.
        let edits_later =
            matches!(kind, CommandKind::Focus(_) | CommandKind::MotionMode(_));
        assert!(
            edits == (group == OnText::Edits) || edits_later && !edits,
            "{kind:?} is in the group {group:?}, and edits: {edits}"
        );
        for (off, on) in off.iter().zip(on) {
            let (_, n, before, after, has_note) = on;
            assert_eq!(*has_note, group != OnText::Keeps, "{kind:?} from {n}");
            assert!(!off.4, "{kind:?} from {n} with review off");
            let begins_visual_mode = matches!(
                kind,
                CommandKind::Edit(
                    EditCommand::ToggleVisualMode
                        | EditCommand::ToggleLinewiseVisualMode
                        | EditCommand::ToggleBlockwiseVisualMode
                )
            );
            if begins_visual_mode && before.1.is_normal() {
                assert!(after.1.is_visual(), "{kind:?} from {n}");
            } else if group == OnText::Keeps {
                let mut wanted = off.3.clone();
                // Without modal editing a caret of normal mode goes to insert mode.
                if let CursorMode::Normal { offset, affinity } = wanted.1.mode {
                    let caret = Selection::caret(offset, affinity);
                    wanted.1.mode = CursorMode::Insert(caret);
                }
                assert_eq!(after, &wanted, "{kind:?} from {n}");
            } else {
                assert_eq!(after, before, "{kind:?} from {n}");
            }
        }
    }

    press_the_button(&mut lapce);
    let again = read_first_tab(&lapce, outcomes);
    assert_eq!(again, off, "off again");
}

pub fn no_command_edits_a_file_in_review() {
    no_command_edits(|lapce| open_confirmed(lapce, "same.rs"));
}

pub fn no_command_edits_a_difference_in_review() {
    no_command_edits(|lapce| {
        open_changes(lapce, "a.rs");
        lapce.wait_until_app("the change", |lapce| {
            read_first_tab(lapce, |tab| {
                let diff = tab.main_split.active_diff();
                diff.is_some_and(|diff| !diff.right.kind.get_untracked().is_normal())
            })
        });
        lapce.click_at(1000.0, 200.0);
        lapce.settle();
    });
}

pub fn no_command_edits_an_unsaved_file_in_review() {
    no_command_edits(|lapce| {
        send(lapce, LapceWorkbenchCommand::NewFile);
        lapce.focus_editor();
        read_first_tab(lapce, |tab| {
            active(tab).doc().set_language(LapceLanguage::Rust)
        });
    });
}

pub fn a_key_that_would_edit_brings_a_note_that_turns_review_off() {
    let mut lapce = start(repository());
    open_confirmed(&mut lapce, "a.rs");
    let text = active_editor_text(&lapce);
    turn_on(&mut lapce);
    assert_eq!(lapce_focus(&lapce), Focus::Workbench);
    for press in ["x", "Backspace", "Enter"] {
        lapce.press_key(press, &[]);
        lapce.settle();
        let outline = lapce.snapshot();
        assert!(has_words(&outline, IN_REVIEW), "{press}: {outline}");
        assert_eq!(active_editor_text(&lapce), text, "{press}");
        lapce.press_key("ArrowRight", &[]);
        lapce.settle();
        assert_eq!(note(&lapce), None, "after {press} and an arrow");
    }
    lapce.type_text("ime");
    lapce.settle();
    assert_eq!(note(&lapce), Some(ReadOnly::InReview), "text from an IME");

    // Right under the caret's row, and within the window.
    let outline = lapce.snapshot();
    let words = format!("Label value=\"{IN_REVIEW}\"");
    let (x, y, w, h) = bounds(find_node(&outline, &words).unwrap()).unwrap();
    let (caret, row) = read_first_tab(&lapce, |tab| {
        let editor = active(tab);
        let offset = editor.cursor().with_untracked(|c| c.offset());
        let affinity = CursorAffinity::Forward;
        let (_, below) = editor.editor.points_of_offset(offset, affinity);
        let view = editor.viewport().get_untracked();
        let origin = editor.window_origin().get_untracked();
        let height = editor.common.config.get_untracked().editor.line_height();
        (origin + (below - view.origin()), height as f64)
    });
    assert!(y > caret.y && y < caret.y + row, "{y} under {caret:?}");
    assert!(
        (x - caret.x).abs() < 20.0 && x + w < 1200.0 && h > 5.0,
        "{x}"
    );

    let (x, y, w, h) = lapce.node_bounds("Button \"Turn Off\"");
    lapce.click_at(x + w / 2.0, y + h / 2.0);
    lapce.settle();
    assert_eq!((is_on(&lapce), note(&lapce)), (false, None));
    let shows = |tab: &WindowTabData| tab.panel.is_panel_visible(&PanelKind::Review);
    assert!(read_first_tab(&lapce, shows), "the panel stays");
    lapce.press_key("x", &[]);
    lapce.settle();
    assert_ne!(active_editor_text(&lapce), text, "it can be typed again");
}

pub fn a_click_takes_the_note_away() {
    let mut lapce = start(repository());
    open_confirmed(&mut lapce, "a.rs");
    turn_on(&mut lapce);
    lapce.press_key("x", &[]);
    lapce.settle();
    let words = lapce.node_bounds(&format!("Label value=\"{IN_REVIEW}\""));
    lapce.click_at(words.0 + 3.0, words.1 + 3.0);
    lapce.settle();
    assert!(note(&lapce).is_some(), "a click on its words");
    lapce.click_at(1000.0, 400.0);
    lapce.settle();
    assert_eq!(note(&lapce), None);
}

fn in_front(lapce: &Lapce) -> Option<PanelKind> {
    read_first_tab(lapce, |tab| {
        let review = PanelKind::Review;
        let (_, at) = tab.panel.panel_position(&review).unwrap();
        let (kind, is_shown) = tab.panel.active_panel_at_position(&at, false)?;
        is_shown.then_some(kind)
    })
}

pub fn the_button_brings_the_panel_before_back_and_a_key_in_an_editor_does_not() {
    let mut lapce = start(repository());
    open_confirmed(&mut lapce, "a.rs");
    let review = Some(PanelKind::Review);
    let before = Some(PanelKind::FileExplorer);
    assert_eq!(in_front(&lapce), before);

    press_the_button(&mut lapce);
    assert_eq!((is_on(&lapce), in_front(&lapce)), (true, review));
    let button = |lapce: &mut Lapce, state: &str| {
        let outline = lapce.snapshot();
        let node = find_node(&outline, "Button \"Review Changes\"").unwrap();
        assert!(node.contains(state), "{node}");
    };
    button(&mut lapce, " checked");
    let (x, y, w, h) = lapce.node_bounds("Button \"Review Changes\"");
    move_pointer(&lapce, x + w / 2.0, y + h / 2.0);
    lapce.settle();
    let a_second = Duration::from_millis(1000);
    lapce.with_headless(move |lapce| lapce.app.advance_clock(a_second));
    lapce.wait_for("what it means", |o| o.contains("files are read only"));
    press_the_button(&mut lapce);
    assert_eq!((is_on(&lapce), in_front(&lapce)), (false, before));

    press_the_button(&mut lapce);
    lapce.open_source_control();
    press_the_button(&mut lapce);
    let other = Some(PanelKind::SourceControl);
    assert_eq!((is_on(&lapce), in_front(&lapce)), (false, other));

    lapce.focus_editor();
    turn_on(&mut lapce);
    press_the_key(&mut lapce);
    assert_eq!((is_on(&lapce), in_front(&lapce)), (false, review));

    // With the side closed before, it is closed again.
    lapce.click_panel_switcher("Review");
    lapce.settle();
    assert_eq!(in_front(&lapce), None);
    press_the_button(&mut lapce);
    assert_eq!(in_front(&lapce), review);
    press_the_button(&mut lapce);
    assert_eq!((is_on(&lapce), in_front(&lapce)), (false, None));
}

pub fn there_is_no_review_without_a_repository() {
    let mut lapce = Lapce::start(Fixture::new().file("a.rs", "alpha\n"));
    resized_window_layout(&mut lapce, 1200, 900);
    open_confirmed(&mut lapce, "a.rs");
    let outline = lapce.snapshot();
    let node = find_node(&outline, "Button \"Review Changes\"").unwrap();
    assert!(node.contains("disabled"), "{node}");
    press_the_key(&mut lapce);
    assert!(!is_on(&lapce), "by the key");
    let why = "There is no Git repository to review.";
    assert!(lapce.snapshot().contains(why), "it says why");
    press_the_button(&mut lapce);
    assert!(!is_on(&lapce), "by the button");
}

pub fn review_is_on_again_after_a_restart_with_the_panel_before() {
    let mut lapce = start(repository());
    open_confirmed(&mut lapce, "a.rs");
    turn_on(&mut lapce);
    let mut lapce = restart(lapce);
    resized_window_layout(&mut lapce, 1200, 900);
    assert!(is_on(&lapce));
    // On the new side of its difference.
    lapce.click_at(1000.0, 200.0);
    lapce.press_key("x", &[]);
    lapce.settle();
    assert_eq!(note(&lapce), Some(ReadOnly::InReview));
    assert_eq!(active_editor_text(&lapce), "alpha\nchanged\n");
    press_the_button(&mut lapce);
    let before = Some(PanelKind::FileExplorer);
    assert_eq!((is_on(&lapce), in_front(&lapce)), (false, before));
    let lapce = restart(lapce);
    assert!(!is_on(&lapce));
}

pub fn each_window_tab_has_its_own_review() {
    let mut lapce = start(repository());
    open_confirmed(&mut lapce, "a.rs");
    turn_on(&mut lapce);
    let folder = lapce.fixture.workspace().to_path_buf();
    lapce.with_app(move |app| {
        use lapce_app::{command::WindowCommand, workspace::LapceWorkspace};
        let windows = app.windows.get_untracked();
        let window = windows.values().next().unwrap();
        let workspace = LapceWorkspace {
            path: Some(folder.join("..").join("other")),
            ..Default::default()
        };
        let command = WindowCommand::NewWorkspaceTab {
            workspace,
            end: true,
        };
        window.common.window_command.send(command);
    });
    lapce.settle();
    let both = lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        let tabs = windows.values().next().unwrap().window_tabs.get_untracked();
        let on = |tab: &WindowTabData| tab.common.is_reviewing_untracked();
        tabs.iter().map(|(_, tab)| on(tab)).collect::<Vec<_>>()
    });
    assert_eq!(both, [true, false]);
}

pub fn the_base_is_asked_for_while_review_is_on() {
    let mut lapce = start(repository());
    let base = |lapce: &Lapce| read_first_tab(lapce, |tab| tab.review.base());
    assert_eq!(base(&lapce), None);
    press_the_button(&mut lapce);
    lapce.click_panel_switcher("File Explorer");
    lapce.settle();
    assert_eq!(in_front(&lapce), Some(PanelKind::FileExplorer));
    assert_eq!(base(&lapce), Some(ReviewBase::Automatic));
    let folder = lapce.fixture.workspace().to_path_buf();
    std::fs::write(folder.join("new.txt"), "new\n").unwrap();
    lapce.wait_until_app("two files differ", |lapce| {
        read_first_tab(lapce, |tab| tab.review.review())
            .is_some_and(|review| review.unwrap().files.len() == 2)
    });
    press_the_button(&mut lapce);
    assert_eq!(base(&lapce), None);
}

pub fn fields_can_be_typed_in_while_review_is_on() {
    let mut lapce = start(repository());
    open_confirmed(&mut lapce, "a.rs");
    turn_on(&mut lapce);
    lapce.press_command_key("f", &[]);
    lapce.settle();
    lapce.type_keys("chan");
    lapce.settle();
    let outline = lapce.snapshot();
    let find = find_node(&outline, "TextInput \"Find\"").unwrap();
    assert!(find.contains("chan"), "{find}");
    lapce.press_key("Backspace", &[]);
    lapce.settle();
    let outline = lapce.snapshot();
    let find = find_node(&outline, "TextInput \"Find\"").unwrap();
    assert!(find.contains("\"cha\""), "{find}");
    lapce.open_source_control();
    lapce.click_node("MultilineTextInput \"Commit Message\"");
    lapce.settle();
    lapce.type_keys("words");
    lapce.press_key("Backspace", &[]);
    lapce.settle();
    assert_eq!(commit_message(&lapce), "word");
    assert_eq!(note(&lapce), None);
}

pub fn what_another_program_writes_comes_in_while_review_is_on() {
    let lines: String = (0..60).map(|n| format!("line {n}\n")).collect();
    let mut lapce = start(repository().file("long.txt", &lines));
    open_confirmed(&mut lapce, "long.txt");
    turn_on(&mut lapce);
    read_first_tab(&lapce, |tab| {
        let editor = active(tab);
        let at = editor.editor.offset_of_line_col(20, 2);
        let backward = CursorAffinity::Backward;
        editor
            .cursor()
            .update(|c| c.set_offset(at, backward, false, false));
    });
    let written = format!("written\nby an agent\n{lines}");
    write_from_outside(&mut lapce, "long.txt", &written);
    let caret = read_first_tab(&lapce, |tab| {
        let editor = active(tab);
        let offset = editor.cursor().with_untracked(|c| c.offset());
        editor.editor.offset_to_line_col(offset)
    });
    assert_eq!(caret, (22, 2));
}

pub fn a_save_in_review_writes_the_text_as_it_is() {
    let mut lapce = unsaved_with_a_formatter("");
    let mine = active_editor_text(&lapce);
    set_reviewing(&mut lapce);
    save(&mut lapce);
    lapce.wait_until_app("saved", |lapce| {
        on_disk(lapce, "a.txt").as_deref() == Some(&mine[..])
    });
    assert_eq!(active_editor_text(&lapce), mine);
    assert_eq!(note(&lapce), None);
}

pub fn a_save_in_review_leaves_the_line_endings_unlike() {
    let mixed = "one\r\ntwo\nthree\r\n";
    let fixture = Fixture::new().file("a.rs", "alpha\n").git("main", &[]);
    let fixture = fixture.settings("[editor]\nnormalize-line-endings = true\n");
    let mut lapce = start(fixture);
    open_confirmed(&mut lapce, "a.rs");
    read_first_tab(&lapce, |tab| {
        let doc = active(tab).doc();
        doc.reload(Rope::from("one\r\ntwo\nthree\r\n"), false);
    });
    turn_on(&mut lapce);
    save(&mut lapce);
    lapce.wait_until_app("saved", |lapce| {
        on_disk(lapce, "a.rs").as_deref() == Some(mixed)
    });
    press_the_key(&mut lapce);
    type_unsaved(&mut lapce, "x");
    save(&mut lapce);
    lapce.wait_until_app("saved with review off", |lapce| {
        on_disk(lapce, "a.rs").is_some_and(|text| text != mixed)
    });
    let text = on_disk(&lapce, "a.rs").unwrap();
    let count = |ending: &str| text.matches(ending).count();
    assert!(
        [0, 3].contains(&count("\r\n")) && count("\n") == 3,
        "{text:?}"
    );
}

/// On in a folder that is no repository.
fn set_reviewing(lapce: &mut Lapce) {
    with_first_tab(lapce, |tab| {
        let reviewing = lapce_app::review::Reviewing {
            panel_before: None,
            had_keys: false,
        };
        tab.common.reviewing.set(Some(reviewing));
    });
}

pub fn an_autosave_in_review_writes_the_text_as_it_is() {
    let mut lapce = unsaved_with_a_formatter("autosave-interval = 100\n");
    let mine = active_editor_text(&lapce);
    set_reviewing(&mut lapce);
    pass_autosaves(&mut lapce);
    lapce.wait_until_app("saved", |lapce| {
        on_disk(lapce, "a.txt").as_deref() == Some(&mine[..])
    });
    assert_eq!(active_editor_text(&lapce), mine);
}

/// The formatter's answer to a command before review comes when it is on.
pub fn a_format_asked_for_before_review_changes_nothing() {
    let mut lapce = unsaved_with_a_formatter("");
    let mine = active_editor_text(&lapce);
    read_first_tab(&lapce, |tab| {
        run_on(
            &active(tab),
            &CommandKind::Focus(FocusCommand::FormatDocument),
        );
        let reviewing = lapce_app::review::Reviewing {
            panel_before: None,
            had_keys: false,
        };
        tab.common.reviewing.set(Some(reviewing));
    });
    lapce.settle();
    std::thread::sleep(Duration::from_millis(300));
    lapce.settle();
    assert_eq!(active_editor_text(&lapce), mine);
    assert_eq!(note(&lapce), None);
}

/// The commands that change a file and are no editor's own, from an editor and from a panel.
pub fn no_command_of_the_window_changes_a_file_in_review() {
    let mut lapce = start(repository());
    open_confirmed(&mut lapce, "a.rs");
    turn_on(&mut lapce);
    let edits: Vec<_> = LapceWorkbenchCommand::iter()
        .filter(|command| command.on_text() == OnText::Edits)
        .collect();
    assert!(edits.len() > 5);
    let files = || {
        let mut names: Vec<_> = std::fs::read_dir(lapce.fixture.workspace())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    let before = files();
    let edits_again = edits.clone();
    read_first_tab(&lapce, move |tab| {
        for command in edits_again {
            tab.common.caret_note.set(None);
            tab.run_workbench_command(command.clone(), None);
            assert!(tab.common.caret_note.get_untracked().is_some());
            assert_eq!(tab.common.focus.get_untracked(), Focus::Workbench);
        }
        tab.leave_caret_note();
        tab.common.focus.set(Focus::Panel(PanelKind::FileExplorer));
    });
    assert_eq!(files(), before);
    let rename = LapceWorkbenchCommand::FileExplorerRename;
    send(&mut lapce, rename);
    assert_eq!(note(&lapce), None);
    let outline = lapce.snapshot();
    assert!(has_words(&outline, IN_REVIEW), "a message: {outline}");
}

/// An edit of more than one file, as a language server sends it.
pub fn an_edit_of_a_language_server_opens_no_file_in_review() {
    let mut lapce = start(repository());
    open_confirmed(&mut lapce, "a.rs");
    turn_on(&mut lapce);
    let folder = lapce.fixture.workspace().to_path_buf();
    let open = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            tab.main_split.docs.with_untracked(|docs| docs.len())
        })
    };
    let before = open(&lapce);
    with_first_tab(&mut lapce, move |tab| {
        let zero = lsp_types::Position::new(0, 0);
        let edit = lsp_types::TextEdit {
            range: lsp_types::Range::new(zero, zero),
            new_text: "server ".to_string(),
        };
        let uri = |name| lsp_types::Url::from_file_path(folder.join(name)).unwrap();
        let changes =
            [uri("a.rs"), uri("gone.txt")].map(|uri| (uri, vec![edit.clone()]));
        let edit = lsp_types::WorkspaceEdit::new(changes.into_iter().collect());
        let command = InternalCommand::ApplyWorkspaceEdit { edit };
        tab.common.internal_command.send(command);
    });
    assert_eq!(note(&lapce), Some(ReadOnly::InReview));
    assert_eq!(open(&lapce), before);
    assert_eq!(active_editor_text(&lapce), "alpha\nchanged\n");
}

pub fn what_would_change_a_file_is_grey_in_review() {
    let mut lapce = start(repository());
    open_confirmed(&mut lapce, "a.rs");
    let greys = |lapce: &mut Lapce| {
        if in_front(lapce) != Some(PanelKind::FileExplorer) {
            lapce.open_file_explorer();
            lapce.settle();
        }
        let (x, y, w, h) = lapce.node_bounds("Label value=\"gone.txt\"");
        lapce.click_at_with("secondary", x + w / 2.0, y + h / 2.0);
        lapce.settle();
        let grey = lapce.with_headless(|lapce| {
            use floem::menu::items::MenuItemKind;
            let window = lapce.app.windows()[0];
            let menu = lapce.app.context_menu(window).expect("a menu");
            let mut grey = Vec::new();
            for item in menu.items() {
                if let MenuItemKind::MenuItem(item) = item
                    && !item.is_enabled()
                {
                    grey.push(item.text());
                }
            }
            grey
        });
        lapce.press_key("Escape", &[]);
        lapce.settle();
        grey
    };
    assert_eq!(greys(&mut lapce), Vec::<String>::new());
    press_the_button(&mut lapce);
    let changes = [
        "New File",
        "New Directory",
        "Rename",
        "Duplicate",
        "Move File to Trash",
    ];
    assert_eq!(greys(&mut lapce), changes);
}

/// A file that is not there any more, in its difference from the last commit.
pub fn a_deleted_file_says_why_it_takes_no_edit() {
    let mut lapce = start(repository());
    let gone = lapce.fixture.workspace().join("gone.txt");
    std::fs::remove_file(&gone).unwrap();
    open_changes(&mut lapce, "gone.txt");
    both_sides_come(&mut lapce);
    for is_in_review in [false, true] {
        if is_in_review {
            turn_on(&mut lapce);
        }
        for is_right in [true, false] {
            press_in_side(&mut lapce, is_right);
            let outline = lapce.snapshot();
            let words = ReadOnly::Deleted.words();
            assert!(has_words(&outline, words), "{is_right}: {outline}");
            assert!(!has_node(&outline, "Button \"Turn Off\""), "{outline}");
        }
    }
}

fn both_sides_come(lapce: &mut Lapce) {
    lapce.wait_until_app("both sides", |lapce| {
        read_first_tab(lapce, |tab| {
            tab.main_split.active_diff().is_some_and(|diff| {
                diff.left.doc().loaded() && diff.right.doc().loaded()
            })
        })
    });
    lapce.settle();
}

/// Clicks into a side of the difference in front and presses x.
fn press_in_side(lapce: &mut Lapce, is_right: bool) {
    let at = read_first_tab(lapce, move |tab| {
        let diff = tab.main_split.active_diff().unwrap();
        let side = if is_right { &diff.right } else { &diff.left };
        side.window_origin().get_untracked()
    });
    lapce.click_at(at.x + 40.0, at.y + 8.0);
    lapce.settle();
    lapce.press_key("x", &[]);
    lapce.settle();
}

pub fn the_old_text_says_why_it_takes_no_edit_in_review() {
    let mut lapce = start(repository());
    open_changes(&mut lapce, "a.rs");
    both_sides_come(&mut lapce);
    press_in_side(&mut lapce, false);
    assert_eq!(note(&lapce), None, "with review off");
    turn_on(&mut lapce);
    press_in_side(&mut lapce, false);
    let outline = lapce.snapshot();
    assert!(has_words(&outline, ReadOnly::Old.words()), "{outline}");
    assert!(!has_node(&outline, "Button \"Turn Off\""), "{outline}");
    press_in_side(&mut lapce, true);
    assert_eq!(note(&lapce), Some(ReadOnly::InReview));
}

/// A sparse checkout without out/a.rs, which became `text` on a branch.
pub fn left_out(text: &str) -> Fixture {
    let fixture = Fixture::new()
        .file("in/kept.txt", "kept\n")
        .file("out/a.rs", "alpha\n")
        .git("main", &[]);
    let folder = fixture.workspace().to_path_buf();
    git_in(&folder, &["checkout", "-q", "-b", "work"]);
    std::fs::write(folder.join("out/a.rs"), text).unwrap();
    git_in(&folder, &["commit", "-q", "-a", "-m", "change"]);
    git_in(&folder, &["sparse-checkout", "set", "in"]);
    assert!(!folder.join("out/a.rs").exists());
    fixture
}

/// Its new side is the text in git's index, which is not old, and nobody deleted the file.
pub fn a_file_left_out_of_the_disk_says_why_it_takes_no_edit_in_review() {
    let mut lapce = start(left_out(""));
    lapce.click_panel_switcher("Review");
    lapce.wait_for("the file", |o| has_node(o, "ListBoxOption \"a.rs\""));
    lapce.click_node("ListBoxOption \"a.rs\"");
    lapce.wait_until_app("both sides", |lapce| {
        read_first_tab(lapce, |tab| {
            tab.main_split.active_diff().is_some_and(|diff| {
                diff.left.doc().loaded() && diff.right.doc().loaded()
            })
        })
    });
    lapce.settle();
    press_in_side(&mut lapce, true);
    assert_eq!(note(&lapce), Some(ReadOnly::NotOnDisk), "with review off");
    turn_on(&mut lapce);
    press_in_side(&mut lapce, true);
    let outline = lapce.snapshot();
    assert!(
        has_words(&outline, ReadOnly::NotOnDisk.words()),
        "{:?} in:\n{outline}",
        note(&lapce)
    );
    assert!(!has_node(&outline, "Button \"Turn Off\""), "{outline}");
    press_in_side(&mut lapce, false);
    assert_eq!(note(&lapce), Some(ReadOnly::Old));
}

pub fn a_file_that_is_no_text_brings_no_note() {
    let fixture = repository();
    std::fs::write(fixture.workspace().join("b.bin"), [0xff, 0xfe, 0]).unwrap();
    let mut lapce = start(fixture);
    open_confirmed(&mut lapce, "b.bin");
    lapce.wait_until_app("what it is", |lapce| {
        let is_read_only = |tab: &WindowTabData| {
            let content = active(tab).doc().content;
            content.with_untracked(|content| content.read_only())
        };
        read_first_tab(lapce, is_read_only)
    });
    lapce.focus_editor();
    lapce.press_key("x", &[]);
    lapce.settle();
    assert_eq!(note(&lapce), None);
    turn_on(&mut lapce);
    lapce.press_key("x", &[]);
    lapce.settle();
    assert_eq!(note(&lapce), None, "in review");
}

/// A deleted file that has been typed in has text to go on with.
pub fn a_deleted_file_with_unsaved_text_can_be_typed_in() {
    let mut lapce = start(repository());
    let gone = lapce.fixture.workspace().join("gone.txt");
    std::fs::remove_file(&gone).unwrap();
    with_first_tab(&mut lapce, move |tab| {
        let open = InternalCommand::OpenFile { path: gone };
        tab.common.internal_command.send(open);
    });
    lapce.focus_editor();
    lapce.press_key("x", &[]);
    lapce.settle();
    assert_eq!(lapce.document_text("gone.txt").as_deref(), Some("x"));
    open_changes(&mut lapce, "gone.txt");
    both_sides_come(&mut lapce);
    press_in_side(&mut lapce, true);
    assert_eq!(note(&lapce), None);
    let text = lapce.document_text("gone.txt").unwrap();
    assert_eq!(text.len(), 2, "{text}");
}

/// The new one of two files to compare is not there yet.
pub fn a_file_beside_another_one_can_be_begun() {
    let mut lapce = start(repository());
    let folder = lapce.fixture.workspace().to_path_buf();
    with_first_tab(&mut lapce, move |tab| {
        let [old, new] = ["a.rs", "new.txt"].map(|name| folder.join(name));
        tab.main_split.open_diff_files(old, new);
    });
    both_sides_come(&mut lapce);
    press_in_side(&mut lapce, true);
    assert_eq!(note(&lapce), None);
    assert_eq!(lapce.document_text("new.txt").as_deref(), Some("x"));
}

pub fn the_buttons_that_replace_are_grey_in_review() {
    let mut lapce = start(repository());
    open_confirmed(&mut lapce, "a.rs");
    lapce.press_command_key("f", &[]);
    lapce.settle();
    lapce.type_keys("alpha");
    lapce.settle();
    read_first_tab(&lapce, |tab| tab.common.find.replace_active.set(true));
    lapce.settle();
    let greys = |lapce: &mut Lapce| {
        let outline = lapce.snapshot();
        ["Replace Next", "Replace All"].map(|name| {
            let button = format!("Button \"{name}\"");
            find_node(&outline, &button).unwrap().contains(" disabled")
        })
    };
    assert_eq!(greys(&mut lapce), [false; 2]);
    press_the_button(&mut lapce);
    assert_eq!(greys(&mut lapce), [true; 2]);
    lapce.press_command_key("f", &[]);
    lapce.settle();
    let stops = tabbed(&mut lapce, &[], 7);
    assert!(stops[5].starts_with("Button \"Next Match"), "{stops:?}");
    assert!(stops[6].starts_with("Button \"Close"), "{stops:?}");
    // The file's own bar is the last one, where its difference is shown.
    let outline = lapce.snapshot();
    let bars = crate::driver::nodes(&outline)
        .filter(|n| n.starts_with("Button \"Replace All\""));
    let (x, y, w, h) = bars.last().and_then(bounds).unwrap();
    lapce.click_at(x + w / 2.0, y + h / 2.0);
    lapce.settle();
    assert_eq!(active_editor_text(&lapce), "alpha\nchanged\n");
    // By its key and its entry in the palette it says why.
    send(&mut lapce, LapceWorkbenchCommand::ReplaceNext);
    lapce.settle();
    assert_eq!(active_editor_text(&lapce), "alpha\nchanged\n");
    assert_eq!(note(&lapce), Some(ReadOnly::InReview));
}

pub fn a_new_file_is_grey_in_the_palette_in_review() {
    let mut lapce = start(repository());
    open_confirmed(&mut lapce, "a.rs");
    turn_on(&mut lapce);
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    lapce.type_keys("New File");
    lapce.settle();
    let outline = lapce.snapshot();
    let row = find_node(&outline, "ListBoxOption \"New File\"").unwrap();
    assert!(row.contains(" disabled"), "{row}");
    let messages = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let messages = tab.messages.get_untracked();
            let words = messages.iter().map(|m| m.message.message.clone());
            words.collect::<Vec<_>>()
        })
    };
    assert!(messages(&lapce).is_empty());
    lapce.press_key("Enter", &[]);
    lapce.settle();
    assert_eq!(lapce_focus(&lapce), Focus::Palette, "it stays open");
    assert_eq!(messages(&lapce), [ReadOnly::InReview.words()]);
    assert_eq!(active_editor_text(&lapce), "alpha\nchanged\n");
}

/// All of the name is typed, so each of its letters is a match.
pub fn the_matched_letters_of_a_new_file_are_grey_too_in_review() {
    let mut lapce = start(repository());
    open_confirmed(&mut lapce, "a.rs");
    let brightest = |lapce: &mut Lapce| {
        lapce.press_command_key("p", &["shift"]);
        lapce.settle();
        lapce.type_keys("New File");
        lapce.settle();
        let (x, y, _, h) = lapce.node_bounds("ListBoxOption \"New File\"");
        let image = Screenshot::take(lapce);
        lapce.press_key("Escape", &[]);
        lapce.settle();
        let pixels = (0..60 * h as usize).filter_map(|i| {
            let (across, down) = (i % 60, i / 60);
            image.at(x + across as f64, y + down as f64)
        });
        pixels.map(|[_, green, _]| green).max().unwrap()
    };
    let config = |lapce: &Lapce, name: &'static str| {
        read_first_tab(lapce, move |tab| {
            tab.common.config.get_untracked().color(name).to_rgba8().g
        })
    };
    let dim = config(&lapce, LapceColor::EDITOR_DIM);
    let off = brightest(&mut lapce);
    assert!(off > dim + 20, "{off} with review off, dim is {dim}");
    turn_on(&mut lapce);
    let on = brightest(&mut lapce);
    assert!(on <= dim + 5, "{on} in review, dim is {dim}");
}

/// In vim's modes: a command that leads to typing leaves normal mode as it is.
pub fn vims_keys_bring_the_note_and_stay_in_normal_mode() {
    let fixture = repository().settings("[core]\nmodal = true\n");
    let mut lapce = start(fixture);
    open_confirmed(&mut lapce, "a.rs");
    turn_on(&mut lapce);
    let mode = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            active(tab).cursor().with_untracked(|c| c.get_mode())
        })
    };
    for key in ["i", "a", "I", "A", "o", "d", ">", "x", "p"] {
        lapce.type_keys(key);
        lapce.settle();
        assert_eq!(note(&lapce), Some(ReadOnly::InReview), "{key}");
        assert_eq!(mode(&lapce), Mode::Normal, "{key}");
        lapce.press_key("l", &[]);
        lapce.settle();
        assert_eq!(note(&lapce), None, "l after {key}");
    }
    assert_eq!(active_editor_text(&lapce), "alpha\nchanged\n");
    press_the_key(&mut lapce);
    lapce.press_key("i", &[]);
    lapce.settle();
    assert_eq!(mode(&lapce), Mode::Insert);
}

pub fn a_commit_is_made_while_review_is_on() {
    let mut lapce = start(repository_to_commit_in());
    press_the_button(&mut lapce);
    assert!(is_on(&lapce));
    commit_and(&mut lapce, |_| {});
    lapce.wait_for("no change mark", |o| {
        has_node(o, "Button \"Source Control\" value=\"main\"")
    });
    assert_eq!(commits(&lapce), "Mine\nfixture\n");
    assert_eq!(commit_message(&lapce), "");
}

pub fn an_untitled_file_is_saved_while_review_is_on() {
    let mut lapce = start(repository());
    send(&mut lapce, LapceWorkbenchCommand::NewFile);
    type_unsaved(&mut lapce, "mine");
    turn_on(&mut lapce);
    assert_eq!(active_editor_text(&lapce), "mine");
    save_untitled_as(&mut lapce, "new.txt");
    lapce.wait_until_app("saved", |lapce| {
        on_disk(lapce, "new.txt").as_deref() == Some("mine")
    });
    lapce.click_at(1000.0, 200.0);
    lapce.press_key("x", &[]);
    lapce.settle();
    assert_eq!(note(&lapce), Some(ReadOnly::InReview));
}

/// The settings pages edit no file of the folder.
pub fn a_setting_can_be_typed_while_review_is_on() {
    let mut lapce = start(repository());
    press_the_button(&mut lapce);
    send(&mut lapce, LapceWorkbenchCommand::OpenSettings);
    let input = "TextInput value=\"13\"";
    lapce.scroll_into_view(input);
    lapce.settle();
    let (x, y, w, h) = lapce.node_bounds(input);
    lapce.click_at(x + w / 2.0, y + h / 2.0);
    lapce.settle();
    lapce.press_command_key("a", &[]);
    lapce.type_keys("17");
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(has_node(&outline, "TextInput value=\"17\""), "{outline}");
}

/// What began before review: a name in the explorer, the box of a rename, a completion.
pub fn turning_review_on_ends_what_would_edit() {
    let mut lapce = start(repository());
    open_confirmed(&mut lapce, "a.rs");
    let folder = lapce.fixture.workspace().to_path_buf();
    let start_rename = |tab: &WindowTabData, path| {
        let command = InternalCommand::StartRename {
            path,
            placeholder: "alpha".to_string(),
            start: 0,
            position: lsp_types::Position::new(0, 0),
        };
        tab.common.internal_command.send(command);
    };
    let is_named = |tab: &WindowTabData| {
        tab.file_explorer
            .naming
            .with_untracked(|n| !matches!(n, Naming::None))
    };
    let state = move |lapce: &Lapce| {
        read_first_tab(lapce, move |tab| {
            let completion = tab.common.completion;
            let is_completing = completion
                .with_untracked(|c| c.status != CompletionStatus::Inactive);
            (
                tab.rename.active.get_untracked(),
                is_named(tab),
                is_completing,
            )
        })
    };
    let here = folder.clone();
    read_first_tab(&lapce, move |tab| {
        tab.file_explorer.name_new_node(here, false)
    });
    lapce.wait_until_app("a name is asked for", |lapce| state(lapce).1);
    lapce.settle();
    let before = read_first_tab(&lapce, move |tab| {
        let started = CompletionStatus::Started;
        tab.common.completion.update(|c| c.status = started);
        tab.rename.active.set(true);
        let before = is_named(tab);
        tab.press_review();
        before
    });
    assert!(before);
    assert_eq!(state(&lapce), (false, false, false));

    // The answers that come when it is on.
    let path = folder.join("a.rs");
    with_first_tab(&mut lapce, move |tab| start_rename(tab, path));
    assert_eq!(state(&lapce), (false, false, false), "a rename");
    press_the_button(&mut lapce);
    read_first_tab(&lapce, move |tab| {
        tab.file_explorer.name_new_node(folder, true);
        tab.press_review();
    });
    lapce.settle();
    std::thread::sleep(Duration::from_millis(300));
    lapce.settle();
    assert!(is_on(&lapce));
    assert_eq!(state(&lapce), (false, false, false), "late");
}

pub fn a_line_ending_chosen_from_an_open_list_is_refused_in_review() {
    let mut lapce = start(repository());
    open_confirmed(&mut lapce, "a.rs");
    with_first_tab(&mut lapce, |tab| tab.palette.run(PaletteKind::LineEnding));
    with_first_tab(&mut lapce, |tab| tab.press_review());
    assert!(is_on(&lapce));
    lapce.click_node("ListBoxOption \"CRLF\"");
    lapce.settle();
    let ending = read_first_tab(&lapce, |tab| {
        active(tab).doc().buffer.with_untracked(|b| b.line_ending())
    });
    assert_eq!(ending, LineEnding::Lf);
}

/// The palette of what can be run fills an empty run.toml.
pub fn no_run_toml_is_filled_in_review() {
    let mut lapce = start(repository());
    open_confirmed(&mut lapce, "a.rs");
    turn_on(&mut lapce);
    let run_toml = |lapce: &Lapce| lapce.document_text(".lapce/run.toml");
    let run = |lapce: &mut Lapce| {
        let runs = |tab: &WindowTabData| tab.palette.run(PaletteKind::RunAndDebug);
        with_first_tab(lapce, runs);
        lapce.wait_until_app("run.toml is read", |lapce| run_toml(lapce).is_some());
        std::thread::sleep(Duration::from_millis(300));
        lapce.settle();
    };
    run(&mut lapce);
    assert_eq!(run_toml(&lapce).as_deref(), Some(""));
}

pub fn there_is_no_light_bulb_in_review() {
    let mut lapce = start(repository());
    open_confirmed(&mut lapce, "a.rs");
    // A file that has actions at its caret has one more image than one that has none.
    let bulbs = |lapce: &mut Lapce| {
        let mut images = [false, true].map(|has_actions| {
            with_first_tab(lapce, move |tab| {
                let editor = active(tab);
                let offset = editor.cursor().with_untracked(|c| c.offset());
                let command = lsp_types::Command::default();
                let action = lsp_types::CodeActionOrCommand::Command(command);
                let actions = match has_actions {
                    true => vec![action],
                    false => Vec::new(),
                };
                let actions = (PluginId(0), actions.into());
                editor
                    .doc()
                    .code_actions()
                    .update(|all| drop(all.insert(offset, actions.clone())));
            });
            count_nodes(&lapce.snapshot(), "Image ")
        });
        images.reverse();
        images[0] - images[1]
    };
    assert_eq!(bulbs(&mut lapce), 1);
    press_the_button(&mut lapce);
    assert_eq!(bulbs(&mut lapce), 0);
}

pub fn text_that_an_ime_composes_brings_the_note() {
    let mut lapce = start(repository());
    open_confirmed(&mut lapce, "a.rs");
    turn_on(&mut lapce);
    let composed = winit::event::Ime::Preedit("x".to_string(), Some((1, 1)));
    lapce.send_ime(composed);
    lapce.settle();
    let preedit = read_first_tab(&lapce, |tab| {
        let preedit = active(tab).doc().preedit.preedit;
        preedit.with_untracked(|preedit| preedit.is_some())
    });
    assert!(!preedit);
    assert_eq!(note(&lapce), Some(ReadOnly::InReview));
}

fn takes_an_input_method(lapce: &Lapce) -> bool {
    read_first_tab(lapce, |tab| {
        tab.common.window_common.ime_allowed.get_untracked()
    })
}

pub fn an_input_method_is_off_in_an_editor_in_review_and_on_in_a_field() {
    let mut lapce = start(repository());
    open_confirmed(&mut lapce, "a.rs");
    assert!(takes_an_input_method(&lapce));
    turn_on(&mut lapce);
    assert!(!takes_an_input_method(&lapce), "in review");
    lapce.press_command_key("f", &[]);
    lapce.settle();
    assert!(takes_an_input_method(&lapce), "in the field of Find");
    lapce.press_key("Escape", &[]);
    lapce.settle();
    assert!(!takes_an_input_method(&lapce), "in the editor again");
    press_the_key(&mut lapce);
    assert!(!is_on(&lapce));
    assert!(takes_an_input_method(&lapce), "with review off again");
}

pub fn an_input_method_is_on_in_a_terminal_in_review() {
    let mut lapce = start(repository());
    open_confirmed(&mut lapce, "a.rs");
    turn_on(&mut lapce);
    lapce.click_at(900.0, 750.0);
    lapce.settle();
    assert_eq!(lapce_focus(&lapce), Focus::Panel(PanelKind::Terminal));
    assert!(takes_an_input_method(&lapce), "in the terminal");
    let set_mode = |lapce: &mut Lapce, mode| {
        with_first_tab(lapce, move |tab| {
            let tab = tab.terminal.active_tab(false).unwrap();
            let terminal = tab.active_terminal(false).unwrap();
            terminal.mode.set(mode);
        });
        lapce.settle();
    };
    set_mode(&mut lapce, Mode::Normal);
    assert!(!takes_an_input_method(&lapce), "in its normal mode");
    set_mode(&mut lapce, Mode::Terminal);
    assert!(takes_an_input_method(&lapce), "in its own mode again");
    lapce.focus_editor();
    lapce.settle();
    assert!(!takes_an_input_method(&lapce), "in the editor again");
}

pub fn an_input_method_is_off_in_old_text() {
    let mut lapce = start(repository());
    open_changes(&mut lapce, "a.rs");
    both_sides_come(&mut lapce);
    press_in_side(&mut lapce, true);
    assert!(takes_an_input_method(&lapce), "the file");
    press_in_side(&mut lapce, false);
    assert!(!takes_an_input_method(&lapce), "its old text");
    press_in_side(&mut lapce, true);
    assert!(takes_an_input_method(&lapce), "the file again");
}

pub fn an_input_method_is_off_in_a_deleted_file_until_it_is_back() {
    let mut lapce = start(repository());
    let gone = lapce.fixture.workspace().join("gone.txt");
    let text = std::fs::read_to_string(&gone).unwrap();
    std::fs::remove_file(&gone).unwrap();
    open_changes(&mut lapce, "gone.txt");
    both_sides_come(&mut lapce);
    press_in_side(&mut lapce, true);
    assert_eq!(note(&lapce), Some(ReadOnly::Deleted));
    assert!(!takes_an_input_method(&lapce));
    std::fs::write(&gone, text).unwrap();
    lapce.wait_until_app("an input method", takes_an_input_method);
}

pub fn the_menu_of_a_changed_file_discards_nothing_in_review() {
    let mut lapce = start(repository());
    lapce.open_source_control();
    lapce.wait_for("a.rs", |o| has_node(o, "ListBoxOption \"a.rs\""));
    let is_enabled = |lapce: &mut Lapce| {
        let (x, y, w, h) = lapce.node_bounds("ListBoxOption \"a.rs\"");
        lapce.click_at_with("secondary", x + w / 2.0, y + h / 2.0);
        lapce.settle();
        lapce.with_headless(|lapce| {
            use floem::menu::items::MenuItemKind;
            let window = lapce.app.windows()[0];
            let menu = lapce.app.context_menu(window).expect("a menu");
            let items = menu.items();
            let MenuItemKind::MenuItem(item) = &items[0] else {
                panic!("no item")
            };
            assert_eq!(item.text(), "Discard Changes");
            item.is_enabled()
        })
    };
    assert!(is_enabled(&mut lapce));
    lapce.focus_editor();
    turn_on(&mut lapce);
    if in_front(&lapce) != Some(PanelKind::SourceControl) {
        lapce.open_source_control();
    }
    lapce.settle();
    assert!(!is_enabled(&mut lapce));
}

pub fn the_focus_goes_to_the_editors_when_its_panel_closes() {
    let mut lapce = start(repository());
    lapce.click_panel_switcher("File Explorer");
    lapce.settle();
    assert_eq!(in_front(&lapce), None);
    press_the_button(&mut lapce);
    with_first_tab(&mut lapce, |tab| {
        tab.common.focus.set(Focus::Panel(PanelKind::Review));
    });
    press_the_button(&mut lapce);
    assert_eq!(
        (in_front(&lapce), lapce_focus(&lapce)),
        (None, Focus::Workbench)
    );
}

/// From a panel that Review takes the place of. No other focus moves.
pub fn review_has_the_keys_of_the_panel_that_it_covers() {
    let mut lapce = start(crate::review_files::files(&["a.txt", "b.txt"], &[]));
    open_confirmed(&mut lapce, "a.txt");
    let show = |lapce: &mut Lapce, kind| {
        with_first_tab(lapce, move |tab| tab.show_panel(kind));
        lapce.settle();
    };
    let review = Focus::Panel(PanelKind::Review);
    let turn_on = [press_the_key, press_the_button];
    for kind in [PanelKind::FileExplorer, PanelKind::Branches] {
        for turn_on in turn_on {
            show(&mut lapce, kind);
            turn_on(&mut lapce);
            assert!(is_on(&lapce), "from {kind:?}");
            assert_eq!(lapce_focus(&lapce), review, "from {kind:?}");
            crate::review_files::wait_for_the_answer(&mut lapce);
            lapce.press_key("End", &[]);
            crate::review_files::wait_for_kind(&mut lapce, "b.txt", true);
            lapce.press_key("Home", &[]);
            crate::review_files::wait_for_kind(&mut lapce, "a.txt", true);
            press_the_button(&mut lapce);
            let after = (in_front(&lapce), lapce_focus(&lapce));
            assert_eq!(after, (Some(kind), Focus::Panel(kind)), "given back");
        }
    }
    // One who has gone to Review from the text goes back there.
    show(&mut lapce, PanelKind::FileExplorer);
    lapce.focus_editor();
    press_the_button(&mut lapce);
    show(&mut lapce, PanelKind::Review);
    press_the_button(&mut lapce);
    let explorer = Some(PanelKind::FileExplorer);
    let after = (in_front(&lapce), lapce_focus(&lapce));
    assert_eq!(after, (explorer, Focus::Workbench));

    show(&mut lapce, PanelKind::Terminal);
    press_the_button(&mut lapce);
    let terminal = Focus::Panel(PanelKind::Terminal);
    assert_eq!((is_on(&lapce), lapce_focus(&lapce)), (true, terminal));
    press_the_button(&mut lapce);
    lapce.focus_editor();
    press_the_key(&mut lapce);
    let editor = Focus::Workbench;
    assert_eq!((is_on(&lapce), lapce_focus(&lapce)), (true, editor));
}

/// Its line ending is not one to change.
pub fn the_status_bar_tells_the_place_in_the_old_text() {
    let mut lapce = start(repository());
    open_changes(&mut lapce, "a.rs");
    both_sides_come(&mut lapce);
    for is_in_review in [false, true] {
        if is_in_review {
            turn_on(&mut lapce);
        }
        press_in_side(&mut lapce, true);
        press_in_side(&mut lapce, false);
        lapce.press_key("ArrowDown", &[]);
        lapce.settle();
        let outline = lapce.snapshot();
        for words in ["Ln 2, Col ", "LF\"", "Rust\""] {
            let label = format!("Label value=\"{words}");
            assert!(has_node(&outline, &label), "{words}: {outline}");
        }
        send(&mut lapce, LapceWorkbenchCommand::ChangeFileLineEnding);
        lapce.settle();
        assert_eq!(note(&lapce), Some(ReadOnly::Old));
        assert_eq!(lapce_focus(&lapce), Focus::Workbench);
    }
    // A press of the place goes to a line of the old text.
    lapce.click_node("Label value=\"Ln 2, Col ");
    lapce.settle();
    lapce.type_keys("1");
    lapce.settle();
    let previewed = read_first_tab(&lapce, |tab| {
        let left = tab.main_split.active_diff().unwrap().left;
        let preview = &tab.palette.preview_editor;
        let offset = preview.cursor().with_untracked(|cursor| cursor.offset());
        std::rc::Rc::ptr_eq(&preview.doc(), &left.doc())
            .then(|| preview.editor.line_of_offset(offset))
    });
    assert_eq!(previewed, Some(0), "the old text at its first line");
    lapce.press_key("Enter", &[]);
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(has_node(&outline, "Label value=\"Ln 1, Col "), "{outline}");
    let is_old = read_first_tab(&lapce, |tab| {
        let left = tab.main_split.active_diff().unwrap().left.id();
        active(tab).id() == left
    });
    assert!(is_old);

    // It has nothing to do with the text, and works once review is off.
    send(&mut lapce, LapceWorkbenchCommand::NewFile);
    lapce.settle();
    assert_eq!(note(&lapce), Some(ReadOnly::InReview));
    assert!(has_node(&lapce.snapshot(), "Button \"Turn Off\""));
}

/// Its difference looks as that of a deleted file does.
pub fn an_emptied_file_can_be_typed_in_beside_its_old_text() {
    let mut lapce = start(repository());
    let folder = lapce.fixture.workspace().to_path_buf();
    std::fs::write(folder.join("gone.txt"), "").unwrap();
    open_changes(&mut lapce, "gone.txt");
    both_sides_come(&mut lapce);
    press_in_side(&mut lapce, true);
    assert_eq!(note(&lapce), None);
    assert_eq!(lapce.document_text("gone.txt").as_deref(), Some("x"));
}

/// However often it is said.
pub fn a_command_that_would_edit_beside_the_text_says_so_in_one_box() {
    let mut lapce = start(crate::review_files::files(&["a.txt"], &[]));
    turn_on(&mut lapce);
    read_first_tab(&lapce, |tab| {
        tab.common.focus.set(Focus::Panel(PanelKind::FileExplorer));
    });
    lapce.settle();
    for _ in 0..3 {
        with_first_tab(&mut lapce, |tab| {
            let commands = tab.common.internal_command;
            commands.send(InternalCommand::RefuseEdit);
        });
        lapce.settle();
        assert_eq!(crate::tests::messages(&lapce), [ReadOnly::InReview.words()]);
    }
}
