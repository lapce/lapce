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
    Shell(String),
    RunsLines(String),
    LeadsElsewhere(String),
    NoPastes(String),
    NotKnown,
}

impl NotSent {
    pub fn words(&self) -> String {
        match self {
            NotSent::Shell(name) | NotSent::RunsLines(name) => {
                format!("{name} would run the lines")
            }
            NotSent::LeadsElsewhere(name) => {
                format!("what runs inside {name} cannot be seen")
            }
            NotSent::NoPastes(name) => format!("{name} takes no paste as one piece"),
            NotSent::NotKnown => "what runs in the terminal is not known".into(),
        }
    }

    /// What a person can do then, with the comments on the clipboard, if there is something.
    pub const fn way_out(&self) -> &'static str {
        match self {
            NotSent::Shell(_) => " Start an agent in that terminal.",
            // An agent started there would be lines for that prompt.
            NotSent::RunsLines(_) => "",
            _ => " Paste them to your agent.",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Goes {
    To(WentTo),
    /// A person says where.
    Asks,
    /// None can get them, by the one that is meant: the last, or else the first of the window tab.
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
            ProgramKind::Shell => Err(NotSent::Shell(name)),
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

    /// What tells it from others, and why it cannot be chosen.
    pub fn hint(&self) -> String {
        let branch = match &self.in_front {
            InFront::Program(program) => program.branch.clone(),
            InFront::NotKnown => None,
        };
        let other_tab = (!self.is_in_this_tab).then(|| "another window tab".into());
        let hints = [
            branch,
            other_tab,
            self.other_machine.clone(),
            self.taker().err().map(|why| why.words()),
        ];
        hints.into_iter().flatten().collect::<Vec<_>>().join(", ")
    }
}

/// `all` in the order of their window tabs. `asks` is whether a person wants to say where.
pub fn goes(all: Vec<Terminal>, last: Option<&WentTo>, asks: bool) -> Goes {
    let there = last.filter(|_| !asks).and_then(|last| {
        let there = all.iter().find(|of| of.term_id == last.term_id)?;
        Some((last, there))
    });
    let meant = there.map(|(_, there)| there);
    let meant = meant.or_else(|| all.iter().find(|of| of.is_in_this_tab));
    let Some(meant) = meant.or(all.first()) else {
        return Goes::NoTerminal;
    };
    if let Some((last, there)) = there {
        let is_as_it_was = |now: &&TerminalProgram| {
            now.is_same(&last.program) && now.folder == last.program.folder
        };
        if let Some(program) = there.taker().ok().filter(is_as_it_was) {
            return Goes::To(WentTo {
                term_id: last.term_id,
                program: program.clone(),
            });
        }
    }
    if all.iter().all(|of| of.taker().is_err()) {
        return Goes::Nowhere(meant.taker().err().unwrap_or(NotSent::NotKnown));
    }
    Goes::Asks
}

/// Those that can be chosen first, from the likeliest on. `root` is the folder of the work.
pub fn in_order(
    mut all: Vec<Terminal>,
    last: Option<&WentTo>,
    root: Option<&Path>,
) -> Vec<Terminal> {
    all.sort_by_key(|of| {
        let place = [
            last.is_some_and(|last| last.term_id == of.term_id),
            of.is_in(root),
            of.is_in_this_tab,
        ];
        let place = place.iter().position(|is_it| *is_it).unwrap_or(place.len());
        (of.taker().is_err(), place)
    });
    all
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
        let shell = program("zsh", ProgramKind::Shell, "/work");
        terminal(title, InFront::Program(shell))
    }

    fn went_to(of: &Terminal) -> WentTo {
        WentTo {
            term_id: of.term_id,
            program: of.taker().unwrap().clone(),
        }
    }

    fn titles(all: Vec<Terminal>, last: Option<&WentTo>) -> Vec<String> {
        let all = in_order(all, last, Some(Path::new("/work")));
        all.into_iter().map(|of| of.title).collect()
    }

    #[test]
    fn it_asks_once_and_then_goes_to_the_same_one() {
        let one = agent("one", "/work");
        let all = vec![one.clone()];
        assert_eq!(goes(all.clone(), None, false), Goes::Asks);
        let last = went_to(&one);
        let to = goes(all.clone(), Some(&last), false);
        assert_eq!(to, Goes::To(last.clone()));
        assert_eq!(goes(all, Some(&last), true), Goes::Asks);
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
            goes(vec![now], Some(&last), false)
        };
        assert_eq!(after(|it| it.process = 8), Goes::Asks);
        assert_eq!(after(|it| it.started = 101), Goes::Asks);
        assert_eq!(after(|it| it.folder = Some("/work/in".into())), Goes::Asks);
        assert_eq!(after(|it| it.folder = None), Goes::Asks);
        // Its terminal was closed.
        let two = vec![agent("two", "/work")];
        assert_eq!(goes(two, Some(&last), false), Goes::Asks);
        // The branch says nothing of who gets it.
        let mut now = one.clone();
        if let InFront::Program(program) = &mut now.in_front {
            program.branch = Some("other".into());
        }
        let to = goes(vec![now], Some(&last), false);
        assert!(matches!(to, Goes::To(_)), "{to:?}");
    }

    #[test]
    fn a_shell_where_the_agent_was_gets_none() {
        let one = agent("one", "/work");
        let last = went_to(&one);
        let mut now = shell("one");
        now.term_id = one.term_id;
        let to = goes(vec![now], Some(&last), false);
        assert_eq!(to, Goes::Nowhere(NotSent::Shell("zsh".into())));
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
            titles(all, Some(&went)),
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
        assert_eq!(goes(Vec::new(), None, true), Goes::NoTerminal);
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
            match goes(vec![other, here], None, false) {
                Goes::Nowhere(not_sent) => assert_eq!(not_sent.words(), why),
                goes => panic!("{goes:?}"),
            }
        }
    }

    #[test]
    fn it_says_what_to_do_where_that_would_work() {
        let way_out = |kind| {
            let here = terminal("", InFront::Program(program("it", kind, "/work")));
            here.taker().unwrap_err().way_out()
        };
        let agent = " Start an agent in that terminal.";
        assert_eq!(way_out(ProgramKind::Shell), agent);
        // It would be a line for psql.
        assert_eq!(way_out(ProgramKind::RunsLines), "");
        let paste = " Paste them to your agent.";
        assert_eq!(way_out(ProgramKind::LeadsElsewhere), paste);
    }

    #[test]
    fn it_says_why_the_last_one_gets_none() {
        let mut here = shell("here");
        here.is_in_this_tab = true;
        let mut there = agent("there", "/work");
        let last = went_to(&there);
        there.in_front = InFront::NotKnown;
        let zsh = NotSent::Shell("zsh".into());
        let all = vec![here.clone(), there.clone()];
        let to = goes(all.clone(), Some(&last), false);
        assert_eq!(to, Goes::Nowhere(NotSent::NotKnown));
        assert_eq!(goes(all, Some(&last), true), Goes::Nowhere(zsh.clone()));
        there.in_front =
            InFront::Program(program("tmux", ProgramKind::LeadsElsewhere, "/work"));
        let to = goes(vec![here.clone(), there], Some(&last), false);
        let tmux = NotSent::LeadsElsewhere("tmux".into());
        assert_eq!(to, Goes::Nowhere(tmux));
        // It was closed.
        assert_eq!(goes(vec![here], Some(&last), false), Goes::Nowhere(zsh));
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
        let mut shell = shell("one");
        assert_eq!(shell.hint(), "another window tab, zsh would run the lines");
        shell.is_in_this_tab = true;
        if let InFront::Program(program) = &mut shell.in_front {
            program.branch = Some("main".into());
        }
        assert_eq!(shell.hint(), "main, zsh would run the lines");
    }
}
