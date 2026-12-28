//! What Lapce asks and says as it restarts as its new version.

use std::sync::Arc;

use floem::reactive::{SignalGet, SignalUpdate};
use lapce_app::{
    command::LapceWorkbenchCommand,
    update::{ReleaseInfo, testing},
};

use crate::{
    driver::{Fixture, Lapce, has_node},
    quit::{
        answer, assert_question, ended, name_the_untitled, quit, second_window,
        wait_ended,
    },
    tests::{
        assert_nothing_asked, editors_on, give_answer, messages, on_disk,
        open_an_untitled_file, open_confirmed, replace_with_a_folder, restart,
        two_files, type_unsaved,
    },
    updating::{Installed, LATEST, NEW, OLD, Server, kinds, release, version_of},
};

/// Lapce with a release to update to, as if it was the stand-in at `installed`.
struct Updated {
    lapce: Lapce,
    installed: Installed,
    server: Server,
}

const WITHOUT: &str = "Restart Without Saving";
const RESTART_KEPT: &str = "Lapce restarts to finish the update. What you don't save is there again afterwards.";
const RESTART_LOST: &str =
    "Lapce restarts to finish the update. What you don't save will be lost.";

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
        self.lapce.wait_until_app(what, done);
    }

    #[track_caller]
    fn ask_and_wait_for_the_question(&mut self) {
        self.ask_and_wait("the question", |lapce| {
            lapce.with_app(|app| {
                let windows = app.windows.get_untracked();
                let mut tabs =
                    windows.values().flat_map(|w| w.window_tabs.get_untracked());
                tabs.any(|(_, tab)| tab.alert_data.active.get_untracked())
            })
        });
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

pub fn an_update_with_nothing_unsaved_asks_nothing() {
    let mut updated = Updated::start(two_files());
    open_confirmed(&mut updated.lapce, "a.txt");
    updated.ask();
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
    updated.ask_and_wait_for_the_question();
    updated.lapce.press_key("Escape", &[]);
    updated.assert_it_stays();
    assert!(messages(&updated.lapce).is_empty());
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
    updated.lapce.press_key("Enter", &[]);
    updated.assert_it_restarts();
    let saved = on_disk(&updated.lapce, "a.txt").unwrap();
    assert_eq!(saved, "MINE alpha\n");
}

pub fn an_update_says_what_is_lost_of_a_folder_open_in_two_windows() {
    let mut updated = Updated::with_unsaved_text();
    second_window(&mut updated.lapce, ".", "b.txt");
    updated.ask_and_wait_for_the_question();
    let message = format!("a.txt\nb.txt\n\n{RESTART_LOST}");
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
