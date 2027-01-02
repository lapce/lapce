use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Arc,
};

use crossbeam_channel::{Receiver, unbounded};
use notify::{
    Event, EventKind, RecursiveMode,
    event::{ModifyKind, RenameMode},
};
use parking_lot::Mutex;

#[cfg_attr(target_os = "macos", path = "watcher/macos.rs")]
#[cfg_attr(not(target_os = "macos"), path = "watcher/elsewhere.rs")]
mod inner;

use inner::Inner;

/// Wrapper around a `notify::Watcher`. It runs the inner watcher
/// in a separate thread, and communicates with it via a [crossbeam channel].
/// [crossbeam channel]: https://docs.rs/crossbeam-channel
pub struct FileWatcher {
    rx_event: Option<Receiver<Result<Event, notify::Error>>>,
    inner: Inner,
    state: Arc<Mutex<WatcherState>>,
}

#[derive(Debug, Default)]
struct WatcherState {
    events: EventQueue,
    watchees: Vec<Watchee>,
}

/// Tracks a registered 'that-which-is-watched'.
#[doc(hidden)]
struct Watchee {
    /// The path as `watch` was given it, which can go through a link.
    asked: PathBuf,
    /// The canonical path, under which the reports come.
    path: PathBuf,
    recursive: bool,
    token: WatchToken,
    filter: Option<Box<PathFilter>>,
}

/// Token provided to `FileWatcher`, to associate events with
/// interested parties.
///
/// Note: `WatchToken`s are assumed to correspond with an
/// 'area of interest'; that is, they are used to route delivery
/// of events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchToken(pub usize);

/// A trait for types which can be notified of new events.
/// New events are accessible through the `FileWatcher` instance.
pub trait Notify: Send {
    fn notify(&self, events: Vec<(WatchToken, Event)>);
}

pub type EventQueue = VecDeque<(WatchToken, Event)>;

pub type PathFilter = dyn Fn(&Path) -> bool + Send + 'static;

impl FileWatcher {
    pub fn new() -> Self {
        let (tx_event, rx_event) = unbounded();

        let state = Arc::new(Mutex::new(WatcherState::default()));

        let inner = Inner::new(tx_event);

        FileWatcher {
            rx_event: Some(rx_event),
            inner,
            state,
        }
    }

    pub fn notify<T: Notify + 'static>(&mut self, peer: T) {
        let rx_event = self.rx_event.take().unwrap();
        let state = self.state.clone();
        std::thread::spawn(move || {
            while let Ok(event) = rx_event.recv() {
                let event = match event {
                    Ok(event) => event,
                    Err(err) => {
                        tracing::error!("{:?}", err);
                        continue;
                    }
                };
                let mut events = Vec::new();
                {
                    let mut state = state.lock();
                    let WatcherState {
                        ref mut watchees, ..
                    } = *state;

                    watchees
                        .iter()
                        .filter(|w| w.wants_event(&event))
                        .for_each(|w| events.push((w.token, w.as_asked(&event))));
                }

                peer.notify(events);
            }
        });
    }

    /// Begin watching `path`, whose events name it as given here. As `Event`s (documented in the
    /// [notify](https://docs.rs/notify) crate) arrive, they are stored
    /// with the associated `token` and a task is added to the runloop's
    /// idle queue.
    ///
    /// Delivery of events then requires that the runloop's handler
    /// correctly forward the `handle_idle` call to the interested party.
    pub fn watch(&mut self, path: &Path, recursive: bool, token: WatchToken) {
        self.watch_impl(path, recursive, token, None);
    }

    /// Like `watch`, but taking a predicate function that filters delivery
    /// of events based on their path.
    pub fn watch_filtered<F>(
        &mut self,
        path: &Path,
        recursive: bool,
        token: WatchToken,
        filter: F,
    ) where
        F: Fn(&Path) -> bool + Send + 'static,
    {
        let filter = Box::new(filter) as Box<PathFilter>;
        self.watch_impl(path, recursive, token, Some(filter));
    }

    fn watch_impl(
        &mut self,
        path: &Path,
        recursive: bool,
        token: WatchToken,
        filter: Option<Box<PathFilter>>,
    ) {
        let asked = path.to_owned();
        let path = match path.canonicalize() {
            Ok(ref p) => p.to_owned(),
            Err(_) => {
                return;
            }
        };

        let mut state = self.state.lock();

        let w = Watchee {
            asked,
            path,
            recursive,
            token,
            filter,
        };
        state.watchees.push(w);
        self.inner.added(&state.watchees);
    }

    /// Removes the provided token/path pair from the watch list, by the path `watch` was given.
    /// Does not stop watching this path, if it is associated with
    /// other tokens.
    pub fn unwatch(&mut self, path: &Path, token: WatchToken) {
        let mut state = self.state.lock();

        let idx = state
            .watchees
            .iter()
            .position(|w| w.token == token && w.asked == path);

        if let Some(idx) = idx {
            let removed = state.watchees.remove(idx);
            self.inner.removed(&removed, &state.watchees);
        }
    }

    /// Whether `path` is watched for `token`, by the path `watch` was given.
    #[cfg(test)]
    pub fn is_watching(&self, path: &Path, token: WatchToken) -> bool {
        let state = self.state.lock();
        state
            .watchees
            .iter()
            .any(|w| w.token == token && w.asked == path)
    }

    /// Takes ownership of this `Watcher`'s current event queue.
    pub fn take_events(&self) -> VecDeque<(WatchToken, Event)> {
        let mut state = self.state.lock();
        let WatcherState { ref mut events, .. } = *state;
        std::mem::take(events)
    }
}

impl Default for FileWatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl Watchee {
    fn wants_event(&self, event: &Event) -> bool {
        match &event.kind {
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => {
                if event.paths.len() == 2 {
                    //There will be two paths. First is "from" and other is "to".
                    self.applies_to_path(&event.paths[0])
                        || self.applies_to_path(&event.paths[1])
                } else {
                    false
                }
            }
            EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(_) => {
                if event.paths.len() == 1 {
                    self.applies_to_path(&event.paths[0])
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    /// The event with every path under this one named as it was asked for.
    fn as_asked(&self, event: &Event) -> Event {
        let mut event = event.clone();
        for path in &mut event.paths {
            match path.strip_prefix(&self.path) {
                // A join with nothing would end the path in a separator.
                Ok(rest) if rest.as_os_str().is_empty() => {
                    path.clone_from(&self.asked)
                }
                Ok(rest) => *path = self.asked.join(rest),
                Err(_) => {}
            }
        }
        event
    }

    fn applies_to_path(&self, path: &Path) -> bool {
        let general_case = if path.starts_with(&self.path) {
            (self.recursive || self.path == path)
                || path.parent() == Some(self.path.as_path())
        } else {
            false
        };

        if let Some(ref filter) = self.filter {
            general_case && filter(path)
        } else {
            general_case
        }
    }
}
impl std::fmt::Debug for Watchee {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(
            f,
            "Watchee path: {:?}, r {}, t {} f {}",
            self.path,
            self.recursive,
            self.token.0,
            self.filter.is_some()
        )
    }
}

fn mode_from_bool(is_recursive: bool) -> RecursiveMode {
    if is_recursive {
        RecursiveMode::Recursive
    } else {
        RecursiveMode::NonRecursive
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::{path::PathBuf, time::Duration};

    use crossbeam_channel::{Sender, unbounded};
    use notify::Event;

    use super::{FileWatcher, Notify, WatchToken};

    pub(super) struct Paths(pub(super) Sender<(usize, PathBuf)>);

    impl Notify for Paths {
        fn notify(&self, events: Vec<(WatchToken, Event)>) {
            for (token, event) in events {
                for path in event.paths {
                    let _ = self.0.send((token.0, path));
                }
            }
        }
    }

    #[test]
    fn a_report_names_the_path_each_watch_asked_for() {
        let folder = tempfile::tempdir().unwrap();
        let real = folder.path().join("real");
        let linked = folder.path().join("linked");
        std::fs::create_dir(&real).unwrap();
        std::fs::write(real.join("a.txt"), "alpha").unwrap();
        std::os::unix::fs::symlink(&real, &linked).unwrap();

        let (sender, receiver) = unbounded();
        let mut watcher = FileWatcher::new();
        watcher.notify(Paths(sender));
        watcher.watch(&linked, true, WatchToken(1));
        watcher.watch(&real.join("a.txt"), false, WatchToken(2));
        watcher.watch(&linked.join("a.txt"), false, WatchToken(3));
        std::fs::write(real.join("a.txt"), "beta").unwrap();

        let mut waited_for = vec![
            (1, linked.join("a.txt")),
            (2, real.join("a.txt")),
            (3, linked.join("a.txt")),
        ];
        while !waited_for.is_empty() {
            let (token, path) = receiver
                .recv_timeout(Duration::from_secs(20))
                .unwrap_or_else(|_| panic!("no report of {waited_for:?}"));
            waited_for.retain(|waited| *waited != (token, path.clone()));
        }
    }

    /// Writes 40 files for each of three pauses, and right after each begins or ends the watch of
    /// another file, which is to take no report away.
    fn no_report_is_lost(is_inside: bool) {
        let folder = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let folder = folder.path().canonicalize().unwrap();
        let other = elsewhere.path().join("other.txt");
        std::fs::write(&other, "other").unwrap();
        let (sender, receiver) = unbounded();
        let mut watcher = FileWatcher::new();
        watcher.notify(Paths(sender));
        let mut waited_for = Vec::new();
        for pause in [0, 1, 5] {
            for nth in 0..40 {
                let path = folder.join(format!("{pause}-{nth}.txt"));
                std::fs::write(&path, "before").unwrap();
                waited_for.push((pause, path));
            }
        }
        if is_inside {
            watcher.watch(&folder, true, WatchToken(1));
        } else {
            for (_, path) in &waited_for {
                watcher.watch(path, false, WatchToken(1));
            }
        }
        // What was written before can still be reported.
        std::thread::sleep(Duration::from_millis(1500));
        while receiver.try_recv().is_ok() {}

        for (nth, (pause, path)) in waited_for.iter().enumerate() {
            std::fs::write(path, "after").unwrap();
            std::thread::sleep(Duration::from_millis(*pause));
            if nth % 2 == 0 {
                watcher.watch(&other, false, WatchToken(2));
            } else {
                watcher.unwatch(&other, WatchToken(2));
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        while let Ok((_, path)) = receiver.recv_timeout(Duration::from_secs(3)) {
            waited_for.retain(|(_, waited)| *waited != path);
        }
        assert!(waited_for.is_empty(), "not reported: {waited_for:?}");
    }

    #[test]
    fn a_change_in_a_folder_is_reported_while_other_watches_begin_and_end() {
        no_report_is_lost(true);
    }

    #[test]
    fn a_change_of_a_file_is_reported_while_other_watches_begin_and_end() {
        no_report_is_lost(false);
    }
}
