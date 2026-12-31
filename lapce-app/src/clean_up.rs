//! Clean Up: which merged branches and worktrees go, and what came of it.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

use floem::{
    Timer,
    reactive::{Effect, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
    window::WindowId,
};
use floem_store::Store;
use lapce_core::directory::Directory;
use lapce_rpc::{
    RpcError,
    clean_up::{
        AppHas, CanGo, CleanedUp, DoneWork, How, ItsPullRequest, Reason, Tick, ToGo,
        Unread, Walked, WhatCanGo,
    },
    github::{PullRequestState, clean},
    proxy::{ProxyCallback, ProxyResponse, ProxyRpcHandler},
    source_control::{WorkId, WorkName},
};

use lsp_types::{MessageType, ShowMessageParams};

use crate::{
    all_work::{AllWorkData, WorkRow},
    db::LapceDb,
    doc::DocContent,
    id::WindowMessageId,
    review::ReviewData,
    window::WindowData,
    window_tab::{MessageAction, WindowMessage, WindowTabData},
    workspace::{LapceWorkspace, LapceWorkspaceType},
};

/// How long the size of a worktree holds that is only shown beside how many there are.
const SIZES_STAY: Duration = Duration::from_secs(6 * 60 * 60);

/// From how many bytes on that is shown.
const MUCH: u64 = 3_000_000_000;

/// How many bytes are worth a word.
const LEAST_TO_TELL: u64 = 1_000_000;

/// How long nothing is heard of a Clean Up that goes on until it is asked for: the window tab that
/// began it can have been closed.
const SILENCE: Duration = Duration::from_secs(10);

/// What a tab that ends has is kept for the next start only after the tab has gone.
const AFTER_AN_END: Duration = Duration::from_millis(200);

/// One Clean Up, by the clone that it was in.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LineId {
    pub machine: LapceWorkspaceType,
    pub repository: PathBuf,
    pub number: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    Undo,
    Close,
    /// To bring back what could not be.
    TryAgain,
}

/// What came of one Clean Up, till a person closes it.
#[derive(Clone, Debug, PartialEq, Store)]
pub struct Line {
    #[store(key, rename = key)]
    pub id: LineId,
    pub of: CleanedUp,
    /// What it was asked for and is still at.
    pub asked: Option<Asked>,
    /// Why it could not be undone or closed.
    pub failed: Option<String>,
}

struct Size {
    bytes: u64,
    at: Instant,
}

/// What the window tabs know together. There is one for all windows.
#[derive(Clone)]
pub struct AllCleanUps {
    /// The oldest first.
    pub lines: Store<Vec<Line>>,
    /// What a window tab had asked for as it ended, for another one to ask.
    left: RwSignal<Vec<(LineId, Asked)>>,
    sizes: RwSignal<HashMap<LapceWorkspaceType, HashMap<PathBuf, Size>>>,
    /// Those that could not be read, and were told of.
    unread: Rc<RefCell<HashSet<LineId>>>,
    windows: RwSignal<im::HashMap<WindowId, WindowData>>,
}

impl AllCleanUps {
    pub fn new(
        cx: Scope,
        windows: RwSignal<im::HashMap<WindowId, WindowData>>,
    ) -> Self {
        Self {
            lines: cx.enter(|| Store::new(Vec::new())),
            left: cx.create_rw_signal(Vec::new()),
            sizes: cx.create_rw_signal(HashMap::new()),
            unread: Rc::default(),
            windows,
        }
    }

    /// An answer can come after news that is newer.
    fn put(&self, id: LineId, of: CleanedUp) {
        let known = self.lines.by_key(id.clone());
        if known.try_with_untracked(|known| known.is_none()) {
            self.lines.push(Line {
                id,
                of,
                asked: None,
                failed: None,
            });
            return;
        }
        let of_known = known.of();
        if of_known
            .with_untracked(|known| *known != of && known.changes <= of.changes)
        {
            of_known.set(of);
        }
    }

    fn put_size(&self, machine: &LapceWorkspaceType, walked: &Walked) {
        let size = Size {
            bytes: walked.size,
            at: Instant::now(),
        };
        self.sizes.update(|sizes| {
            let of_machine = sizes.entry(machine.clone()).or_default();
            of_machine.insert(walked.folder.clone(), size);
        });
    }

    /// How many bytes `folder` takes, tracked, if that was added up in the last hours.
    fn size(&self, machine: &LapceWorkspaceType, folder: &Path) -> Option<u64> {
        self.sizes.with(|sizes| {
            let size = sizes.get(machine)?.get(folder)?;
            (size.at.elapsed() < SIZES_STAY).then_some(size.bytes)
        })
    }

    /// Whether the folder of `workspace` is on its way out, so that nobody is to open it.
    pub fn has(&self, workspace: &LapceWorkspace) -> bool {
        let Some(folder) = &workspace.path else {
            return false;
        };
        let goes = self.lines.with_untracked(|lines| {
            let of_machine = lines
                .iter()
                .filter(|line| line.id.machine == workspace.kind);
            of_machine
                .flat_map(|line| &line.of.pieces)
                .filter(|piece| matches!(piece.how, How::Waits | How::IsGoing))
                .filter_map(|piece| piece.worktree.as_ref())
                .any(|place| folder.starts_with(place))
        });
        // Another Lapce can be at it.
        goes || workspace.kind.is_local()
            && lapce_proxy::clean_up::is_being_cleaned_up(folder)
    }

    /// What there is in the window tabs that are open on `machine`, tracked. `repository` is that of the
    /// one who asks.
    fn app_has(
        &self,
        machine: &LapceWorkspaceType,
        repository: Option<&Path>,
    ) -> AppHas {
        let mut has = AppHas {
            has_trash: machine.is_local(),
            ..AppHas::default()
        };
        let mut files = BTreeSet::new();
        let windows = self.windows.get();
        let tabs = windows.values().flat_map(|window| window.window_tabs.get());
        for (_, tab) in tabs.filter(|(_, tab)| tab.workspace.kind == *machine) {
            let folder = tab.workspace.path.as_ref();
            has.open.extend(folder.cloned());
            has.shown.extend(shown_in(&tab, repository));
            has.not_saved.extend(not_saved_in(&tab, &mut files));
            if tab.source_control.has_message()
                && let Some(folder) = folder
            {
                has.messages.push(folder.clone());
            }
        }
        // In one order, as another one would be news.
        has.open.sort();
        has.shown.sort();
        has.not_saved.sort();
        has.messages.sort();
        has
    }
}

/// Adds what is kept for the next start and no open tab has. It reads the disk.
fn add_closed_tabs(has: &mut AppHas, machine: &LapceWorkspaceType) {
    for (folder, unsaved) in LapceDb::global().unsaved_of_closed_tabs(machine) {
        for (path, is_file) in unsaved.places(folder.as_deref()) {
            if !is_file || !has.not_saved.contains(&path) {
                has.not_saved.push(path);
            }
        }
        if !unsaved.commit_message.trim().is_empty() {
            has.messages.extend(folder);
        }
    }
}

/// What the review of `tab` shows, unless that is known to be of another repository.
fn shown_in(tab: &WindowTabData, repository: Option<&Path>) -> Option<WorkId> {
    let is_of_another = tab.all_work.repository.with(|of| match of {
        Some(Ok(of)) => repository.is_some_and(|repository| repository != of),
        _ => false,
    });
    let work = tab.review.work().flatten().filter(|_| !is_of_another)?;
    Some(match work.name {
        WorkName::Branch(name) => WorkId::Branch(name),
        WorkName::Commit(_) => WorkId::Worktree(work.root),
    })
}

/// Each document of `tab` once, and each file once in `files`.
fn not_saved_in(tab: &WindowTabData, files: &mut BTreeSet<PathBuf>) -> Vec<PathBuf> {
    tab.main_split.editors.with_editors(|_| {});
    let mut seen = HashSet::new();
    let mut all = Vec::new();
    for editor in tab.main_split.editors.in_tabs() {
        let doc = editor.doc();
        doc.buffer.with(|_| {});
        if !doc.is_unsaved() || !seen.insert(doc.buffer_id) {
            continue;
        }
        match doc.content.get() {
            DocContent::File { path, .. } => {
                if files.insert(path.clone()) {
                    all.push(path);
                }
            }
            DocContent::Scratch { folder, .. } => {
                all.extend(folder.or(tab.workspace.path.clone()));
            }
            DocContent::Local | DocContent::History(_) | DocContent::Both { .. } => {
            }
        }
    }
    all
}

/// A merged branch in the list of Clean Up.
#[derive(Clone, Debug, PartialEq, Store)]
pub struct GoRow {
    #[store(key, rename = key)]
    pub id: WorkId,
    pub can_go: CanGo,
    /// What is in its worktree, once that was walked through.
    pub walked: Option<Walked>,
    pub is_ticked: bool,
    /// What stood against it as it was last known whether it can go, and a tick could come.
    known: Option<Vec<Reason>>,
}

impl GoRow {
    #[cfg(test)]
    pub(crate) fn new(can_go: CanGo, walked: Option<Walked>) -> Self {
        Self::looked_at(can_go, walked, false)
    }

    fn looked_at(can_go: CanGo, walked: Option<Walked>, is_held: bool) -> Self {
        let mut row = Self {
            id: can_go.id.clone(),
            can_go,
            walked,
            is_ticked: false,
            known: None,
        };
        row.look(is_held);
        row
    }

    pub fn tick(&self) -> Option<Tick> {
        self.can_go.tick(self.walked.as_ref())
    }

    /// The most important first.
    pub fn against(&self) -> Vec<&Reason> {
        self.can_go.against(self.walked.as_ref())
    }

    pub fn can_be_ticked(&self) -> bool {
        self.tick().is_some_and(|tick| tick != Tick::Never)
    }

    pub fn goes(&self) -> bool {
        self.is_ticked && self.can_be_ticked()
    }

    /// Has the tick go by what stands against it now. It gets one only as that is known for the first
    /// time, and loses it by whatever a person was not shown as they left it there. None comes while it
    /// `is_held`.
    fn look(&mut self, is_held: bool) {
        let Some(tick) = self.tick() else {
            return;
        };
        if self.known.is_none() && is_held {
            return;
        }
        let against: Vec<_> = self.against().into_iter().cloned().collect();
        self.is_ticked = match &self.known {
            None => tick == Tick::Ticked,
            Some(known) => {
                self.is_ticked && against.iter().all(|of| known.contains(of))
            }
        };
        self.known = Some(against);
    }
}

/// What the ticked ones come to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sum {
    pub branches: usize,
    pub worktrees: usize,
    pub bytes: u64,
}

impl Sum {
    pub fn add(&mut self, has_worktree: bool, bytes: u64) {
        self.branches += 1;
        if has_worktree {
            self.worktrees += 1;
            self.bytes += bytes;
        }
    }

    /// "3 branches and 1 worktree".
    pub fn words(&self) -> String {
        let of = |count: usize, one: &str, many: &str| match count {
            1 => format!("1 {one}"),
            _ => format!("{count} {many}"),
        };
        let branches = of(self.branches, "branch", "branches");
        match self.worktrees {
            0 => branches,
            count => {
                format!("{branches} and {}", of(count, "worktree", "worktrees"))
            }
        }
    }

    /// "3 branches and 1 worktree, 95 GB".
    pub fn words_with_size(&self) -> String {
        match self.bytes {
            0..LEAST_TO_TELL => self.words(),
            // A line does not end between a number and its unit.
            bytes => {
                let size = size_words(bytes).replace(' ', "\u{a0}");
                format!("{}, {size}", self.words())
            }
        }
    }
}

/// ".env", ".env and 3 more".
pub fn some_of(names: &[String]) -> String {
    let first = names.first().map(|name| clean(name)).unwrap_or_default();
    match names.len() {
        0 | 1 => first,
        count => format!("{first} and {} more", count - 1),
    }
}

/// Each line by itself, as only so much of one is shown.
fn sentences(words: &str) -> String {
    let lines = words.lines().map(clean).filter(|line| !line.is_empty());
    let ended =
        lines.map(
            |line| match line.ends_with(['.', ':', '!', '?', '\u{2026}']) {
                true => line,
                false => format!("{line}."),
            },
        );
    ended.collect::<Vec<_>>().join(" ")
}

/// Each name is cut by itself, so that the last one is there too.
fn about_unread(unread: &Unread) -> String {
    let name = |path: &PathBuf| clean(&path.display().to_string());
    let Unread {
        why,
        record,
        commits,
        folders,
    } = unread;
    let folders: Vec<_> = folders.iter().map(name).collect();
    let files = match folders.is_empty() {
        true => String::new(),
        false => format!(" the files in {},", folders.join(" and ")),
    };
    format!(
        "Its record can't be read: {} Nothing more is deleted. The commits are in {},{files} \
         the record is {}.",
        sentences(why),
        clean(commits),
        name(record),
    )
}

/// `words` with "~" in the place of the path of the home folder, wherever that begins a path.
fn with_tilde(words: &str, home: &Path) -> String {
    let home = home.display().to_string();
    let mut all = String::new();
    let mut rest = words;
    while let Some(at) = rest.find(&home).filter(|_| home.len() > 1) {
        let (before, after) = (&rest[..at], &rest[at + home.len()..]);
        let is_end = |of: Option<char>| {
            of.is_none_or(|of| !of.is_alphanumeric() && !"/\\._-~".contains(of))
        };
        let begins = is_end(before.chars().next_back().or(all.chars().next_back()));
        let ends = after.starts_with(['/', '\\']) || is_end(after.chars().next());
        all += before;
        all += if begins && ends { "~" } else { &home };
        rest = after;
    }
    all + rest
}

/// "95 GB", "2.1 GB".
pub fn size_words(bytes: u64) -> String {
    let mut size = bytes as f64 / 1_000.0;
    for unit in ["KB", "MB", "GB"] {
        // What would be written as 1000 is one of the next.
        if size < 999.5 {
            return size_in(size, unit);
        }
        size /= 1_000.0;
    }
    size_in(size, "TB")
}

fn size_in(size: f64, unit: &str) -> String {
    let shown = match size < 9.95 {
        true => format!("{size:.1}"),
        false => format!("{size:.0}"),
    };
    let shown = shown.strip_suffix(".0").unwrap_or(&shown);
    format!("{shown} {unit}")
}

/// How long a shell can take to end once its window tab is closed. A look before that would tell of it
/// in the folder.
const SHELLS_END: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Default, PartialEq)]
enum Asking {
    #[default]
    No,
    Asks,
    /// Something is news since it was asked.
    AsksAgain,
}

/// The Clean Up of a window tab.
#[derive(Clone)]
pub struct CleanUpData {
    /// Whether the panel has its list in the place of that of all work.
    pub is_open: RwSignal<bool>,
    pub rows: Store<Vec<GoRow>>,
    /// Whether git has told, since it was opened, or why it can't.
    pub told: RwSignal<Option<Result<(), String>>>,
    /// Whether Delete was pressed and nothing has begun yet.
    pub is_asked: RwSignal<bool>,
    /// Why nothing was deleted.
    pub failed: RwSignal<Option<String>>,
    /// Whether a person is about to press Delete: what that says is what goes.
    pub is_held: RwSignal<bool>,
    pub all: AllCleanUps,
    /// Every row that was in the list since it was opened, as it was last there. One can be out of it
    /// for a while, as when its worktree opens in a window tab.
    known: Rc<RefCell<Vec<GoRow>>>,
    /// What this window tab has asked for and has no answer to.
    asks: Rc<RefCell<Vec<(LineId, Asked)>>>,
    has_ended: Rc<Cell<bool>>,
    asking: Rc<Cell<Asking>>,
    /// Whether a window tab has just closed.
    is_closing: Rc<Cell<bool>>,
    to_walk: Rc<RefCell<Vec<PathBuf>>>,
    silence: Rc<Cell<Option<Timer>>>,
    /// What was told before the repository was.
    early: Rc<RefCell<Vec<CleanedUp>>>,
    cx: Scope,
    machine: LapceWorkspaceType,
    all_work: AllWorkData,
    review: ReviewData,
    messages: RwSignal<Vec<WindowMessage>>,
    proxy: ProxyRpcHandler,
}

impl CleanUpData {
    pub fn new(
        cx: Scope,
        machine: LapceWorkspaceType,
        all_work: AllWorkData,
        review: ReviewData,
        all: AllCleanUps,
        messages: RwSignal<Vec<WindowMessage>>,
        proxy: ProxyRpcHandler,
    ) -> Self {
        Self {
            is_open: cx.create_rw_signal(false),
            rows: cx.enter(|| Store::new(Vec::new())),
            told: cx.create_rw_signal(None),
            is_asked: cx.create_rw_signal(false),
            failed: cx.create_rw_signal(None),
            is_held: cx.create_rw_signal(false),
            all,
            known: Rc::default(),
            asks: Rc::default(),
            has_ended: Rc::default(),
            asking: Rc::default(),
            is_closing: Rc::default(),
            to_walk: Rc::default(),
            silence: Rc::default(),
            early: Rc::default(),
            cx,
            machine,
            all_work,
            review,
            messages,
            proxy,
        }
    }

    /// `words` as they can be shown: each of their lines a sentence, with "~" for the home folder if it
    /// is that of this machine.
    pub fn shown(&self, words: &str) -> String {
        self.with_tilde(sentences(words))
    }

    fn with_tilde(&self, words: String) -> String {
        match self.machine.is_local().then(Directory::home_dir).flatten() {
            Some(home) => with_tilde(&words, &home),
            None => words,
        }
    }

    /// In the corner of the window.
    fn say(&self, title: String, words: String, action: Option<MessageAction>) {
        let message = WindowMessage {
            id: WindowMessageId::next(),
            title,
            message: ShowMessageParams {
                typ: MessageType::WARNING,
                message: words,
            },
            action,
        };
        self.messages.update(|messages| messages.push(message));
    }

    pub fn open(&self) {
        if self.is_open.get_untracked() {
            return;
        }
        self.rows.clear();
        self.known.borrow_mut().clear();
        self.told.set(None);
        self.failed.set(None);
        self.is_held.set(false);
        self.to_walk.borrow_mut().clear();
        self.is_open.set(true);
    }

    pub fn cancel(&self) {
        self.is_open.set(false);
    }

    /// The repository, tracked.
    fn repository(&self) -> Option<PathBuf> {
        let of = |of: &Option<Result<PathBuf, _>>| of.clone()?.ok();
        self.all_work.repository.with(of)
    }

    fn line_id(&self, number: u64) -> Option<LineId> {
        Some(LineId {
            machine: self.machine.clone(),
            repository: Effect::untrack(|| self.repository())?,
            number,
        })
    }

    /// Those of the repository, tracked, the last first.
    pub fn lines(&self) -> Vec<LineId> {
        let Some(repository) = self.repository() else {
            return Vec::new();
        };
        let keys = self.all.lines.keys().into_iter().rev();
        keys.filter(|id| id.machine == self.machine && id.repository == repository)
            .collect()
    }

    fn app_has(&self) -> AppHas {
        self.all
            .app_has(&self.machine, self.repository().as_deref())
    }

    /// All that Lapce has, now.
    fn app_has_now(&self) -> AppHas {
        let mut has = Effect::untrack(|| self.app_has());
        add_closed_tabs(&mut has, &self.machine);
        has
    }

    fn what_now(&self) -> WhatCanGo {
        WhatCanGo {
            app: self.app_has_now(),
            ..Effect::untrack(|| self.what())
        }
    }

    /// What git is asked about, tracked, without what is kept of closed tabs.
    fn what(&self) -> WhatCanGo {
        let work = self
            .all_work
            .rows
            .with(|rows| rows.iter().filter_map(done).collect());
        WhatCanGo {
            work,
            bases: self.review.chosen_bases(),
            app: self.app_has(),
        }
    }

    /// Goes by what is seen of the panel.
    pub fn look_while(&self, is_seen: impl Fn() -> bool + 'static) {
        let cx = self.cx;
        let is_seen = cx.create_memo(move |_| is_seen());
        let is_open = self.is_open;

        let data = self.clone();
        let wanted = cx.create_memo(move |_| {
            let is_wanted = is_seen.get() && is_open.get();
            // Nobody tells of a program that starts in a folder: it is asked for by the clock.
            is_wanted.then(|| (data.what(), data.git(), data.all_work.now.get()))
        });
        let data = self.clone();
        cx.create_effect(move |before: Option<Vec<PathBuf>>| {
            let open =
                wanted.with(|wanted| Some(wanted.as_ref()?.0.app.open.clone()));
            let Some(open) = open else {
                return Vec::new();
            };
            let before = before.unwrap_or_default();
            if before.iter().any(|folder| !open.contains(folder)) {
                data.is_closing.set(true);
                let data = data.clone();
                Timer::after(SHELLS_END, move || {
                    data.is_closing.set(false);
                    if data.is_open.try_get_untracked() == Some(true) {
                        data.ask();
                    }
                });
            }
            data.ask();
            open
        });

        // Lapce has text of its own meanwhile, or opens what is about to go.
        let data = self.clone();
        let has = cx.create_memo(move |_| data.goes_on().then(|| data.app_has()));
        let data = self.clone();
        cx.create_effect(move |_| {
            if has.with(Option::is_some) {
                data.proxy.app_has(data.app_has_now());
                let data = data.clone();
                Timer::after(AFTER_AN_END, move || {
                    if data.is_open.try_get_untracked().is_some() {
                        data.proxy.app_has(data.app_has_now());
                    }
                });
            }
        });

        let data = self.clone();
        let worktrees = cx.create_memo(move |_| data.worktrees());
        // Sizes get old.
        let now = self.all_work.now;
        let hour = cx.create_memo(move |_| now.get() / 3_600);
        let data = self.clone();
        cx.create_effect(move |was_asked: Option<bool>| {
            hour.get();
            let worktrees = worktrees.get();
            if is_open.get() {
                return true;
            }
            let is_seen = is_seen.get();
            let folders: Vec<_> = Effect::untrack(|| {
                let is_old = |folder: &PathBuf| {
                    data.all.size(&data.machine, folder).is_none()
                };
                let folders = worktrees.into_iter().filter(is_old);
                folders.filter(|_| is_seen).collect()
            });
            let is_asked = !folders.is_empty();
            if is_asked || was_asked == Some(true) {
                data.proxy.walk_worktrees(folders, SIZES_STAY);
            }
            is_asked
        });

        let data = self.clone();
        let repository = cx.create_memo(move |_| data.repository());
        let data = self.clone();
        cx.create_effect(move |_| {
            if repository.with(Option::is_some) {
                for line in data.early.take() {
                    data.receive_line(line);
                }
            }
        });
        let data = self.clone();
        cx.create_effect(move |_| {
            let goes_on = data.goes_on();
            data.listen_for(goes_on);
        });
        let data = self.clone();
        cx.create_effect(move |_| data.take_over());
        let data = self.clone();
        cx.create_effect(move |_| {
            if !data.is_held.get() {
                Effect::untrack(|| data.let_go());
            }
        });
    }

    /// Has another window tab ask for what this one, which ends, gets no answer to.
    pub fn end(&self) {
        self.has_ended.set(true);
        let asks = self.asks.take();
        if asks.is_empty() {
            return;
        }
        let all = self.all.clone();
        // The tabs of the window can be borrowed just now.
        Timer::after(Duration::ZERO, move || {
            for (id, _) in &asks {
                let line = all.lines.by_key(id.clone());
                if line.try_with_untracked(|line| line.is_some()) {
                    line.asked().set(None);
                }
            }
            all.left.update(|left| left.extend(asks));
        });
    }

    fn take_over(&self) {
        let repository = self.repository();
        let is_its = |(id, _): &(LineId, Asked)| {
            id.machine == self.machine && Some(&id.repository) == repository.as_ref()
        };
        let asks: Vec<_> = self
            .all
            .left
            .with(|left| left.iter().filter(|of| is_its(of)).cloned().collect());
        if asks.is_empty() || self.has_ended.get() {
            return;
        }
        self.all.left.update(|left| left.retain(|of| !is_its(of)));
        for (id, asked) in asks {
            match asked {
                Asked::Undo => self.undo(&id),
                Asked::Close => self.close(&id),
                Asked::TryAgain => self.try_again(&id),
            }
        }
    }

    /// Whether anything is deleted in the repository now, tracked with each step.
    fn goes_on(&self) -> bool {
        let lines = self.lines().into_iter();
        let mut goes_on = false;
        for id in lines {
            let line = self.all.lines.by_key(id);
            goes_on |=
                line.try_with(|line| line.is_some_and(|line| line.of.is_going_on()));
        }
        goes_on
    }

    fn listen_for(&self, goes_on: bool) {
        let timer = goes_on.then(|| {
            let data = self.clone();
            Timer::after(SILENCE, move || {
                if data.is_open.try_get_untracked().is_some() {
                    data.ask_for_lines();
                }
            })
        });
        if let Some(before) = self.silence.replace(timer) {
            before.cancel();
        }
    }

    /// Asks what came of each one that is not closed, which has one go on that was left halfway.
    pub fn ask_for_lines(&self) {
        self.ask_for_lines_after(None, None);
    }

    /// Asks for them, and with that brings back what waits if there is room for it.
    pub fn try_again(&self, id: &LineId) {
        if self.has_asked(id, Asked::TryAgain) {
            self.ask_for_lines_after(None, Some(id.clone()));
        }
    }

    /// `undo` is one that could not be undone, with why, and `tried` the one that it is for.
    fn ask_for_lines_after(
        &self,
        undo: Option<(LineId, String)>,
        tried: Option<LineId>,
    ) {
        // Those that an answer has to have if they are open still.
        let before = Effect::untrack(|| self.lines());
        let data = self.clone();
        let send =
            self.cx
                .create_sender(move |answer: Result<ProxyResponse, RpcError>| {
                    if let Some(id) = &tried {
                        data.asks.borrow_mut().retain(|(of, _)| of != id);
                        let line = data.all.lines.by_key(id.clone());
                        if line.try_with_untracked(|line| line.is_some()) {
                            line.asked().set(None);
                            let why = answer.as_ref().err();
                            line.failed().set(why.map(|err| err.message.clone()));
                        }
                    }
                    match answer {
                        Ok(ProxyResponse::CleanUps { open }) => {
                            let is_open = |id: &LineId| {
                                open.iter().any(|line| {
                                    line.number == id.number && line.unread.is_none()
                                })
                            };
                            for id in before.iter().filter(|id| !is_open(id)) {
                                data.is_closed_elsewhere(id, undo.as_ref());
                            }
                            for line in open {
                                data.receive_line(line);
                            }
                        }
                        Ok(_) => {}
                        Err(err) => tracing::error!("{err:?}"),
                    }
                    data.listen_for(Effect::untrack(|| data.goes_on()));
                });
        self.proxy.clean_ups(send);
    }

    /// By another Lapce, or as its time was over.
    fn is_closed_elsewhere(&self, id: &LineId, undo: Option<&(LineId, String)>) {
        let line = self.all.lines.by_key(id.clone());
        // One that is asked for goes by its own answer.
        if line.asked().try_get_untracked() != Some(None) {
            return;
        }
        self.all.lines.remove_by_key(id);
        if let Some((_, why)) = undo.filter(|(undo, _)| undo == id) {
            self.say(
                "Clean Up can't be undone".to_string(),
                self.shown(why),
                None,
            );
        }
    }

    /// Whether there is a merged branch in the clone beside that of the window, tracked.
    pub fn has_any(&self) -> bool {
        self.all_work.rows.with(|rows| {
            let mut done = rows.iter().filter(|row| done(row).is_some());
            done.any(|row| row.git.as_ref().is_some_and(|git| !git.is_this_windows))
        })
    }

    /// What git tells of the merged work by itself, tracked, as each change of it is news.
    fn git(&self) -> Vec<(WorkId, i64, bool)> {
        self.all_work.rows.with(|rows| {
            let of_git = rows.iter().filter(|row| row.is_done());
            let of_git = of_git.filter_map(|row| row.git.as_ref());
            of_git
                .map(|git| (git.id.clone(), git.changed, git.has_changes))
                .collect()
        })
    }

    /// The folders of the merged work, tracked, without that of the window.
    fn worktrees(&self) -> Vec<PathBuf> {
        self.all_work.rows.with(|rows| {
            let done = rows.iter().filter(|row| row.is_done());
            let of_git = done.filter_map(|row| row.git.as_ref());
            let of_git = of_git.filter(|git| !git.is_this_windows);
            of_git.filter_map(|git| git.worktree.clone()).collect()
        })
    }

    /// What the worktrees of the merged work take, tracked, once all is added up and is much.
    pub fn much(&self) -> Option<u64> {
        let sizes = self.worktrees().into_iter();
        let sizes = sizes.map(|folder| self.all.size(&self.machine, &folder));
        let all: u64 = sizes.sum::<Option<u64>>()?;
        (all > MUCH).then_some(all)
    }

    fn ask(&self) {
        if self.is_closing.get() {
            return;
        }
        if self.asking.get() != Asking::No {
            self.asking.set(Asking::AsksAgain);
            return;
        }
        self.asking.set(Asking::Asks);
        let data = self.clone();
        let send =
            self.cx
                .create_sender(move |answer: Result<ProxyResponse, RpcError>| {
                    let asking = data.asking.replace(Asking::No);
                    match answer {
                        Ok(ProxyResponse::WhatCanGo { can_go }) => {
                            data.receive(can_go);
                        }
                        Ok(_) => {}
                        Err(err) => data.told.set(Some(Err(err.message))),
                    }
                    if asking == Asking::AsksAgain && data.is_open.get_untracked() {
                        data.ask();
                    }
                });
        self.proxy.what_can_go(self.what_now(), send);
    }

    fn receive(&self, can_go: Vec<CanGo>) {
        if !self.is_open.get_untracked() {
            return;
        }
        let shown = self.rows.get_untracked();
        let is_held = self.is_held.get_untracked();
        let mut known = self.known.borrow_mut();
        for row in &shown {
            match known.iter_mut().find(|known| known.id == row.id) {
                Some(known) => *known = row.clone(),
                None => known.push(row.clone()),
            }
        }
        let mut to_walk = Vec::new();
        let rows = can_go.into_iter().map(|can_go| {
            let before = shown.iter().find(|row| row.id == can_go.id);
            let is_as_known = before.is_some_and(|row| row.can_go == can_go);
            let known = known.iter().find(|row| row.id == can_go.id);
            if !is_as_known {
                to_walk.extend(can_go.worktree.clone());
            }
            match known {
                Some(known) => {
                    let mut row = known.clone();
                    if row.can_go.worktree != can_go.worktree {
                        row.walked = None;
                    }
                    row.can_go = can_go;
                    row.look(is_held);
                    row
                }
                None => GoRow::looked_at(can_go, None, is_held),
            }
        });
        let rows: Vec<_> = rows.collect();
        // By the list of all work as it was at first, and what is new at the end.
        let place = |row: &GoRow| known.iter().position(|known| known.id == row.id);
        let mut rows = rows;
        rows.sort_by_key(|row| place(row).unwrap_or(usize::MAX));
        drop(known);
        self.rows.patch(rows);
        self.told.set(Some(Ok(())));
        if to_walk.is_empty() {
            return;
        }
        let mut wanted = self.to_walk.borrow_mut();
        to_walk.retain(|folder| !wanted.contains(folder));
        wanted.extend(to_walk);
        self.proxy.walk_worktrees(wanted.clone(), Duration::ZERO);
    }

    pub fn receive_walked(&self, walked: &Walked) {
        self.all.put_size(&self.machine, walked);
        self.to_walk
            .borrow_mut()
            .retain(|folder| *folder != walked.folder);
        let is_its =
            |row: &&GoRow| row.can_go.worktree.as_ref() == Some(&walked.folder);
        let row = self
            .rows
            .with_untracked(|rows| rows.iter().find(is_its).cloned());
        if let Some(mut row) = row {
            row.walked = Some(walked.clone());
            row.look(self.is_held.get_untracked());
            self.rows.by_key(row.id.clone()).patch(row);
        }
    }

    pub fn receive_line(&self, line: CleanedUp) {
        let Some(id) = self.line_id(line.number) else {
            self.early.borrow_mut().push(line);
            return;
        };
        let Some(unread) = &line.unread else {
            self.all.put(id, line);
            return;
        };
        if self.all.unread.borrow_mut().insert(id) {
            let (proxy, number) = (self.proxy.clone(), line.number);
            let action = MessageAction {
                text: "Don't Show Again".to_string(),
                run: Rc::new(move || {
                    proxy.close_clean_up(number, |answer| {
                        if let Err(err) = answer {
                            tracing::error!("{err:?}");
                        }
                    });
                }),
            };
            let title = "Clean Up can't go on".to_string();
            self.say(title, self.with_tilde(about_unread(unread)), Some(action));
        }
    }

    /// What of it could not go to the trash as it was closed.
    fn say_is_left(&self, line: &CleanedUp) {
        for piece in &line.pieces {
            if let Some(folder) = &piece.left_out {
                let names = &piece.left_out_names;
                let title = format!("{} could not go to the trash", some_of(names));
                let words = format!("What is not in git is in {}", folder.display());
                self.say(title, self.shown(&words), None);
            }
        }
    }

    pub fn toggle(&self, id: &WorkId) {
        if self.is_asked.get_untracked() {
            return;
        }
        let of_id = self.rows.by_key(id.clone());
        let row = of_id.try_with_untracked(|row| row.cloned());
        if let Some(mut row) = row.filter(GoRow::can_be_ticked) {
            // None comes by itself after that.
            row.look(false);
            let was_ticked = of_id.is_ticked().get_untracked();
            row.is_ticked = !was_ticked;
            of_id.patch(row);
        }
    }

    /// Gives those their tick that got none while a person was about to press Delete.
    fn let_go(&self) {
        for mut row in self.rows.get_untracked() {
            if row.known.is_none() {
                row.look(false);
                self.rows.by_key(row.id.clone()).patch(row);
            }
        }
    }

    /// Those that are ticked, tracked.
    pub fn to_go(&self) -> Vec<ToGo> {
        self.rows.with(|rows| {
            let ticked = rows
                .iter()
                .filter(|row| row.is_ticked && row.can_be_ticked());
            ticked
                .map(|row| ToGo {
                    can_go: row.can_go.clone(),
                    walked: row.walked.clone(),
                })
                .collect()
        })
    }

    pub fn delete(&self) {
        let (what, to_go) = (self.what_now(), Effect::untrack(|| self.to_go()));
        if to_go.is_empty() || self.is_asked.get_untracked() {
            return;
        }
        self.is_asked.set(true);
        self.failed.set(None);
        let data = self.clone();
        let send =
            self.cx
                .create_sender(move |answer: Result<ProxyResponse, RpcError>| {
                    data.is_asked.set(false);
                    match answer {
                        Ok(ProxyResponse::CleanUp { line }) => {
                            data.receive_line(line);
                            data.is_open.set(false);
                        }
                        Ok(_) => {}
                        Err(err) => data.failed.set(Some(err.message)),
                    }
                });
        self.proxy.clean_up(what, to_go, send);
    }

    /// Whether it can be asked for now, and then it is.
    fn has_asked(&self, id: &LineId, asked: Asked) -> bool {
        let line = self.all.lines.by_key(id.clone());
        if line.asked().try_get_untracked() != Some(None) {
            return false;
        }
        line.asked().set(Some(asked));
        line.failed().set(None);
        self.asks.borrow_mut().push((id.clone(), asked));
        true
    }

    fn ask_of_line(
        &self,
        id: &LineId,
        asked: Asked,
        ask: impl FnOnce(&ProxyRpcHandler, u64, Box<dyn ProxyCallback>),
    ) {
        if !self.has_asked(id, asked) {
            return;
        }
        let number = id.number;
        let (lines, id) = (self.all.lines, id.clone());
        let data = self.clone();
        let send =
            self.cx
                .create_sender(move |answer: Result<ProxyResponse, RpcError>| {
                    data.asks.borrow_mut().retain(|(of, _)| *of != id);
                    let line = lines.by_key(id.clone());
                    if line.try_with_untracked(|line| line.is_none()) {
                        return;
                    }
                    line.asked().set(None);
                    match answer {
                        Ok(ProxyResponse::CleanUp { line: of }) => match asked {
                            Asked::Close => {
                                lines.remove_by_key(&id);
                                data.say_is_left(&of);
                            }
                            Asked::Undo | Asked::TryAgain => {
                                data.all.put(id.clone(), of);
                            }
                        },
                        Ok(_) => {}
                        Err(err) => {
                            line.failed().set(Some(err.message.clone()));
                            let undo = (asked == Asked::Undo)
                                .then(|| (id.clone(), err.message));
                            data.ask_for_lines_after(undo, None);
                        }
                    }
                });
        ask(&self.proxy, number, Box::new(send));
    }

    pub fn undo(&self, id: &LineId) {
        self.ask_of_line(id, Asked::Undo, |proxy, number, send| {
            proxy.undo_clean_up(number, send);
        });
    }

    /// Has what git left out go to the trash, and then the line.
    pub fn close(&self, id: &LineId) {
        self.ask_of_line(id, Asked::Close, |proxy, number, send| {
            proxy.close_clean_up(number, send);
        });
    }
}

/// A branch whose work is merged or closed, also with something that came after.
fn done(row: &WorkRow) -> Option<DoneWork> {
    let git = row.git.as_ref()?;
    let of = row.pull_request.as_ref().map(|pr| &pr.of);
    let has_ended = of.is_some_and(|of| of.state != PullRequestState::Open);
    let is_done = git.is_merged || has_ended;
    let is_branch = matches!(git.id, WorkId::Branch(_));
    (is_done && is_branch).then(|| DoneWork {
        id: git.id.clone(),
        pull_request: of.map(|of| ItsPullRequest {
            number: of.number,
            state: of.state,
            head_commit: of.head_commit.clone(),
        }),
    })
}

#[cfg(test)]
mod tests {
    use lapce_rpc::{
        clean_up::{CanGo, Reason, Walked},
        source_control::WorkId,
    };

    use super::{
        GoRow, Sum, Unread, about_unread, sentences, size_words, with_tilde,
    };

    #[test]
    fn a_record_that_cannot_be_read_says_where_all_is() {
        let mut unread = Unread {
            why: "EOF at line 1".to_string(),
            record: "/data/1.json".into(),
            commits: "refs/lapce/undo/1".to_string(),
            folders: vec!["/src/.lapce-1".into()],
        };
        let words = "Its record can't be read: EOF at line 1. Nothing more is deleted. \
                     The commits are in refs/lapce/undo/1, the files in /src/.lapce-1, \
                     the record is /data/1.json.";
        assert_eq!(about_unread(&unread), words);
        unread.folders.push("/disk/.lapce-1".into());
        let both = "the files in /src/.lapce-1 and /disk/.lapce-1, the record";
        assert!(about_unread(&unread).contains(both));
        unread.folders.clear();
        let none = "refs/lapce/undo/1, the record is /data/1.json.";
        assert!(about_unread(&unread).ends_with(none));
    }

    fn id() -> WorkId {
        WorkId::Branch("refs/heads/a".to_string())
    }

    fn can_go(has_worktree: bool, reasons: Vec<Reason>) -> CanGo {
        CanGo {
            id: id(),
            commit: String::new(),
            worktree: has_worktree.then(|| "a".into()),
            reasons,
        }
    }

    #[test]
    fn a_tick_comes_by_itself_once_alone_and_goes_with_each_new_reason() {
        let is_ticked = |has_worktree, reasons| {
            GoRow::new(can_go(has_worktree, reasons), None).is_ticked
        };
        assert!(is_ticked(false, vec![]));
        assert!(!is_ticked(false, vec![Reason::Closed]));
        assert!(!is_ticked(false, vec![Reason::NotCommitted(1)]));
        assert!(!is_ticked(true, vec![]), "nobody has looked through it yet");
        let mut held = GoRow::looked_at(can_go(false, vec![]), None, true);
        assert!(!held.is_ticked);
        held.look(false);
        assert!(held.is_ticked);
        held.look(true);
        assert!(held.is_ticked, "it stays as it is");

        let mut row = GoRow::new(can_go(true, vec![]), None);
        row.walked = Some(Walked::default());
        row.look(false);
        assert!(row.is_ticked);
        // The size alone is no reason.
        row.walked = Some(Walked {
            size: 7,
            ..Walked::default()
        });
        row.look(false);
        assert!(row.is_ticked);
        for reason in [Reason::NotCommitted(1), Reason::ChangedToday] {
            let mut row = row.clone();
            row.can_go.reasons = vec![reason.clone()];
            row.look(false);
            assert!(!row.is_ticked, "{reason:?}");
            // It does not come back.
            row.can_go.reasons.clear();
            row.look(false);
            assert!(!row.is_ticked, "{reason:?}");
        }

        // One that a person has ticked against its reason, and then has one more.
        let left_out = |names: &[&str]| {
            Reason::LeftOut(names.iter().map(|name| name.to_string()).collect())
        };
        let mut row = GoRow::new(can_go(false, vec![Reason::Closed]), None);
        row.is_ticked = true;
        row.look(false);
        assert!(row.is_ticked);
        row.can_go.reasons.push(left_out(&[".env"]));
        row.look(false);
        assert!(!row.is_ticked);
        row.is_ticked = true;
        row.can_go.reasons[1] = left_out(&[".env", "key"]);
        row.look(false);
        assert!(!row.is_ticked);
        // And one less.
        row.is_ticked = true;
        row.can_go.reasons.pop();
        row.look(false);
        assert!(row.is_ticked);
    }

    #[test]
    fn a_size_is_short() {
        let of = [
            (0, "0 KB"),
            (4_096, "4.1 KB"),
            (999_499, "999 KB"),
            (999_500, "1 MB"),
            (2_100_000_000, "2.1 GB"),
            (9_940_000_000, "9.9 GB"),
            (9_950_000_000, "10 GB"),
            (95_400_000_000, "95 GB"),
            (3_200_000_000_000, "3.2 TB"),
        ];
        for (bytes, words) in of {
            assert_eq!(size_words(bytes), words, "{bytes}");
        }
    }

    #[test]
    fn a_sum_says_what_there_is() {
        let words = |branches, worktrees, bytes| {
            let sum = Sum {
                branches,
                worktrees,
                bytes,
            };
            sum.words_with_size()
        };
        assert_eq!(words(1, 0, 0), "1 branch");
        assert_eq!(
            words(3, 1, 95_000_000_000),
            "3 branches and 1 worktree, 95\u{a0}GB"
        );
        assert_eq!(words(1, 1, 999_999), "1 branch and 1 worktree");
        assert_eq!(words(2, 2, 0), "2 branches and 2 worktrees");
    }

    #[test]
    fn each_line_of_a_message_is_a_sentence() {
        let words = "error: no\u{202e}\n\nIts folder is at /a\nTry again.\n";
        assert_eq!(
            sentences(words),
            "error: no. Its folder is at /a. Try again."
        );
        let long = format!("{}\nand this", "a".repeat(400));
        assert!(sentences(&long).ends_with("\u{2026} and this."));
    }

    #[cfg(unix)]
    #[test]
    fn a_path_in_the_home_folder_is_short() {
        let of = [
            ("in /home/ann/a and /home/ann", "in ~/a and ~"),
            (
                "'/home/ann/a.lock': File exists.",
                "'~/a.lock': File exists.",
            ),
            ("/home/anna/a", "/home/anna/a"),
            ("/disk/home/ann/a", "/disk/home/ann/a"),
            ("no path", "no path"),
        ];
        for (words, short) in of {
            assert_eq!(with_tilde(words, "/home/ann".as_ref()), short);
        }
        assert_eq!(with_tilde("/a", "/".as_ref()), "/a");
    }
}
