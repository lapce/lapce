//! Restarting Lapce as its new version: what is asked and said around the steps of [`update`].

use std::sync::Arc;

use floem::{
    Application,
    reactive::{RwSignal, Scope, SignalGet, SignalUpdate},
};
use lapce_core::meta;
use lsp_types::{MessageType, ShowMessageParams};

use crate::{
    app::AppData,
    quit::{Leave, Words},
    update::{self, Failure, Ready, ReleaseInfo},
};

const RESTART: Words = Words {
    title: "Update",
    without_saving: "Restart Without Saving",
    kept: "Lapce restarts to finish the update. What you don't save is there again afterwards.",
    lost: "Lapce restarts to finish the update. What you don't save will be lost.",
    enter_saves: false,
    cancelled: Some("The update was cancelled."),
};

/// Lapce updates as long as this is there.
struct Updating(RwSignal<bool>);

impl Drop for Updating {
    fn drop(&mut self) {
        self.0.try_update(|is_updating| *is_updating = false);
    }
}

impl AppData {
    /// Gets the new version ready while Lapce goes on, asks about unsaved text as quitting does, and
    /// starts the new version in place of this one.
    pub fn restart_to_update(&self) {
        let release = self.latest_release.get_untracked();
        let is_new = |release: &ReleaseInfo| release.version != meta::VERSION;
        if !release.as_ref().as_ref().is_some_and(is_new)
            || self.is_updating.get_untracked()
        {
            return;
        }
        self.is_updating.set(true);
        let updating = Updating(self.is_updating);
        let app = self.clone();
        let send = Scope::new().create_sender(move |ready| match ready {
            Ok(ready) => app.restart_as(ready, updating),
            Err(failure) => app.say_that_it_stays(&failure),
        });
        let latest = self.latest_release;
        let tell = Scope::new()
            .create_sender(move |release| latest.set(Arc::new(Some(release))));
        let get_ready = std::thread::Builder::new().name("Update".to_owned());
        let started = get_ready.spawn(move || send(update::get_ready(tell)));
        if let Err(err) = started {
            tracing::error!("No thread for the update: {err}");
        }
    }

    fn restart_as(&self, ready: Ready, updating: Updating) {
        let app = self.clone();
        let leave = Leave::new(RESTART, move || {
            let _updating = updating;
            match ready.replace() {
                Ok(()) => Application::quit(),
                Err(failure) => app.say_that_it_stays(&failure),
            }
        });
        // It was asked for a while ago, and would take the keys that are meant for a text.
        let app = self.clone();
        self.typing.once_over(move || app.leave(leave));
    }

    /// Says why Lapce is not updated.
    fn say_that_it_stays(&self, failure: &Failure) {
        tracing::error!("Lapce is not updated: {failure}");
        let Some(tab) = self.active_window_tab() else {
            return;
        };
        if let Failure::IsLatest = failure {
            let typ = MessageType::INFO;
            let message = failure.to_string();
            tab.show_message(RESTART.title, &ShowMessageParams { typ, message });
            return;
        }
        let message = format!("{failure}\nLapce {} stays as it is.", meta::VERSION);
        tab.common.show_error(RESTART.title, message);
    }
}
