//! When the unsaved texts of a window tab are kept while somebody types.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use floem::Timer;

/// They are kept one to two of these after the last letter.
const PAUSE: Duration = Duration::from_secs(1);

/// And after this many of them where nobody rests.
const AT_MOST: u32 = 10;

/// After this many bytes of text the next ones wait a second longer, so that a file of 200 MB is not
/// written all the time.
const BYTES_A_SECOND: usize = 4_000_000;

/// What is asked of the disk. If it fails there, it is tried again there.
pub trait Keeps {
    /// Gives the bytes of the texts that are written.
    fn keep(&self) -> usize;
}

/// It costs a letter no more than a look at two flags.
#[derive(Clone, Default)]
pub struct KeptSoon(Rc<Inner>);

#[derive(Default)]
struct Inner {
    keeps: RefCell<Option<Rc<dyn Keeps>>>,
    timer: Cell<Option<Timer>>,
    /// Something is another since it was kept.
    is_to_keep: Cell<bool>,
    /// And since the timer began.
    has_changed: Cell<bool>,
    pauses: Cell<u32>,
}

impl KeptSoon {
    pub fn begin(&self, keeps: impl Keeps + 'static) {
        self.0.keeps.replace(Some(Rc::new(keeps)));
    }

    /// Something was saved: what is kept of it must not come back over what the file has later.
    pub fn at_once(&self) {
        self.0.is_to_keep.set(true);
        self.0.has_changed.set(false);
        if let Some(timer) = self.0.timer.take() {
            timer.cancel();
        }
        self.go_on();
    }

    /// Something is another, or given up.
    pub fn has_changed(&self) {
        self.0.is_to_keep.set(true);
        self.0.has_changed.set(true);
        if self.0.timer.get().is_none() {
            self.wait(PAUSE);
        }
    }

    pub fn end(&self) {
        self.0.keeps.take();
        if let Some(timer) = self.0.timer.take() {
            timer.cancel();
        }
    }

    fn wait(&self, how_long: Duration) {
        if self.0.keeps.borrow().is_none() {
            return;
        }
        let this = self.clone();
        let timer = Timer::after(how_long, move || {
            this.0.timer.set(None);
            this.go_on();
        });
        self.0.timer.set(Some(timer));
    }

    fn go_on(&self) {
        let Some(keeps) = self.0.keeps.borrow().clone() else {
            return;
        };
        let pauses = self.0.pauses.get() + 1;
        if !self.0.is_to_keep.get() {
            self.0.pauses.set(0);
        } else if self.0.has_changed.take() && pauses < AT_MOST {
            self.0.pauses.set(pauses);
            self.wait(PAUSE);
        } else {
            self.0.pauses.set(0);
            self.0.is_to_keep.set(false);
            let written =
                Duration::from_secs((keeps.keep() / BYTES_A_SECOND) as u64);
            self.wait(written.max(PAUSE));
        }
    }
}
