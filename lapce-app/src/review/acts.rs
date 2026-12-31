//! Which act of a person is the last one.

use std::{cell::Cell, rc::Rc};

/// Counts the acts of a person, so that what comes late does not take them from where they are by
/// then.
#[derive(Clone, Default)]
pub struct Acts(Rc<Cell<u64>>);

/// One of them.
#[derive(Clone)]
pub struct OneAct {
    all: Acts,
    number: u64,
}

impl Acts {
    /// A key, a press of the pointer or a command.
    pub fn begin(&self) -> OneAct {
        let number = self.0.get() + 1;
        self.0.set(number);
        let all = self.clone();
        OneAct { all, number }
    }
}

impl OneAct {
    /// Whether the person has done nothing since.
    pub fn is_last(&self) -> bool {
        self.all.0.get() == self.number
    }
}
