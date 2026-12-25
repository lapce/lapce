use std::{path::PathBuf, rc::Rc};

use floem::{
    reactive::{RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
    ui_events::keyboard::Modifiers,
};
use indexmap::IndexMap;
use lapce_core::{
    cursor::CursorAffinity, editor::EditType, mode::Mode, selection::Selection,
};
use lapce_rpc::{RpcError, proxy::ProxyResponse, source_control::FileDiff};

use crate::{
    command::{CommandExecuted, CommandKind},
    editor::EditorData,
    keypress::{KeyPressFocus, condition::Condition},
    main_split::Editors,
    window_tab::CommonData,
};

#[derive(Clone, Debug)]
pub struct SourceControlData {
    // VCS modified files & whether they should be included in the next commit
    pub file_diffs: RwSignal<IndexMap<PathBuf, (FileDiff, bool)>>,
    pub branch: RwSignal<String>,
    pub branches: RwSignal<im::Vector<String>>,
    pub tags: RwSignal<im::Vector<String>>,
    pub editor: EditorData,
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
        command: &crate::command::LapceCommand,
        count: Option<usize>,
        mods: Modifiers,
    ) -> CommandExecuted {
        match &command.kind {
            CommandKind::Edit(_)
            | CommandKind::Move(_)
            | CommandKind::MultiSelection(_) => {
                self.editor.run_command(command, count, mods)
            }
            _ => CommandExecuted::No,
        }
    }

    fn receive_char(&self, c: &str) {
        self.editor.receive_char(c);
    }

    fn ime_preedit(&self, text: &str, cursor: Option<(usize, usize)>) {
        self.editor.ime_preedit(text, cursor);
    }

    fn ime_commit(&self, text: &str) {
        self.editor.ime_commit(text);
    }
}

impl SourceControlData {
    pub fn new(cx: Scope, editors: Editors, common: Rc<CommonData>) -> Self {
        Self {
            file_diffs: cx.create_rw_signal(IndexMap::new()),
            branch: cx.create_rw_signal("".to_string()),
            branches: cx.create_rw_signal(im::Vector::new()),
            tags: cx.create_rw_signal(im::Vector::new()),
            editor: editors.make_local(cx, common.clone()),
            committing: cx.create_rw_signal(false),
            common,
        }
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
        if diffs.is_empty() {
            return;
        }

        let doc = self.editor.doc();
        let text = doc.buffer.with_untracked(|buffer| buffer.to_string());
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
                let now = doc.buffer.with_untracked(|buffer| buffer.to_string());
                if let Some(start) = now.find(&text) {
                    let sent = Selection::region(
                        start,
                        start + text.len(),
                        CursorAffinity::Backward,
                    );
                    doc.do_raw_edit(&[(sent, "")], EditType::Delete);
                }
            },
        );
        self.common.proxy.git_commit(message, diffs, send);
    }
}
