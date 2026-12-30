//! The walks through the folders of worktrees, which see how much room each takes on the disk, and
//! what is in it at any depth.

use std::{
    collections::{HashMap, HashSet},
    fs::Metadata,
    io::ErrorKind,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant, SystemTime},
};

use crossbeam_channel::{Receiver, Sender, TryRecvError, unbounded};
use lapce_rpc::{
    clean_up::{Reason, Walked},
    core::{CoreNotification, CoreRpcHandler},
};
use parking_lot::Mutex;
use walkdir::{DirEntry, WalkDir};

use super::folder::{is_build_folder, is_finders};

/// How many files are passed between two looks at what is wanted.
const AT_ONCE: usize = 1_000;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

struct Wanted {
    folders: Vec<PathBuf>,
    /// How long ago a walk can have begun that will do.
    within: Duration,
}

/// Goes through one worktree after the other while the app asks for them, on a thread of its own.
#[derive(Default)]
pub(crate) struct WalksWorktrees {
    thread: Mutex<Option<Sender<Wanted>>>,
}

impl WalksWorktrees {
    pub(crate) fn want(
        &self,
        folders: Vec<PathBuf>,
        within: Duration,
        core_rpc: &CoreRpcHandler,
    ) {
        let mut thread = self.thread.lock();
        if folders.is_empty() && thread.is_none() {
            return;
        }
        let sender = thread.get_or_insert_with(|| {
            let (sender, news) = unbounded();
            let core_rpc = core_rpc.clone();
            thread::spawn(move || {
                run(&news, &mut |walked| {
                    let walked = walked.clone();
                    core_rpc
                        .notification(CoreNotification::WorktreeWalked { walked });
                })
            });
            sender
        });
        if let Err(err) = sender.send(Wanted { folders, within }) {
            tracing::error!("{err:?}");
        }
    }
}

fn run(news: &Receiver<Wanted>, tell: &mut dyn FnMut(&Walked)) {
    let mut known: HashMap<PathBuf, (Instant, Walked)> = HashMap::new();
    let mut wanted = Wanted {
        folders: Vec::new(),
        within: Duration::ZERO,
    };
    loop {
        let first = match wanted.folders.is_empty() {
            true => match news.recv() {
                Ok(first) => Some(first),
                Err(_) => return,
            },
            false => None,
        };
        if let Some(last) = first.into_iter().chain(news.try_iter()).last() {
            wanted = last;
        }
        if wanted.folders.is_empty() {
            continue;
        }
        let folder = wanted.folders.remove(0);
        if let Some((begun, walked)) = known.get(&folder)
            && begun.elapsed() < wanted.within
        {
            tell(walked);
            continue;
        }
        let goes_on = &mut || is_wanted(news, &folder, &mut wanted);
        let begun = Instant::now();
        if let Some(walked) = walk(&folder, SystemTime::now(), goes_on) {
            tell(&walked);
            known.insert(folder, (begun, walked));
        }
    }
}

/// Whether the walk through `folder` goes on, by what was asked for since it began. It does not begin
/// anew after it.
fn is_wanted(news: &Receiver<Wanted>, folder: &Path, wanted: &mut Wanted) -> bool {
    let mut last = None;
    loop {
        match news.try_recv() {
            Ok(next) => last = Some(next),
            Err(TryRecvError::Empty) => break,
            // Nobody is there any more.
            Err(TryRecvError::Disconnected) => {
                wanted.folders.clear();
                return false;
            }
        }
    }
    let Some(last) = last else {
        return true;
    };
    *wanted = last;
    let count = wanted.folders.len();
    wanted.folders.retain(|of| of != folder);
    wanted.folders.len() < count
}

/// None if it was stopped. Of each kind of reason it has the first alone.
pub(super) fn walk(
    folder: &Path,
    now: SystemTime,
    goes_on: &mut dyn FnMut() -> bool,
) -> Option<Walked> {
    let mut walk = Walk {
        folder,
        now,
        disk: std::fs::symlink_metadata(folder)
            .ok()
            .and_then(|of| disk_of(&of)),
        walked: Walked {
            folder: folder.to_path_buf(),
            ..Walked::default()
        },
        seen: HashSet::new(),
        made_again: None,
    };
    let mut all = WalkDir::new(folder).into_iter();
    let mut passed = 0;
    while let Some(entry) = all.next() {
        passed += 1;
        if passed % AT_ONCE == 0 && !goes_on() {
            return None;
        }
        match entry {
            Ok(entry) => {
                if !walk.is_on_its_disk(&entry) {
                    all.skip_current_dir();
                }
            }
            Err(err) => {
                let place = err.path().unwrap_or(folder);
                let kind = err.io_error().map(|err| err.kind());
                match kind {
                    // It is gone since its folder was read.
                    Some(ErrorKind::NotFound) => {}
                    Some(ErrorKind::PermissionDenied) => {
                        let place = walk.place(place);
                        walk.found(Reason::NoAccess(place));
                    }
                    _ => walk.found(Reason::NotKnown(err.to_string())),
                }
            }
        }
    }
    Some(walk.walked)
}

struct Walk<'a> {
    folder: &'a Path,
    now: SystemTime,
    disk: Option<u64>,
    walked: Walked,
    seen: HashSet<(u64, u64)>,
    /// How deep the folder is within which no file counts as one of the person.
    made_again: Option<usize>,
}

impl Walk<'_> {
    fn found(&mut self, reason: Reason) {
        let kind = std::mem::discriminant(&reason);
        let mut all = self.walked.reasons.iter();
        if !all.any(|known| std::mem::discriminant(known) == kind) {
            self.walked.reasons.push(reason);
        }
    }

    fn place(&self, path: &Path) -> String {
        match path.strip_prefix(self.folder) {
            Ok(place) if place != Path::new("") => place.display().to_string(),
            _ => path.display().to_string(),
        }
    }

    /// Takes it in, unless another disk is mounted there.
    fn is_on_its_disk(&mut self, entry: &DirEntry) -> bool {
        let of = match entry.metadata() {
            Ok(of) => of,
            Err(err) => {
                let kind = err.io_error().map(|err| err.kind());
                if kind != Some(ErrorKind::NotFound) {
                    self.found(Reason::NotKnown(err.to_string()));
                }
                return true;
            }
        };
        let (path, depth) = (entry.path(), entry.depth());
        if of.is_dir() && disk_of(&of) != self.disk {
            self.found(Reason::HasDisk);
            return false;
        }
        self.walked.size += on_disk(&of, &mut self.seen);
        if self.made_again.is_some_and(|above| depth <= above) {
            self.made_again = None;
        }
        let is_locked = is_locked(&of);
        if is_locked {
            self.found(Reason::Locked(self.place(path)));
        }
        // git's own file of the worktree.
        if depth == 1 && entry.file_name() == ".git" {
            return true;
        }
        if entry.file_name() == ".git" {
            let place = path.parent().unwrap_or(path);
            self.found(Reason::HasClone(self.place(place)));
        }
        if of.is_dir() {
            // Nobody can write into one that is locked.
            if !is_locked && !can_be_emptied(path) {
                self.found(Reason::NoAccess(self.place(path)));
            }
            let is_bare = ["objects", "refs"]
                .iter()
                .all(|name| path.join(name).is_dir())
                && path.join("HEAD").is_file();
            if is_bare {
                self.found(Reason::HasClone(self.place(path)));
            }
            let is_made_again = is_build_folder(path) || entry.file_name() == ".git";
            if self.made_again.is_none() && is_made_again {
                self.made_again = Some(depth);
            }
        } else if self.made_again.is_none() {
            let written = of.modified();
            let is_old = written.is_ok_and(|at| {
                self.now.duration_since(at).is_ok_and(|ago| ago >= DAY)
            });
            if !is_old && !is_finders(path) {
                self.found(Reason::ChangedToday);
            }
        }
        true
    }
}

/// Whether what is in it can be seen and deleted, as far as that can be asked.
#[cfg(unix)]
fn can_be_emptied(folder: &Path) -> bool {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};

    let Ok(path) = CString::new(folder.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `path` ends with a zero.
    unsafe { libc::access(path.as_ptr(), libc::R_OK | libc::W_OK | libc::X_OK) == 0 }
}

#[cfg(not(unix))]
fn can_be_emptied(_: &Path) -> bool {
    true
}

/// Whether nobody can delete it before that is taken back, as Finder has it for a file.
#[cfg(target_os = "macos")]
fn is_locked(of: &Metadata) -> bool {
    let all =
        libc::UF_IMMUTABLE | libc::UF_APPEND | libc::SF_IMMUTABLE | libc::SF_APPEND;
    std::os::macos::fs::MetadataExt::st_flags(of) & all != 0
}

#[cfg(not(target_os = "macos"))]
fn is_locked(_: &Metadata) -> bool {
    false
}

#[cfg(unix)]
fn disk_of(of: &Metadata) -> Option<u64> {
    Some(std::os::unix::fs::MetadataExt::dev(of))
}

#[cfg(not(unix))]
fn disk_of(_: &Metadata) -> Option<u64> {
    None
}

/// A file that has two names in the folder is there once.
#[cfg(unix)]
fn on_disk(of: &Metadata, seen: &mut HashSet<(u64, u64)>) -> u64 {
    use std::os::unix::fs::MetadataExt;

    let is_new = of.is_dir() || of.nlink() < 2 || seen.insert((of.dev(), of.ino()));
    if is_new { of.blocks() * 512 } else { 0 }
}

#[cfg(not(unix))]
fn on_disk(of: &Metadata, _: &mut HashSet<(u64, u64)>) -> u64 {
    of.len()
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::{Path, PathBuf},
        sync::mpsc,
        thread,
        time::{Duration, SystemTime},
    };

    use crossbeam_channel::unbounded;
    use lapce_rpc::clean_up::{Reason, Walked};

    use super::{AT_ONCE, Wanted, run, walk};

    const LONG: Duration = Duration::from_secs(20);

    fn later() -> SystemTime {
        SystemTime::now() + Duration::from_secs(2 * 24 * 60 * 60)
    }

    fn walked(folder: &Path) -> Walked {
        walk(folder, later(), &mut || true).unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn a_file_with_two_names_takes_its_room_once() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        let empty = walked(folder).size;
        fs::write(folder.join("a"), vec![1; 100_000]).unwrap();
        let one = walked(folder).size;
        assert!(one >= empty + 100_000, "{empty} {one}");
        fs::hard_link(folder.join("a"), folder.join("b")).unwrap();
        assert_eq!(walked(folder).size, one);
        // One with holes takes less than its length, and a link not what it leads to.
        let holes = fs::File::create(folder.join("c")).unwrap();
        holes.set_len(1 << 30).unwrap();
        std::os::unix::fs::symlink("/", folder.join("d")).unwrap();
        assert!(walked(folder).size < one + 100_000);
    }

    #[test]
    fn a_repository_of_its_own_is_found_at_any_depth() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        fs::write(folder.join(".git"), "gitdir: x").unwrap();
        fs::create_dir_all(folder.join("node_modules/a")).unwrap();
        assert_eq!(walked(folder).reasons, []);
        let bare = folder.join("node_modules/a/bare");
        for name in ["objects", "refs"] {
            fs::create_dir_all(bare.join(name)).unwrap();
        }
        assert_eq!(walked(folder).reasons, []);
        fs::write(bare.join("HEAD"), "").unwrap();
        let is_at = |place: PathBuf| {
            let place = place.display().to_string();
            assert_eq!(walked(folder).reasons, [Reason::HasClone(place)]);
        };
        is_at(["node_modules", "a", "bare"].iter().collect());
        fs::remove_dir_all(&bare).unwrap();
        fs::create_dir(folder.join("node_modules/a/.git")).unwrap();
        is_at(["node_modules", "a"].iter().collect());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_without_access_is_named() {
        use std::os::unix::fs::PermissionsExt;

        // SAFETY: it has no conditions.
        if unsafe { libc::getuid() } == 0 {
            // Root has access to all.
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let inner = folder.path().join("node_modules/a");
        fs::create_dir_all(&inner).unwrap();
        let of_mode = |mode| {
            let mode = fs::Permissions::from_mode(mode);
            fs::set_permissions(&inner, mode).unwrap();
            walked(folder.path()).reasons
        };
        assert_eq!(of_mode(0o700), []);
        let none = Reason::NoAccess("node_modules/a".to_string());
        for mode in [0o500, 0o300, 0o000] {
            assert_eq!(of_mode(mode), std::slice::from_ref(&none), "{mode:o}");
        }
        of_mode(0o700);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_file_that_finder_has_locked_is_named() {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};

        /// Unlocked in the end, as nobody could delete the folder of the test.
        struct Locks(CString);

        impl Locks {
            fn set(&self, flags: libc::c_uint) -> bool {
                // SAFETY: it ends with a zero.
                unsafe { libc::chflags(self.0.as_ptr(), flags) == 0 }
            }
        }

        impl Drop for Locks {
            fn drop(&mut self) {
                self.set(0);
            }
        }

        let folder = tempfile::tempdir().unwrap();
        let inner = folder.path().join("node_modules");
        fs::create_dir(&inner).unwrap();
        let file = inner.join("a");
        fs::write(&file, "").unwrap();
        for (place, name) in [(&file, "node_modules/a"), (&inner, "node_modules")] {
            let locks = CString::new(place.as_os_str().as_bytes());
            let locks = Locks(locks.unwrap());
            for flags in [libc::UF_IMMUTABLE, libc::UF_APPEND, 0] {
                assert!(locks.set(flags));
                let locked = Reason::Locked(name.to_string());
                let locked = (flags != 0).then_some(locked);
                let found = walked(folder.path()).reasons;
                assert_eq!(found, Vec::from_iter(locked), "{flags:x}");
            }
        }
    }

    /// Each walk of `run`, as its folder and size, while the folders are asked for.
    #[test]
    fn a_walk_that_is_young_enough_is_told_again() {
        let folder = tempfile::tempdir().unwrap();
        let [a, b] = ["a", "b"].map(|name| folder.path().join(name));
        for folder in [&a, &b] {
            fs::create_dir(folder).unwrap();
        }
        let (sender, news) = unbounded();
        let (tell, told) = mpsc::channel();
        let thread = thread::spawn(move || {
            run(&news, &mut |walked| tell.send(walked.clone()).unwrap())
        });
        let ask = |folders: &[&PathBuf], within| {
            let folders = folders.iter().map(|of| of.to_path_buf()).collect();
            sender.send(Wanted { folders, within }).unwrap();
        };
        let next = || told.recv_timeout(LONG).unwrap();
        ask(&[&b, &a], Duration::ZERO);
        let [of_b, of_a] = [next(), next()];
        assert_eq!([&of_b.folder, &of_a.folder], [&b, &a], "in their order");
        fs::create_dir(a.join(".x")).unwrap();
        fs::write(a.join(".x/y"), vec![1; 100_000]).unwrap();
        ask(&[&a], Duration::from_secs(60 * 60));
        assert_eq!(next(), of_a);
        ask(&[&a], Duration::ZERO);
        assert!(next().size > of_a.size);
        drop(sender);
        thread.join().unwrap();
        assert!(told.try_recv().is_err());
    }

    #[test]
    fn what_is_asked_for_meanwhile_ends_a_walk_or_not() {
        let [a, b, c] = ["a", "b", "c"].map(PathBuf::from);
        let (sender, news) = unbounded();
        let of = |folders: &[&PathBuf], seconds| Wanted {
            folders: folders.iter().map(|of| of.to_path_buf()).collect(),
            within: Duration::from_secs(seconds),
        };
        let mut wanted = of(&[&b], 1);
        let goes_on = |wanted: &mut Wanted| super::is_wanted(&news, &a, wanted);
        assert!(goes_on(&mut wanted));
        assert_eq!(wanted.folders, std::slice::from_ref(&b));
        // What is asked for last counts, and it is not walked through again after it.
        sender.send(of(&[&b], 2)).unwrap();
        sender.send(of(&[&c, &a], 3)).unwrap();
        assert!(goes_on(&mut wanted));
        assert_eq!(
            (&wanted.folders[..], wanted.within.as_secs()),
            (&[c][..], 3)
        );
        sender.send(of(&[&a], 1)).unwrap();
        sender.send(of(&[&b], 4)).unwrap();
        assert!(!goes_on(&mut wanted));
        assert_eq!(wanted.folders, std::slice::from_ref(&b));
        sender.send(of(&[&a, &b], 4)).unwrap();
        drop(sender);
        goes_on(&mut wanted);
        assert!(!goes_on(&mut wanted));
        assert!(wanted.folders.is_empty(), "nobody hears of it");
    }

    fn with_many() -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        for n in 0..AT_ONCE * 2 {
            fs::write(folder.path().join(n.to_string()), "").unwrap();
        }
        folder
    }

    #[test]
    fn walks_end_with_the_window_tab() {
        let folder = with_many();
        let (sender, news) = unbounded();
        let folders = vec![folder.path().to_path_buf(); 2];
        let within = Duration::ZERO;
        sender.send(Wanted { folders, within }).unwrap();
        drop(sender);
        run(&news, &mut |walked| panic!("{walked:?}"));
    }

    #[test]
    fn a_walk_ends_once_it_is_not_wanted() {
        let folder = with_many();
        let mut looks = 0;
        let mut goes_on = |goes_on: bool| {
            looks = 0;
            let walked = walk(folder.path(), later(), &mut || {
                looks += 1;
                goes_on
            });
            (walked.is_some(), looks)
        };
        assert_eq!(goes_on(true), (true, 2));
        assert_eq!(goes_on(false), (false, 1));
    }
}
