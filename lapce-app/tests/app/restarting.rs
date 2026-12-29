//! What Lapce asks and says as it restarts as its new version.

use std::{sync::Arc, time::Duration};

use floem::reactive::{SignalGet, SignalUpdate};
use lapce_app::{
    command::LapceWorkbenchCommand,
    update::{ReleaseInfo, testing},
};
use winit::event::{Ime, WindowEvent};

use crate::{
    driver::{Fixture, Lapce, has_node},
    quit::{
        answer, assert_question, ended, name_the_untitled, quit, second_window,
        wait_ended,
    },
    tests::{
        assert_nothing_asked, editors_on, give_answer, messages, on_disk,
        open_an_untitled_file, open_confirmed, pass_time, replace_with_a_folder,
        restart, two_files, type_unsaved, with_first_tab,
    },
    updating::{
        Installed, LATEST, NEW, OLD, REFUSAL, Server, kinds, release, version_of,
    },
};

/// Lapce with a release to update to, as if it was the stand-in at `installed`.
struct Updated {
    lapce: Lapce,
    installed: Installed,
    server: Server,
}

/// So long after the last key nobody types.
const PAUSE: Duration = Duration::from_secs(1);

const CANCELLED: &str = "The update was cancelled.";

const WITHOUT: &str = "Restart Without Saving";
const RESTART_KEPT: &str = "Lapce restarts to finish the update. What you don't save is there again afterwards.";

impl Updated {
    fn start(fixture: Fixture) -> Updated {
        let installed = Installed::new(*kinds().last().unwrap());
        let place = Some(installed.place());
        testing::run_as(installed.program(), place, Vec::new());
        let server = Server::start(&installed.path().join("release"), false);
        let lapce = Lapce::start(fixture.with_network());
        testing::release_from(format!("{}/{LATEST}", server.url));
        // What was heard of an hour ago, and is gone.
        let release = ReleaseInfo {
            tag_name: "nightly".to_string(),
            target_commitish: "0123456789".to_string(),
            assets: Vec::new(),
            version: "1.5.0".to_string(),
        };
        lapce.with_app(move |app| app.latest_release.set(Arc::new(Some(release))));
        Updated {
            lapce,
            installed,
            server,
        }
    }

    fn with_unsaved_text() -> Updated {
        let mut updated = Updated::start(two_files());
        open_confirmed(&mut updated.lapce, "a.txt");
        type_unsaved(&mut updated.lapce, "MINE ");
        updated
    }

    /// Asks for the update as the command does.
    fn ask(&self) {
        self.lapce.with_app(|app| {
            let tab = app.active_window_tab().expect("a window tab");
            let command = tab.common.workbench_command;
            command.send(LapceWorkbenchCommand::RestartToUpdate);
        });
    }

    /// Asks for the update and waits until it is ready.
    fn ask_and_wait(&mut self, what: &str, done: impl Fn(&Lapce) -> bool) {
        self.ask();
        self.wait_for(what, done);
    }

    #[track_caller]
    fn wait_for(&mut self, what: &str, done: impl Fn(&Lapce) -> bool) {
        self.lapce.wait_until_app(what, |lapce| {
            // The end of the text is typing too, and the clock stands still.
            lapce.with_headless(|lapce| lapce.app.advance_clock(PAUSE));
            done(lapce)
        });
    }

    /// Asks for the update and waits until it is ready and waits for a pause in the typing.
    #[track_caller]
    fn ask_while_typing(&mut self) {
        self.lapce.press_key("ArrowRight", &[]);
        self.ask();
        self.lapce.wait_until_app("a ready update", |lapce| {
            lapce.with_app(|app| app.typing.is_waited_for())
        });
    }

    #[track_caller]
    fn assert_it_waits(&mut self) {
        self.lapce.settle();
        assert_nothing_asked(&mut self.lapce);
        assert!(!ended(&self.lapce));
        assert!(self.is_updating());
        assert_eq!(version_of(&self.installed.program()), OLD);
    }

    /// A key each 0.3 s for longer than the pause lasts, up to just before its end.
    #[track_caller]
    fn type_on(&mut self) {
        for _ in 0..5 {
            pass_time(&mut self.lapce, 300);
            self.assert_it_waits();
            self.lapce.press_key("ArrowRight", &[]);
        }
        pass_time(&mut self.lapce, 900);
        self.assert_it_waits();
    }

    #[track_caller]
    fn ask_and_wait_for_the_question(&mut self) {
        self.ask_and_wait("the question", is_asked);
    }

    fn is_updating(&self) -> bool {
        self.lapce.with_app(|app| app.is_updating.get_untracked())
    }

    /// Asserts that Lapce goes on as it was, and can be asked again.
    #[track_caller]
    fn assert_it_stays(&mut self) {
        self.lapce.settle();
        assert!(!ended(&self.lapce));
        assert!(!self.is_updating());
        assert_eq!(version_of(&self.installed.program()), OLD);
        assert!(self.installed.is_alone());
    }

    #[track_caller]
    fn assert_it_restarts(&mut self) {
        wait_ended(&mut self.lapce);
        assert_eq!(version_of(&self.installed.program()), NEW);
    }
}

fn is_asked(lapce: &Lapce) -> bool {
    lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        let mut tabs = windows.values().flat_map(|w| w.window_tabs.get_untracked());
        tabs.any(|(_, tab)| tab.alert_data.active.get_untracked())
    })
}

pub fn an_update_with_nothing_unsaved_asks_nothing() {
    let mut updated = Updated::start(two_files());
    open_confirmed(&mut updated.lapce, "a.txt");
    updated.ask_and_wait("Lapce ends", ended);
    updated.assert_it_restarts();
    let lapce = restart(updated.lapce);
    assert_eq!(editors_on(&lapce, "a.txt").len(), 1, "the tab is back");
}

pub fn an_update_that_is_cancelled_changes_nothing_and_can_be_asked_for_again() {
    let mut updated = Updated::with_unsaved_text();
    updated.ask_and_wait_for_the_question();
    assert_question(&updated.lapce, "a.txt", RESTART_KEPT);
    let outline = updated.lapce.snapshot();
    assert!(has_node(&outline, &format!("Label value=\"{WITHOUT}\"")));
    assert!(!outline.contains("Quit Without Saving"), "{outline}");
    assert!(updated.is_updating());
    give_answer(&mut updated.lapce, "Cancel");
    assert_nothing_asked(&mut updated.lapce);
    updated.assert_it_stays();
    assert_eq!(messages(&updated.lapce), [CANCELLED]);
    updated.ask_and_wait_for_the_question();
    // Escape can have been meant for the text.
    updated.lapce.press_key("Escape", &[]);
    assert_nothing_asked(&mut updated.lapce);
    updated.assert_it_stays();
    assert_eq!(messages(&updated.lapce), [CANCELLED, CANCELLED]);
    updated.ask_and_wait_for_the_question();
    answer(&updated.lapce, WITHOUT);
    updated.assert_it_restarts();
}

pub fn an_update_can_save_the_file() {
    let mut updated = Updated::with_unsaved_text();
    updated.ask_and_wait_for_the_question();
    answer(&updated.lapce, "Save");
    updated.assert_it_restarts();
    let text = on_disk(&updated.lapce, "a.txt");
    assert_eq!(text.as_deref(), Some("MINE alpha\n"));
}

pub fn an_update_without_saving_keeps_the_text_for_the_new_version() {
    let mut updated = Updated::with_unsaved_text();
    updated.ask_and_wait_for_the_question();
    answer(&updated.lapce, WITHOUT);
    updated.assert_it_restarts();
    let lapce = restart(updated.lapce);
    assert_eq!(on_disk(&lapce, "a.txt").as_deref(), Some("alpha\n"));
    assert_eq!(editors_on(&lapce, "a.txt")[0].text, "MINE alpha\n");
}

pub fn an_update_ends_when_a_save_fails() {
    let mut updated = Updated::with_unsaved_text();
    replace_with_a_folder(&mut updated.lapce, "a.txt");
    updated.ask_and_wait_for_the_question();
    answer(&updated.lapce, "Save");
    updated
        .lapce
        .wait_until_app("a message", |lapce| !messages(lapce).is_empty());
    assert!(messages(&updated.lapce)[0].contains("Can't save"));
    updated.assert_it_stays();
}

pub fn an_update_ends_when_an_untitled_file_gets_no_name() {
    let mut updated = Updated::start(two_files());
    open_an_untitled_file(&mut updated.lapce);
    updated.lapce.focus_editor();
    updated.lapce.type_text("NEW");
    updated.ask_and_wait_for_the_question();
    name_the_untitled(&updated.lapce, None);
    let said = messages(&updated.lapce);
    assert_eq!(said, ["Lapce stays open, Untitled-1 is not saved"]);
    updated.assert_it_stays();
}

pub fn an_update_asks_about_the_files_of_two_windows() {
    let fixture = two_files().file("other/c.txt", "gamma\n");
    let mut updated = Updated::start(fixture);
    open_confirmed(&mut updated.lapce, "a.txt");
    type_unsaved(&mut updated.lapce, "MINE ");
    second_window(&mut updated.lapce, "other", "c.txt");
    updated.ask_and_wait_for_the_question();
    let message = format!("a.txt\nc.txt\n\n{RESTART_KEPT}");
    assert_question(&updated.lapce, "2 files", &message);
    answer(&updated.lapce, "Save All");
    updated.assert_it_restarts();
    let saved = |name| on_disk(&updated.lapce, name).unwrap();
    assert_eq!(saved("a.txt"), "MINE alpha\n");
    assert_eq!(saved("other/c.txt"), "OURS gamma\n");
}

pub fn two_windows_that_ask_for_the_update_get_one() {
    let fixture = two_files().file("other/c.txt", "gamma\n");
    let mut updated = Updated::start(fixture);
    second_window(&mut updated.lapce, "other", "c.txt");
    let held = Arc::clone(&updated.server.holds);
    let hold = held.lock().unwrap();
    updated.lapce.with_app(|app| {
        for window in app.windows.get_untracked().values() {
            let tab = window.active_window_tab().unwrap();
            assert!(!tab.common.window_common.is_updating.get_untracked());
        }
        for window in app.windows.get_untracked().values() {
            let tab = window.active_window_tab().unwrap();
            let command = tab.common.workbench_command;
            command.send(LapceWorkbenchCommand::RestartToUpdate);
            assert!(tab.common.window_common.is_updating.get_untracked());
        }
    });
    drop(hold);
    updated.lapce.wait_until_app("the question", |lapce| {
        lapce.with_app(|app| {
            let windows = app.windows.get_untracked();
            windows.values().any(|window| {
                let tab = window.active_window_tab().unwrap();
                tab.alert_data.active.get_untracked()
            })
        })
    });
    // The release and its file.
    assert_eq!(updated.server.asked().len(), 2);
    assert_question(&updated.lapce, "c.txt", RESTART_KEPT);
}

pub fn the_updates_question_waits_for_a_pause_in_the_typing() {
    let mut updated = Updated::with_unsaved_text();
    updated.ask_while_typing();
    updated.type_on();
    pass_time(&mut updated.lapce, 100);
    assert_question(&updated.lapce, "a.txt", RESTART_KEPT);
    // It comes once.
    updated.lapce.press_key("Escape", &[]);
    pass_time(&mut updated.lapce, 5000);
    assert_nothing_asked(&mut updated.lapce);
    updated.assert_it_stays();
}

/// As from dictation or the window of emoji, with no key and no composition.
pub fn a_text_that_comes_by_itself_is_typing() {
    let mut updated = Updated::with_unsaved_text();
    updated.ask_while_typing();
    for _ in 0..3 {
        pass_time(&mut updated.lapce, 900);
        updated.assert_it_waits();
        updated.lapce.send_ime(Ime::Commit("🙂".to_string()));
    }
    pass_time(&mut updated.lapce, 900);
    updated.assert_it_waits();
    pass_time(&mut updated.lapce, 100);
    assert_question(&updated.lapce, "a.txt", RESTART_KEPT);
}

pub fn a_restart_that_asks_nothing_waits_for_a_pause_in_the_typing() {
    let mut updated = Updated::start(two_files());
    open_confirmed(&mut updated.lapce, "a.txt");
    updated.ask_while_typing();
    updated.type_on();
    updated
        .lapce
        .with_headless(|lapce| lapce.app.advance_clock(PAUSE / 10));
    updated.assert_it_restarts();
}

/// However long one looks for the right word.
pub fn an_update_waits_for_the_end_of_a_composition() {
    let mut updated = Updated::with_unsaved_text();
    let text = Ime::Preedit("ni".to_string(), Some((2, 2)));
    updated.lapce.send_ime(text.clone());
    updated.ask_while_typing();
    pass_time(&mut updated.lapce, 5000);
    updated.assert_it_waits();
    updated.lapce.send_ime(Ime::Preedit(String::new(), None));
    updated.lapce.send_ime(Ime::Commit("你".to_string()));
    pass_time(&mut updated.lapce, 900);
    updated.assert_it_waits();
    pass_time(&mut updated.lapce, 100);
    assert_question(&updated.lapce, "a.txt", RESTART_KEPT);
    give_answer(&mut updated.lapce, "Cancel");

    // One that is given up gives no text.
    updated.lapce.send_ime(text);
    updated.ask_while_typing();
    pass_time(&mut updated.lapce, 5000);
    updated.assert_it_waits();
    updated.lapce.send_ime(Ime::Preedit(String::new(), None));
    pass_time(&mut updated.lapce, 1000);
    assert_question(&updated.lapce, "a.txt", RESTART_KEPT);
}

/// The system does not say then that the composition is over.
#[track_caller]
fn assert_it_ends_a_composition(event: WindowEvent, files: &str, message: &str) {
    let fixture = two_files().file("other/c.txt", "gamma\n");
    let mut updated = Updated::start(fixture);
    open_confirmed(&mut updated.lapce, "a.txt");
    updated.lapce.focus_editor();
    second_window(&mut updated.lapce, "other", "c.txt");
    let text = Ime::Preedit("ni".to_string(), Some((2, 2)));
    updated.lapce.send_ime(text);
    updated.ask_while_typing();
    pass_time(&mut updated.lapce, 5000);
    updated.assert_it_waits();
    updated.lapce.with_headless(move |lapce| {
        let window = lapce.app.windows()[0];
        lapce.app.send_window_event(window, event);
    });
    updated.wait_for("the question", is_asked);
    assert_question(&updated.lapce, files, message);
}

pub fn a_composition_ends_as_its_window_loses_the_focus() {
    // The letters are text of its file then.
    let message = format!("a.txt\nc.txt\n\n{RESTART_KEPT}");
    assert_it_ends_a_composition(WindowEvent::Focused(false), "2 files", &message);
}

pub fn a_composition_ends_as_its_window_closes() {
    assert_it_ends_a_composition(WindowEvent::CloseRequested, "c.txt", RESTART_KEPT);
}

/// With no word but that: no empty text comes before it.
pub fn a_composition_ends_as_input_methods_are_turned_off() {
    let mut updated = Updated::with_unsaved_text();
    for moves_the_focus in [false, true] {
        let text = Ime::Preedit("ni".to_string(), Some((2, 2)));
        updated.lapce.send_ime(text);
        updated.ask_while_typing();
        if moves_the_focus {
            updated.lapce.press_command_key("f", &[]);
        }
        pass_time(&mut updated.lapce, 5000);
        updated.assert_it_waits();
        updated.lapce.send_ime(Ime::Disabled);
        pass_time(&mut updated.lapce, 1000);
        assert_question(&updated.lapce, "a.txt", RESTART_KEPT);
        give_answer(&mut updated.lapce, "Cancel");
        updated.lapce.focus_editor();
    }
}

/// A click that is on its way would give an answer to the update's.
#[track_caller]
fn assert_it_waits_for_the_answer_to(ask: fn(&mut Lapce), answer: &str) {
    let mut updated = Updated::with_unsaved_text();
    updated.ask_while_typing();
    ask(&mut updated.lapce);
    pass_time(&mut updated.lapce, 5000);
    // The second begins with the answer, not with the last look.
    pass_time(&mut updated.lapce, 500);
    let outline = updated.lapce.snapshot();
    assert!(outline.contains(answer), "{outline}");
    assert!(!outline.contains(WITHOUT), "{outline}");
    give_answer(&mut updated.lapce, "Cancel");
    pass_time(&mut updated.lapce, 900);
    updated.assert_it_waits();
    pass_time(&mut updated.lapce, 100);
    assert_question(&updated.lapce, "a.txt", RESTART_KEPT);
}

pub fn an_update_waits_for_the_answer_about_a_tab_that_closes() {
    let close = |lapce: &mut Lapce| {
        with_first_tab(lapce, |tab| {
            tab.main_split.editor_tab_child_close_active();
        })
    };
    assert_it_waits_for_the_answer_to(close, "Don't Save");
}

pub fn an_update_waits_for_the_answer_about_quitting() {
    assert_it_waits_for_the_answer_to(quit, "Quit Without Saving");
}

/// Nobody can answer a question whose window has closed.
pub fn an_update_does_not_wait_for_a_question_that_closed_with_its_window() {
    let fixture = two_files().file("other/c.txt", "gamma\n");
    let mut updated = Updated::start(fixture);
    open_confirmed(&mut updated.lapce, "a.txt");
    type_unsaved(&mut updated.lapce, "MINE ");
    second_window(&mut updated.lapce, "other", "c.txt");
    updated.ask_while_typing();
    quit(&mut updated.lapce);
    updated.wait_for("the question about quitting", is_asked);
    let asked = updated.lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        let asked = windows.values().find(|window| window.is_asked());
        asked.unwrap().window_id
    });
    let left = updated.lapce.with_headless(move |lapce| {
        let is_first = lapce.app.windows()[0] == asked;
        let event = WindowEvent::CloseRequested;
        lapce.app.send_window_event(asked, event);
        if is_first { "c.txt" } else { "a.txt" }
    });
    updated
        .lapce
        .wait_until_app("the question goes", |lapce| !is_asked(lapce));
    updated.wait_for("the question", is_asked);
    assert_question(&updated.lapce, left, RESTART_KEPT);
}

/// The question comes by itself, and Enter can be meant for the text.
pub fn enter_gives_no_answer_to_the_updates_question() {
    let mut updated = Updated::with_unsaved_text();
    updated.ask_and_wait_for_the_question();
    updated.lapce.press_key("Enter", &[]);
    updated.lapce.settle();
    assert_question(&updated.lapce, "a.txt", RESTART_KEPT);
    let saved = on_disk(&updated.lapce, "a.txt").unwrap();
    assert_eq!(saved, "alpha\n");
    assert!(updated.is_updating());
    // On an answer that has the focus it gives that one.
    updated.lapce.press_key("Tab", &[]);
    updated.lapce.press_key_closing_window("Enter", &[]);
    updated.assert_it_restarts();
    let saved = on_disk(&updated.lapce, "a.txt").unwrap();
    assert_eq!(saved, "MINE alpha\n");
}

pub fn an_update_keeps_the_texts_of_a_folder_open_in_two_windows() {
    let mut updated = Updated::with_unsaved_text();
    second_window(&mut updated.lapce, ".", "b.txt");
    updated.ask_and_wait_for_the_question();
    let message = format!("a.txt\nb.txt\n\n{RESTART_KEPT}");
    assert_question(&updated.lapce, "2 files", &message);
}

pub fn quitting_takes_the_place_of_the_updates_question() {
    let mut updated = Updated::with_unsaved_text();
    updated.ask_and_wait_for_the_question();
    quit(&mut updated.lapce);
    let outline = updated.lapce.snapshot();
    assert!(outline.contains("Quit Without Saving"), "{outline}");
    assert!(!outline.contains(WITHOUT), "{outline}");
    updated.assert_it_stays();
    assert!(messages(&updated.lapce).is_empty());
    // The update ended with its question.
    updated.lapce.press_key("Escape", &[]);
    updated.assert_it_stays();
    assert_eq!(messages(&updated.lapce), [CANCELLED]);
    quit(&mut updated.lapce);
    answer(&updated.lapce, "Quit Without Saving");
    wait_ended(&mut updated.lapce);
    assert_eq!(version_of(&updated.installed.program()), OLD);
}

pub fn a_failed_update_says_why_and_lapce_goes_on() {
    let mut updated = Updated::with_unsaved_text();
    let asset = updated.installed.place().asset();
    let folder = updated.installed.path().join("release");
    std::fs::write(folder.join(LATEST), release(&folder, "nightly")).unwrap();
    let path = folder.join(&asset);
    let away = path.with_extension("away");
    std::fs::rename(&path, &away).unwrap();
    updated.ask_and_wait("a message", |lapce| !messages(lapce).is_empty());
    let version = lapce_core::meta::VERSION;
    let expected = format!(
        "The new version can't be downloaded: GitHub answers 404 Not Found.\nLapce {version} stays as it is."
    );
    assert_eq!(messages(&updated.lapce), [expected]);
    updated.assert_it_stays();
    std::fs::rename(&away, &path).unwrap();
    updated.ask_and_wait_for_the_question();
}

pub fn an_update_shows_and_takes_the_release_that_is_there_now() {
    let mut updated = Updated::with_unsaved_text();
    let shown = |updated: &Updated| {
        updated.lapce.with_app(|app| {
            let release = app.latest_release.get_untracked();
            release.as_ref().as_ref().unwrap().version.clone()
        })
    };
    assert_eq!(shown(&updated), "1.5.0");
    updated.ask_and_wait_for_the_question();
    let number = env!("CARGO_PKG_VERSION");
    assert_eq!(shown(&updated), format!("{number}+Nightly.abcdef0"));
}

pub fn an_update_to_the_version_that_runs_says_so() {
    let mut updated = Updated::with_unsaved_text();
    let folder = updated.installed.path().join("release");
    let own = lapce_core::meta::VERSION;
    let told = release(&folder, &format!("v{own}"));
    std::fs::write(folder.join(LATEST), told).unwrap();
    updated.ask_and_wait("a message", |lapce| !messages(lapce).is_empty());
    let expected = format!("Lapce {own} is the latest version already.");
    assert_eq!(messages(&updated.lapce), [expected]);
    let is_error = updated.lapce.with_app(|app| {
        let tab = app.active_window_tab().unwrap();
        let messages = tab.messages.get_untracked();
        messages[0].message.typ == lsp_types::MessageType::ERROR
    });
    assert!(!is_error, "nothing failed");
    updated.assert_it_stays();
    updated.lapce.with_app(move |app| {
        let release = app.latest_release.get_untracked();
        assert_eq!(release.as_ref().as_ref().unwrap().version, own);
    });
}

/// An update that was heard of if `known`, and a GitHub that then answers with `status`.
fn refused(known: bool, status: &str) -> Updated {
    let updated = Updated::with_unsaved_text();
    let release = lapce_app::update::get_latest_release().unwrap();
    let release = Arc::new(known.then_some(release));
    let app = &updated.lapce;
    app.with_app(move |app| app.latest_release.set(release));
    let folder = updated.installed.path().join("release");
    std::fs::write(folder.join(REFUSAL), status).unwrap();
    updated
}

/// Within an hour from now, as the clock of the person shows it.
fn free_again() -> (String, String) {
    let time = chrono::Local::now() + chrono::TimeDelta::minutes(37);
    let time_of = time.timestamp();
    let header = format!("x-ratelimit-remaining: 0\r\nx-ratelimit-reset: {time_of}");
    (header, time.format("%H:%M").to_string())
}

pub fn an_update_goes_on_with_what_is_known_if_github_takes_no_question() {
    let (header, _) = free_again();
    let mut updated = refused(true, &format!("403 Forbidden\r\n{header}"));
    updated.ask_and_wait_for_the_question();
    answer(&updated.lapce, WITHOUT);
    updated.assert_it_restarts();
}

/// There can be a later one since that was heard.
pub fn a_refusal_is_not_taken_for_the_latest_version() {
    let (header, time) = free_again();
    let mut updated = refused(true, &format!("403 Forbidden\r\n{header}"));
    let own = lapce_core::meta::VERSION;
    updated.lapce.with_app(move |app| {
        let known = app.latest_release.get_untracked();
        let mut known = known.as_ref().clone().unwrap();
        known.version = own.to_string();
        app.latest_release.set(Arc::new(Some(known)));
    });
    updated.ask_and_wait("a message", |lapce| !messages(lapce).is_empty());
    let expected = format!(
        "GitHub takes no more questions from this network until {time}. Try again then.\nLapce {own} stays as it is."
    );
    assert_eq!(messages(&updated.lapce), [expected]);
    updated.assert_it_stays();
}

pub fn an_update_to_a_replaced_file_waits_until_github_takes_questions() {
    let (header, time) = free_again();
    let mut updated = refused(true, &format!("403 Forbidden\r\n{header}"));
    let file = updated.installed.place().asset();
    let file = updated.installed.path().join("release").join(file);
    let mut bytes = std::fs::read(&file).unwrap();
    bytes.push(0);
    std::fs::write(&file, bytes).unwrap();
    updated.ask_and_wait("a message", |lapce| !messages(lapce).is_empty());
    let own = lapce_core::meta::VERSION;
    let expected = format!(
        "GitHub takes no more questions from this network until {time}. Try again then.\nLapce {own} stays as it is."
    );
    assert_eq!(messages(&updated.lapce), [expected]);
    updated.assert_it_stays();
}

pub fn an_update_that_nothing_is_known_of_says_that_github_takes_no_question() {
    let mut updated = refused(false, "429 Too Many Requests");
    updated.ask_and_wait("a message", |lapce| !messages(lapce).is_empty());
    let said = messages(&updated.lapce).remove(0);
    let expected =
        "GitHub takes no more questions from this network for now. Try again later.";
    assert_eq!(said.lines().next(), Some(expected));
    updated.assert_it_stays();
}

/// GitHub gives `x-ratelimit-reset` with each answer, and a proxy of a company refuses with none.
pub fn an_update_that_is_refused_for_something_else_says_so() {
    let (header, _) = free_again();
    let header = header.replace("remaining: 0", "remaining: 41");
    let mut updated = refused(false, &format!("403 Forbidden\r\n{header}"));
    updated.ask_and_wait("a message", |lapce| !messages(lapce).is_empty());
    let said = messages(&updated.lapce).remove(0);
    let expected =
        "The new version can't be downloaded: GitHub answers 403 Forbidden.";
    assert_eq!(said.lines().next(), Some(expected));
    updated.assert_it_stays();
}

pub fn an_update_goes_on_with_what_is_known_if_github_is_refused() {
    let mut updated = refused(true, "403 Forbidden");
    updated.ask_and_wait_for_the_question();
    answer(&updated.lapce, WITHOUT);
    updated.assert_it_restarts();
}

/// As for too many questions at a time, whatever is left of the hour's.
pub fn an_update_waits_as_long_as_github_says() {
    let (header, _) = free_again();
    let header = header.replace("remaining: 0", "remaining: 41");
    let before = chrono::Local::now();
    let status = format!("403 Forbidden\r\n{header}\r\nretry-after: 7200");
    let mut updated = refused(false, &status);
    updated.ask_and_wait("a message", |lapce| !messages(lapce).is_empty());
    let said = messages(&updated.lapce).remove(0);
    let after = chrono::Local::now();
    let mut expected = [before, after].map(|time| {
        let time = (time + chrono::TimeDelta::hours(2)).format("%H:%M");
        format!("GitHub takes no more questions from this network until {time}. Try again then.")
    }).into_iter();
    let said = said.lines().next().unwrap();
    assert!(expected.any(|expected| expected == said), "{said}");
    updated.assert_it_stays();
}

/// Where it fails last, everything was put in place.
pub fn an_update_that_fails_after_the_question_says_why() {
    let mut updated = Updated::with_unsaved_text();
    testing::end_at(testing::Step::Put, false);
    updated.ask_and_wait_for_the_question();
    answer(&updated.lapce, WITHOUT);
    updated
        .lapce
        .wait_until_app("a message", |lapce| !messages(lapce).is_empty());
    let said = messages(&updated.lapce).remove(0);
    assert!(said.contains("a test's failure.\nLapce "), "{said}");
    updated.assert_it_stays();
    assert_eq!(editors_on(&updated.lapce, "a.txt")[0].text, "MINE alpha\n");
}
