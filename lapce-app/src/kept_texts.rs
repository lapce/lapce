//! The texts that are not saved, on the disk. Each window tab keeps its own in files of its own,
//! and holds a lock beside them for as long as it is open. The system lets go of that however Lapce
//! ends, and the next tab that opens in the same place, of any Lapce, takes the texts that nobody
//! holds.

use std::{
    collections::{HashMap, HashSet},
    fmt::{Display, Formatter},
    fs::{self, File, TryLockError},
    io::{Read, Seek, Write},
    path::PathBuf,
    str::FromStr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::SystemTime,
};

use anyhow::Result;
use floem_rope::Rope;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    id::WindowTabId,
    stored_files::StoredFiles,
    unsaved_tabs::Unsaved,
    workspace::{LapceWorkspace, LapceWorkspaceType},
};

/// What a window tab is open on: a path is another folder on another machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub machine: LapceWorkspaceType,
    pub folder: Option<PathBuf>,
}

impl Place {
    pub fn of(workspace: &LapceWorkspace) -> Self {
        let folder = workspace.path.as_ref();
        Self {
            machine: workspace.kind.clone(),
            // "folder/" is "folder".
            folder: folder.map(|path| path.components().collect()),
        }
    }
}

/// The file that says what a window tab keeps.
#[derive(Serialize, Deserialize)]
struct Index {
    place: Place,
    /// With the name of its file in the place of each text.
    kept: Vec<Unsaved>,
}

#[derive(Default)]
struct OpenTab {
    /// That of what was asked last to be kept. What was asked before it is of no use any more.
    turn: u64,
    held: Option<Held>,
    /// The texts that were kept last with their names, so that only another one is read through.
    names: Names,
}

type Names = Vec<(Rope, String)>;

/// What an open window tab keeps.
struct Held {
    name: String,
    lock: File,
    /// The files of its texts, as they were last put.
    texts: HashSet<String>,
    message: String,
    written: u64,
    is_there: bool,
}

/// What nobody had, for the one that takes it.
struct Free {
    name: String,
    kept: Vec<Unsaved>,
    lock: File,
    files: Vec<PathBuf>,
}

#[derive(Clone)]
pub struct KeptTexts {
    folder: PathBuf,
    files: StoredFiles,
    tabs: Arc<Mutex<HashMap<WindowTabId, OpenTab>>>,
    /// The locks of tabs that have ended, till all of theirs is on the disk.
    ending: Arc<Mutex<HashMap<String, File>>>,
    #[cfg(test)]
    has_no_locks: bool,
}

const INDEX: &str = "tabs";
const LOCK: &str = "lock";
/// In the name of a file that could not be read.
const UNREADABLE: &str = "unreadable-";

/// How old, in milliseconds, what no list names is when it goes. Another Lapce can be at making it.
const MAKING: u64 = 60_000;

impl KeptTexts {
    pub fn new(folder: PathBuf, files: StoredFiles) -> Self {
        Self {
            folder,
            files,
            tabs: Arc::default(),
            ending: Arc::default(),
            #[cfg(test)]
            has_no_locks: false,
        }
    }

    /// Begins with no open window tab.
    pub fn begin(&self) {
        self.tabs.lock().clear();
        self.ending.lock().clear();
    }

    fn file(&self, name: &str, of: &str) -> PathBuf {
        self.folder.join(format!("{name}.{of}"))
    }

    /// Takes all that is kept for `place` and that no open window tab has, for the tab `id` that
    /// opens there, with `before` in front, which was kept elsewhere. An error if it could not be
    /// kept for that one: it stays where it is too then. Otherwise the files that have it now.
    pub fn open(
        &self,
        id: WindowTabId,
        place: &Place,
        before: Vec<Unsaved>,
    ) -> (Vec<Unsaved>, Result<Vec<PathBuf>>) {
        let mut all = before;
        let mut taken = Vec::new();
        for name in self.names() {
            match self.take(&name, place) {
                Ok(Some(free)) => {
                    all.extend(free.kept.iter().cloned());
                    taken.push(free);
                }
                Ok(None) => {}
                Err(err) => tracing::error!("{name}: {err:?}"),
            }
        }
        let own = match self.keep(id, place, &all) {
            Ok(own) => own,
            Err(err) => return (all, Err(err)),
        };
        for free in taken {
            // It is there as its own before that of the other goes.
            for file in free.files {
                self.files.remove(file, &own);
            }
            let lock_file = self.file(&free.name, LOCK);
            let lock = Mutex::new(Some(free.lock));
            self.files.run(&own, move || {
                lock.lock().take();
                let _ = fs::remove_file(&lock_file);
            });
        }
        let this = self.clone();
        self.files.run(&own, move || this.clean());
        (all, Ok(own))
    }

    /// The files on the disk, as their name and what they are of it.
    fn on_disk(&self) -> Vec<(String, String)> {
        let entries = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        let parts = entries.filter_map(|entry| {
            let file = entry.file_name().into_string().ok()?;
            let (name, of) = file.split_once('.')?;
            Some((name.to_string(), of.to_string()))
        });
        parts.collect()
    }

    /// Removes what a Lapce that was killed left without a list that names it.
    fn clean(&self) {
        let mut all: HashMap<_, Vec<_>> = HashMap::new();
        for (name, of) in self.on_disk() {
            all.entry(name).or_default().push(of);
        }
        let is_named = |of: &String| of == INDEX || of.contains(UNREADABLE);
        all.retain(|_, all| !all.iter().any(is_named));
        let now = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default();
        for (name, all) in all {
            let made = name.split('-').next().and_then(|made| made.parse().ok());
            let age = made.map(|made| (now.as_millis() as u64).saturating_sub(made));
            if age.is_none_or(|age| age < MAKING) {
                continue;
            }
            let Ok(Some(lock)) = self.lock(&name) else {
                continue;
            };
            // The one that held it can have written it just before it ended.
            if !self.file(&name, INDEX).exists() {
                let files = all.iter().filter(|of| *of != LOCK);
                for of in files.map(String::as_str).chain([LOCK]) {
                    let _ = fs::remove_file(self.file(&name, of));
                }
            }
            drop(lock);
        }
    }

    /// The names of those that are on the disk or on their way there, the oldest first.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = self.ending.lock().keys().cloned().collect();
        let entries = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        names.extend(entries.filter_map(|entry| {
            let file = entry.file_name().into_string().ok()?;
            let name = file.strip_suffix(INDEX)?.strip_suffix('.')?;
            Some(name.to_string())
        }));
        names.sort();
        names.dedup();
        names
    }

    /// What `name` keeps, if that is for `place` and nobody has it.
    fn take(&self, name: &str, place: &Place) -> Result<Option<Free>> {
        let path = self.file(name, INDEX);
        let index = self.files.read_or_put_aside::<Index>(&path);
        if !index.is_ok_and(|index| index.place == *place) {
            return Ok(None);
        }
        let ending = self.ending.lock().remove(name);
        let lock = match ending {
            Some(lock) => Some(lock),
            None => self.lock(name)?,
        };
        let Some(lock) = lock else {
            return Ok(None);
        };
        // Another Lapce can have taken it since.
        let Ok(Index { mut kept, .. }) = self.files.read(&path) else {
            return Ok(None);
        };
        let mut files = vec![path];
        let mut unreadable = Vec::new();
        let mut read = |text: &mut Rope| {
            let file = self.file(name, &text.to_string());
            match self.files.read_text(&file) {
                Ok(read) => {
                    *text = Rope::from(read);
                    files.push(file);
                    true
                }
                // It stays on the disk, for a person to look at.
                Err(err) => {
                    tracing::error!("{}: {err:?}", file.display());
                    unreadable.push(file);
                    false
                }
            }
        };
        for unsaved in &mut kept {
            unsaved.tabs.retain_mut(|tab| {
                tab.retain_texts(&mut read);
                tab.is_unsaved()
            });
        }
        // What no list names was given up, or is half written.
        for (_, of) in self.on_disk().into_iter().filter(|(of, _)| of == name) {
            let file = self.file(name, &of);
            let is_known = files.contains(&file) || unreadable.contains(&file);
            if !is_known && of != LOCK && !of.contains(UNREADABLE) {
                files.push(file);
            }
        }
        let name = name.to_string();
        Ok(Some(Free {
            name,
            kept,
            lock,
            files,
        }))
    }

    /// Keeps `all` as what the open tab `id` has, and gives the files. What has no time is of now, if
    /// it is not as it was.
    pub fn keep(
        &self,
        id: WindowTabId,
        place: &Place,
        all: &[Unsaved],
    ) -> Result<Vec<PathBuf>> {
        let mut tabs = self.tabs.lock();
        let tab = tabs.entry(id).or_default();
        tab.turn += 1;
        let turn = tab.turn;
        drop(tabs);
        self.keep_in(turn, id, place, all)
    }

    /// As [`Self::keep`], on the thread that writes, if the tab `id` is open and nothing newer is
    /// kept till then. Gives the bytes of the texts that are others than those kept last.
    pub fn keep_soon(
        &self,
        id: WindowTabId,
        place: Place,
        mut unsaved: Unsaved,
    ) -> usize {
        let mut tabs = self.tabs.lock();
        let Some(tab) = tabs.get_mut(&id) else {
            return 0;
        };
        tab.turn += 1;
        let turn = tab.turn;
        let texts = unsaved.tabs.iter_mut().flat_map(|tab| tab.texts());
        let is_kept =
            |text: &Rope| tab.names.iter().any(|(kept, _)| kept.ptr_eq(text));
        let bytes = texts.filter(|text| !is_kept(text)).map(|text| text.len());
        let bytes = bytes.sum();
        drop(tabs);
        let this = self.clone();
        let all = [unsaved];
        self.files.run(&[], move || {
            if let Err(err) = this.keep_in(turn, id, &place, &all) {
                tracing::error!("Can't keep the unsaved texts: {err:?}");
            }
        });
        bytes
    }

    fn keep_in(
        &self,
        turn: u64,
        id: WindowTabId,
        place: &Place,
        all: &[Unsaved],
    ) -> Result<Vec<PathBuf>> {
        let mut kept: Vec<_> =
            all.iter().filter(|one| !one.is_empty()).cloned().collect();
        let names_before = match self.tabs.lock().get(&id) {
            Some(tab) if tab.turn == turn => tab.names.clone(),
            _ => return Ok(Vec::new()),
        };
        // Without the lock, which is asked for where letters are drawn: a text can be long.
        let mut names = Names::new();
        let texts = kept.iter_mut().flat_map(|one| &mut one.tabs);
        for text in texts.flat_map(|tab| tab.texts()) {
            let known = names.iter().chain(&names_before);
            let known = known.into_iter().find(|(known, _)| known.ptr_eq(text));
            let name = match known {
                Some((_, name)) => name.clone(),
                None => name_of(text),
            };
            names.push((std::mem::replace(text, Rope::from(&name)), name));
        }

        let mut tabs = self.tabs.lock();
        let Some(tab) = tabs.get_mut(&id).filter(|tab| tab.turn == turn) else {
            return Ok(Vec::new());
        };
        let held = match &mut tab.held {
            Some(held) => held,
            None if kept.is_empty() => return Ok(Vec::new()),
            none => none.insert(self.make()?),
        };
        let mut files = Vec::new();
        let mut now = HashSet::new();
        for (text, name) in &names {
            let path = self.file(&held.name, name);
            if now.insert(name.clone()) {
                if !held.texts.contains(name) {
                    self.files.put_text(path.clone(), text.clone());
                }
                files.push(path);
            }
        }
        tab.names = names;
        let messages = kept.iter().map(|one| one.commit_message.as_str());
        let messages = messages.filter(|message| !message.trim().is_empty());
        let message = messages.collect::<Vec<_>>().join("\0");
        let of_before = kept.iter().map(|one| one.written).max();
        let written = match of_before.unwrap_or_default() {
            0 if now == held.texts && message == held.message => held.written,
            0 => time_of_now(),
            written => written,
        };
        for one in kept.iter_mut().filter(|one| one.written == 0) {
            one.written = written;
        }
        (held.message, held.written) = (message, written);
        let index = self.file(&held.name, INDEX);
        if !kept.is_empty() {
            let place = place.clone();
            self.files
                .put_safely(index.clone(), Index { place, kept }, &files);
            files.push(index.clone());
            held.is_there = true;
        } else if held.is_there {
            self.files.remove(index.clone(), &[]);
            held.is_there = false;
        }
        for gone in held.texts.difference(&now) {
            let index = std::slice::from_ref(&index);
            self.files.remove(self.file(&held.name, gone), index);
        }
        held.texts = now;
        Ok(files)
    }

    /// The lock of `name`, or none if another has it.
    fn lock(&self, name: &str) -> Result<Option<File>> {
        let mut file = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.file(name, LOCK))?;
        let locked = file.try_lock();
        #[cfg(test)]
        let locked = match self.has_no_locks {
            true => Err(TryLockError::Error(std::io::ErrorKind::Unsupported.into())),
            false => locked,
        };
        match locked {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(None),
            // There are disks without locks. The one that wrote its name there last has it then, for
            // as long as it lives.
            Err(TryLockError::Error(_)) => {
                let mut owner = String::new();
                file.read_to_string(&mut owner)?;
                let has_it = |owner: Owner| match owner == Owner::this() {
                    true => self.has(name),
                    false => owner.lives(),
                };
                if owner.parse().is_ok_and(has_it) {
                    return Ok(None);
                }
                file.rewind()?;
                sign(&mut file, false)?;
                return Ok(Some(file));
            }
        }
        sign(&mut file, true)?;
        Ok(Some(file))
    }

    /// Whether `name` is that of a tab of this Lapce, open or about to end.
    fn has(&self, name: &str) -> bool {
        self.tabs
            .lock()
            .values()
            .any(|tab| tab.held.as_ref().is_some_and(|held| held.name == name))
            || self.ending.lock().contains_key(name)
    }

    fn make(&self) -> Result<Held> {
        static MADE: AtomicU64 = AtomicU64::new(0);
        fs::create_dir_all(&self.folder)?;
        loop {
            let since = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default();
            let n = MADE.fetch_add(1, Ordering::Relaxed);
            // By their time, as they are read.
            let time = since.as_millis();
            let name = format!("{time:013}-{}-{n}", std::process::id());
            if let Some(lock) = self.lock(&name)? {
                return Ok(Held {
                    name,
                    lock,
                    texts: HashSet::new(),
                    message: String::new(),
                    written: 0,
                    is_there: false,
                });
            }
        }
    }

    /// Leaves what the tab `id` keeps to the next one there.
    pub fn end(&self, id: WindowTabId) {
        let tab = self.tabs.lock().remove(&id);
        let Some(held) = tab.and_then(|tab| tab.held) else {
            return;
        };
        let Held {
            name,
            lock,
            texts,
            is_there,
            ..
        } = held;
        let lock_file = self.file(&name, LOCK);
        let mut after = vec![self.file(&name, INDEX)];
        after.extend(texts.iter().map(|text| self.file(&name, text)));
        self.ending.lock().insert(name.clone(), lock);
        let ending = self.ending.clone();
        self.files.run(&after, move || {
            // Else another tab has taken it already.
            if ending.lock().remove(&name).is_some() && !is_there {
                let _ = fs::remove_file(&lock_file);
            }
        });
    }
}

/// The end of the name of the file of `text`, which is another for another text.
fn name_of(text: &Rope) -> String {
    let mut hasher = Sha256::new();
    for part in text.iter_chunks(..) {
        hasher.update(part.as_bytes());
    }
    format!("{:x}", hasher.finalize())
}

/// In milliseconds, and another each time.
fn time_of_now() -> u64 {
    static LAST: Mutex<u64> = Mutex::new(0);
    let now = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default();
    let mut last = LAST.lock();
    *last = (now.as_millis() as u64).max(*last + 1);
    *last
}

/// Writes this process into a lock.
fn sign(file: &mut File, is_locked: bool) -> Result<()> {
    let signed = file
        .set_len(0)
        .and_then(|()| file.write_all(Owner::this().to_string().as_bytes()));
    match signed {
        // Who has it is asked of the disk then.
        Err(err) if is_locked => tracing::warn!("{err:?}"),
        signed => signed?,
    }
    Ok(())
}

/// A process, as it is written into a lock.
#[derive(Debug, PartialEq)]
struct Owner {
    process: u32,
    machine: String,
}

impl Owner {
    fn this() -> Self {
        Self {
            process: std::process::id(),
            machine: machine(),
        }
    }

    /// One on another machine cannot be asked, and has it still.
    fn lives(&self) -> bool {
        self.machine != machine() || is_running(self.process)
    }
}

impl Display for Owner {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.process, self.machine)
    }
}

impl FromStr for Owner {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        let (process, machine) = text.split_once(' ').unwrap_or((text, ""));
        Ok(Self {
            process: process.parse()?,
            machine: machine.to_string(),
        })
    }
}

#[cfg(unix)]
fn machine() -> String {
    let mut name = [0u8; 256];
    // SAFETY: it writes no more than the length it is given.
    let failed =
        unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len() - 1) };
    let end = name.iter().position(|byte| *byte == 0).unwrap_or(0);
    match failed {
        0 => String::from_utf8_lossy(&name[..end]).into_owned(),
        _ => String::new(),
    }
}

#[cfg(windows)]
fn machine() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_default()
}

#[cfg(unix)]
fn is_running(process: u32) -> bool {
    let Ok(process) = libc::pid_t::try_from(process) else {
        return false;
    };
    // SAFETY: signal 0 is sent to nobody.
    let is_told = unsafe { libc::kill(process, 0) } == 0;
    let err = std::io::Error::last_os_error();
    is_told || err.raw_os_error() == Some(libc::EPERM)
}

/// Windows has locks on its shares too.
#[cfg(windows)]
fn is_running(_process: u32) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        editor_tab::EditorTabChildInfo, main_split::UnsavedText,
        unsaved_tabs::untitled,
    };

    fn kept_in(folder: &Path) -> KeptTexts {
        KeptTexts::new(folder.join("unsaved"), StoredFiles::new())
    }

    fn place(folder: &str) -> Place {
        Place {
            machine: LapceWorkspaceType::Local,
            folder: Some(folder.into()),
        }
    }

    fn typed(texts: &[&str]) -> Vec<Unsaved> {
        let tab = |text: &&str| untitled(text, format!("text of {text}").into());
        vec![Unsaved {
            tabs: texts.iter().map(tab).collect(),
            ..Default::default()
        }]
    }

    fn texts(all: Vec<Unsaved>) -> Vec<String> {
        let tabs = all.into_iter().flat_map(|one| one.tabs);
        let texts = |mut tab: crate::editor_tab::EditorTabChildInfo| {
            let texts = tab.texts().into_iter();
            texts.map(|text| text.to_string()).collect::<Vec<_>>()
        };
        tabs.flat_map(texts).collect()
    }

    fn open(of: &KeptTexts, id: WindowTabId, at: &str) -> Vec<String> {
        let (all, kept) = of.open(id, &place(at), Vec::new());
        kept.unwrap();
        texts(all)
    }

    fn files(of: &KeptTexts) -> usize {
        of.files.write_all().unwrap();
        fs::read_dir(&of.folder).map_or(0, |all| all.count())
    }

    #[test]
    fn a_text_goes_to_the_next_tab_in_its_place_alone() {
        let folder = tempfile::tempdir().unwrap();
        let kept = kept_in(folder.path());
        let [one, two, three, four] = [(); 4].map(|()| WindowTabId::next());
        kept.keep(one, &place("/a"), &typed(&["x", "y"])).unwrap();
        assert!(open(&kept, two, "/a").is_empty(), "the first is open");
        kept.end(one);
        assert!(open(&kept, three, "/b").is_empty());
        // Whether it is on the disk or not yet.
        assert_eq!(open(&kept, four, "/a"), ["text of x", "text of y"]);
        assert!(open(&kept, WindowTabId::next(), "/a").is_empty());
        assert_eq!(files(&kept), 4, "a list, a lock and two texts");
        kept.keep(four, &place("/a"), &typed(&["y"])).unwrap();
        assert_eq!(files(&kept), 3);
        kept.keep(four, &place("/a"), &typed(&[])).unwrap();
        kept.end(four);
        assert_eq!(files(&kept), 0);
    }

    #[test]
    fn a_text_has_the_time_when_it_was_last_another() {
        let folder = tempfile::tempdir().unwrap();
        let kept = kept_in(folder.path());
        let [one, two, three] = [(); 3].map(|()| WindowTabId::next());
        let place = place("/a");
        kept.keep(one, &place, &typed(&["x"])).unwrap();
        kept.keep(two, &place, &typed(&["y"])).unwrap();
        kept.keep(one, &place, &typed(&["x"])).unwrap();
        kept.end(one);
        kept.end(two);
        let times = |all: &[Unsaved]| {
            let time = |one: &Unsaved| (one.written, texts(vec![one.clone()]));
            let mut all: Vec<_> = all.iter().map(time).collect();
            all.sort();
            all
        };
        let (all, _) = kept.open(three, &place, Vec::new());
        let first = times(&all);
        let in_order: Vec<_> = first.iter().map(|(_, texts)| &texts[..]).collect();
        assert_eq!(in_order, [["text of x"], ["text of y"]]);
        assert!(0 < first[0].0 && first[0].0 < first[1].0);
        // It is no other for being taken.
        kept.end(three);
        let (all, _) = kept.open(one, &place, Vec::new());
        assert_eq!(times(&all), first);
        kept.keep(one, &place, &typed(&["x", "y"])).unwrap();
        kept.end(one);
        let (all, _) = kept.open(two, &place, Vec::new());
        assert_eq!(all[0].written, first[1].0);
    }

    #[test]
    fn what_was_asked_before_the_last_time_or_the_end_is_not_kept() {
        let folder = tempfile::tempdir().unwrap();
        let kept = kept_in(folder.path());
        let [one, two] = [(); 2].map(|()| WindowTabId::next());
        let soon = |text| {
            let unsaved = typed(&[text]).remove(0);
            kept.keep_soon(one, place("/a"), unsaved)
        };
        assert_eq!(soon("w"), 0);
        assert_eq!(files(&kept), 0, "it is not open");
        assert!(open(&kept, one, "/a").is_empty());
        assert_eq!(soon("x"), "text of x".len());
        assert_eq!(files(&kept), 3, "a list, a lock and a text");
        // The thread waits here, as on a slow disk.
        let writing = kept.files.hold_writing();
        soon("y");
        kept.keep(one, &place("/a"), &typed(&["z"])).unwrap();
        drop(writing);
        assert_eq!(files(&kept), 3);
        let writing = kept.files.hold_writing();
        soon("late");
        kept.end(one);
        drop(writing);
        assert_eq!(open(&kept, two, "/a"), ["text of z"]);
        assert_eq!(files(&kept), 3);
    }

    #[test]
    fn a_text_that_is_as_it_was_is_not_read_or_written_again() {
        let folder = tempfile::tempdir().unwrap();
        let kept = kept_in(folder.path());
        let one = WindowTabId::next();
        let mut all = typed(&["x", "y"]);
        kept.keep(one, &place("/a"), &all).unwrap();
        let names = |kept: &KeptTexts| kept.tabs.lock()[&one].names.clone();
        let before = names(&kept);
        // As far as its name goes, it is what it was.
        kept.tabs.lock().get_mut(&one).unwrap().names[0].1 = "known".to_string();
        *all[0].tabs[1].texts()[0] = Rope::from("text of z");
        kept.keep(one, &place("/a"), &all).unwrap();
        let now = names(&kept);
        assert_eq!(now[0].1, "known");
        assert!(now[1].1 != before[1].1 && now[1].1.len() == 64);
        assert_eq!(name_of(&Rope::from("text of y")), before[1].1);
    }

    /// Run by hand, in release.
    #[test]
    #[ignore]
    fn time_of_a_long_text() {
        let folder = tempfile::tempdir().unwrap();
        let kept = kept_in(folder.path());
        let one = WindowTabId::next();
        kept.keep(one, &place("/a"), &[]).unwrap();
        let mut text = Rope::from("a line of a long text\n".repeat(500_000));
        for _ in 0..5 {
            text.edit(5..5, "x");
            let begun = std::time::Instant::now();
            let unsaved = Unsaved {
                tabs: vec![untitled("long", text.clone())],
                ..Default::default()
            };
            kept.keep_soon(one, place("/a"), unsaved);
            let asked = begun.elapsed();
            let begun = std::time::Instant::now();
            text.edit(5..5, "y");
            let letter = begun.elapsed();
            let begun = std::time::Instant::now();
            kept.files.write_all().unwrap();
            println!(
                "asked {asked:?}, letter {letter:?}, all {:?}",
                begun.elapsed()
            );
        }
    }

    #[test]
    fn a_difference_keeps_the_side_that_can_be_read() {
        use crate::{doc::DocContent, editor::diff::DiffEditorInfo};
        let side = |name: &str| DocContent::File {
            path: name.into(),
            read_only: false,
        };
        let text = |text: &str| {
            Some(UnsavedText {
                text: text.into(),
                was_on_disk: true,
                text_from: None,
            })
        };
        for (is_left, left) in [(true, "left"), (false, "right")] {
            let folder = tempfile::tempdir().unwrap();
            let kept = kept_in(folder.path());
            let [one, two] = [(); 2].map(|()| WindowTabId::next());
            let tab = EditorTabChildInfo::DiffEditor(DiffEditorInfo {
                left_content: side("/left"),
                right_content: side("/right"),
                left_unsaved: text("left"),
                right_unsaved: text("right"),
                origin: Default::default(),
                file: None,
            });
            let all = Unsaved {
                tabs: vec![tab],
                ..Default::default()
            };
            kept.keep(one, &place("/a"), &[all]).unwrap();
            kept.end(one);
            kept.files.write_all().unwrap();
            let gone = if is_left { "right" } else { "left" };
            let is_gone = |path: &PathBuf| {
                fs::read_to_string(path).is_ok_and(|text| text == gone)
            };
            let mut paths = fs::read_dir(&kept.folder).unwrap();
            let path =
                paths.find_map(|file| Some(file.ok()?.path()).filter(is_gone));
            // No text that could be shown.
            fs::write(path.unwrap(), b"\xff").unwrap();
            assert_eq!(open(&kept, two, "/a"), [left]);
            assert_eq!(files(&kept), 4, "a list, a lock, a text and the other");
        }
    }

    #[test]
    fn a_folder_that_is_opened_again_has_its_texts_on_a_disk_without_locks() {
        let folder = tempfile::tempdir().unwrap();
        let mut kept = kept_in(folder.path());
        kept.has_no_locks = true;
        let [one, two, three] = [(); 3].map(|()| WindowTabId::next());
        kept.keep(one, &place("/a"), &typed(&["x"])).unwrap();
        kept.files.write_all().unwrap();
        assert!(open(&kept, two, "/a").is_empty(), "the first is open");
        kept.end(one);
        kept.files.write_all().unwrap();
        assert_eq!(open(&kept, three, "/a"), ["text of x"]);
        assert!(open(&kept, WindowTabId::next(), "/a").is_empty());
    }

    #[test]
    fn a_lock_is_one_without_the_name_of_who_holds_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a");
        fs::write(&path, "").unwrap();
        // It cannot be written, as where the disk is full.
        let mut file = File::open(&path).unwrap();
        sign(&mut file, true).unwrap();
        assert!(sign(&mut file, false).is_err());
    }

    #[test]
    fn what_a_kill_left_goes_with_the_next_that_opens() {
        let folder = tempfile::tempdir().unwrap();
        let kept = kept_in(folder.path());
        let [one, two, three] = [(); 3].map(|()| WindowTabId::next());
        kept.keep(one, &place("/a"), &typed(&["x"])).unwrap();
        kept.files.write_all().unwrap();
        let name = kept.tabs.lock()[&one].held.as_ref().unwrap().name.clone();
        let put = |file: &str| {
            let path = kept.folder.join(file);
            fs::write(&path, "given up").unwrap();
            path
        };
        let long_ago = "0000000000001-1";
        let of_open = [put(&format!("{name}.ab")), put(&format!("{name}.ab.1.new"))];
        let of_none = [
            put(&format!("{long_ago}-0.ab")),
            put(&format!("{long_ago}-0.lock")),
            put(&format!("{long_ago}-1.lock")),
        ];
        // Another Lapce makes these just now, or a person is to look at them.
        let now = time_of_now();
        let others = [
            put(&format!("{now}-1-0.ab")),
            put(&format!("{long_ago}-2.ab")),
            put(&format!("{long_ago}-2.tabs.unreadable-1")),
        ];
        let held = put(&format!("{long_ago}-3.ab"));
        let lock = kept.lock(&format!("{long_ago}-3")).unwrap().unwrap();
        assert!(open(&kept, two, "/b").is_empty());
        kept.files.write_all().unwrap();
        assert!(of_open.iter().all(|path| path.exists()));
        assert!(of_none.iter().all(|path| !path.exists()));
        assert!(others.iter().all(|path| path.exists()));
        assert!(held.exists());
        drop(lock);
        kept.end(one);
        assert_eq!(open(&kept, three, "/a"), ["text of x"]);
        kept.files.write_all().unwrap();
        assert!(of_open.iter().all(|path| !path.exists()));
        assert!(!held.exists());
    }

    #[test]
    fn another_lapce_takes_what_one_that_ended_had_and_no_more() {
        let folder = tempfile::tempdir().unwrap();
        let [ours, theirs] = [(); 2].map(|()| kept_in(folder.path()));
        let [one, two, three] = [(); 3].map(|()| WindowTabId::next());
        ours.keep(one, &place("/a"), &typed(&["x"])).unwrap();
        ours.files.write_all().unwrap();
        assert!(open(&theirs, two, "/a").is_empty());
        theirs.keep(two, &place("/a"), &typed(&["y"])).unwrap();
        theirs.files.write_all().unwrap();
        // As the system does it where Lapce is killed.
        ours.begin();
        theirs.begin();
        let next = kept_in(folder.path());
        assert_eq!(open(&next, three, "/a"), ["text of x", "text of y"]);
        assert_eq!(files(&next), 4);
        assert!(open(&ours, WindowTabId::next(), "/a").is_empty());
    }

    #[test]
    fn a_text_that_cannot_be_written_anew_stays_where_it_was() {
        let folder = tempfile::tempdir().unwrap();
        let kept = kept_in(folder.path());
        let [one, two] = [(); 2].map(|()| WindowTabId::next());
        kept.keep(one, &place("/a"), &typed(&["x"])).unwrap();
        kept.end(one);
        kept.files.write_all().unwrap();
        kept.files.fail_writes(true);
        assert_eq!(open(&kept, two, "/a"), ["text of x"]);
        assert!(kept.files.write_all().is_err());
        let next = kept_in(folder.path());
        // Killed there, it is where it was.
        kept.begin();
        kept.files.forget();
        assert_eq!(open(&next, WindowTabId::next(), "/a"), ["text of x"]);
    }

    #[test]
    fn a_lock_without_one_of_the_disk_is_of_the_process_that_lives() {
        let this = Owner::this();
        assert!(this.lives());
        assert_eq!(this.to_string().parse::<Owner>().unwrap(), this);
        let of = |process, machine: String| Owner { process, machine };
        assert!(of(1, "another".to_string()).lives());
        #[cfg(unix)]
        {
            assert!(of(1, machine()).lives(), "that of another person");
            assert!(!of(i32::MAX as u32, machine()).lives());
        }
        assert!("".parse::<Owner>().is_err());
    }
}
