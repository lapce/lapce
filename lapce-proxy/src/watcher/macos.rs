use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::Duration,
};

use crossbeam_channel::Sender;
use notify::{
    Config, Event, EventKind, PollWatcher, RecommendedWatcher, Result, Watcher,
    event::ModifyKind, recommended_watcher,
};

use super::{Watchee, mode_from_bool};

type Begin = dyn FnMut(&Path, bool) -> Result<RecommendedWatcher> + Send;

/// A stream of FSEvents for each folder, and a look at the time of each file that is in none of
/// them. One stream for all is ended and begun anew as paths come and go, and loses reports on the
/// way. A file gets none, as macOS has 1024 for all programs together.
pub(super) struct Inner {
    sender: Sender<Result<Event>>,
    begin: Box<Begin>,
    /// Each with whether it has all that is below its path.
    streams: HashMap<PathBuf, (bool, RecommendedWatcher)>,
    looks: Option<PollWatcher>,
    looked_at: HashSet<PathBuf>,
    look_every: Duration,
}

impl Inner {
    pub(super) fn new(sender: Sender<Result<Event>>) -> Self {
        let to = sender.clone();
        let begin = move |path: &Path, recursive| {
            let mut stream = recommended_watcher(to.clone())?;
            stream.watch(path, mode_from_bool(recursive))?;
            Ok(stream)
        };
        Self::beginning_with(sender, Box::new(begin))
    }

    fn beginning_with(sender: Sender<Result<Event>>, begin: Box<Begin>) -> Self {
        Self {
            sender,
            begin,
            streams: HashMap::new(),
            looks: None,
            looked_at: HashSet::new(),
            look_every: Duration::from_secs(1),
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
        let mut in_order: Vec<_> =
            wanted.iter().map(|(of, all)| (*of, *all)).collect();
        // Those with all that is in them first, as what is in one needs nothing of its own.
        in_order.sort_by_key(|(path, recursive)| (Reverse(*recursive), *path));
        let mut files = HashSet::new();
        for (path, recursive) in in_order {
            let is_there = self
                .streams
                .get(path)
                .is_some_and(|(is, _)| *is == recursive);
            if is_there || self.is_in_a_stream(path, &wanted) {
                continue;
            }
            // One that is looked at can be gone for a while.
            if self.looked_at.contains(path) || !path.is_dir() {
                files.insert(path.to_path_buf());
                continue;
            }
            match (self.begin)(path, recursive) {
                Ok(stream) => {
                    self.streams.insert(path.to_path_buf(), (recursive, stream));
                }
                // A look at all that is in it would take too long.
                Err(err) => {
                    tracing::error!("{} is not watched: {:?}", path.display(), err)
                }
            }
        }
        self.look_at(files, &wanted);
        self.streams
            .retain(|path, _| wanted.contains_key(path.as_path()));
    }

    /// Whether a folder around `path` that is wanted has a stream with all in it.
    fn is_in_a_stream(&self, path: &Path, wanted: &HashMap<&Path, bool>) -> bool {
        path.ancestors().skip(1).any(|folder| {
            wanted.contains_key(folder)
                && self.streams.get(folder).is_some_and(|(all, _)| *all)
        })
    }

    /// Looks at `files` from now on, and at no others.
    fn look_at(&mut self, files: HashSet<PathBuf>, wanted: &HashMap<&Path, bool>) {
        for path in self.looked_at.difference(&files) {
            if let Some(looks) = &mut self.looks
                && let Err(err) = looks.unwatch(path)
            {
                tracing::debug!("{:?}", err);
            }
            if wanted.contains_key(path.as_path()) {
                // It can have changed since the last look, before a stream had it.
                let kind = EventKind::Modify(ModifyKind::Any);
                let _ = self
                    .sender
                    .send(Ok(Event::new(kind).add_path(path.clone())));
            }
        }
        self.looked_at.retain(|path| files.contains(path));
        for path in files {
            if self.looked_at.contains(&path) {
                continue;
            }
            match self.begin_to_look_at(&path) {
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

    fn begin_to_look_at(&mut self, path: &Path) -> Result<()> {
        let looks = match &mut self.looks {
            Some(looks) => looks,
            None => {
                let config = Config::default().with_poll_interval(self.look_every);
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
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering::Relaxed},
        },
        time::Duration,
    };

    use crossbeam_channel::{Receiver, unbounded};
    use notify::{Error, ErrorKind};

    use super::Inner;
    use crate::watcher::{FileWatcher, WatchToken, tests::Paths};

    /// Three files, a folder beside them, and a watcher that gets as many streams as there is room for.
    struct Set {
        files: [PathBuf; 3],
        folder: PathBuf,
        watcher: FileWatcher,
        room: Arc<AtomicUsize>,
        reported: Receiver<(usize, PathBuf)>,
        _root: tempfile::TempDir,
    }

    impl Set {
        fn new(room: usize) -> Self {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().canonicalize().unwrap();
            let files = ["a.txt", "b.txt", "c.txt"].map(|name| path.join(name));
            for file in &files {
                std::fs::write(file, "before").unwrap();
            }
            let folder = path.join("folder");
            std::fs::create_dir(&folder).unwrap();
            let room = Arc::new(AtomicUsize::new(room));
            let (sender, rx_event) = unbounded();
            let mut begin = Inner::new(sender.clone()).begin;
            let left = room.clone();
            let begin = move |path: &Path, recursive| {
                if left.load(Relaxed) == 0 {
                    return Err(Error::new(ErrorKind::MaxFilesWatch));
                }
                left.fetch_sub(1, Relaxed);
                begin(path, recursive)
            };
            let mut watcher = FileWatcher {
                rx_event: Some(rx_event),
                inner: Inner::beginning_with(sender, Box::new(begin)),
                state: Default::default(),
            };
            let (to, reported) = unbounded();
            watcher.notify(Paths(to));
            Self {
                files,
                folder,
                watcher,
                room,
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

        /// The paths with a stream, and those that are looked at.
        fn watched(&self) -> (Vec<&Path>, Vec<&Path>) {
            let inner = &self.watcher.inner;
            assert_eq!(inner.looks.is_some(), !inner.looked_at.is_empty());
            let sorted = |mut paths: Vec<_>| {
                paths.sort();
                paths
            };
            let streams = inner.streams.keys().map(PathBuf::as_path);
            let looked_at = inner.looked_at.iter().map(PathBuf::as_path);
            (sorted(streams.collect()), sorted(looked_at.collect()))
        }

        fn is_whole(&self, folder: &Path) -> Option<bool> {
            Some(self.watcher.inner.streams.get(folder)?.0)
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
    fn a_file_is_looked_at_and_gets_no_stream() {
        let mut set = Set::new(usize::MAX);
        let [a, b, c] = set.files.clone();
        for path in [&a, &b, &c] {
            set.watch(path, false);
        }
        let all = vec![&*a, &*b, &*c];
        assert_eq!(set.watched(), (vec![], all.clone()));
        set.hears_of(&c);
        std::fs::remove_file(&b).unwrap();
        set.hears_of(&a);
        let folder = set.folder.clone();
        set.watch(&folder, false);
        assert_eq!(set.watched(), (vec![&*folder], all));
        set.hears_of(&b);
        for path in [&folder, &a, &b, &c] {
            set.unwatch(path);
        }
        assert_eq!(set.watched(), (vec![], vec![]));
    }

    #[test]
    fn what_changes_before_the_folder_of_a_file_gets_a_stream_is_reported() {
        let mut set = Set::new(usize::MAX);
        // So that it is looked at as that begins and never again.
        set.watcher.inner.look_every = Duration::from_secs(3600);
        let folder = set.folder.clone();
        let file = folder.join("inside.txt");
        std::fs::write(&file, "before").unwrap();
        set.watch(&file, false);
        std::thread::sleep(Duration::from_secs(1));
        assert!(set.reported.is_empty());
        std::fs::write(&file, "after").unwrap();
        // The new stream would still hear of what is only some milliseconds old.
        std::thread::sleep(Duration::from_secs(1));
        set.watcher.watch(&folder, true, WatchToken(2));
        assert_eq!(set.watched(), (vec![&*folder], vec![]));
        let reported = set.reported.recv_timeout(Duration::from_secs(20));
        assert_eq!(reported, Ok((1, file)));
    }

    #[test]
    fn a_folder_without_a_stream_is_tried_again() {
        let mut set = Set::new(0);
        let ([a, ..], folder) = (set.files.clone(), set.folder.clone());
        let inside = folder.join("inside.txt");
        std::fs::write(&inside, "before").unwrap();
        set.watch(&folder, true);
        set.watch(&inside, false);
        assert_eq!(set.watched(), (vec![], vec![&*inside]));
        set.room.store(1, Relaxed);
        set.watch(&a, false);
        assert_eq!(set.watched(), (vec![&*folder], vec![&*a]));
        set.hears_of(&folder.join("new.txt"));
        set.hears_of(&inside);
    }

    #[test]
    fn a_file_in_a_watched_folder_is_not_looked_at() {
        let mut set = Set::new(usize::MAX);
        let ([a, ..], folder) = (set.files.clone(), set.folder.clone());
        set.watch(&folder, true);
        let inside = folder.join("inside.txt");
        std::fs::write(&inside, "before").unwrap();
        set.watch(&inside, false);
        assert_eq!(set.watched(), (vec![&*folder], vec![]));
        // It leads out of the folder, whose stream has nothing of it.
        let link = folder.join("link.txt");
        std::os::unix::fs::symlink(&a, &link).unwrap();
        set.watch(&link, false);
        assert_eq!(set.watched(), (vec![&*folder], vec![&*a]));
        set.unwatch(&link);
        set.unwatch(&folder);
        assert_eq!(set.watched(), (vec![], vec![&*inside]));
        set.hears_of(&inside);
    }

    #[test]
    fn a_path_is_watched_until_the_last_one_lets_go() {
        let mut set = Set::new(usize::MAX);
        let ([a, ..], folder) = (set.files.clone(), set.folder.clone());
        set.watch(&a, false);
        set.watch(&a, false);
        set.watcher.watch(&folder, true, WatchToken(2));
        set.watch(&folder, false);
        assert_eq!(set.is_whole(&folder), Some(true));
        set.unwatch(&a);
        set.hears_of(&a);
        set.unwatch(&a);
        set.watcher.unwatch(&folder, WatchToken(2));
        assert_eq!(set.is_whole(&folder), Some(false));
        set.hears_of(&folder.join("new.txt"));
        set.unwatch(&folder);
        assert_eq!(set.watched(), (vec![], vec![]));
    }

    #[test]
    fn an_error_does_not_end_the_reports() {
        let mut set = Set::new(usize::MAX);
        let folder = set.folder.clone();
        set.watch(&folder, true);
        let error = Error::new(ErrorKind::WatchStartFailed);
        set.watcher.inner.sender.send(Err(error)).unwrap();
        set.hears_of(&folder.join("new.txt"));
    }
}
