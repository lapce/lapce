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

#[derive(Clone)]
pub struct Typing(Rc<Inner>);

struct Inner {
    /// Whether a question stands in any window.
    is_asked: Box<dyn Fn() -> bool>,
    /// Runs from the last key to the end of the pause after it.
    pause: Cell<Option<Timer>>,
    /// The windows in which an input method composes.
    composing: RefCell<HashSet<WindowId>>,
    waiting: RefCell<Option<Box<dyn FnOnce()>>>,
    acts: Cell<u64>,
    presses: Cell<u64>,
}

impl Typing {
    pub fn new(is_asked: impl Fn() -> bool + 'static) -> Self {
        Self(Rc::new(Inner {
            is_asked: Box::new(is_asked),
            pause: Cell::default(),
            composing: RefCell::default(),
            waiting: RefCell::default(),
            acts: Cell::default(),
            presses: Cell::default(),
        }))
    }

    /// A key was pressed, an input method gave a text, or a question has ended.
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

    /// How often a key or a button of the mouse was pressed in any window, but for what
    /// [`Self::leave_out`] was told of.
    pub fn acts(&self) -> u64 {
        self.0.acts.get()
    }

    /// How often one was pressed, whatever for. What a key sends while it is held is no press.
    pub fn presses(&self) -> u64 {
        self.0.presses.get()
    }

    pub fn act(&self, is_repeated: bool) {
        self.0.acts.set(self.0.acts.get() + 1);
        if !is_repeated {
            self.0.presses.set(self.0.presses.get() + 1);
        }
    }

    /// The press that was counted last is one of those that are not meant.
    pub fn leave_out(&self) {
        self.0.acts.set(self.0.acts.get().saturating_sub(1));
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

    /// Runs `action` once nobody types or is asked something, in place of one that waits already.
    pub fn once_over(&self, action: impl FnOnce() + 'static) {
        self.0.waiting.replace(Some(Box::new(action)));
        self.go_on();
    }

    fn go_on(&self) {
        let types =
            self.0.pause.get().is_some() || !self.0.composing.borrow().is_empty();
        if types || self.0.waiting.borrow().is_none() {
            return;
        }
        if (self.0.is_asked)() {
            // Its tab can also close, or go behind another one, which nobody tells.
            self.key();
            return;
        }
        let action = self.0.waiting.take();
        if let Some(action) = action {
            action();
        }
    }

    #[cfg(feature = "test-support")]
    pub fn is_waited_for(&self) -> bool {
        self.0.waiting.borrow().is_some()
    }
}
