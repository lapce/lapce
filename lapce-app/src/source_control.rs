use std::{path::PathBuf, rc::Rc};

use floem::{
    reactive::{RwSignal, Scope, SignalGet, SignalTrack, SignalUpdate, SignalWith},
    ui_events::keyboard::Modifiers,
};
use indexmap::IndexMap;
use lapce_core::mode::Mode;
use lapce_rpc::{RpcError, proxy::ProxyResponse, source_control::FileDiff};

use crate::{
    command::CommandExecuted,
    keypress::{KeyPressFocus, condition::Condition},
    text_field::Composed,
    window_tab::CommonData,
};

#[derive(Clone, Debug)]
pub struct SourceControlData {
    // VCS modified files & whether they should be included in the next commit
    pub file_diffs: RwSignal<IndexMap<PathBuf, (FileDiff, bool)>>,
    pub branch: RwSignal<String>,
    pub branches: RwSignal<im::Vector<String>>,
    pub tags: RwSignal<im::Vector<String>>,
    pub is_merging: RwSignal<bool>,
    /// The text of the field for the commit's message.
    pub message: RwSignal<String>,
    /// What an input method composes in that field.
    pub composed: Composed,
    /// Whether a commit is on its way that git has not answered.
    committing: RwSignal<bool>,
    pub common: Rc<CommonData>,
}

impl KeyPressFocus for SourceControlData {
    fn get_mode(&self) -> Mode {
        Mode::Insert
    }

    fn check_condition(&self, condition: Condition) -> bool {
        matches!(
            condition,
            Condition::PanelFocus | Condition::SourceControlFocus
        )
    }

    fn run_command(
        &self,
        _command: &crate::command::LapceCommand,
        _count: Option<usize>,
        _mods: Modifiers,
    ) -> CommandExecuted {
        CommandExecuted::No
    }

    fn receive_char(&self, _c: &str) {}

    fn takes_text(&self) -> bool {
        false
    }
}

impl SourceControlData {
    pub fn new(cx: Scope, common: Rc<CommonData>) -> Self {
        Self {
            file_diffs: cx.create_rw_signal(IndexMap::new()),
            branch: cx.create_rw_signal("".to_string()),
            branches: cx.create_rw_signal(im::Vector::new()),
            tags: cx.create_rw_signal(im::Vector::new()),
            is_merging: cx.create_rw_signal(false),
            message: cx.create_rw_signal(String::new()),
            composed: Composed::new(cx),
            committing: cx.create_rw_signal(false),
            common,
        }
    }

    /// The message with what is composed in it, untracked.
    pub fn message_to_keep(&self) -> String {
        self.composed.put_in(self.message.get_untracked())
    }

    /// Whether a commit message is begun, tracked.
    pub fn has_message(&self) -> bool {
        self.message.track();
        !self.message_to_keep().trim().is_empty()
    }

    /// Commits the ticked files. The message stays in its field until git has made the commit.
    pub fn commit(&self) {
        if self.committing.get_untracked() {
            return;
        }
        let diffs: Vec<FileDiff> = self.file_diffs.with_untracked(|file_diffs| {
            file_diffs
                .iter()
                .filter_map(
                    |(_, (diff, checked))| {
                        if *checked { Some(diff) } else { None }
                    },
                )
                .cloned()
                .collect()
        });
        if diffs.is_empty()
            && !(self.is_merging.get_untracked()
                && self.file_diffs.with_untracked(|files| files.is_empty()))
        {
            return;
        }

        let field = self.message;
        let text = field.get_untracked();
        let message = text.trim().to_string();
        if message.is_empty() {
            return;
        }

        let committing = self.committing;
        committing.set(true);
        let send = self.common.scope.create_sender(
            move |result: Result<ProxyResponse, RpcError>| {
                committing.set(false);
                if result.is_err() {
                    return;
                }
                // What was typed since stays, and where the text itself was changed, all of it.
                let mut now = field.get_untracked();
                if let Some(start) = now.find(&text) {
                    now.replace_range(start..start + text.len(), "");
                    field.set(now);
                }
            },
        );
        self.common.proxy.git_commit(message, diffs, send);
    }
}
