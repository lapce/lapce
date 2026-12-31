//! Sending the comments of a review into a terminal, and the way back from there.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::{Rc, Weak},
    time::Duration,
};

use floem::{
    Timer,
    reactive::{
        Effect, ReadSignal, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith,
    },
    views::editor::id::EditorId,
    window::WindowId,
};
use floem_store::Store;
use lapce_rpc::{
    RpcError,
    proxy::ProxyResponse,
    source_control::WorkName,
    terminal::{InFront, PasteAnswer, TermId},
};
use lsp_types::{MessageType, ShowMessageParams};

use super::{
    ReviewData,
    comment_actions::Chosen,
    send_to::{Goes, NotSent, Terminal, WentTo, goes, in_order},
};
use crate::{
    app::AppCommand,
    caret_note::Why,
    command::InternalCommand,
    id::WindowTabId,
    listener::Listener,
    main_split::MainSplitData,
    panel::kind::PanelKind,
    terminal::data::TerminalData,
    window::WindowData,
    window_tab::{CommonData, Focus, WindowTabData},
    workspace::LapceWorkspaceType,
};

/// How long the proxies have to say which programs are in front, till one that has not is taken as
/// not known.
const LOOK: Duration = Duration::from_secs(1);

/// How long all of them are waited for where one could already be chosen.
const SOON: Duration = Duration::from_millis(200);

/// How long one has to write a paste.
const WRITE: Duration = Duration::from_secs(5);

type Windows = im::HashMap<WindowId, WindowData>;

/// What one agent is told of: a branch of a repository on a machine.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct WorkKey {
    machine: String,
    repository: PathBuf,
    name: WorkName,
}

/// Where the comments of a piece of work went last.
#[derive(Clone, Debug, PartialEq, Store)]
struct WorkWent {
    #[store(key, rename = key)]
    work: WorkKey,
    to: WentTo,
}

/// Where a person was as they sent.
#[derive(Clone)]
struct Place {
    tab: WindowTabId,
    focus: Focus,
    editor: Option<EditorId>,
    path: Option<PathBuf>,
    /// Which text that has.
    rev: Option<u64>,
    /// The file by its name from the root, whether it is the old text, and the line.
    at: Option<(String, bool, usize)>,
}

impl Place {
    /// Whether a person who is at `tab` now has begun nothing else since they sent.
    fn is_still_at(&self, tab: &WindowTabData) -> bool {
        let focus = tab.common.focus.get_untracked();
        // From the palette the keys come back to the one or the other.
        let is_in_review =
            matches!(focus, Focus::Workbench | Focus::Panel(PanelKind::Review));
        tab.window_tab_id == self.tab
            && (is_in_review || focus == self.focus)
            && Effect::untrack(|| tab.main_split.active_path()) == self.path
            && !self.is_typed_in(&tab.main_split)
            && !tab.is_in_a_field()
    }

    /// An agent can have written the file too, which is no text that is not saved.
    fn is_typed_in(&self, main_split: &MainSplitData) -> bool {
        let doc = main_split.key_editor().map(|editor| editor.doc());
        doc.is_some_and(|doc| Some(doc.rev()) != self.rev && !doc.is_pristine())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    OnTheWay,
    There,
    /// The terminal was left by another way.
    Over,
}

#[derive(Clone)]
struct WayBack {
    from: (WindowTabId, TermId),
    to: Place,
    stage: Rc<Cell<Stage>>,
}

/// Comments that wait for a person to say where they go.
#[derive(Clone)]
pub struct ToSend {
    /// In the order of their window tabs. The proxies of some may still answer.
    all: Vec<Terminal>,
    last: Option<WentTo>,
    /// The folder of the work.
    root: Option<PathBuf>,
    asks: bool,
    chosen: Rc<Chosen>,
    place: Place,
}

impl ToSend {
    pub fn count(&self) -> usize {
        self.chosen.ids.len()
    }

    pub fn terminals(&self) -> Vec<Terminal> {
        let (last, root) = (self.last.as_ref(), self.root.as_deref());
        in_order(self.all.clone(), last, root)
    }
}

struct Open {
    window: WindowId,
    index: usize,
    tab: Rc<WindowTabData>,
    data: TerminalData,
}

impl Open {
    /// As it is seen from `place`, with its program not known yet.
    fn terminal(&self, place: &Place, own: &LapceWorkspaceType) -> Terminal {
        let machine = &self.tab.workspace.kind;
        Terminal {
            term_id: self.data.term_id,
            title: self.data.title.get_untracked(),
            in_front: InFront::NotKnown,
            takes_pastes: self.data.takes_pastes(),
            is_in_this_tab: self.tab.window_tab_id == place.tab,
            other_machine: (machine != own).then(|| machine.to_string()),
        }
    }
}

/// There is one for all windows.
#[derive(Clone)]
pub struct Sending {
    windows: ReadSignal<Windows>,
    in_front: ReadSignal<WindowId>,
    app_command: Listener<AppCommand>,
    went: Store<Vec<WorkWent>>,
    /// There while something is sent.
    is_on_its_way: Rc<RefCell<Weak<()>>>,
    way_back: Rc<RefCell<Option<WayBack>>>,
    way_changed: floem::reactive::Trigger,
}

impl Sending {
    pub fn new(
        cx: Scope,
        windows: ReadSignal<Windows>,
        in_front: ReadSignal<WindowId>,
        app_command: Listener<AppCommand>,
    ) -> Self {
        let sending = Self {
            windows,
            in_front,
            app_command,
            went: cx.enter(|| Store::new(Vec::new())),
            is_on_its_way: Rc::default(),
            way_back: Rc::default(),
            way_changed: cx.create_trigger(),
        };
        let of = sending.clone();
        cx.create_effect(move |_| {
            of.way_changed.track();
            let way = of.way_back.borrow().clone();
            let Some(way) = way else {
                return;
            };
            match (of.is_there(&way), way.stage.get()) {
                (true, Stage::OnTheWay) => way.stage.set(Stage::There),
                (false, Stage::There) => way.stage.set(Stage::Over),
                _ => {}
            }
        });
        sending
    }

    /// Whether a terminal is open in any window that can be sent to, tracked. On Windows nobody
    /// tells which program is in front.
    pub fn can_send(&self) -> bool {
        !cfg!(windows)
            && self.windows.with(|windows| {
                windows.values().any(|window| {
                    window.window_tabs.with(|tabs| {
                        tabs.iter().any(|(_, tab)| {
                            tab.terminal.tab_info.with(|info| !info.tabs.is_empty())
                        })
                    })
                })
            })
    }

    /// The program that the comments of the work went to last, and its branch, tracked.
    pub fn went_to(&self, review: &ReviewData) -> Option<String> {
        let to = self.went.by_key(review.work_key()?).to().try_get()?;
        Some(match to.program.branch {
            Some(branch) => format!("{} on {branch}", to.program.name),
            None => to.program.name,
        })
    }

    /// All window tabs, those of the window of `tab` first.
    pub fn all_tabs(
        &self,
        tab: WindowTabId,
    ) -> impl Iterator<Item = Rc<WindowTabData>> + use<> {
        self.tabs(tab).into_iter().map(|(_, _, tab)| tab)
    }

    /// Those of the window of `tab` first.
    fn tabs(&self, tab: WindowTabId) -> Vec<(WindowId, usize, Rc<WindowTabData>)> {
        let windows = self.windows.get_untracked();
        let mut all = Vec::new();
        for (window, data) in &windows {
            let tabs = data.window_tabs.get_untracked();
            let is_other = !tabs.iter().any(|(_, of)| of.window_tab_id == tab);
            let tabs = tabs.into_iter().enumerate();
            let tabs = tabs.map(|(index, (_, tab))| (*window, index, tab));
            all.push(((is_other, window.into_raw()), tabs.collect::<Vec<_>>()));
        }
        all.sort_by_key(|(order, _)| *order);
        all.into_iter().flat_map(|(_, tabs)| tabs).collect()
    }

    fn terminals(&self, tab: WindowTabId) -> Vec<Open> {
        let mut all = Vec::new();
        for (window, index, tab) in self.tabs(tab) {
            let groups = tab.terminal.tab_info.with_untracked(|info| {
                info.tabs
                    .iter()
                    .map(|(_, of)| of.clone())
                    .collect::<Vec<_>>()
            });
            for (_, data) in
                groups.iter().flat_map(|of| of.terminals.get_untracked())
            {
                let tab = tab.clone();
                all.push(Open {
                    window,
                    index,
                    tab,
                    data,
                });
            }
        }
        all
    }

    /// The one of `term_id`, if it was not closed.
    fn terminal(&self, tab: WindowTabId, term_id: TermId) -> Option<Open> {
        let mut all = self.terminals(tab).into_iter();
        all.find(|of| of.data.term_id == term_id)
    }

    fn tab_of(&self, common: &Rc<CommonData>) -> Option<Rc<WindowTabData>> {
        let windows = self.windows.get_untracked();
        windows.values().find_map(|window| {
            let tabs = window.window_tabs.get_untracked();
            let mut tabs = tabs.into_iter().map(|(_, tab)| tab);
            tabs.find(|tab| Rc::ptr_eq(&tab.common, common))
        })
    }

    /// The window tab that a person is at, or was before they went to another program.
    fn tab_in_front(&self) -> Option<Rc<WindowTabData>> {
        let windows = self.windows.get_untracked();
        let window = windows.get(&self.in_front.get_untracked())?;
        window.active_window_tab()
    }

    /// Whether the system sends the keys to Lapce.
    fn has_the_keys(&self) -> bool {
        let windows = self.windows.get_untracked();
        let mut windows = windows.values();
        windows.any(|window| window.common.is_in_front.get_untracked())
    }

    /// None while something else is.
    fn set_out(&self) -> Option<Rc<()>> {
        let mut now = self.is_on_its_way.borrow_mut();
        if now.strong_count() > 0 {
            return None;
        }
        let way = Rc::new(());
        *now = Rc::downgrade(&way);
        Some(way)
    }

    /// Tracked.
    fn is_there(&self, way: &WayBack) -> bool {
        let (tab, terminal) = way.from;
        let front = self.in_front.get();
        self.windows.with(|windows| {
            let Some(window) = windows.get(&front) else {
                return false;
            };
            let at = window.active.get();
            window.window_tabs.with(|tabs| {
                let Some((_, now)) = tabs.get(at).or_else(|| tabs.last()) else {
                    return false;
                };
                let active = || {
                    let group = now.terminal.active_tab(true)?;
                    Some(group.active_terminal(true)?.term_id)
                };
                now.window_tab_id == tab
                    && now.common.focus.get() == Focus::Panel(PanelKind::Terminal)
                    && active() == Some(terminal)
            })
        })
    }

    /// Goes back to where the comments were sent from, if `tab` is at the terminal that got them and
    /// was not left since. It leads back once, and leaves the terminal open.
    pub fn go_back(&self, tab: &WindowTabData) -> bool {
        let Some(way) = self.way_back.borrow().clone() else {
            return false;
        };
        let group = tab.terminal.active_tab(false);
        let active = group.and_then(|group| group.active_terminal(false));
        let from = active.map(|active| (tab.window_tab_id, active.term_id));
        if way.stage.get() == Stage::Over || from != Some(way.from) {
            return false;
        }
        *self.way_back.borrow_mut() = None;
        let mut all = self.tabs(way.to.tab).into_iter();
        let there = all.find(|(_, _, of)| of.window_tab_id == way.to.tab);
        let Some((window, index, there)) = there else {
            return false;
        };
        self.bring_forward(window, index);
        // It would cover the text.
        if there.panel.panel_bottom_maximized(false) {
            there.panel.toggle_bottom_maximize();
        }
        there.common.focus.set(Focus::Workbench);
        let split = &there.main_split;
        let has_it = way.to.editor.is_some_and(|of| split.focus_editor(of, None));
        if let Some((file, is_old, line)) = way.to.at {
            let now = there.review.place_of_caret().filter(|_| has_it);
            if now.is_none_or(|(now, ..)| now != file) {
                there.review.go_to_line(&file, is_old, line);
            }
        }
        if way.to.focus == Focus::Panel(PanelKind::Review) {
            there.show_panel(PanelKind::Review);
        }
        true
    }

    fn bring_forward(&self, window: WindowId, tab: usize) {
        self.show_tab(window, tab);
        self.app_command.send(AppCommand::BringForward(window));
    }

    fn show_tab(&self, window: WindowId, tab: usize) {
        if let Some(data) = self.windows.get_untracked().get(&window)
            && data.active.get_untracked() != tab
        {
            data.active.set(tab);
        }
    }
}

/// Runs once, with an answer or after its time, or never if the scope that it is of goes before.
struct Once<T: 'static> {
    scope: Scope,
    then: RwSignal<Option<Then<T>>>,
}

type Then<T> = Box<dyn FnOnce(T)>;

impl<T> Clone for Once<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Once<T> {}

impl<T: 'static> Once<T> {
    fn new(
        of: Scope,
        limit: Duration,
        late: impl FnOnce() -> T + 'static,
        then: impl FnOnce(T) + 'static,
    ) -> Self {
        let scope = of.create_child();
        let then: Then<T> = Box::new(then);
        let then = scope.create_rw_signal(Some(then));
        let once = Self { scope, then };
        Timer::after(limit, move || once.run(late()));
        once
    }

    fn run(self, with: T) {
        if let Some(then) = self.then.try_update(Option::take).flatten() {
            self.scope.dispose();
            then(with);
        }
    }
}

impl ReviewData {
    /// The name of the work for all windows, tracked.
    fn work_key(&self) -> Option<WorkKey> {
        let machine = self.main_split.common.workspace.kind.to_string();
        self.commented.work.with(|work| {
            let work = work.as_ref()?.as_ref()?;
            Some(WorkKey {
                machine,
                repository: work.repository.clone(),
                name: work.name.clone(),
            })
        })
    }

    fn work_key_untracked(&self) -> Option<WorkKey> {
        Effect::untrack(|| self.work_key())
    }

    fn sending(&self) -> Sending {
        self.main_split.common.window_common.sending.clone()
    }

    /// What is told in the panel, tracked.
    pub fn note_in_panel(&self) -> Option<Why> {
        self.note_in_panel.get()
    }

    pub fn leave_note_in_panel(&self) {
        if self.note_in_panel.with_untracked(Option::is_some) {
            self.note_in_panel.set(None);
        }
    }

    /// Pastes the comments that are new, or all with `takes_all`, into the terminal that the last of
    /// this work went to. It asks for one the first time, after a change there, and if `asks`.
    pub fn send_comments(&self, takes_all: bool, asks: bool) {
        if cfg!(windows) {
            return self.copy_comments(takes_all);
        }
        let sending = self.sending();
        let Some(tab) = sending.tab_of(&self.main_split.common) else {
            return;
        };
        let tab = tab.window_tab_id;
        if sending.terminals(tab).is_empty() {
            return self.tell_here(Why::NoTerminal);
        }
        let Some(way) = sending.set_out() else {
            return;
        };
        let place = Place {
            tab,
            focus: self.main_split.common.focus.get_untracked(),
            editor: self.main_split.key_editor().map(|editor| editor.id()),
            path: Effect::untrack(|| self.main_split.active_path()),
            rev: self
                .main_split
                .key_editor()
                .map(|editor| editor.doc().rev()),
            at: self.place_of_caret(),
        };
        let review = self.clone();
        self.with_chosen(takes_all, true, move |chosen| {
            review.look(Rc::new(chosen), place, asks, way);
        });
    }

    /// Sees which programs are in front, and goes on by that. Where the comments went last only the
    /// program there says whether they go there again, so that no other proxy is waited for.
    fn look(&self, chosen: Rc<Chosen>, place: Place, asks: bool, way: Rc<()>) {
        let last = self.work_key_untracked().and_then(|key| {
            self.sending().went.by_key(key).to().try_get_untracked()
        });
        let there = last.as_ref().filter(|_| !asks);
        let there =
            there.and_then(|last| self.sending().terminal(place.tab, last.term_id));
        let Some(there) = there else {
            return self.look_at_all(last, chosen, place, asks, way);
        };
        let review = self.clone();
        let term_id = there.data.term_id;
        let then = move |in_front| {
            let own = &review.main_split.common.workspace.kind;
            let there = review.sending().terminal(place.tab, term_id);
            let now = there.map(|of| Terminal {
                in_front,
                ..of.terminal(&place, own)
            });
            let now = now.into_iter().collect();
            match goes(now, last.as_ref(), false) {
                Goes::To(to) => review.paste(to, chosen, place, way),
                _ => review.look_at_all(last, chosen, place, asks, way),
            }
        };
        let scope = self.main_split.common.scope;
        let once = Once::new(scope, LOOK, || InFront::NotKnown, then);
        self.ask_who_is_in_front(&there, move |in_front| once.run(in_front));
    }

    /// `then` does not run if the proxy has no answer, or the window tab is closed before.
    fn ask_who_is_in_front(&self, of: &Open, then: impl FnOnce(InFront) + 'static) {
        let scope = self.main_split.common.scope;
        let send =
            scope.create_sender(move |answer: Result<ProxyResponse, RpcError>| {
                then(match answer {
                    Ok(ProxyResponse::TerminalInFront { in_front }) => in_front,
                    _ => InFront::NotKnown,
                });
            });
        let proxy = &of.tab.common.proxy;
        proxy.terminal_in_front(of.data.term_id, send);
    }

    fn look_at_all(
        &self,
        last: Option<WentTo>,
        chosen: Rc<Chosen>,
        place: Place,
        asks: bool,
        way: Rc<()>,
    ) {
        let open = self.sending().terminals(place.tab);
        if open.is_empty() {
            return self.tell_here(Why::NoTerminal);
        }
        let own = &self.main_split.common.workspace.kind;
        let root = self
            .commented
            .work
            .with_untracked(|work| Some(work.as_ref()?.as_ref()?.root.clone()));
        self.to_send.set(Some(ToSend {
            all: open.iter().map(|of| of.terminal(&place, own)).collect(),
            last,
            root,
            asks,
            chosen: chosen.clone(),
            place,
        }));
        let review = self.clone();
        let scope = self.main_split.common.scope;
        let once = Once::new(scope, LOOK, || (), move |()| review.send_or_ask(way));
        let is_soon = Rc::new(Cell::new(false));
        let left = Rc::new(Cell::new(open.len()));
        let has_one = {
            let to_send = self.to_send;
            move || {
                let has_one = to_send.try_with_untracked(|to_send| {
                    let mut all = to_send?.as_ref()?.all.iter();
                    Some(all.any(|of| of.taker().is_ok()))
                });
                has_one == Some(true)
            }
        };
        Timer::after(SOON, {
            let is_soon = is_soon.clone();
            move || {
                is_soon.set(true);
                if has_one() {
                    once.run(());
                }
            }
        });
        for of in &open {
            let term_id = of.data.term_id;
            let (is_soon, left) = (is_soon.clone(), left.clone());
            let (to_send, chosen) = (self.to_send, chosen.clone());
            self.ask_who_is_in_front(of, move |in_front| {
                // Also after the palette is open: its row is filled then.
                let is_of_it = to_send.with_untracked(|to_send| {
                    to_send
                        .as_ref()
                        .is_some_and(|now| Rc::ptr_eq(&now.chosen, &chosen))
                });
                if is_of_it {
                    to_send.update(|to_send| {
                        let all = to_send.iter_mut().flat_map(|now| &mut now.all);
                        for of in all.filter(|of| of.term_id == term_id) {
                            of.in_front = in_front.clone();
                        }
                    });
                }
                left.set(left.get() - 1);
                if left.get() == 0 || is_soon.get() && has_one() {
                    once.run(());
                }
            });
        }
    }

    fn send_or_ask(&self, way: Rc<()>) {
        let Some(to_send) = self.to_send.get_untracked() else {
            return;
        };
        let ToSend {
            all,
            last,
            asks,
            chosen,
            place,
            ..
        } = to_send;
        let goes = goes(all, last.as_ref(), asks);
        if goes != Goes::Asks {
            self.to_send.set(None);
        }
        match goes {
            Goes::To(to) => self.paste(to, chosen, place, way),
            Goes::Asks => {
                let command = self.main_split.common.internal_command;
                command.send(InternalCommand::ChooseTerminal);
            }
            Goes::Nowhere(why) => self.copy_instead(&chosen, why),
            Goes::NoTerminal => self.tell_here(Why::NoTerminal),
        }
    }

    /// What waits for a choice, tracked.
    pub fn to_send(&self) -> Option<ToSend> {
        self.to_send.get()
    }

    /// Sends what waits to `terminal`, that a person chose.
    pub fn send_to(&self, terminal: &Terminal) {
        let Some(to_send) = self.to_send.get_untracked() else {
            return;
        };
        self.to_send.set(None);
        let (Ok(program), Some(way)) = (terminal.taker(), self.sending().set_out())
        else {
            return;
        };
        let to = WentTo {
            term_id: terminal.term_id,
            program: program.clone(),
        };
        self.paste(to, to_send.chosen, to_send.place, way);
    }

    /// They stay new: nobody knows whether a person pastes them.
    fn copy_instead(&self, chosen: &Chosen, why: NotSent) {
        if self.put_on_the_clipboard(chosen) {
            self.tell_here(Why::NotSent(why));
        }
    }

    fn paste(&self, to: WentTo, chosen: Rc<Chosen>, place: Place, way: Rc<()>) {
        let Some(there) = self.sending().terminal(place.tab, to.term_id) else {
            return self.copy_instead(&chosen, NotSent::NotKnown);
        };
        // It can have changed while a person chose.
        if !there.data.takes_pastes() {
            let why = NotSent::NoPastes(to.program.name.clone());
            return self.copy_instead(&chosen, why);
        }
        let (term_id, program) = (to.term_id, to.program.clone());
        let proxy = there.tab.common.proxy.clone();
        let text = chosen.to_send.clone();
        let review = self.clone();
        let own = self.main_split.common.workspace.kind.clone();
        let then = move |answer| {
            let there = review.sending().terminal(place.tab, to.term_id);
            match (answer, there) {
                // It can still get them.
                (None, _) => {
                    if review.put_on_the_clipboard(&chosen) {
                        review.tell_here(Why::NoAnswer);
                    }
                }
                // Closed since, and what was pasted went with it.
                (Some(_), None) => review.look(chosen, place, true, way),
                (Some(PasteAnswer::Written), Some(there)) => {
                    review.are_given(&chosen, true);
                    review.has_sent(to, there, place, chosen.ids.len());
                }
                (Some(PasteAnswer::NotWritten(in_front)), Some(there)) => {
                    let now = Terminal {
                        in_front,
                        ..there.terminal(&place, &own)
                    };
                    match now.taker().map(|_| ()) {
                        // Another one that could have them.
                        Ok(()) => review.look(chosen, place, true, way),
                        Err(why) => review.copy_instead(&chosen, why),
                    }
                }
            }
        };
        let scope = self.main_split.common.scope;
        let once = Once::new(scope, WRITE, || None, then);
        let send =
            scope.create_sender(move |answer: Result<ProxyResponse, RpcError>| {
                once.run(match answer {
                    Ok(ProxyResponse::TerminalPaste { answer }) => Some(answer),
                    _ => None,
                });
            });
        proxy.terminal_paste(term_id, program, text, send);
    }

    /// Remembers it, and goes there if the person still waits for it.
    fn has_sent(&self, to: WentTo, there: Open, place: Place, count: usize) {
        let sending = self.sending();
        let term_id = to.term_id;
        let name = to.program.name.clone();
        if let Some(work) = self.work_key_untracked() {
            let mut all = sending.went.with_untracked(Vec::clone);
            all.retain(|of| of.work != work);
            all.push(WorkWent { work, to });
            sending.went.patch(all);
        }
        let tell = |tab: &WindowTabData| {
            let comments = if count == 1 { "comment" } else { "comments" };
            let message = ShowMessageParams {
                typ: MessageType::INFO,
                message: format!("Sent {count} {comments} to {name}."),
            };
            tab.show_message("Review Comments", &message);
        };
        let in_front = sending.tab_in_front();
        if let Some(tab) = &in_front
            && !place.is_still_at(tab)
        {
            return tell(tab);
        }
        there.data.go_to_input();
        there.tab.show_panel(PanelKind::Terminal);
        there.tab.terminal.focus_terminal(term_id);
        // What a person types into another program would go to the agent.
        if sending.has_the_keys() {
            sending.bring_forward(there.window, there.index);
        } else {
            sending.show_tab(there.window, there.index);
            let is_seen = sending.in_front.get_untracked() == there.window;
            if let Some(tab) = in_front.filter(|_| !is_seen) {
                tell(&tab);
            }
        }
        *sending.way_back.borrow_mut() = Some(WayBack {
            from: (there.tab.window_tab_id, term_id),
            to: place,
            stage: Rc::new(Cell::new(Stage::OnTheWay)),
        });
        sending.way_changed.notify();
    }
}
