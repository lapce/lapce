//! Sending the comments of a review into a terminal, and the way back from there.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

use floem::{
    Timer,
    reactive::{ReadSignal, Scope, SignalGet, SignalUpdate, SignalWith},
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

use super::{
    ReviewData,
    comment_actions::Chosen,
    send_to::{Goes, NotSent, Terminal, WentTo, goes},
};
use crate::{
    app::AppCommand,
    caret_note::Why,
    command::InternalCommand,
    id::WindowTabId,
    listener::Listener,
    panel::kind::PanelKind,
    terminal::data::TerminalData,
    window::WindowData,
    window_tab::{CommonData, Focus, WindowTabData},
};

/// How long the proxies have to say which programs are in front.
const LOOK: Duration = Duration::from_secs(1);

/// How long one has to write a paste.
const WRITE: Duration = Duration::from_secs(5);

type Windows = im::HashMap<WindowId, WindowData>;

/// What one agent is told of: a branch of a repository on a machine.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct WorkKey {
    machine: String,
    repository: std::path::PathBuf,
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
    is_in_the_panel: bool,
    editor: Option<EditorId>,
    /// The file by its name from the root, whether it is the old text, and the line.
    at: Option<(String, bool, usize)>,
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
    pub terminals: Vec<Terminal>,
    chosen: Rc<Chosen>,
    place: Place,
}

impl ToSend {
    pub fn count(&self) -> usize {
        self.chosen.ids.len()
    }
}

struct Open {
    window: WindowId,
    index: usize,
    tab: Rc<WindowTabData>,
    data: TerminalData,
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

    fn tab_of(&self, common: &Rc<CommonData>) -> Option<Rc<WindowTabData>> {
        let windows = self.windows.get_untracked();
        windows.values().find_map(|window| {
            let tabs = window.window_tabs.get_untracked();
            let mut tabs = tabs.into_iter().map(|(_, tab)| tab);
            tabs.find(|tab| Rc::ptr_eq(&tab.common, common))
        })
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
    /// was not left since. It leads back once.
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
        if there.window_tab_id == tab.window_tab_id {
            tab.hide_panel(PanelKind::Terminal);
        }
        self.bring_forward(window, index);
        there.common.focus.set(Focus::Workbench);
        let split = &there.main_split;
        let has_it = way.to.editor.is_some_and(|of| split.focus_editor(of, None));
        if let Some((file, is_old, line)) = way.to.at {
            let now = there.review.place_of_caret().filter(|_| has_it);
            if now.is_none_or(|(now, ..)| now != file) {
                there.review.go_to_line(&file, is_old, line);
            }
        }
        if way.to.is_in_the_panel {
            there.show_panel(PanelKind::Review);
        }
        true
    }

    fn bring_forward(&self, window: WindowId, tab: usize) {
        if let Some(data) = self.windows.get_untracked().get(&window)
            && data.active.get_untracked() != tab
        {
            data.active.set(tab);
        }
        self.app_command.send(AppCommand::BringForward(window));
    }
}

/// Runs once, with an answer or after its time.
struct Once<T>(Rc<RefCell<Option<OnceThen<T>>>>);

struct OnceThen<T> {
    then: Box<dyn FnOnce(T)>,
    end: Option<Timer>,
}

impl<T> Clone for Once<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: 'static> Once<T> {
    fn new(
        limit: Duration,
        late: impl FnOnce() -> T + 'static,
        then: impl FnOnce(T) + 'static,
    ) -> Self {
        let then = Box::new(then);
        let once = Self(Rc::new(RefCell::new(Some(OnceThen { then, end: None }))));
        let of = once.clone();
        let end = Timer::after(limit, move || of.run(late()));
        if let Some(once) = once.0.borrow_mut().as_mut() {
            once.end = Some(end);
        }
        once
    }

    fn run(&self, with: T) {
        let once = self.0.borrow_mut().take();
        if let Some(OnceThen { then, end }) = once {
            if let Some(end) = end {
                end.cancel();
            }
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
        floem::reactive::Effect::untrack(|| self.work_key())
    }

    fn sending(&self) -> Sending {
        self.main_split.common.window_common.sending.clone()
    }

    /// Why nothing was sent, tracked.
    pub fn note_in_list(&self) -> Option<Why> {
        self.note_in_list.get()
    }

    pub fn leave_note_in_list(&self) {
        if self.note_in_list.with_untracked(Option::is_some) {
            self.note_in_list.set(None);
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
            return self.tell_of_sending(Why::NoTerminal);
        }
        let Some(way) = sending.set_out() else {
            return;
        };
        let place = Place {
            tab,
            is_in_the_panel: self.main_split.common.has_review_focus(),
            editor: self.main_split.key_editor().map(|editor| editor.id()),
            at: self.place_of_caret(),
        };
        let review = self.clone();
        self.with_chosen(takes_all, true, move |chosen| {
            review.look(Rc::new(chosen), place, asks, way);
        });
    }

    /// Sees which programs are in front, and goes on by that.
    fn look(&self, chosen: Rc<Chosen>, place: Place, asks: bool, way: Rc<()>) {
        let sending = self.sending();
        let open = sending.terminals(place.tab);
        let own = &self.main_split.common.workspace.kind;
        let seen: Vec<_> = open
            .iter()
            .map(|of| {
                let machine = &of.tab.workspace.kind;
                Terminal {
                    term_id: of.data.term_id,
                    title: of.data.title.get_untracked(),
                    in_front: InFront::NotKnown,
                    takes_pastes: of.data.takes_pastes(),
                    is_in_this_tab: of.tab.window_tab_id == place.tab,
                    other_machine: (machine != own).then(|| machine.to_string()),
                }
            })
            .collect();
        let left = Rc::new(Cell::new(seen.len()));
        let seen = Rc::new(RefCell::new(seen));
        let review = self.clone();
        let all = seen.clone();
        let once = Once::new(
            LOOK,
            || (),
            move |()| {
                let all = all.borrow().clone();
                review.send_or_ask(all, chosen, place, asks, way);
            },
        );
        if open.is_empty() {
            return once.run(());
        }
        for (at, of) in open.iter().enumerate() {
            let (seen, left, once) = (seen.clone(), left.clone(), once.clone());
            let scope = self.main_split.common.scope;
            let send = scope.create_sender(
                move |answer: Result<ProxyResponse, RpcError>| {
                    if let Ok(ProxyResponse::TerminalInFront { in_front }) = answer {
                        seen.borrow_mut()[at].in_front = in_front;
                    }
                    left.set(left.get() - 1);
                    if left.get() == 0 {
                        once.run(());
                    }
                },
            );
            let proxy = &of.tab.common.proxy;
            proxy.terminal_in_front(of.data.term_id, send);
        }
    }

    fn send_or_ask(
        &self,
        all: Vec<Terminal>,
        chosen: Rc<Chosen>,
        place: Place,
        asks: bool,
        way: Rc<()>,
    ) {
        let last = self.work_key_untracked().and_then(|key| {
            self.sending().went.by_key(key).to().try_get_untracked()
        });
        let root = self
            .commented
            .work
            .with_untracked(|work| Some(work.as_ref()?.as_ref()?.root.clone()));
        match goes(all, last.as_ref(), root.as_deref(), asks) {
            Goes::To(to) => self.paste(to, chosen, place, way),
            Goes::Asks(terminals) => {
                self.to_send.set(Some(ToSend {
                    terminals,
                    chosen,
                    place,
                }));
                let command = self.main_split.common.internal_command;
                command.send(InternalCommand::ChooseTerminal);
            }
            Goes::Nowhere(why) => self.copy_instead(&chosen, why),
            Goes::NoTerminal => self.tell_of_sending(Why::NoTerminal),
        }
    }

    /// What waits for a choice, untracked.
    pub fn to_send(&self) -> Option<ToSend> {
        self.to_send.get_untracked()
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

    fn copy_instead(&self, chosen: &Chosen, why: NotSent) {
        if self.copy(chosen) {
            self.tell_of_sending(Why::NotSent(why));
        }
    }

    fn paste(&self, to: WentTo, chosen: Rc<Chosen>, place: Place, way: Rc<()>) {
        let open = self.sending().terminals(place.tab);
        let Some(there) = open.into_iter().find(|of| of.data.term_id == to.term_id)
        else {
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
        let once = Once::new(
            WRITE,
            || None,
            move |answer: Option<PasteAnswer>| match answer {
                Some(PasteAnswer::Written) => {
                    review.are_given(&chosen);
                    review.has_sent(to, there, place);
                }
                Some(PasteAnswer::NotWritten(in_front)) => {
                    let now = Terminal {
                        term_id: to.term_id,
                        title: String::new(),
                        in_front,
                        takes_pastes: there.data.takes_pastes(),
                        is_in_this_tab: false,
                        other_machine: None,
                    };
                    match now.taker().map(|_| ()) {
                        // Another one that could have them.
                        Ok(()) => review.look(chosen, place, true, way),
                        Err(why) => review.copy_instead(&chosen, why),
                    }
                }
                // It can still get them.
                None => {
                    if review.copy(&chosen) {
                        review.tell_of_sending(Why::NoAnswer);
                    }
                }
            },
        );
        let scope = self.main_split.common.scope;
        let send =
            scope.create_sender(move |answer: Result<ProxyResponse, RpcError>| {
                once.run(match answer {
                    Ok(ProxyResponse::TerminalPaste { answer }) => Some(answer),
                    _ => None,
                });
            });
        proxy.terminal_paste(term_id, program, text, send);
    }

    /// Remembers it, and goes there.
    fn has_sent(&self, to: WentTo, there: Open, place: Place) {
        let sending = self.sending();
        let term_id = to.term_id;
        if let Some(work) = self.work_key_untracked() {
            let mut all = sending.went.with_untracked(Vec::clone);
            all.retain(|of| of.work != work);
            all.push(WorkWent { work, to });
            sending.went.patch(all);
        }
        there.data.go_to_input();
        // It can have another number by now.
        let tabs = sending.tabs(place.tab).into_iter();
        let mut tabs =
            tabs.filter(|(_, _, of)| of.window_tab_id == there.tab.window_tab_id);
        let (window, index) = match tabs.next() {
            Some((window, index, _)) => (window, index),
            None => (there.window, there.index),
        };
        there.tab.show_panel(PanelKind::Terminal);
        there.tab.terminal.focus_terminal(term_id);
        sending.bring_forward(window, index);
        *sending.way_back.borrow_mut() = Some(WayBack {
            from: (there.tab.window_tab_id, term_id),
            to: place,
            stage: Rc::new(Cell::new(Stage::OnTheWay)),
        });
        sending.way_changed.notify();
    }
}
