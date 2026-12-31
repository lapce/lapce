//! A worktree for a branch that has none, or for a pull request without a branch here, once a person
//! has said yes to it.

use std::{path::PathBuf, rc::Rc};

use floem::reactive::{SignalGet, SignalUpdate};
use lapce_rpc::{
    RpcError,
    proxy::ProxyResponse,
    source_control::{
        ListedWork, MadeWorktree, NewWorktree, NotMade, PlaceOfWorktree, WorkId,
        WorktreeOf,
    },
};
use lsp_types::{MessageType, ShowMessageParams};

use crate::{
    alert::AlertButton,
    all_work::{PullRequestOfRow, RowId, WorkRow},
    command::WindowCommand,
    window_tab::{MessageAction, WindowTabData},
};

/// What a worktree can be made for.
#[derive(Clone)]
struct Wanted {
    row: RowId,
    of: WorktreeOf,
    /// "review-panel", or "#4147 by mossy".
    name: String,
}

impl Wanted {
    /// None for a worktree without a branch.
    fn of_work(work: &ListedWork) -> Option<Self> {
        let WorkId::Branch(branch) = &work.id else {
            return None;
        };
        Some(Self {
            row: RowId::Work(work.id.clone()),
            of: WorktreeOf::Branch(branch.clone()),
            name: work.short.clone(),
        })
    }

    fn of_pull_request(row: RowId, pr: PullRequestOfRow) -> Option<Self> {
        let RowId::PullRequest(id) = &row else {
            return None;
        };
        if let Some(branch) = pr.branch {
            return Some(Self {
                of: WorktreeOf::Branch(format!("refs/heads/{branch}")),
                row,
                name: branch,
            });
        }
        let author = pr.of.author.as_ref().filter(|_| !pr.is_own);
        let by = author.map(|author| format!(" by {author}"));
        Some(Self {
            name: format!("#{}{}", pr.of.number, by.unwrap_or_default()),
            of: WorktreeOf::PullRequest(id.repository.clone(), Box::new(pr.of)),
            row,
        })
    }
}

impl WindowTabData {
    /// Asks whether to make one for `work`, whose branch has none.
    pub fn ask_for_worktree(&self, work: &ListedWork) {
        if let Some(wanted) = Wanted::of_work(work) {
            self.ask_for(wanted);
        }
    }

    /// Asks whether to make one for the pull request of `row`, whose branch is not here or has no
    /// commits of its own.
    pub fn ask_for_pull_request(&self, row: WorkRow) {
        let wanted = row.pull_request;
        let wanted = wanted.and_then(|pr| Wanted::of_pull_request(row.id, pr));
        if let Some(wanted) = wanted {
            self.ask_for(wanted);
        }
    }

    fn ask_for(&self, wanted: Wanted) {
        if self.all_work.makes_worktree_of(&wanted.row) {
            return;
        }
        let config = self.common.config.get_untracked();
        let folder = config.core.worktrees_folder.clone();
        let of = wanted.of.clone();
        let typing = self.common.window_common.typing.clone();
        let presses = typing.presses();
        let tab = self.clone();
        let send = self.scope.create_sender(
            move |result: Result<ProxyResponse, RpcError>| match result {
                // Enter says yes, which a person who has gone on by now does not mean.
                Ok(ProxyResponse::PlaceWorktree { place })
                    if typing.presses() == presses =>
                {
                    match place {
                        PlaceOfWorktree::New(new) => tab.ask_at(wanted.clone(), new),
                        PlaceOfWorktree::There(folder) => tab.go_to(folder, None),
                    }
                }
                Ok(_) => {}
                Err(err) => tab.tell_of_worktree(&wanted, err.into()),
            },
        );
        self.common.proxy.place_worktree(of, folder, send);
    }

    fn ask_at(&self, wanted: Wanted, new: NewWorktree) {
        // One that came meanwhile is not taken away.
        if self.alert_data.active.get_untracked() {
            return;
        }
        let gets = match wanted.of {
            WorktreeOf::Branch(_) => "The branch gets",
            WorktreeOf::PullRequest(..) => {
                "Its branch is fetched from GitHub and gets"
            }
        };
        let text = format!(
            "{gets} a folder of its own, {}, which opens in a window tab.",
            new.shown
        );
        let title = format!("Make a worktree for {}?", wanted.name);
        let tab = self.clone();
        let make = move || {
            tab.alert_data.active.set(false);
            tab.make_worktree(wanted.clone(), new.clone());
        };
        self.show_alert(
            title,
            text,
            vec![AlertButton {
                text: "Make a Worktree".to_string(),
                action: Rc::new(make),
            }],
            false,
        );
        self.alert_data.enter_answers.set(true);
    }

    fn make_worktree(&self, wanted: Wanted, new: NewWorktree) {
        if self.all_work.makes_worktree_of(&wanted.row) {
            return;
        }
        self.all_work.set_makes_worktree(&wanted.row, true);
        let of = wanted.of.clone();
        let branch = new.branch.clone();
        let acts = self.common.window_common.typing.acts();
        let tab = self.clone();
        let send = self.scope.create_sender(
            move |result: Result<ProxyResponse, RpcError>| {
                tab.all_work.set_makes_worktree(&wanted.row, false);
                let made = match result {
                    Ok(ProxyResponse::MakeWorktree { made }) => made,
                    Ok(_) => return,
                    Err(err) => Err(err.into()),
                };
                let MadeWorktree { folder, words } = match made {
                    Ok(made) => {
                        tab.all_work.has_made_worktree(&wanted.row, &branch);
                        made
                    }
                    Err(err) => return tab.tell_of_worktree(&wanted, err),
                };
                let message = words.map(|message| {
                    let typ = MessageType::WARNING;
                    let title = format!("Worktree for {}", wanted.name);
                    (title, ShowMessageParams { typ, message })
                });
                // It does not come in front under a person's hands.
                if tab.common.window_common.typing.acts() == acts {
                    tab.go_to(folder, message);
                } else if let Some((title, message)) = message {
                    tab.show_message(&title, &message);
                }
            },
        );
        self.common.proxy.make_worktree(of, new, send);
    }

    fn go_to(&self, folder: PathBuf, message: Option<(String, ShowMessageParams)>) {
        let commands = self.common.window_common.window_command;
        commands.send(WindowCommand::GoToWorkspace {
            workspace: self.workspace.with_folder(folder),
            in_new_window: false,
            message,
        });
    }

    fn tell_of_worktree(&self, wanted: &Wanted, err: NotMade) {
        let title = format!("Can't make a worktree for {}", wanted.name);
        let typ = MessageType::ERROR;
        let message = ShowMessageParams {
            typ,
            message: err.words,
        };
        let action = err.sign_in_at.map(|host| {
            let tab = self.clone();
            let machine = self.workspace.kind.machine();
            let on = machine.map(|machine| format!(" on {machine}"));
            MessageAction {
                text: format!("Sign In to GitHub{}", on.unwrap_or_default()),
                run: Rc::new(move || tab.sign_in_to_github(Some(host.clone()))),
            }
        });
        self.show_message_with(&title, &message, action);
    }
}
