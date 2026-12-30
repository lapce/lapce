use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::Duration,
};

use crossbeam_channel::Sender;
use notify::{
    Config, ErrorKind, Event, EventKind, PollWatcher, Result, Watcher,
    event::ModifyKind, recommended_watcher,
};

use super::{Watchee, mode_from_bool};

type Stream = Box<dyn Watcher + Send>;

/// The stream of FSEvents, and a look at the time of each file that it refuses. notify takes only
/// so many paths for all streams of a process, as beyond that macOS closes files of the process.
pub(super) struct Inner {
    sender: Sender<Result<Event>>,
    begin: fn(Sender<Result<Event>>) -> Result<Stream>,
    stream: Stream,
    /// What the stream has, each with whether that is with all below it.
    streamed: HashMap<PathBuf, bool>,
    looks: Option<PollWatcher>,
    looked_at: HashSet<PathBuf>,
}

impl Inner {
    pub(super) fn new(sender: Sender<Result<Event>>) -> Self {
        Self::with_streams(sender, |sender| {
            Ok(Box::new(recommended_watcher(sender)?))
        })
    }

    fn with_streams(
        sender: Sender<Result<Event>>,
        begin: fn(Sender<Result<Event>>) -> Result<Stream>,
    ) -> Self {
        Self {
            stream: begin(sender.clone()).expect("watcher should spawn"),
            sender,
            begin,
            streamed: HashMap::new(),
            looks: None,
            looked_at: HashSet::new(),
        }
    }

    pub(super) fn added(&mut self, watchees: &[Watchee]) {
        self.follow(watchees);
    }

    pub(super) fn removed(&mut self, _: &Watchee, watchees: &[Watchee]) {
        self.follow(watchees);
    }

    /// Watches what `watchees` name and no more. What was refused is tried again each time.
    fn follow(&mut self, watchees: &[Watchee]) {
        let mut wanted: HashMap<&Path, bool> = HashMap::new();
        for w in watchees {
            *wanted.entry(&w.path).or_default() |= w.recursive;
        }
        if self.stream_follows(&wanted).is_err() {
            // It has ended, and all that it had with it.
            self.streamed.clear();
            match (self.begin)(self.sender.clone()) {
                Ok(stream) => self.stream = stream,
                Err(err) => tracing::error!("{:?}", err),
            }
        }
        self.look_at_the_rest(&wanted);
    }

    /// Fails if the stream did not start again.
    fn stream_follows(&mut self, wanted: &HashMap<&Path, bool>) -> Result<()> {
        let mut ended: Vec<_> = self
            .streamed
            .keys()
            .filter(|path| !wanted.contains_key(path.as_path()))
            .cloned()
            .collect();
        // A folder last: the files in it take no place before it goes.
        ended.sort_by(|a, b| b.cmp(a));
        for path in ended {
            match self.stream.unwatch(&path) {
                Err(err) if matches!(err.kind, ErrorKind::MaxFilesWatch) => {}
                Err(err) if matches!(err.kind, ErrorKind::WatchStartFailed) => {
                    tracing::error!("{:?}", err);
                    return Err(err);
                }
                _ => {
                    self.streamed.remove(&path);
                }
            }
        }
        let mut new: Vec<_> = wanted
            .iter()
            .filter(|(path, recursive)| {
                self.streamed.get(**path) != Some(*recursive)
            })
            .collect();
        // Folders first, as the files in them take no place then.
        new.sort_by_key(|(path, recursive)| (Reverse(**recursive), **path));
        for (path, recursive) in new {
            match self.stream.watch(path, mode_from_bool(*recursive)) {
                Ok(()) => {
                    self.streamed.insert(path.to_path_buf(), *recursive);
                }
                Err(err) => {
                    tracing::error!("{} is not watched: {:?}", path.display(), err);
                    if matches!(err.kind, ErrorKind::WatchStartFailed) {
                        return Err(err);
                    }
                }
            }
        }
        Ok(())
    }

    /// Looks at the files that the stream has not, each second. A folder is left out: a look at
    /// all in it takes too long.
    fn look_at_the_rest(&mut self, wanted: &HashMap<&Path, bool>) {
        let rest: HashSet<PathBuf> = wanted
            .keys()
            .filter(|path| !self.streamed.contains_key(**path) && path.is_file())
            .map(|path| path.to_path_buf())
            .collect();
        for path in self.looked_at.difference(&rest) {
            if let Some(looks) = &mut self.looks
                && let Err(err) = looks.unwatch(path)
            {
                tracing::debug!("{:?}", err);
            }
            if self.streamed.contains_key(path) {
                // It can have changed since the last look, before the stream had it.
                let kind = EventKind::Modify(ModifyKind::Any);
                let _ = self
                    .sender
                    .send(Ok(Event::new(kind).add_path(path.clone())));
            }
        }
        self.looked_at.retain(|path| rest.contains(path));
        for path in rest {
            if self.looked_at.contains(&path) {
                continue;
            }
            match self.look_at(&path) {
                Ok(()) => {
                    self.looked_at.insert(path);
                }
                Err(err) => tracing::error!("{:?}", err),
            }
        }
        if self.looked_at.is_empty() {
            self.looks = None;
        }
    }

    fn look_at(&mut self, path: &Path) -> Result<()> {
        let looks = match &mut self.looks {
            Some(looks) => looks,
            None => {
                let config =
                    Config::default().with_poll_interval(Duration::from_secs(1));
                let looks = PollWatcher::new(self.sender.clone(), config)?;
                self.looks.insert(looks)
            }
        };
        looks.watch(path, mode_from_bool(false))
    }
}

#[cfg(test)]
mod tests {
    use std::{
        path::{Path, PathBuf},
        time::Duration,
    };

    use crossbeam_channel::{Receiver, Sender, unbounded};
    use notify::{
        Config, Error, ErrorKind, Event, EventHandler, RecommendedWatcher,
        RecursiveMode, Result, Watcher, WatcherKind, recommended_watcher,
    };

    use super::{Inner, Stream};
    use crate::watcher::{FileWatcher, WatchToken, tests::Paths};

    /// A stream with room for two paths.
    struct Small {
        stream: RecommendedWatcher,
        paths: Vec<PathBuf>,
        refusal: fn() -> ErrorKind,
    }

    impl Watcher for Small {
        fn new<F: EventHandler>(_: F, _: Config) -> Result<Self> {
            unreachable!()
        }

        fn watch(&mut self, path: &Path, mode: RecursiveMode) -> Result<()> {
            if self.paths.len() == 2 {
                return Err(Error::new((self.refusal)()));
            }
            self.stream.watch(path, mode)?;
            self.paths.push(path.to_path_buf());
            Ok(())
        }

        fn unwatch(&mut self, path: &Path) -> Result<()> {
            self.paths.retain(|watched| watched != path);
            self.stream.unwatch(path)
        }

        fn kind() -> WatcherKind {
            WatcherKind::Fsevent
        }
    }

    fn small(
        sender: Sender<Result<Event>>,
        refusal: fn() -> ErrorKind,
    ) -> Result<Stream> {
        Ok(Box::new(Small {
            stream: recommended_watcher(sender)?,
            paths: Vec::new(),
            refusal,
        }))
    }

    /// Three files, a folder, and a watcher whose stream begins with `begin`.
    struct Set {
        files: [PathBuf; 3],
        folder: PathBuf,
        watcher: FileWatcher,
        reported: Receiver<(usize, PathBuf)>,
        _root: tempfile::TempDir,
    }

    impl Set {
        fn new(begin: fn(Sender<Result<Event>>) -> Result<Stream>) -> Self {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().canonicalize().unwrap();
            let files = ["a.txt", "b.txt", "c.txt"].map(|name| path.join(name));
            for file in &files {
                std::fs::write(file, "before").unwrap();
            }
            let folder = path.join("folder");
            std::fs::create_dir(&folder).unwrap();
            let (sender, rx_event) = unbounded();
            let (to, reported) = unbounded();
            let mut watcher = FileWatcher {
                rx_event: Some(rx_event),
                inner: Inner::with_streams(sender, begin),
                state: Default::default(),
            };
            watcher.notify(Paths(to));
            Self {
                files,
                folder,
                watcher,
                reported,
                _root: root,
            }
        }

        fn watch(&mut self, path: &Path, recursive: bool) {
            self.watcher.watch(path, recursive, WatchToken(1));
        }

        fn unwatch(&mut self, path: &Path) {
            self.watcher.unwatch(path, WatchToken(1));
        }

        /// How many paths the stream has, and how many are looked at.
        fn counts(&self) -> (usize, usize) {
            let inner = &self.watcher.inner;
            assert_eq!(inner.looks.is_some(), !inner.looked_at.is_empty());
            (inner.streamed.len(), inner.looked_at.len())
        }

        #[track_caller]
        fn hears_of(&self, path: &Path) {
            while self
                .reported
                .recv_timeout(Duration::from_millis(1500))
                .is_ok()
            {}
            std::fs::write(path, "after").unwrap();
            loop {
                match self.reported.recv_timeout(Duration::from_secs(20)) {
                    Ok((_, reported)) if reported == path => return,
                    Ok(_) => {}
                    Err(_) => panic!("no report of {path:?}"),
                }
            }
        }
    }

    #[test]
    fn a_file_that_the_stream_refuses_is_looked_at() {
        let mut set = Set::new(|sender| small(sender, || ErrorKind::MaxFilesWatch));
        let [a, b, c] = set.files.clone();
        for path in [&a, &b, &c] {
            set.watch(path, false);
        }
        assert_eq!(set.counts(), (2, 1));
        set.hears_of(&c);
        set.hears_of(&a);
        set.unwatch(&a);
        assert_eq!(set.counts(), (2, 0));
        set.hears_of(&c);
        set.unwatch(&c);
        set.unwatch(&b);
        assert_eq!(set.counts(), (0, 0));
    }

    #[test]
    fn what_changes_as_a_file_goes_over_to_the_stream_is_reported() {
        let mut set = Set::new(|sender| small(sender, || ErrorKind::MaxFilesWatch));
        let [a, b, c] = set.files.clone();
        for path in [&a, &b, &c] {
            set.watch(path, false);
        }
        std::thread::sleep(Duration::from_millis(1500));
        while set.reported.try_recv().is_ok() {}
        std::fs::write(&c, "after").unwrap();
        set.unwatch(&a);
        let reported = set.reported.recv_timeout(Duration::from_secs(20));
        assert_eq!(reported, Ok((1, c)));
    }

    #[test]
    fn a_folder_that_the_stream_refuses_is_tried_again() {
        let mut set = Set::new(|sender| small(sender, || ErrorKind::MaxFilesWatch));
        let ([a, b, _], folder) = (set.files.clone(), set.folder.clone());
        set.watch(&a, false);
        set.watch(&b, false);
        set.watch(&folder, true);
        assert_eq!(set.counts(), (2, 0));
        set.unwatch(&a);
        assert_eq!(set.counts(), (2, 0));
        set.hears_of(&folder.join("new.txt"));
    }

    #[test]
    fn a_stream_that_does_not_start_again_leaves_no_file_unwatched() {
        let mut set =
            Set::new(|sender| small(sender, || ErrorKind::WatchStartFailed));
        let [a, b, c] = set.files.clone();
        for path in [&a, &b, &c] {
            set.watch(path, false);
        }
        assert_eq!(set.counts(), (0, 3));
        for path in [&a, &b, &c] {
            set.hears_of(path);
        }
        set.unwatch(&b);
        assert_eq!(set.counts(), (2, 0));
        set.hears_of(&a);
    }

    #[test]
    fn a_path_is_watched_until_the_last_one_lets_go() {
        let mut set = Set::new(|sender| Ok(Box::new(recommended_watcher(sender)?)));
        let ([a, ..], folder) = (set.files.clone(), set.folder.clone());
        let inside = folder.join("inside.txt");
        std::fs::write(&inside, "before").unwrap();
        set.watch(&a, false);
        set.watch(&a, false);
        set.watch(&inside, false);
        set.watch(&folder, false);
        set.watcher.watch(&folder, true, WatchToken(2));
        assert_eq!(set.watcher.inner.streamed.get(&folder), Some(&true));
        set.unwatch(&a);
        set.hears_of(&a);
        set.unwatch(&a);
        set.watcher.unwatch(&folder, WatchToken(2));
        assert_eq!(set.watcher.inner.streamed.get(&folder), Some(&false));
        set.unwatch(&folder);
        assert_eq!(set.counts(), (1, 0));
        set.hears_of(&inside);
    }
}
