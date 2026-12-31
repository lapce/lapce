use std::{collections::HashMap, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::counter::Counter;

#[derive(Eq, PartialEq, Hash, Copy, Clone, Debug, Serialize, Deserialize)]
pub struct TermId(pub u64);

impl TermId {
    pub fn next() -> Self {
        static TERMINAL_ID_COUNTER: Counter = Counter::new();
        Self(TERMINAL_ID_COUNTER.next())
    }
}

#[derive(Eq, PartialEq, Clone, Debug, Serialize, Deserialize, Default)]
pub struct TerminalProfile {
    pub name: String,
    pub command: Option<String>,
    pub arguments: Option<Vec<String>>,
    pub workdir: Option<url::Url>,
    pub environment: Option<HashMap<String, String>>,
}

impl TerminalProfile {}

/// What becomes of a text that is typed into a program.
#[derive(Eq, PartialEq, Clone, Copy, Debug, Serialize, Deserialize)]
pub enum ProgramKind {
    TakesText,
    /// It carries out what it is given.
    Shell,
    /// Another prompt, which does so too.
    RunsLines,
    /// It gets to another machine, to a program of another person, or into a terminal of its own.
    LeadsElsewhere,
}

/// The program that a terminal's keys go to.
#[derive(Eq, PartialEq, Clone, Debug, Serialize, Deserialize)]
pub struct TerminalProgram {
    pub process: u32,
    /// When it started, as its system counts, since a number is given again.
    pub started: u64,
    /// What it was called by. For a script it is the script's name.
    pub name: String,
    pub kind: ProgramKind,
    /// The folder it works in now, and that folder's branch.
    pub folder: Option<PathBuf>,
    pub branch: Option<String>,
}

impl TerminalProgram {
    /// Whether this is `other`, that may have gone to another folder. A shell in the process of
    /// another program is not.
    pub fn is_same(&self, other: &TerminalProgram) -> bool {
        let id = |it: &TerminalProgram| (it.process, it.started, it.kind);
        id(self) == id(other) && self.name == other.name
    }
}

#[derive(Eq, PartialEq, Clone, Debug, Serialize, Deserialize)]
pub enum InFront {
    Program(TerminalProgram),
    /// The program has ended or cannot be read. On Windows it is always this.
    NotKnown,
}

#[derive(Eq, PartialEq, Clone, Debug, Serialize, Deserialize)]
pub enum PasteAnswer {
    /// The terminal has the text. Whether the program has read it is not known.
    Written,
    /// Nothing was written, as this is in front.
    NotWritten(InFront),
}

#[cfg(test)]
mod tests {
    use super::{ProgramKind, TerminalProgram};

    #[test]
    fn a_program_is_the_same_in_another_folder_alone() {
        let program = TerminalProgram {
            process: 7,
            started: 100,
            name: "agent".into(),
            kind: ProgramKind::TakesText,
            folder: Some("/one".into()),
            branch: Some("one".into()),
        };
        let with = |change: fn(&mut TerminalProgram)| {
            let mut other = program.clone();
            change(&mut other);
            other.is_same(&program) && program.is_same(&other)
        };
        assert!(with(|it| it.folder = Some("/two".into())));
        assert!(with(|it| it.branch = None));
        assert!(!with(|it| it.process = 8));
        assert!(!with(|it| it.started = 101));
        assert!(!with(|it| it.name = "other".into()));
        assert!(!with(|it| it.kind = ProgramKind::RunsLines));
    }
}
