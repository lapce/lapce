//! A worktree for a branch that has none, once a person has said yes to it.

use std::rc::Rc;

use floem::reactive::{SignalGet, SignalUpdate};
use lapce_rpc::{
    RpcError,
    proxy::ProxyResponse,
    source_control::{ListedWork, MadeWorktree, NewWorktree, WorkId},
};
use lsp_types::{MessageType, ShowMessageParams};

use crate::{alert::AlertButton, command::WindowCommand, window_tab::WindowTabData};

impl WindowTabData {
    /// Asks whether to make one for `work`, whose branch has none.
    pub fn ask_for_worktree(&self, work: &ListedWork) {
        let WorkId::Branch(branch) = work.id.clone() else {
            return;
        };
        if self.all_work.makes_worktree_of(&work.id) {
            return;
        }
        let config = self.common.config.get_untracked();
        let folder = config.core.worktrees_folder.clone();
        let short = work.short.clone();
        let typing = self.common.window_common.typing.clone();
        let presses = typing.presses();
        let tab = self.clone();
        let send = {
            let branch = branch.clone();
            self.scope.create_sender(
                move |result: Result<ProxyResponse, RpcError>| match result {
                    // Enter says yes, which a person who has gone on by now does not mean.
                    Ok(ProxyResponse::PlaceWorktree { new })
                        if typing.presses() == presses =>
                    {
                        tab.ask_at(branch.clone(), &short, new)
                    }
                    Ok(_) => {}
                    Err(err) => tab.tell_of_worktree(&short, err.message),
                },
            )
        };
        self.common.proxy.place_worktree(branch, folder, send);
    }

    fn ask_at(&self, branch: String, short: &str, new: NewWorktree) {
        // One that came meanwhile is not taken away.
        if self.alert_data.active.get_untracked() {
            return;
        }
        let text = format!(
            "The branch gets a folder of its own, {}, which opens in a window tab.",
            new.shown
        );
        let tab = self.clone();
        let of = short.to_string();
        let make = move || {
            tab.alert_data.active.set(false);
            tab.make_worktree(branch.clone(), of.clone(), new.clone());
        };
        self.show_alert(
            format!("Make a worktree for {short}?"),
            text,
            vec![AlertButton {
                text: "Make a Worktree".to_string(),
                action: Rc::new(make),
            }],
        );
        self.alert_data.enter_answers.set(true);
    }

    fn make_worktree(&self, branch: String, short: String, new: NewWorktree) {
        let id = WorkId::Branch(branch.clone());
        if self.all_work.makes_worktree_of(&id) {
            return;
        }
        self.all_work.set_makes_worktree(&id, true);
        let acts = self.common.window_common.typing.acts();
        let tab = self.clone();
        let send = self.scope.create_sender(
            move |result: Result<ProxyResponse, RpcError>| {
                tab.all_work.set_makes_worktree(&id, false);
                match result {
                    Ok(ProxyResponse::MakeWorktree { made }) => {
                        let MadeWorktree { folder, words } = made;
                        let message = words.map(|message| {
                            let typ = MessageType::WARNING;
                            let title = format!("Worktree for {short}");
                            (title, ShowMessageParams { typ, message })
                        });
                        // It does not come in front under a person's hands.
                        if tab.common.window_common.typing.acts() == acts {
                            let commands = tab.common.window_common.window_command;
                            commands.send(WindowCommand::GoToWorkspace {
                                workspace: tab.workspace.with_folder(folder),
                                in_new_window: false,
                                message,
                            });
                        } else if let Some((title, message)) = message {
                            tab.show_message(&title, &message);
                        }
                    }
                    Ok(_) => {}
                    Err(err) => tab.tell_of_worktree(&short, err.message),
                }
            },
        );
        self.common.proxy.make_worktree(branch, new, send);
    }

    fn tell_of_worktree(&self, short: &str, message: String) {
        let title = format!("Can't make a worktree for {short}");
        let typ = MessageType::ERROR;
        self.show_message(&title, &ShowMessageParams { typ, message });
    }
}
