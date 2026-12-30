//! Which terminal gets the comments of a review.

use std::path::Path;

use lapce_rpc::terminal::{InFront, ProgramKind, TermId, TerminalProgram};

/// A terminal of any window tab, as it is now.
#[derive(Clone, Debug, PartialEq)]
pub struct Terminal {
    pub term_id: TermId,
    pub title: String,
    pub in_front: InFront,
    /// Whether the program has asked for pastes as one piece.
    pub takes_pastes: bool,
    pub is_in_this_tab: bool,
    /// Its machine, if that is not the one that the work is on.
    pub other_machine: Option<String>,
}

/// Where the comments of a piece of work went last.
#[derive(Clone, Debug, PartialEq)]
pub struct WentTo {
    pub term_id: TermId,
    pub program: TerminalProgram,
}

/// Why a terminal gets no comments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotSent {
    RunsLines(String),
    LeadsElsewhere(String),
    NoPastes(String),
    NotKnown,
    /// Whether it has them is not known.
    NoAnswer,
}

impl NotSent {
    pub fn words(&self) -> String {
        match self {
            NotSent::RunsLines(name) => format!("{name} would run the lines"),
            NotSent::LeadsElsewhere(name) => {
                format!("what runs inside {name} cannot be seen")
            }
            NotSent::NoPastes(name) => format!("{name} takes no paste as one piece"),
            NotSent::NotKnown => "what runs in the terminal is not known".into(),
            NotSent::NoAnswer => "the terminal has not answered".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Goes {
    To(WentTo),
    /// A person says to which of them.
    Asks(Vec<Terminal>),
    /// None can get them, by what the first one is.
    Nowhere(NotSent),
    NoTerminal,
}

impl Terminal {
    pub fn taker(&self) -> Result<&TerminalProgram, NotSent> {
        let InFront::Program(program) = &self.in_front else {
            return Err(NotSent::NotKnown);
        };
        let name = program.name.clone();
        match program.kind {
            ProgramKind::RunsLines => Err(NotSent::RunsLines(name)),
            ProgramKind::LeadsElsewhere => Err(NotSent::LeadsElsewhere(name)),
            ProgramKind::TakesText if !self.takes_pastes => {
                Err(NotSent::NoPastes(name))
            }
            ProgramKind::TakesText => Ok(program),
        }
    }

    fn is_in(&self, root: Option<&Path>) -> bool {
        let folder = match &self.in_front {
            InFront::Program(program) => program.folder.as_deref(),
            InFront::NotKnown => None,
        };
        let is_in =
            |folder: &Path| root.is_some_and(|root| folder.starts_with(root));
        self.other_machine.is_none() && folder.is_some_and(is_in)
    }

    /// The title, with the program if neither that nor the hint says it.
    pub fn name(&self) -> String {
        let title = self.title.trim();
        match self.taker() {
            Ok(program)
                if !title.to_lowercase().contains(&program.name.to_lowercase()) =>
            {
                format!("{title} {}", program.name).trim().to_string()
            }
            _ => title.to_string(),
        }
    }

    /// What tells it from others, or why it cannot be chosen.
    pub fn hint(&self) -> String {
        let program = match self.taker() {
            Ok(program) => program,
            Err(why) => return why.words(),
        };
        let other_tab = (!self.is_in_this_tab).then(|| "another window tab".into());
        let hints = [
            program.branch.clone(),
            other_tab,
            self.other_machine.clone(),
        ];
        hints.into_iter().flatten().collect::<Vec<_>>().join(", ")
    }
}

/// `all` in the order of their window tabs. `root` is the folder of the work, and `asks` whether a
/// person wants to say where.
pub fn goes(
    mut all: Vec<Terminal>,
    last: Option<&WentTo>,
    root: Option<&Path>,
    asks: bool,
) -> Goes {
    let Some(first) = all.iter().find(|of| of.is_in_this_tab).or(all.first()) else {
        return Goes::NoTerminal;
    };
    let why = first.taker().err();
    if let Some(last) = last
        && !asks
    {
        let is_as_it_was = |now: &&TerminalProgram| {
            now.is_same(&last.program) && now.folder == last.program.folder
        };
        let there = all.iter().find(|of| of.term_id == last.term_id);
        let now = there.and_then(|of| of.taker().ok());
        if let Some(program) = now.filter(is_as_it_was) {
            return Goes::To(WentTo {
                term_id: last.term_id,
                program: program.clone(),
            });
        }
    }
    if all.iter().all(|of| of.taker().is_err()) {
        return Goes::Nowhere(why.unwrap_or(NotSent::NotKnown));
    }
    all.sort_by_key(|of| {
        let place = [
            last.is_some_and(|last| last.term_id == of.term_id),
            of.is_in(root),
            of.is_in_this_tab,
        ];
        let place = place.iter().position(|is_it| *is_it).unwrap_or(place.len());
        (of.taker().is_err(), place)
    });
    Goes::Asks(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(name: &str, kind: ProgramKind, folder: &str) -> TerminalProgram {
        TerminalProgram {
            process: 7,
            started: 100,
            name: name.into(),
            kind,
            folder: Some(folder.into()),
            branch: None,
        }
    }

    fn terminal(title: &str, in_front: InFront) -> Terminal {
        Terminal {
            term_id: TermId::next(),
            title: title.into(),
            in_front,
            takes_pastes: true,
            is_in_this_tab: false,
            other_machine: None,
        }
    }

    fn agent(title: &str, folder: &str) -> Terminal {
        let agent = program("agent", ProgramKind::TakesText, folder);
        terminal(title, InFront::Program(agent))
    }

    fn shell(title: &str) -> Terminal {
        let shell = program("zsh", ProgramKind::RunsLines, "/work");
        terminal(title, InFront::Program(shell))
    }

    fn went_to(of: &Terminal) -> WentTo {
        WentTo {
            term_id: of.term_id,
            program: of.taker().unwrap().clone(),
        }
    }

    fn titles(goes: Goes) -> Vec<String> {
        match goes {
            Goes::Asks(all) => all.into_iter().map(|of| of.title).collect(),
            goes => panic!("{goes:?}"),
        }
    }

    fn root() -> Option<&'static Path> {
        Some(Path::new("/work"))
    }

    #[test]
    fn it_asks_once_and_then_goes_to_the_same_one() {
        let one = agent("one", "/work");
        let all = vec![one.clone()];
        assert_eq!(titles(goes(all.clone(), None, root(), false)), ["one"]);
        let last = went_to(&one);
        let to = goes(all.clone(), Some(&last), root(), false);
        assert_eq!(to, Goes::To(last.clone()));
        assert_eq!(titles(goes(all, Some(&last), root(), true)), ["one"]);
    }

    #[test]
    fn it_asks_again_after_another_program_or_folder() {
        let one = agent("one", "/work");
        let last = went_to(&one);
        let after = |change: fn(&mut TerminalProgram)| {
            let mut now = one.clone();
            let InFront::Program(program) = &mut now.in_front else {
                panic!()
            };
            change(program);
            titles(goes(vec![now], Some(&last), root(), false))
        };
        assert_eq!(after(|it| it.process = 8), ["one"]);
        assert_eq!(after(|it| it.started = 101), ["one"]);
        assert_eq!(after(|it| it.folder = Some("/work/in".into())), ["one"]);
        assert_eq!(after(|it| it.folder = None), ["one"]);
        // Its terminal was closed.
        let two = vec![agent("two", "/work")];
        assert_eq!(titles(goes(two, Some(&last), root(), false)), ["two"]);
        // The branch says nothing of who gets it.
        let mut now = one.clone();
        if let InFront::Program(program) = &mut now.in_front {
            program.branch = Some("other".into());
        }
        let to = goes(vec![now], Some(&last), root(), false);
        assert!(matches!(to, Goes::To(_)), "{to:?}");
    }

    #[test]
    fn a_shell_where_the_agent_was_gets_none() {
        let one = agent("one", "/work");
        let last = went_to(&one);
        let mut now = shell("one");
        now.term_id = one.term_id;
        let to = goes(vec![now], Some(&last), root(), false);
        assert_eq!(to, Goes::Nowhere(NotSent::RunsLines("zsh".into())));
    }

    #[test]
    fn those_that_can_be_chosen_are_in_order_and_the_others_last() {
        let mut in_tab = agent("in the tab", "/other");
        in_tab.is_in_this_tab = true;
        let mut elsewhere = agent("the same folder elsewhere", "/work");
        elsewhere.other_machine = Some("ssh://box".into());
        let beside = agent("beside", "/work-too");
        let in_work = agent("in the work", "/work/lapce-app");
        let last = agent("last", "/other");
        let mut own_shell = shell("a shell in the tab");
        own_shell.is_in_this_tab = true;
        if let InFront::Program(program) = &mut own_shell.in_front {
            program.folder = Some("/other".into());
        }
        let went = went_to(&last);
        let all = vec![
            own_shell,
            shell("a shell in the work"),
            elsewhere,
            beside,
            in_tab,
            in_work,
            last,
        ];
        assert_eq!(
            titles(goes(all, Some(&went), root(), true)),
            [
                "last",
                "in the work",
                "in the tab",
                "the same folder elsewhere",
                "beside",
                "a shell in the work",
                "a shell in the tab",
            ]
        );
    }

    #[test]
    fn it_says_why_none_can_get_them() {
        assert_eq!(goes(Vec::new(), None, root(), true), Goes::NoTerminal);
        let of = |name, kind| program(name, kind, "/work");
        let mut old = agent("old", "/work");
        old.takes_pastes = false;
        let tmux = InFront::Program(of("tmux", ProgramKind::LeadsElsewhere));
        for (one, why) in [
            (shell(""), "zsh would run the lines"),
            (terminal("", tmux), "what runs inside tmux cannot be seen"),
            (old, "agent takes no paste as one piece"),
            (
                terminal("", InFront::NotKnown),
                "what runs in the terminal is not known",
            ),
        ] {
            // That of the window tab is the one that a person means.
            let mut here = one.clone();
            here.is_in_this_tab = true;
            let mut other = shell("");
            if let InFront::Program(program) = &mut other.in_front {
                program.name = "bash".into();
            }
            match goes(vec![other, here], None, root(), false) {
                Goes::Nowhere(not_sent) => assert_eq!(not_sent.words(), why),
                goes => panic!("{goes:?}"),
            }
        }
    }

    #[test]
    fn a_row_tells_what_the_title_does_not() {
        let mut one = agent("fix the panel", "/work");
        if let InFront::Program(program) = &mut one.in_front {
            program.branch = Some("review-panel".into());
        }
        assert_eq!(one.name(), "fix the panel agent");
        assert_eq!(one.hint(), "review-panel, another window tab");
        one.is_in_this_tab = true;
        assert_eq!(one.hint(), "review-panel");
        one.other_machine = Some("ssh://box".into());
        assert_eq!(one.hint(), "review-panel, ssh://box");
        assert_eq!(agent("Agent: fix", "/work").name(), "Agent: fix");
        assert_eq!(agent("", "/work").name(), "agent");
        assert_eq!(shell("one").name(), "one");
        assert_eq!(shell("one").hint(), "zsh would run the lines");
    }
}
