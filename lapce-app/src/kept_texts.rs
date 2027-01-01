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
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result};
use floem_rope::Rope;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    id::WindowTabId,
    stored_files::{
        StoredFiles, UNREADABLE, is_broken, is_missing, make_private_folder,
        name_aside, private,
    },
    unsaved_tabs::Unsaved,
    workspace::{LapceWorkspace, LapceWorkspaceType},
};

/// What a window tab is open on: a path is another folder on another machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub machine: LapceWorkspaceType,
    pub folder: Option<PathBuf>,
}

impl From<&LapceWorkspace> for Place {
    fn from(workspace: &LapceWorkspace) -> Self {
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
    /// The name of the tab, which it has over a restart too. Those of the files are never used again.
    tab: String,
    /// With the name of its file in the place of each text.
    kept: Vec<Unsaved>,
}

struct OpenTab {
    /// The one it has from the start, and over a restart of its window.
    name: String,
    /// That of what was asked last to be kept. What was asked before it is of no use any more.
    turn: u64,
    held: Option<Held>,
    /// The texts that were kept last with their names, so that only another one is read through.
    names: Names,
}

type Names = Vec<(Rope, String)>;

impl OpenTab {
    fn new(name: String) -> Self {
        Self {
            name,
            turn: 0,
            held: None,
            names: Names::new(),
        }
    }
}

/// A tab that is about to be opened again with its window.
struct Awaited {
    name: String,
    /// Whether it takes what has no tab any more too.
    takes_rest: bool,
}

/// The file of a lock, which is let go with this. A process that is just being made by another thread
/// has the file open too, and would hold it for that moment.
struct Lock(File);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// What an open window tab keeps.
struct Held {
    name: String,
    lock: Lock,
    /// The files of its texts, as they were last put.
    texts: HashSet<String>,
    message: String,
    written: u64,
    is_there: bool,
}

/// What nobody had, for the one that takes it.
struct Free {
    name: String,
    tab: String,
    kept: Vec<Unsaved>,
    lock: Lock,
    files: Vec<PathBuf>,
    /// Those that no list names.
    others: Vec<PathBuf>,
}

#[derive(Clone)]
pub struct KeptTexts {
    folder: PathBuf,
    files: StoredFiles,
    tabs: Arc<Mutex<HashMap<WindowTabId, OpenTab>>>,
    awaited: Arc<Mutex<Vec<Awaited>>>,
    /// The locks of tabs that have ended, till all of theirs is on the disk.
    ending: Arc<Mutex<HashMap<String, Lock>>>,
    #[cfg(test)]
    has_no_locks: bool,
    /// Runs after each look at a lock that is still held, with how many there were.
    #[cfg(test)]
    after_look: Arc<Mutex<Option<AfterLook>>>,
}

#[cfg(test)]
type AfterLook = Box<dyn FnMut(usize) + Send>;

const INDEX: &str = "tabs";
const LOCK: &str = "lock";
/// How old, in milliseconds, what no list names is when it goes. Another Lapce can be at making it.
const MAKING: u64 = 60_000;

impl KeptTexts {
    pub fn new(folder: PathBuf, files: StoredFiles) -> Self {
        Self {
            folder,
            files,
            tabs: Arc::default(),
            awaited: Arc::default(),
            ending: Arc::default(),
            #[cfg(test)]
            has_no_locks: false,
            #[cfg(test)]
            after_look: Arc::default(),
        }
    }

    /// Begins with no open window tab.
    pub fn begin(&self) {
        self.tabs.lock().clear();
        self.awaited.lock().clear();
        self.ending.lock().clear();
    }

    /// Leaves to each of `tabs`, which are opened soon, what it kept by its name. What has no tab goes
    /// to one in front on its place, or to the first there. Each is given as its name, its place
    /// and whether it is in front.
    pub fn await_tabs(&self, tabs: Vec<(String, Place, bool)>) {
        let takes_rest: Vec<_> = (0..tabs.len())
            .map(|at| {
                let mut there =
                    (0..tabs.len()).filter(|of| tabs[*of].1 == tabs[at].1);
                let first = there.clone().next();
                there.find(|of| tabs[*of].2).or(first) == Some(at)
            })
            .collect();
        let all = tabs.into_iter().zip(takes_rest);
        *self.awaited.lock() = all
            .map(|((name, ..), takes_rest)| Awaited { name, takes_rest })
            .collect();
    }

    /// The name of what the open tab `id` keeps, if it keeps any.
    pub fn name_of(&self, id: WindowTabId) -> Option<String> {
        self.tabs.lock().get(&id).map(|tab| tab.name.clone())
    }

    fn file(&self, name: &str, of: &str) -> PathBuf {
        self.folder.join(format!("{name}.{of}"))
    }

    /// Takes all that is kept for `place` and that no tab has, for the tab `id` that opens there,
    /// with `before` in front, which was kept elsewhere. One that was awaited has its `name` and what
    /// was kept by it. An error if it could not be kept for that one: it stays where it is too
    /// then. Otherwise the files that have it now.
    pub fn open(
        &self,
        id: WindowTabId,
        name: Option<String>,
        place: &Place,
        before: Vec<Unsaved>,
    ) -> (Vec<Unsaved>, Result<Vec<PathBuf>>) {
        let mut awaited = self.awaited.lock();
        let this = awaited
            .iter()
            .position(|one| Some(&one.name) == name.as_ref())
            .map(|at| awaited.remove(at));
        let of_others: Vec<_> = awaited.iter().map(|one| one.name.clone()).collect();
        drop(awaited);

        let name = name.unwrap_or_else(new_name);
        let takes_rest = this.is_none_or(|this| this.takes_rest);
        let is_for_it =
            |tab: &String| *tab == name || takes_rest && !of_others.contains(tab);
        let mut taken = Vec::new();
        for of in self.names() {
            match self.take(&of, place, is_for_it) {
                Ok(free) => taken.extend(free),
                Err(err) => tracing::error!("{of}: {err:?}"),
            }
        }
        // Its own is before that of others.
        taken.sort_by_key(|free| free.tab != name);
        let mut all = before;
        all.extend(taken.iter().flat_map(|free| free.kept.iter().cloned()));

        self.tabs.lock().insert(id, OpenTab::new(name));
        let own = match self.keep(id, place, &all) {
            Ok(own) => own,
            Err(err) => return (all, Err(err)),
        };
        for free in taken {
            // It is there as its own before that of the other goes.
            for file in free.files.into_iter().chain(free.others) {
                self.files.remove(file, &own);
            }
            let lock_file = self.file(&free.name, LOCK);
            let lock = Mutex::new(Some(free.lock));
            self.files.run(&own, move || {
                let lock = lock.lock().take();
                let _ = fs::remove_file(&lock_file);
                drop(lock);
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

    /// What is kept on `machine` and no open tab of this Lapce has, with the folder that it is for. The
    /// texts themselves are not read.
    pub fn of_no_open_tab(
        &self,
        machine: &LapceWorkspaceType,
    ) -> Vec<(Option<PathBuf>, Unsaved)> {
        let is_open = |name: &String| has(&self.tabs.lock(), name);
        let names = self.names().into_iter().filter(|name| !is_open(name));
        let read = |name: String| {
            let path = self.file(&name, INDEX);
            self.files.read::<Index>(&path).ok()
        };
        names
            .filter_map(read)
            .filter(|index| index.place.machine == *machine)
            .flat_map(|index| {
                let folder = index.place.folder;
                let kept = index.kept.into_iter();
                kept.map(move |unsaved| (folder.clone(), unsaved))
            })
            .collect()
    }

    /// What `name` keeps, if that is for `place` and nobody has it, and `is_for_it` says so of its tab.
    fn take(
        &self,
        name: &str,
        place: &Place,
        is_for_it: impl Fn(&String) -> bool,
    ) -> Result<Option<Free>> {
        let path = self.file(name, INDEX);
        let is_it = |index: &Index| index.place == *place && is_for_it(&index.tab);
        match self.files.read::<Index>(&path) {
            Ok(index) if !is_it(&index) => return Ok(None),
            Err(err) if is_missing(&err) => return Ok(None),
            Err(err) if !is_broken(&err) => return Err(err),
            _ => {}
        }
        let ending = self.ending.lock().remove(name);
        let lock = match ending {
            Some(lock) => Some(lock),
            None => self.lock_of_an_ended(name)?,
        };
        let Some(lock) = lock else {
            return Ok(None);
        };
        // Another Lapce can have taken it since.
        let read = self.files.read_or_put_aside::<Index>(&path);
        let Index { tab, mut kept, .. } = match read {
            Ok(index) if is_it(&index) => index,
            Err(err) if !is_missing(&err) => return Err(err),
            _ => return Ok(None),
        };
        let mut files = vec![path.clone()];
        let mut is_whole = true;
        let mut failed = None;
        let mut read = |text: &mut Rope| {
            let file = self.file(name, &text.to_string());
            match self.files.read_text(&file) {
                Ok(read) => {
                    *text = Rope::from(read);
                    files.push(file);
                    true
                }
                Err(err) => {
                    tracing::error!("{}: {err:?}", file.display());
                    is_whole &= is_missing(&err);
                    if !is_missing(&err) && !is_broken(&err) {
                        failed = Some(err);
                    }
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
        if let Some(err) = failed {
            return Err(err);
        }
        if !is_whole {
            // A person can look at the text, and the list says what it is.
            fs::copy(&path, name_aside(&path))?;
        }
        let of_this = self.on_disk().into_iter().filter(|(of, _)| of == name);
        let of_this: Vec<_> = of_this.map(|(_, of)| of).collect();
        let mut others = Vec::new();
        // What no list names was given up, or is half written.
        if !of_this.iter().any(|of| of.contains(UNREADABLE)) {
            let parts = of_this.iter().filter(|of| *of != LOCK);
            let paths = parts.map(|of| self.file(name, of));
            others.extend(paths.filter(|path| !files.contains(path)));
        }
        let name = name.to_string();
        Ok(Some(Free {
            name,
            tab,
            kept,
            lock,
            files,
            others,
        }))
    }

    /// Keeps `all` as what the open tab `id` has, and gives the files. What has no time is of now, if
    /// it is not as it was. If it fails it is tried again later too.
    pub fn keep(
        &self,
        id: WindowTabId,
        place: &Place,
        all: &[Unsaved],
    ) -> Result<Vec<PathBuf>> {
        let mut tabs = self.tabs.lock();
        let tab = tabs.entry(id);
        let tab = tab.or_insert_with(|| OpenTab::new(new_name()));
        tab.turn += 1;
        let turn = tab.turn;
        drop(tabs);
        let kept = self.keep_in(turn, id, place, all);
        if kept.is_err() {
            self.keep_later(turn, id, place.clone(), all.to_vec());
        }
        kept
    }

    fn keep_later(
        &self,
        turn: u64,
        id: WindowTabId,
        place: Place,
        all: Vec<Unsaved>,
    ) {
        let this = self.clone();
        self.files.try_to_run(&[], move || {
            let kept = this.keep_in(turn, id, &place, &all);
            kept.map(drop).context("the unsaved texts can't be kept")
        });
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
        self.keep_later(turn, id, place, vec![unsaved]);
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
                None => digest(text),
            };
            names.push((std::mem::replace(text, Rope::from(&name)), name));
        }

        let mut tabs = self.tabs.lock();
        let Some(tab) = tabs.get(&id).filter(|tab| tab.turn == turn) else {
            return Ok(Vec::new());
        };
        let made = match &tab.held {
            Some(_) => None,
            None if kept.is_empty() => return Ok(Vec::new()),
            None => Some(self.make(&tabs)?),
        };
        let Some(tab) = tabs.get_mut(&id) else {
            return Ok(Vec::new());
        };
        if made.is_some() {
            tab.held = made;
        }
        let tab_name = tab.name.clone();
        let held = tab.held.as_mut().expect("it has one now");
        let mut texts = Vec::new();
        let mut now = HashSet::new();
        for (text, name) in &names {
            if now.insert(name.clone()) {
                texts.push((self.file(&held.name, name), text.clone()));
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
        let mut files = Vec::new();
        if !kept.is_empty() {
            let of_tab = Index {
                place: place.clone(),
                tab: tab_name,
                kept,
            };
            self.files.put_list(index.clone(), of_tab, texts);
            files.push(index);
            held.is_there = true;
        } else if held.is_there {
            self.files.end_list(index);
            held.is_there = false;
        }
        held.texts = now;
        Ok(files)
    }

    /// As [`Self::lock`]. One of a process that has ended can be held for a moment still, by another
    /// that it was just making.
    fn lock_of_an_ended(&self, name: &str) -> Result<Option<Lock>> {
        for _look in 1..=5 {
            let lock = self.lock(name)?;
            let owner = fs::read_to_string(self.file(name, LOCK));
            let owner = owner.ok().and_then(|owner| owner.parse::<Owner>().ok());
            if lock.is_some() || owner.is_none_or(|owner| owner.lives()) {
                return Ok(lock);
            }
            #[cfg(test)]
            if let Some(after_look) = &mut *self.after_look.lock() {
                after_look(_look);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(None)
    }

    /// The lock of `name`, or none if another has it.
    fn lock(&self, name: &str) -> Result<Option<Lock>> {
        self.lock_beside(name, || has(&self.tabs.lock(), name))
    }

    /// As [`Self::lock`]. `is_ours` says whether a tab of this Lapce has it.
    fn lock_beside(
        &self,
        name: &str,
        is_ours: impl Fn() -> bool,
    ) -> Result<Option<Lock>> {
        let path = self.file(name, LOCK);
        let mut options = private();
        let options = options.create(true).truncate(false).read(true);
        let mut file = options.open(&path)?;
        let locked = file.try_lock();
        #[cfg(test)]
        let locked = match self.has_no_locks {
            true => Err(TryLockError::Error(std::io::ErrorKind::Unsupported.into())),
            false => locked,
        };
        match locked {
            // Somebody has just removed it, and it would be a lock that nobody else sees.
            Ok(()) if !path.exists() => return Ok(None),
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(None),
            // There are disks without locks. The one that wrote its name there last has it then, for
            // as long as it lives.
            Err(TryLockError::Error(_)) => {
                let mut owner = String::new();
                file.read_to_string(&mut owner)?;
                let has_it = |owner: Owner| match owner == Owner::this() {
                    true => is_ours() || self.ending.lock().contains_key(name),
                    false => owner.lives(),
                };
                if owner.parse().is_ok_and(has_it) {
                    return Ok(None);
                }
                file.rewind()?;
                sign(&mut file, false)?;
                return Ok(Some(Lock(file)));
            }
        }
        sign(&mut file, true)?;
        Ok(Some(Lock(file)))
    }

    /// Begins to keep by a name of its own.
    fn make(&self, tabs: &HashMap<WindowTabId, OpenTab>) -> Result<Held> {
        make_private_folder(&self.folder)?;
        loop {
            let name = new_name();
            if let Some(lock) = self.lock_beside(&name, || has(tabs, &name))? {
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
            is_there,
            ..
        } = held;
        let lock_file = self.file(&name, LOCK);
        let after = [self.file(&name, INDEX)];
        self.ending.lock().insert(name.clone(), lock);
        let ending = self.ending.clone();
        self.files.run(&after, move || {
            // Else another tab has taken it already.
            let mut ending = ending.lock();
            if ending.contains_key(&name) && !is_there {
                let _ = fs::remove_file(&lock_file);
            }
            ending.remove(&name);
        });
    }
}

/// The end of the name of the file of `text`, which is another for another text.
fn digest(text: &Rope) -> String {
    let mut hasher = Sha256::new();
    for part in text.iter_chunks(..) {
        hasher.update(part.as_bytes());
    }
    format!("{:x}", hasher.finalize())
}

/// Whether one of `tabs` keeps by `name`.
fn has(tabs: &HashMap<WindowTabId, OpenTab>, name: &str) -> bool {
    let mut held = tabs.values().filter_map(|tab| tab.held.as_ref());
    held.any(|held| held.name == name)
}

/// One that nobody has. They are read in the order of their time.
pub fn new_name() -> String {
    static MADE: AtomicU64 = AtomicU64::new(0);
    let since = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default();
    let n = MADE.fetch_add(1, Ordering::Relaxed);
    format!("{:013}-{}-{n}", since.as_millis(), std::process::id())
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
    use std::path::Path;

    use crate::{
        editor_tab::EditorTabChildInfo, main_split::UnsavedText,
        unsaved_tabs::untitled, workspace::SshHost,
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
        let (all, kept) = of.open(id, None, &place(at), Vec::new());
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
    fn a_text_of_another_machine_is_none_of_this_one() {
        let folder = tempfile::tempdir().unwrap();
        let kept = kept_in(folder.path());
        let [here, there] = [(); 2].map(|()| WindowTabId::next());
        let machine = LapceWorkspaceType::RemoteSSH(SshHost::from_string("host"));
        let remote = Place {
            machine: machine.clone(),
            ..place("/a")
        };
        kept.keep(here, &place("/a"), &typed(&["x"])).unwrap();
        kept.keep(there, &remote, &typed(&["y"])).unwrap();
        kept.end(here);
        kept.end(there);
        let of = |machine: &LapceWorkspaceType| {
            kept.files.write_all().unwrap();
            let all = kept.of_no_open_tab(machine);
            texts(all.into_iter().map(|(_, text)| text).collect())
        };
        assert_eq!(of(&LapceWorkspaceType::Local).len(), 1);
        assert_eq!(of(&machine).len(), 1);
        let one_more = WindowTabId::next();
        kept.keep(one_more, &remote, &typed(&["z"])).unwrap();
        kept.end(one_more);
        assert_eq!(of(&LapceWorkspaceType::Local).len(), 1);
        assert_eq!(of(&machine).len(), 2);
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
        let (all, _) = kept.open(three, None, &place, Vec::new());
        let first = times(&all);
        let in_order: Vec<_> = first.iter().map(|(_, texts)| &texts[..]).collect();
        assert_eq!(in_order, [["text of x"], ["text of y"]]);
        assert!(0 < first[0].0 && first[0].0 < first[1].0);
        // It is no other for being taken.
        kept.end(three);
        let (all, _) = kept.open(one, None, &place, Vec::new());
        assert_eq!(times(&all), first);
        kept.keep(one, &place, &typed(&["x", "y"])).unwrap();
        kept.end(one);
        let (all, _) = kept.open(two, None, &place, Vec::new());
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
        assert_eq!(digest(&Rope::from("text of y")), before[1].1);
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
            assert_eq!(
                files(&kept),
                5,
                "a list, a lock, a text, the other and its list"
            );
        }
    }

    #[test]
    fn a_tab_that_opens_again_has_its_own_back() {
        let folder = tempfile::tempdir().unwrap();
        let kept = kept_in(folder.path());
        let ids = [(); 4].map(|()| WindowTabId::next());
        let texts_of = ["w", "x", "y", "z"];
        for (id, text) in ids.into_iter().zip(texts_of) {
            assert!(open(&kept, id, "/a").is_empty());
            kept.keep(id, &place("/a"), &typed(&[text])).unwrap();
        }
        let names = ids.map(|id| kept.name_of(id).unwrap());
        for time in 0..2 {
            kept.files.write_all().unwrap();
            // As the system does it where Lapce is killed.
            kept.begin();
            let of = |at: usize| (names[at].clone(), place("/a"), at > 1);
            kept.await_tabs(vec![of(0), of(2), of(3)]);
            let back = |at: usize| {
                let (id, name) = (WindowTabId::next(), names[at].clone());
                let (all, own) = kept.open(id, Some(name), &place("/a"), Vec::new());
                own.unwrap();
                assert_eq!(kept.name_of(id).as_ref(), Some(&names[at]));
                let mut all = texts(all);
                all.sort();
                all
            };
            assert_eq!(back(0), ["text of w"]);
            // What has no tab goes to the one that is opened by hand, or else to one in front.
            if time == 0 {
                assert_eq!(open(&kept, WindowTabId::next(), "/a"), ["text of x"]);
            }
            let front = back(2);
            assert_eq!(front.contains(&"text of x".to_string()), time == 1);
            assert!(front.contains(&"text of y".to_string()));
            assert_eq!(back(3), ["text of z"]);
        }
    }

    /// Whoever finds the lock of such a name open can have it as another makes it anew.
    #[test]
    fn files_are_never_written_by_a_name_that_was_there_before() {
        let folder = tempfile::tempdir().unwrap();
        let [ours, theirs] = [(); 2].map(|()| kept_in(folder.path()));
        let one = WindowTabId::next();
        ours.keep(one, &place("/a"), &typed(&["x"])).unwrap();
        let name = ours.name_of(one);
        let mut before = HashSet::new();
        for n in 0..3 {
            ours.files.write_all().unwrap();
            let names = ours.names();
            assert_eq!(names.len(), 1);
            assert!(before.insert(names[0].clone()), "at start {n}");
            ours.begin();
            let (id, name) = (WindowTabId::next(), name.clone());
            let (all, own) = ours.open(id, name, &place("/a"), Vec::new());
            own.unwrap();
            assert_eq!(texts(all), ["text of x"]);
        }
        // Two that were started with the same windows.
        ours.files.write_all().unwrap();
        let two = WindowTabId::next();
        let (all, _) = theirs.open(two, name.clone(), &place("/a"), Vec::new());
        assert!(all.is_empty());
        theirs.keep(two, &place("/a"), &typed(&["y"])).unwrap();
        theirs.files.write_all().unwrap();
        ours.begin();
        theirs.begin();
        let next = kept_in(folder.path());
        let (all, _) = next.open(one, name, &place("/a"), Vec::new());
        assert_eq!(texts(all), ["text of x", "text of y"]);
    }

    /// As with a virus scanner, or with too many open files.
    #[cfg(unix)]
    #[test]
    fn what_cannot_be_read_for_a_moment_is_left_for_the_next_time() {
        let folder = tempfile::tempdir().unwrap();
        let kept = kept_in(folder.path());
        let one = WindowTabId::next();
        kept.keep(one, &place("/a"), &typed(&["x", "y"])).unwrap();
        kept.end(one);
        let all = files(&kept);
        let paths = fs::read_dir(&kept.folder).unwrap();
        let paths: Vec<_> = paths.map(|file| file.unwrap().path()).collect();
        let aside = folder.path().join("aside");
        for path in &paths {
            fs::rename(path, &aside).unwrap();
            // Root cannot read a link to itself either.
            std::os::unix::fs::symlink(path, path).unwrap();
            assert!(open(&kept, WindowTabId::next(), "/a").is_empty());
            fs::remove_file(path).unwrap();
            fs::rename(&aside, path).unwrap();
            assert_eq!(files(&kept), all);
        }
        let last = open(&kept, WindowTabId::next(), "/a");
        assert_eq!(last, ["text of x", "text of y"]);
    }

    #[test]
    fn many_pauses_on_a_full_disk_leave_as_much_waiting_as_one() {
        let folder = tempfile::tempdir().unwrap();
        let kept = kept_in(folder.path());
        let [one, two] = [(); 2].map(|()| WindowTabId::next());
        let soon = |text: &str| {
            kept.keep_soon(one, place("/a"), typed(&["same", text]).remove(0));
            let _ = kept.files.write_all();
            kept.files.count_waiting()
        };
        assert!(open(&kept, one, "/a").is_empty());
        for is_there_before in [false, true] {
            kept.files.fail_writes(true);
            let round = if is_there_before { "b" } else { "a" };
            let after_one = soon(round);
            assert!(after_one > 0);
            for n in 1..6 {
                let waiting = soon(&format!("{round}{n}"));
                assert_eq!(waiting, after_one, "{is_there_before}");
            }
            kept.files.fail_writes(false);
            assert_eq!(files(&kept), 4, "a list, a lock and two texts");
            assert_eq!(kept.files.count_waiting(), 0);
        }
        kept.end(one);
        assert_eq!(open(&kept, two, "/a"), ["text of same", "text of b5"]);
    }

    #[test]
    fn it_is_kept_once_its_folder_can_be_made() {
        for is_soon in [true, false] {
            let folder = tempfile::tempdir().unwrap();
            let kept = kept_in(folder.path());
            kept.files.try_again_after(Duration::from_millis(20));
            let one = WindowTabId::next();
            kept.tabs
                .lock()
                .insert(one, OpenTab::new("a tab".to_string()));
            fs::write(&kept.folder, "in its way").unwrap();
            match is_soon {
                true => {
                    kept.keep_soon(one, place("/a"), typed(&["x"]).remove(0));
                }
                false => {
                    let failed = kept.keep(one, &place("/a"), &typed(&["x"]));
                    assert!(failed.is_err());
                }
            }
            assert!(kept.files.write_all().is_err());
            fs::remove_file(&kept.folder).unwrap();
            let end = std::time::Instant::now() + Duration::from_secs(20);
            while kept.names().is_empty() {
                assert!(std::time::Instant::now() < end, "not tried again");
                std::thread::sleep(Duration::from_millis(5));
            }
            kept.end(one);
            assert_eq!(open(&kept, WindowTabId::next(), "/a"), ["text of x"]);
        }
    }

    /// As a program that is started then has it, till it runs.
    #[test]
    fn a_lock_goes_though_another_has_its_file_open() {
        let folder = tempfile::tempdir().unwrap();
        let kept = kept_in(folder.path());
        let [one, two, three] = [(); 3].map(|()| WindowTabId::next());
        kept.keep(one, &place("/a"), &typed(&["x"])).unwrap();
        let also = |id| {
            let tabs = kept.tabs.lock();
            tabs[&id].held.as_ref().unwrap().lock.0.try_clone().unwrap()
        };
        let _of_child = also(one);
        kept.end(one);
        kept.files.write_all().unwrap();
        assert_eq!(open(&kept, two, "/a"), ["text of x"]);
        kept.files.write_all().unwrap();
        let _of_child = also(two);
        kept.begin();
        assert_eq!(open(&kept, three, "/a"), ["text of x"]);
    }

    /// The system closes the files of one that was killed, and not those of its child.
    #[cfg(unix)]
    #[test]
    fn a_lock_that_outlives_its_process_for_a_moment_is_waited_for() {
        let folder = tempfile::tempdir().unwrap();
        let kept = kept_in(folder.path());
        let one = WindowTabId::next();
        kept.keep(one, &place("/a"), &typed(&["x"])).unwrap();
        kept.end(one);
        kept.files.write_all().unwrap();
        let path = kept.file(&kept.names()[0], LOCK);
        let of = |process| Owner {
            process,
            machine: machine(),
        };
        // What it finds as the lock goes after so many looks, and how many there were.
        let open_of = |process: u32, goes_after: usize| {
            fs::write(&path, of(process).to_string()).unwrap();
            let held = File::open(&path).unwrap();
            held.try_lock().unwrap();
            let looks = Arc::new(Mutex::new(0));
            let of_hook = looks.clone();
            *kept.after_look.lock() = Some(Box::new(move |look| {
                *of_hook.lock() = look;
                if look == goes_after {
                    // A program that is just being started can have the file open too.
                    held.unlock().unwrap();
                }
            }));
            let all = open(&kept, WindowTabId::next(), "/a");
            *kept.after_look.lock() = None;
            let looks = *looks.lock();
            (all, looks)
        };
        assert_eq!(open_of(std::process::id(), 1), (vec![], 0), "it has it");
        let ended = i32::MAX as u32;
        assert_eq!(open_of(ended, usize::MAX), (vec![], 5));
        assert_eq!(open_of(ended, 2), (vec!["text of x".to_string()], 2));
    }

    /// What is typed in a file that nobody else can read is not for others here either.
    #[cfg(unix)]
    #[test]
    fn only_their_owner_can_read_the_kept_texts() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let kept = kept_in(folder.path());
        let mode =
            |path: &Path| path.metadata().unwrap().permissions().mode() & 0o777;
        let set = |path: &Path, mode| {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap()
        };
        // As an older Lapce made it.
        fs::create_dir(&kept.folder).unwrap();
        set(&kept.folder, 0o755);
        let one = WindowTabId::next();
        kept.keep(one, &place("/a"), &typed(&["x"])).unwrap();
        assert_eq!(files(&kept), 3);
        assert_eq!(mode(&kept.folder), 0o700);
        for file in fs::read_dir(&kept.folder).unwrap() {
            let path = file.unwrap().path();
            assert_eq!(mode(&path), 0o600, "{}", path.display());
        }
    }

    #[test]
    fn a_list_that_is_not_understood_is_put_aside_once_nobody_has_it() {
        let folder = tempfile::tempdir().unwrap();
        let [ours, theirs] = [(); 2].map(|()| kept_in(folder.path()));
        let one = WindowTabId::next();
        theirs.keep(one, &place("/a"), &typed(&["x"])).unwrap();
        theirs.files.write_all().unwrap();
        let list = theirs.file(&theirs.names()[0], INDEX);
        fs::write(&list, "of a later Lapce").unwrap();
        assert!(open(&ours, WindowTabId::next(), "/a").is_empty());
        assert!(list.exists());
        theirs.begin();
        assert!(open(&ours, WindowTabId::next(), "/a").is_empty());
        assert!(!list.exists());
        assert!(name_aside(&list).to_str().unwrap().ends_with("-2"));
        assert_eq!(files(&ours), 3, "the text, the list aside and a lock");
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
        let name = kept.names().remove(0);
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
