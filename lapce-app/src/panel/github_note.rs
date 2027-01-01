//! The line over the list of all work: why it has no pull requests, or no new ones, and what helps.

use std::rc::Rc;

use chrono::{DateTime, Local};
use floem::{
    IntoView, ParentView,
    reactive::{Memo, RwSignal, SignalGet, SignalUpdate, SignalWith},
    views::{Decorators, Stack},
};
use lapce_rpc::github::{FromGithub, GithubError};

use super::{
    kind::PanelKind,
    review_view::{Kind, Message, PADDING, Said},
};
use crate::{
    command::LapceWorkbenchCommand,
    config::color::LapceColor,
    db::LapceDb,
    window_tab::{Focus, WindowTabData},
};

#[derive(Clone, Debug, PartialEq)]
enum Help {
    SignIn { host: String },
    GetGh,
}

#[derive(Clone, Debug, PartialEq)]
struct Note {
    said: Said,
    /// What its button is for. A line with one can be closed for good.
    help: Option<Help>,
}

const BY_GH: &str = "Pull requests are listed with GitHub's own command, gh.";

/// What an error is, in a sentence.
pub(super) fn why(err: &GithubError) -> String {
    match err {
        GithubError::NoProgram => "gh is not installed.".to_string(),
        GithubError::TooOld => "gh is too old.".to_string(),
        GithubError::NotSignedIn => "Not signed in to GitHub.".to_string(),
        GithubError::NotReached => "GitHub can't be reached.".to_string(),
        GithubError::Other(words) => words.clone(),
    }
}

/// `at` writes a time, given in seconds since 1970.
fn note_from_github(
    github: &[FromGithub],
    machine: Option<&str>,
    at: impl Fn(i64) -> String,
) -> Option<Note> {
    // That of a repository of the clone goes before that of the one that it is a fork of.
    let mut all: Vec<_> = github.iter().filter(|of| of.error.is_some()).collect();
    all.sort_by_key(|of| of.remotes.is_empty());
    let of = all.first()?;
    let error = of.error.as_ref()?;
    let as_of = match of.answered {
        Some(answered) => format!("Pull requests are as of {}.", at(answered)),
        None => "Pull requests are not listed.".to_string(),
    };
    let on = machine.map(|machine| format!(" on {machine}"));
    let on = on.unwrap_or_default();
    let get_gh = |text: &str| Note {
        said: Said::new(Kind::Plain, format!("{BY_GH} {text}"))
            .action(format!("Get gh{on}")),
        help: Some(Help::GetGh),
    };
    let warning = |text: String| Said::new(Kind::Warning, text);
    Some(match error {
        GithubError::NoProgram => get_gh("It is not installed."),
        GithubError::TooOld => get_gh("The one that is installed is too old."),
        GithubError::NotSignedIn => Note {
            said: Said::new(Kind::Plain, as_of)
                .action(format!("Sign In to GitHub{on}")),
            help: Some(Help::SignIn {
                host: of.repository.host.clone(),
            }),
        },
        GithubError::NotReached => Note {
            said: warning(format!("{} {as_of}", why(error))),
            help: None,
        },
        GithubError::Other(words) => Note {
            said: warning(words.clone()).more(as_of),
            help: None,
        },
    })
}

/// "14:02", with the day if that is not today's.
fn clock(seconds: i64, now: DateTime<Local>) -> String {
    let Some(time) = DateTime::from_timestamp(seconds, 0) else {
        return String::new();
    };
    let time = time.with_timezone(&Local);
    let is_today = time.date_naive() == now.date_naive();
    let format = if is_today { "%H:%M" } else { "%-d %b, %H:%M" };
    time.format(format).to_string()
}

pub(super) struct GithubNote {
    tab: Rc<WindowTabData>,
    /// What it is closed for.
    key: Memo<Option<String>>,
    is_closed: RwSignal<bool>,
    note: Memo<Option<Note>>,
}

impl GithubNote {
    pub(super) fn new(tab: &Rc<WindowTabData>) -> Self {
        let kind = tab.common.workspace.kind.clone();
        let (repository, github) = (tab.all_work.repository, tab.all_work.github);
        let key = {
            let machine = kind.to_string();
            Memo::new(move |_| match repository.get() {
                Some(Ok(folder)) => Some(format!("{machine} {}", folder.display())),
                _ => None,
            })
        };
        let was_closed = Memo::new(move |_| {
            key.with(|key| {
                let key = key.as_ref();
                key.is_some_and(|key| LapceDb::global().is_github_note_closed(key))
            })
        });
        let is_closed = RwSignal::new(false);
        let note = Memo::new(move |_| {
            key.with(Option::is_some).then_some(())?;
            let at = |seconds| clock(seconds, Local::now());
            let note = github
                .with(|github| note_from_github(github, kind.machine(), at))?;
            let is_out =
                note.help.is_some() && (was_closed.get() || is_closed.get());
            (!is_out).then_some(note)
        });
        Self {
            tab: tab.clone(),
            key,
            is_closed,
            note,
        }
    }

    pub(super) fn is_shown(&self) -> Memo<bool> {
        let note = self.note;
        Memo::new(move |_| note.with(Option::is_some))
    }

    /// Whether Tab has something to stop at there.
    pub(super) fn has_buttons(&self) -> Memo<bool> {
        let note = self.note;
        Memo::new(move |_| {
            note.with(|note| note.as_ref().is_some_and(|note| note.help.is_some()))
        })
    }
}

impl IntoView for GithubNote {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let has_buttons = self.has_buttons();
        let Self {
            tab,
            key,
            is_closed,
            note,
        } = self;
        let common = tab.common.clone();
        let config = common.config;
        let close = move || {
            if let Some(key) = key.get_untracked() {
                LapceDb::global().close_github_note(key);
            }
            is_closed.set(true);
            // The cross had the keys.
            common.focus.set(Focus::Panel(PanelKind::Branches));
        };
        let help = move || match note.get_untracked().and_then(|note| note.help) {
            Some(Help::SignIn { host }) => tab.sign_in_to_github(Some(host)),
            Some(Help::GetGh) => {
                tab.run_workbench_command(LapceWorkbenchCommand::GetGh, None)
            }
            None => {}
        };
        let message = Message::new(move || Some(note.get()?.said), config)
            .on_action(help)
            .on_close(close, move || has_buttons.get())
            .into_view()
            .style(|s| {
                s.padding_horiz(PADDING)
                    .padding_top(6.0)
                    .padding_bottom(8.0)
            });
        Stack::new().children(message).style(move |s| {
            s.width_full()
                .flex_shrink(0.0f32)
                .border_bottom(1.0)
                .border_color(config.get().color(LapceColor::LAPCE_BORDER))
                .apply_if(note.with(Option::is_none), |s| s.hide())
        })
    }
}

#[cfg(test)]
mod tests {
    use chrono::{Local, TimeZone};
    use lapce_rpc::github::{FromGithub, GithubError, GithubRepository};

    use super::{Help, clock, note_from_github};
    use crate::panel::review_view::{Kind, Said};

    fn from(name: &str, error: Option<GithubError>) -> FromGithub {
        FromGithub {
            repository: GithubRepository {
                host: "git.example".to_string(),
                owner: "lapce".to_string(),
                name: name.to_string(),
            },
            remotes: vec!["origin".to_string()],
            parent: None,
            login: None,
            default_branch: None,
            open: None,
            pull_requests: Vec::new(),
            answered: None,
            error,
        }
    }

    #[test]
    fn it_says_what_is_missing_and_what_helps() {
        let of = |error: GithubError, answered, machine| {
            let mut from = from("a", Some(error));
            from.answered = answered;
            let note =
                note_from_github(&[from], machine, |of| format!("<{of}>")).unwrap();
            (note.said, note.help)
        };
        let plain = |text: &str| Said::new(Kind::Plain, text);
        let host = "git.example".to_string();
        let sign_in = Some(Help::SignIn { host });
        assert_eq!(
            of(GithubError::NotSignedIn, None, None),
            (
                plain("Pull requests are not listed.").action("Sign In to GitHub"),
                sign_in.clone(),
            ),
        );
        assert_eq!(
            of(GithubError::NotSignedIn, Some(7), Some("dev-box")),
            (
                plain("Pull requests are as of <7>.")
                    .action("Sign In to GitHub on dev-box"),
                sign_in,
            ),
        );
        let by = "Pull requests are listed with GitHub's own command, gh.";
        assert_eq!(
            of(GithubError::NoProgram, None, Some("dev-box")),
            (
                plain(&format!("{by} It is not installed."))
                    .action("Get gh on dev-box"),
                Some(Help::GetGh),
            ),
        );
        assert_eq!(
            of(GithubError::TooOld, None, None).0,
            plain(&format!("{by} The one that is installed is too old."))
                .action("Get gh"),
        );
        let warning = |text: &str| Said::new(Kind::Warning, text);
        assert_eq!(
            of(GithubError::NotReached, Some(7), Some("dev-box")),
            (
                warning("GitHub can't be reached. Pull requests are as of <7>."),
                None,
            ),
        );
        assert_eq!(
            of(GithubError::Other("Go slow.".to_string()), None, None),
            (
                warning("Go slow.").more("Pull requests are not listed."),
                None
            ),
        );
    }

    #[test]
    fn a_repository_of_the_clone_goes_before_the_one_that_it_is_a_fork_of() {
        let mut parent = from("parent", Some(GithubError::NotReached));
        parent.remotes.clear();
        let own = from("own", Some(GithubError::NoProgram));
        let good = from("good", None);
        let help = |all: &[FromGithub]| {
            note_from_github(all, None, |_| String::new()).map(|note| note.help)
        };
        let all = [good.clone(), parent.clone(), own];
        assert_eq!(help(&all), Some(Some(Help::GetGh)));
        assert_eq!(help(&[parent, good.clone()]), Some(None));
        assert_eq!(help(&[good]), None);
        assert_eq!(help(&[]), None);
    }

    #[test]
    fn a_time_of_another_day_has_the_day() {
        let at = |day, hour| {
            let time = Local.with_ymd_and_hms(2026, 12, day, hour, 2, 0);
            time.unwrap()
        };
        assert_eq!(clock(at(30, 14).timestamp(), at(30, 20)), "14:02");
        assert_eq!(clock(at(29, 14).timestamp(), at(30, 9)), "29 Dec, 14:02");
    }
}
