//! Whether somebody types or answers a question, which a question that comes by itself waits for.

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    rc::Rc,
    time::Duration,
};

use floem::{Timer, window::WindowId};

/// Nobody types after this long without a key, and nobody is about to click on an answer.
const PAUSE: Duration = Duration::from_secs(1);

#[derive(Clone, Default)]
pub struct Typing(Rc<Inner>);

#[derive(Default)]
struct Inner {
    /// Runs from the last key to the end of the pause after it.
    pause: Cell<Option<Timer>>,
    /// The windows in which an input method composes.
    composing: RefCell<HashSet<WindowId>>,
    /// Whether a question stands in a window.
    asked: Cell<bool>,
    waiting: RefCell<Option<Box<dyn FnOnce()>>>,
}

impl Typing {
    /// A key was pressed, or an input method gave a text.
    pub fn key(&self) {
        let typing = self.clone();
        let pause = Timer::after(PAUSE, move || {
            typing.0.pause.set(None);
            typing.go_on();
        });
        if let Some(last) = self.0.pause.replace(Some(pause)) {
            last.cancel();
        }
    }

    /// Whether an input method composes a text in `window`, however long it takes.
    pub fn compose(&self, window: WindowId, composes: bool) {
        let changed = match composes {
            true => self.0.composing.borrow_mut().insert(window),
            false => self.0.composing.borrow_mut().remove(&window),
        };
        if composes || changed {
            self.key();
        }
    }

    /// Whether a question stands in any window.
    pub fn ask(&self, asked: bool) {
        if self.0.asked.replace(asked) && !asked {
            self.key();
        }
    }

    /// Runs `action` once nobody types or is asked something, in place of one that waits already.
    pub fn once_over(&self, action: impl FnOnce() + 'static) {
        self.0.waiting.replace(Some(Box::new(action)));
        self.go_on();
    }

    fn go_on(&self) {
        let is_busy = self.0.pause.get().is_some()
            || self.0.asked.get()
            || !self.0.composing.borrow().is_empty();
        if !is_busy {
            let action = self.0.waiting.take();
            if let Some(action) = action {
                action();
            }
        }
    }

    #[cfg(feature = "test-support")]
    pub fn is_waited_for(&self) -> bool {
        self.0.waiting.borrow().is_some()
    }
}
