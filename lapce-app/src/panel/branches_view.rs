//! The panel of all the work there is in the repository.

use std::{cell::Cell, collections::HashSet, ops::Range, rc::Rc, sync::Arc};

use chrono::{DateTime, Local};
use floem::{
    IntoView, ParentView, View,
    accesskit::{Node, Role},
    event::{EventCallbackConfig, EventPropagation, Phases, listener},
    menu::Menu,
    reactive::{
        Effect, Memo, ReadSignal, RwSignal, SignalGet, SignalTrack, SignalUpdate,
        SignalWith,
    },
    style::{CursorStyle, Style},
    ui_events::keyboard::{Code, Key, Modifiers, NamedKey},
    views::{
        Decorators, Empty, Label, Scroll, Stack, Svg, VirtualStack, VirtualVector,
    },
    window::Window,
};
use floem_store::Field;
use lapce_rpc::{
    github::{Checks, PullRequestState, clean},
    source_control::{
        ChangedLines, ListedWork, ReviewBase, ReviewError, WorkId, WorkName,
    },
};

use self::clean_up_list::{CleanUpLines, CleanUpList};
use self::looked::{Help, search_at_github};
use self::search_field::{Move, Moves, SearchField};
use super::{
    github_note::{self, GithubNote},
    kind::PanelKind,
    review_view::{
        Counts, GAP, Kind, LABEL_SLACK, ListKey, Message, MessageButton, PADDING,
        RowParts, Said, bold_width, counts_width, list_key, text_width,
    },
};
use crate::{
    alert::wrapped,
    all_work::{AllWorkData, More, PullRequestOfRow, RowId, WorkRow},
    app::tooltip_label,
    clean_up::size_words,
    command::InternalCommand,
    config::{LapceConfig, color::LapceColor, icon::LapceIcons},
    focus_target::{focused_by_a_press, navigable},
    focus_text::{FocusText, focus_text},
    review::{
        Step,
        comment_list::{NoteInPanel, bar_of_keys},
    },
    settings::checkbox,
    short_name::end_that_fits,
    title_name::PrState,
    window_tab::{Focus, WindowTabData},
    work_search::{Marks, Query, Searched, in_sight, take_keys},
};

mod clean_up_list;
mod looked;
mod search_field;

type Config = ReadSignal<Arc<LapceConfig>>;

/// Before the first icon of a row.
const EDGE: f64 = 4.0;
/// Between the icon at the start of a row and what comes after it.
const AFTER_ICON: f64 = 4.0;
/// Between the signs and words at the end of a row, after a label.
const APART: f64 = 8.0 - LABEL_SLACK;
/// Of the dot, and between it and the time.
const DOT: f64 = 8.0;
const AFTER_DOT: f64 = 4.0;
/// What a name keeps of its room while there are words after it that can go.
const LEAST_OF_NAME: f64 = 40.0;

/// One of the two lines of a row: 18 points in the font of 13.
fn line_height(config: &LapceConfig) -> f64 {
    (config.ui.font_size() as f64 * 18.0 / 13.0).round()
}

fn row_height(config: &LapceConfig) -> f64 {
    2.0 * line_height(config) + 6.0
}

/// Every branch and worktree with changes, the newest first.
pub struct BranchesPanel {
    tab: Rc<WindowTabData>,
}

impl BranchesPanel {
    pub fn new(window_tab_data: &Rc<WindowTabData>) -> Self {
        Self {
            tab: window_tab_data.clone(),
        }
    }
}

impl IntoView for BranchesPanel {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let tab = self.tab;
        let common = tab.common.clone();
        let config = common.config;
        let focus = common.focus;
        let width = RwSignal::new(0.0);
        let is_folder_open = common.workspace.path.is_some();
        let in_place_of_list = {
            let all_work = tab.all_work.clone();
            Memo::new(move |_| {
                let is_empty = all_work.rows.is_empty()
                    && all_work.others.with(|others| others.count == 0);
                all_work.repository.with(|repository| {
                    in_place_of_list(is_folder_open, repository.as_ref(), is_empty)
                })
            })
        };
        let message = Message::new(move || in_place_of_list.get().flatten(), config)
            .into_view()
            .style(|s| s.padding(PADDING));
        let is_cleaned = {
            let (is_open, all_work) = (tab.clean_up.is_open, tab.all_work.clone());
            // Else the panel says why there is nothing.
            Memo::new(move |_| {
                let has_none =
                    |of: &Option<Result<_, _>>| matches!(of, Some(Err(_)));
                is_open.get()
                    && is_folder_open
                    && !all_work.repository.with(has_none)
            })
        };
        let not_in_clean_up =
            move |s: Style| s.apply_if(is_cleaned.get(), |s| s.hide());
        let note = GithubNote::new(&tab);
        let has_buttons = note.has_buttons();
        let is_told_why = note.is_shown();
        let note = Stack::new()
            .children(note.into_view())
            .style(move |s| not_in_clean_up(s.width_full().flex_shrink(0.0f32)));
        let lines = CleanUpLines::new(tab.clone()).into_view();
        let is_focused = RwSignal::new(false);
        let clean_up = CleanUpList::new(tab.clone())
            .takes_keys_as(is_focused)
            .panel_width(width)
            .into_view();
        let clean_up = Stack::new()
            .children(clean_up)
            .style(move |s| s.size_full().apply_if(!is_cleaned.get(), |s| s.hide()));
        let of_key = tab.all_work.note;
        let why = NoteInPanel::over(move || of_key.get(), config).into_view();
        let search = tab.all_work.search;
        let has_list = Memo::new(move |_| {
            in_place_of_list.with(Option::is_none) && !is_cleaned.get()
        });
        Effect::new(move |_| search.is_shown().set(has_list.get()));
        let list = WorkList::new(tab.clone(), has_buttons)
            .told_why_over_it(is_told_why)
            .panel_width(width);
        let moves = list.moves.clone();
        let list = list.into_view();
        let list_id = list.id();
        let field = SearchField::new(
            &tab,
            moves,
            move || list_id.request_focus(),
            has_buttons,
        )
        .into_view()
        .style(move |s| s.apply_if(!has_list.get(), |s| s.hide()));
        // The keys that come to the panel are the list's, also once there is one.
        Effect::new(move |_| {
            if has_list.get() && is_focused.get() {
                list_id.request_focus();
            }
        });
        let itself = EventCallbackConfig {
            phases: Phases::TARGET,
        };
        let list = Stack::new().children(list).style(move |s| {
            s.width_full()
                .flex_grow(1.0f32)
                .flex_basis(0.0)
                .apply_if(!has_list.get(), |s| s.hide())
        });
        Stack::new()
            .children((field, note, lines, why, message, list, clean_up))
            .on_event_cont(listener::LayoutChanged, move |_, event| {
                let now = event.new_box.width();
                if width.get_untracked() != now {
                    width.set(now);
                }
            })
            .on_event_with_config(listener::FocusGained, itself, move |_, _| {
                is_focused.set(true);
                EventPropagation::Continue
            })
            .on_event_with_config(listener::FocusLost, itself, move |_, _| {
                is_focused.set(false);
                EventPropagation::Continue
            })
            .on_event_stop(listener::PointerDown, move |_, _| {
                let here = Focus::Panel(PanelKind::Branches);
                if focus.get_untracked() != here {
                    focus.set(here);
                }
            })
            .style(|s| s.flex_col().size_full())
            .debug_name("Branches Panel")
    }
}

/// What the panel says where there is no list, which is nothing till the work is told.
fn in_place_of_list(
    is_folder_open: bool,
    repository: Option<&Result<std::path::PathBuf, ReviewError>>,
    is_empty: bool,
) -> Option<Option<Said>> {
    let plain = |text: &str| Said::new(Kind::Plain, text);
    if !is_folder_open {
        return Some(Some(plain("No folder is open.")));
    }
    let said = match repository {
        None => None,
        Some(Ok(_)) if !is_empty => return None,
        Some(Ok(_)) => Some(plain("No branches yet.").more(
            "A branch, a worktree or a pull request is listed here once it changes \
             something.",
        )),
        Some(Err(ReviewError::Git(why))) => {
            Some(Said::new(Kind::Error, "git can't list the branches.").more(why))
        }
        Some(Err(ReviewError::NoRepository | ReviewError::UnknownBase(_))) => {
            Some(plain("This folder is not in a git repository."))
        }
    };
    Some(said)
}

/// The rows by where they stand.
#[derive(Clone, Debug, Default, PartialEq)]
struct Order {
    list: Vec<RowId>,
    /// Those that are nothing to who is signed in, under a row that opens and closes.
    others: Vec<RowId>,
    /// Those that are merged or closed, under another one.
    done: Vec<RowId>,
}

impl Order {
    /// The work of the window stands in the list, merged or not.
    fn from_rows<'a>(
        rows: impl IntoIterator<Item = &'a WorkRow>,
        own: Option<&RowId>,
    ) -> Self {
        let mut order = Self::default();
        for row in rows {
            let list = match row {
                row if own == Some(&row.id) => &mut order.list,
                row if row.is_others => &mut order.others,
                row if row.is_done() => &mut order.done,
                _ => &mut order.list,
            };
            list.push(row.id.clone());
        }
        order
    }

    /// The rows of `self` where they stood in `before`, and the new ones at the end.
    fn keep_places_of(self, before: &Order) -> Self {
        let all = |order: &Order| {
            let lists = [&order.list, &order.others, &order.done].into_iter();
            lists.flatten().cloned().collect::<HashSet<_>>()
        };
        let (of_now, of_before) = (all(&self), all(before));
        let stay = |of: &[RowId]| {
            let stay = of.iter().filter(|id| of_now.contains(*id));
            stay.cloned().collect::<Vec<_>>()
        };
        let mut order = Self {
            list: stay(&before.list),
            others: stay(&before.others),
            done: stay(&before.done),
        };
        let is_new = |id: &RowId| !of_before.contains(id);
        order.list.extend(self.list.into_iter().filter(is_new));
        order.others.extend(self.others.into_iter().filter(is_new));
        order.done.extend(self.done.into_iter().filter(is_new));
        order
    }

    fn is_empty(&self) -> bool {
        self.list.is_empty() && self.others.is_empty() && self.done.is_empty()
    }

    fn items(&self, shown: Shown, own: Option<&RowId>) -> Rc<[Item]> {
        let work = |id: &RowId| Item::Work(id.clone());
        let mut items: Vec<_> = self.list.iter().map(work).collect();
        if !shown.done {
            // It became the window's while the order stood still.
            let own = self.done.iter().filter(|id| Some(*id) == own);
            items.extend(own.map(work));
        }
        if shown.has_others {
            items.push(Item::Others);
        }
        if shown.has_others && shown.others {
            items.extend(self.others.iter().map(work));
            items.extend(shown.has_more.then_some(Item::More(self.others.len())));
        }
        if !self.done.is_empty() {
            items.push(Item::Done);
        }
        if shown.done {
            items.extend(self.done.iter().map(work));
        }
        items.extend(shown.is_looked_through.then_some(Item::Looked));
        items.into()
    }
}

/// What is listed under the rows that open and close.
#[derive(Clone, Copy, Debug, Default)]
struct Shown {
    has_others: bool,
    others: bool,
    /// Whether some of the others are not known yet.
    has_more: bool,
    done: bool,
    /// Whether the last row says how far they were looked through for a search.
    is_looked_through: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Item {
    Work(RowId),
    /// The row that opens and closes the pull requests of others.
    Others,
    /// In the place of those that GitHub is still to be asked for, after as many as this says. So
    /// the keys that were at it are at the first that came, and not at the end once more.
    More(usize),
    /// The row that opens and closes what is merged or closed.
    Done,
    /// How far the pull requests of others were looked through for a search.
    Looked,
}

struct Items(Rc<[Item]>);

impl VirtualVector<Item> for Items {
    fn total_len(&self) -> usize {
        self.0.len()
    }

    fn slice(&self, range: Range<usize>) -> impl Iterator<Item = Item> {
        self.0.get(range).unwrap_or_default().to_vec().into_iter()
    }
}

/// Where the keys are before any row was wanted.
#[derive(Clone, Copy)]
enum Begins<'a> {
    AtOwn(Option<&'a RowId>),
    /// At the first one that matches, and then they stay there.
    AtMatch,
}

/// `item`, or what it is now if it was a pull request that has a branch here since.
fn followed(item: &Item, items: &[Item], all_work: &AllWorkData) -> Item {
    let its_work = match item {
        Item::Work(RowId::PullRequest(id)) if !items.contains(item) => {
            all_work.work_with(id)
        }
        _ => None,
    };
    its_work.map_or_else(|| item.clone(), |id| Item::Work(RowId::Work(id)))
}

/// Where the keys are: at `wanted`, or where that was if it has gone.
fn at(
    items: &[Item],
    before: Option<&(usize, Item)>,
    wanted: Option<&Item>,
    begins_at: Begins,
) -> Option<(usize, Item)> {
    let place = |of: &Item| items.iter().position(|item| item == of);
    let last = items.len().checked_sub(1)?;
    let is_work = |item: &Item| matches!(item, Item::Work(_));
    let own = || match begins_at {
        Begins::AtOwn(own) => place(&Item::Work(own?.clone())),
        Begins::AtMatch => None,
    };
    let at = match (wanted, begins_at) {
        (None, Begins::AtOwn(_)) => own().unwrap_or(0),
        (None, Begins::AtMatch) if before.is_none_or(|(_, of)| !is_work(of)) => {
            items.iter().position(is_work).unwrap_or(0)
        }
        (wanted, _) => wanted
            .and_then(place)
            .or_else(|| before.and_then(|(_, item)| place(item)))
            .or(before.map(|(at, _)| *at))
            .or_else(own)
            .unwrap_or(0),
    }
    .min(last);
    Some((at, items[at].clone()))
}

#[derive(Clone)]
struct WorkList {
    tab: Rc<WindowTabData>,
    panel_width: RwSignal<f64>,
    /// Whether what is merged or closed is.
    shows_done: RwSignal<bool>,
    wanted: RwSignal<Option<Item>>,
    moves: Moves,
    has_keys: RwSignal<bool>,
    /// Whether a key was used since the list has them. A panel that opens has them before the
    /// worktrees are told, which then go to their places.
    has_used_keys: RwSignal<bool>,
    /// Whether the pointer moved here and is here still.
    is_under_pointer: RwSignal<bool>,
    /// Whether there are buttons between the field of the search and the list.
    has_buttons_over: Memo<bool>,
    /// Whether the line over it says why GitHub did not answer.
    is_told_why: Memo<bool>,
}

impl WorkList {
    fn new(tab: Rc<WindowTabData>, has_buttons_over: Memo<bool>) -> Self {
        Self {
            tab,
            has_buttons_over,
            is_told_why: Memo::new(|_| false),
            panel_width: RwSignal::new(f64::INFINITY),
            shows_done: RwSignal::new(false),
            wanted: RwSignal::new(None),
            moves: Moves::default(),
            has_keys: RwSignal::new(false),
            has_used_keys: RwSignal::new(false),
            is_under_pointer: RwSignal::new(false),
        }
    }

    fn panel_width(mut self, width: RwSignal<f64>) -> Self {
        self.panel_width = width;
        self
    }

    fn told_why_over_it(mut self, is_told: Memo<bool>) -> Self {
        self.is_told_why = is_told;
        self
    }

    fn row(&self, id: &RowId) -> Option<WorkRow> {
        self.tab
            .all_work
            .rows
            .by_key(id.clone())
            .try_get_untracked()
    }

    fn open(&self, id: &RowId, in_new_window: bool) {
        match self.row(id) {
            Some(WorkRow {
                git: Some(work), ..
            }) => self.tab.open_work(&work, in_new_window),
            Some(row) => self.tab.ask_for_pull_request(row),
            None => {}
        }
    }

    fn turn_box(&self, id: &RowId) {
        // It stays there as the row goes to another place.
        self.wanted.set(Some(Item::Work(id.clone())));
        if let Some(row) = self.row(id) {
            self.tab.turn_box(&row);
        }
    }

    fn menu(&self, id: &RowId) -> Menu {
        let row = self.row(id);
        let (work, pr) = match &row {
            Some(row) => (row.git.clone(), row.pull_request.is_some()),
            None => (None, false),
        };
        let has_folder = work.as_ref().is_some_and(|work| work.worktree.is_some());
        // As a pull request has, and a branch.
        let can_have_one = match &work {
            Some(work) => matches!(work.id, WorkId::Branch(_)),
            None => pr,
        };
        let is_elsewhere = work.is_some_and(|work| !work.is_this_windows);
        let open = |in_new_window| {
            let (it, id) = (self.clone(), id.clone());
            move || it.open(&id, in_new_window)
        };
        let menu = Menu::new()
            .item("Open", |item| {
                let can_open = has_folder || can_have_one;
                item.enabled(can_open).action(open(false))
            })
            .item("Open in New Window", |item| {
                item.enabled(has_folder && is_elsewhere).action(open(true))
            });
        let Some(row) = row.filter(|_| pr) else {
            return menu;
        };
        let it = self.clone();
        menu.separator().item("View on GitHub", |item| {
            item.action(move || it.tab.view_on_github(&row))
        })
    }

    /// Whether the row `item` is open, if it is one that opens, tracked. Under a text both are, until
    /// one is closed.
    fn is_open(&self, item: &Item) -> Option<bool> {
        let search = self.tab.all_work.search;
        let (at, is_open) = match item {
            Item::Others => (0, self.tab.all_work.shows_others),
            Item::Done => (1, self.shows_done),
            Item::Work(_) | Item::More(_) | Item::Looked => return None,
        };
        let is_searched =
            search.text().with(|text| Query::from_text(text).is_some());
        Some(match is_searched {
            true => !search.closed().get()[at],
            false => is_open.get(),
        })
    }

    fn set_open(&self, item: &Item, opens: bool) {
        let is_open = Effect::untrack(|| self.is_open(item));
        if is_open.is_none_or(|is_open| is_open == opens) {
            return;
        }
        let all_work = &self.tab.all_work;
        let is_others = *item == Item::Others;
        let search = all_work.search;
        let is_word = |text: &String| Query::from_text(text).is_some();
        if search.text().with_untracked(is_word) {
            let at = if is_others { 0 } else { 1 };
            search.closed().update(|closed| closed[at] = !opens);
        } else if is_others {
            all_work.shows_others.set(opens);
            if opens {
                all_work.ask_for_others_anew();
            }
        } else {
            self.shows_done.set(opens);
        }
    }

    fn toggle(&self, item: &Item) {
        if let Some(is_open) = Effect::untrack(|| self.is_open(item)) {
            self.set_open(item, !is_open);
        }
    }

    fn enter(&self, item: &Item) {
        match item {
            Item::Work(id) => self.open(id, false),
            Item::More(_) => self.tab.all_work.try_for_others(),
            Item::Others | Item::Done => self.toggle(item),
            Item::Looked => self.help_the_search(),
        }
    }

    /// What the button of the last row of a search does, if it has one.
    fn help_the_search(&self) {
        let all_work = &self.tab.all_work;
        let help = all_work.looked.with_untracked(Help::from_looked);
        match help {
            Some(Help::Try) => all_work.try_to_search(),
            Some(Help::Search(at)) => {
                let text = all_work.search.text().get_untracked();
                let command = self.tab.common.internal_command;
                if let Some(uri) = search_at_github(&at, &text) {
                    command.send(InternalCommand::OpenWebUri { uri });
                }
            }
            None => {}
        }
    }

    fn key(
        &self,
        key: &Key,
        modifiers: Modifiers,
        had_g: &Cell<bool>,
        items: &[Item],
        now: Option<(usize, Item)>,
    ) -> EventPropagation {
        // Told each key, or a "g" from before the search would count.
        let of_list = list_key(key, modifiers, had_g);
        let Some((at, item)) = now else {
            return EventPropagation::Continue;
        };
        let go = |to: usize| self.wanted.set(items.get(to).cloned());
        if matches!(key, Key::Character(letter) if letter == "u")
            && modifiers.is_empty()
        {
            had_g.set(false);
            if let Some(row) = self.tab.turn_box_back() {
                self.wanted.set(Some(Item::Work(row)));
            }
            return EventPropagation::Stop;
        }
        let is_tab = matches!(key, Key::Named(NamedKey::Tab));
        if goes_to_the_field(key, modifiers)
            && !(is_tab && self.has_buttons_over.get_untracked())
        {
            let search = self.tab.all_work.search;
            match is_tab {
                true => search.has_keys().set(true),
                false => take_keys(search),
            }
            return EventPropagation::Stop;
        }
        let arrow = match key {
            Key::Named(NamedKey::ArrowLeft) => Some(false),
            Key::Named(NamedKey::ArrowRight) => Some(true),
            _ => None,
        };
        if let Some(opens) = arrow.filter(|_| modifiers.is_empty()) {
            let opens_and_closes =
                |item: &Item| matches!(item, Item::Others | Item::Done);
            match items[..=at].iter().rposition(opens_and_closes) {
                Some(head) if at == head => self.set_open(&item, opens),
                Some(head) if !opens => go(head),
                _ => return EventPropagation::Continue,
            }
            return EventPropagation::Stop;
        }
        match of_list {
            ListKey::Step(Step::Next) => go((at + 1).min(items.len() - 1)),
            // K would type itself there as it is held.
            ListKey::Step(Step::Previous)
                if at == 0 && matches!(key, Key::Named(_)) =>
            {
                self.tab.all_work.search.has_keys().set(true);
            }
            ListKey::Step(Step::Previous) => go(at.saturating_sub(1)),
            ListKey::End { is_first: true } => go(0),
            ListKey::End { is_first: false } => go(items.len() - 1),
            ListKey::Enter => {
                go(at);
                self.enter(&item);
            }
            ListKey::Waits => {}
            ListKey::Other => return EventPropagation::Continue,
        }
        EventPropagation::Stop
    }
}

fn goes_to_the_field(key: &Key, modifiers: Modifiers) -> bool {
    let of_find = match cfg!(target_os = "macos") {
        true => Modifiers::META,
        false => Modifiers::CONTROL,
    };
    match key {
        // It is a big one with Caps Lock.
        Key::Character(letter) if letter.eq_ignore_ascii_case("f") => {
            modifiers == of_find
        }
        // It is on another key with Shift in some layouts.
        Key::Character(letter) if letter == "/" => {
            !modifiers.intersects(!Modifiers::SHIFT)
        }
        Key::Named(NamedKey::Tab) => modifiers == Modifiers::SHIFT,
        _ => false,
    }
}

impl IntoView for WorkList {
    type V = Scroll;
    type Intermediate = Scroll;

    fn into_intermediate(self) -> Scroll {
        let line_height = self.tab.common.ui_line_height;
        let config = self.tab.common.config;
        let rows = self.tab.all_work.rows;
        let (has_keys, under) = (self.has_keys, self.is_under_pointer);
        let has_used_keys = self.has_used_keys;
        let search = self.tab.all_work.search;
        let query =
            Memo::new(move |_| search.text().with(|text| Query::from_text(text)));
        let has_query = Memo::new(move |_| query.with(Option::is_some));
        let own = Memo::new(move |_| {
            rows.with(|rows| {
                let is_own = |row: &&WorkRow| {
                    row.git.as_ref().is_some_and(|git| git.is_this_windows)
                };
                rows.iter().find(is_own).map(|row| row.id.clone())
            })
        });
        // With what was searched for, which can be another before all of the rest has followed.
        let order = Memo::new(move |before: Option<&(Option<Query>, Order)>| {
            let (query, own) = (query.get(), own.get());
            let matches = |row: &&WorkRow| {
                let mut query = query.iter();
                query.all(|query| query.matches(&Searched::from(*row)))
            };
            let now = rows.with(|rows| {
                Order::from_rows(rows.iter().filter(matches), own.as_ref())
            });
            let stands = query.is_some() || has_used_keys.get() || under.get();
            let before = before.filter(|(of, _)| stands && *of == query);
            let now = match before {
                Some((_, before)) => now.keep_places_of(before),
                None => now,
            };
            (query, now)
        });
        let others = self.tab.all_work.others;
        let [of_others, of_done] = [Item::Others, Item::Done].map(|head| {
            let it = self.clone();
            Memo::new(move |_| it.is_open(&head) == Some(true))
        });
        let (shows_others, is_open) = (of_others, of_done);
        let of_others = Memo::new(move |_| {
            others.with(|others| (others.count > 0, others.more.is_some()))
        });
        let looked = self.tab.all_work.looked;
        let is_told_why = self.is_told_why;
        let looked = Memo::new(move |_| {
            let has_matches = order
                .with(|(query, order)| query.is_some().then(|| !order.is_empty()))?;
            let text = search.text().get();
            others.with(|others| {
                let is_told_why = is_told_why.get();
                looked.with(|looked| {
                    looked::note(looked, others, &text, has_matches, is_told_why)
                })
            })
        });
        let is_looked_through = Memo::new(move |_| looked.with(Option::is_some));
        let items = Memo::new(move |_| {
            let own = own.get();
            let (has_others, has_more) = of_others.get();
            order.with(|(query, order)| {
                let is_searched = query.is_some();
                let shown = Shown {
                    has_others: match is_searched {
                        true => !order.others.is_empty(),
                        false => has_others,
                    },
                    others: shows_others.get(),
                    has_more: has_more && !is_searched,
                    done: is_open.get(),
                    is_looked_through: is_looked_through.get(),
                };
                (query.clone(), order.items(shown, own.as_ref()))
            })
        });
        let done = Memo::new(move |_| {
            let own = own.get();
            // The window's stands in the list while the row is closed.
            let is_out = |id: &RowId| !is_open.get() && Some(id) == own.as_ref();
            let done: HashSet<_> = order.with(|(_, order)| {
                let done = order.done.iter().filter(|id| !is_out(id));
                done.cloned().collect()
            });
            rows.with(|rows| {
                let is_one = |row: &&WorkRow| {
                    done.contains(&row.id)
                        || has_query.get()
                            && row.is_done()
                            && !row.is_others
                            && Some(&row.id) != own.as_ref()
                };
                let all = rows.iter().filter(is_one);
                let closed = all.clone().filter(|row| row.is_closed()).count();
                let of_all = (all.count() - closed, closed);
                (has_query.get().then_some(done.len()), of_all)
            })
        });
        let clean_up = self.tab.clean_up.clone();
        let much = Memo::new(move |_| clean_up.much());
        let clean_up = self.tab.clean_up.clone();
        let can_clean_up = Memo::new(move |_| clean_up.has_any());
        let wanted = self.wanted;
        let all_work = self.tab.all_work.clone();
        let used_keys = RwSignal::new(0_usize);
        type At = (Option<Query>, Option<(usize, Item)>);
        let at = Memo::new(move |before: Option<&At>| {
            let (wanted, own) = (wanted.get(), own.get());
            items.with(|(query, items)| {
                let before = before.filter(|(of, _)| of == query);
                let before = before.and_then(|(_, at)| at.as_ref());
                let now = |item: &Item| followed(item, items, &all_work);
                let before = before.map(|(at, item)| (*at, now(item)));
                let wanted = wanted.as_ref().map(now);
                let begins_at = match query {
                    Some(_) => Begins::AtMatch,
                    None => Begins::AtOwn(own.as_ref()),
                };
                let at = at(items, before.as_ref(), wanted.as_ref(), begins_at);
                (query.clone(), at)
            })
        });
        let focus = self.tab.common.focus;
        let field_has_keys = Memo::new(move |_| {
            search.has_keys().get()
                && search.is_shown().get()
                && focus.get() == Focus::Panel(PanelKind::Branches)
        });
        let has_bar = Memo::new(move |_| has_keys.get() || field_has_keys.get());
        let is_at = move |item: &Item| {
            has_bar.get()
                && at.with(|(_, at)| at.as_ref().is_some_and(|(_, at)| at == item))
        };
        let height_of_why = RwSignal::new(0.0);
        let row = {
            let it = self.clone();
            move |item: Item| match &item {
                Item::Others | Item::Done => {
                    let it = it.clone();
                    let [of_press, of_keys] = [item.clone(), item.clone()];
                    let is_open = if item == Item::Others {
                        shows_others
                    } else {
                        is_open
                    };
                    let is_done = item == Item::Done;
                    let words = move || match is_done {
                        false => {
                            let found = order.with(|(query, order)| {
                                query.as_ref().map(|_| order.others.len())
                            });
                            by_others(found, others.with(|of| of.count))
                        }
                        true => {
                            let much = much.get().filter(|_| !is_open.get());
                            let (found, all) = done.get();
                            merged_or_closed(found, all, much)
                        }
                    };
                    let clean_up = it.tab.clean_up.clone();
                    HeadRow::new(words, config)
                        .clean_up(
                            move || {
                                is_done
                                    && is_open.get()
                                    && can_clean_up.get()
                                    && !has_query.get()
                            },
                            move || clean_up.open(),
                        )
                        .open(move || is_open.get())
                        .has_keys(move || is_at(&of_keys))
                        .on_press(move || {
                            it.wanted.set(Some(of_press.clone()));
                            it.toggle(&of_press);
                        })
                        .into_view()
                        .style(move |s| s.height(line_height.get() as f32))
                }
                Item::More(after) => {
                    let (it, of_press) = (it.clone(), item.clone());
                    let all_work = it.tab.all_work.clone();
                    MoreRow::new(*after, all_work, height_of_why, config)
                        .has_keys(move || is_at(&item))
                        .on_press(move || it.wanted.set(Some(of_press.clone())))
                        .into_view()
                        .style(move |s| s.min_height(line_height.get() as f32))
                }
                Item::Looked => {
                    let it = it.clone();
                    NoteRow::new(
                        move || looked.get().unwrap_or_default(),
                        height_of_why,
                        config,
                    )
                    .has_keys(move || {
                        let has_button = |note: &Option<RowNote>| {
                            note.as_ref().is_some_and(|note| note.button.is_some())
                        };
                        // Alone and without one there is nothing to press.
                        let is_alone = || items.with(|(_, items)| items.len() == 1);
                        is_at(&item) && (looked.with(has_button) || !is_alone())
                    })
                    .on_press(move || it.help_the_search())
                    .into_view()
                    .style(move |s| s.min_height(line_height.get() as f32))
                }
                Item::Work(id) => {
                    let id = id.clone();
                    let [of_open, of_own, of_done] =
                        [id.clone(), id.clone(), id.clone()];
                    let (it, of_menu) = (it.clone(), (it.clone(), id.clone()));
                    WorkRowView::new(id, rows, it.tab.all_work.now, query, config)
                        .panel_width(it.panel_width)
                        .selected(move || {
                            own.with(|own| own.as_ref() == Some(&of_own))
                        })
                        .under_done(move || {
                            let is_under = |(_, order): &(_, Order)| {
                                order.done.contains(&of_done)
                            };
                            is_open.get() && order.with(is_under)
                        })
                        .has_keys(move || is_at(&item))
                        .on_open(move || {
                            it.wanted.set(Some(Item::Work(of_open.clone())));
                            // It can go to a tab that has something else here.
                            let window = &it.tab.common.window_common;
                            let view = window.app_view_id.get_untracked();
                            window.done_click.is_done(view);
                            it.open(&of_open, false);
                        })
                        .on_menu(move || {
                            let menu = of_menu.0.menu(&of_menu.1);
                            Window::current().show_context_menu(menu, None);
                        })
                        .into_view()
                        .style(move |s| s.height(row_height(&config.get())))
                }
            }
        };
        // As more of the others come the rows stay where they are, also with the keys under them:
        // else the end would be in sight again, and all of them asked for.
        let last_look = Cell::new((0, None));
        let shown = move || {
            let used = used_keys.get();
            let (_, at) = at.get();
            let (at, item) = at.filter(|_| has_bar.get())?;
            // How high it is is known once it is there.
            if matches!(item, Item::More(_) | Item::Looked) {
                height_of_why.track();
            }
            let (head, more) = items.with_untracked(|(_, items)| {
                let more = items.iter().find(|item| matches!(item, Item::More(_)));
                let head = items.iter().position(|item| *item == Item::Others);
                (head, more.cloned())
            });
            let now = (used, more);
            let before = last_look.replace(now.clone());
            let has_come = before.0 == used && before.1 != now.1;
            let is_under = head.is_some_and(|head| at > head);
            (!has_come || !is_under).then_some(at)
        };
        let list = VirtualStack::full(
            move || Items(items.with(|(_, items)| items.clone())),
            Item::clone,
            row,
        )
        .item_size_fn(move |item| match item {
            Item::Work(_) => row_height(&config.get()),
            Item::More(_) | Item::Looked => {
                line_height.get().max(height_of_why.get())
            }
            Item::Others | Item::Done => line_height.get(),
        })
        .scroll_to_item(shown)
        .style(|s| s.flex_col().width_full());
        let it = self.clone();
        self.moves.on(move |to| {
            let step = match to {
                Move::Stay => {
                    let (query, at) = at.get_untracked();
                    // It may begin at the window's own row, wherever that goes.
                    if let (Some(_), Some((_, item))) = (query, at) {
                        it.wanted.set(Some(item));
                        used_keys.update(|used| *used += 1);
                    }
                    return;
                }
                Move::Anew => {
                    it.wanted.set(None);
                    // For a list that was scrolled away from what is the first match still.
                    used_keys.update(|used| *used += 1);
                    return;
                }
                Move::Step(Step::Next) => 1,
                Move::Step(Step::Previous) => -1,
                Move::Enter => 0,
            };
            let (_, items) = items.get_untracked();
            let (_, Some((at, item))) = at.get_untracked() else {
                return;
            };
            if step == 0 {
                it.enter(&item);
                return;
            }
            let to = at.saturating_add_signed(step).min(items.len() - 1);
            it.wanted.set(items.get(to).cloned());
            used_keys.update(|used| *used += 1);
        });
        let had_g = Cell::new(false);
        // A worktree that is made comes in front although the list was gone through meanwhile.
        let typing = self.tab.common.window_common.typing.clone();
        let of_press = typing.clone();
        focused_by_a_press(Scroll::new(list))
            .on_event_cont(listener::PointerDown, move |_, press| {
                // The second one of a double click is not counted.
                if press.state.count < 2 {
                    of_press.leave_out();
                }
            })
            .on_event(listener::KeyDown, move |_, key| {
                typing.leave_out();
                has_used_keys.set(true);
                let (_, items) = items.get_untracked();
                let (_, at) = at.get_untracked();
                if key.code == Code::Space && key.modifiers.is_empty() {
                    had_g.set(false);
                    if let Some((_, Item::Work(id))) = at.filter(|_| !key.repeat) {
                        self.turn_box(&id);
                    }
                    return EventPropagation::Stop;
                }
                let heard = self.key(&key.key, key.modifiers, &had_g, &items, at);
                used_keys.update(|used| *used += 1);
                heard
            })
            .on_event_cont(listener::FocusGained, move |_, _| has_keys.set(true))
            .on_event_cont(listener::FocusLost, move |_, _| {
                has_keys.set(false);
                has_used_keys.set(false);
            })
            .on_event_cont(listener::PointerMove, move |_, _| {
                if !under.get_untracked() {
                    under.set(true);
                }
            })
            .on_event_cont(listener::PointerLeave, move |_, _| under.set(false))
            .semantics(|node| {
                node.set_role(Role::ListBox);
                node.set_label("Branches and Pull Requests");
            })
            // The bar of the current row says that the list has the keys.
            .style(|s| s.keyboard_navigable().focus_visible(|s| s.outline(0.0)))
            .style(|s| s.overflow_x(floem::taffy::Overflow::Hidden))
            .style(|s| s.absolute().size_full())
    }
}

/// `found` is how many of them match what is searched for.
fn by_others(found: Option<usize>, count: usize) -> String {
    let s = if count == 1 { "" } else { "s" };
    match found {
        Some(found) => format!("{found} of {count} by others"),
        None => format!("{count} pull request{s} by others"),
    }
}

/// `size` is what their worktrees take, where that is to be said.
fn merged_or_closed(
    found: Option<usize>,
    (merged, closed): (usize, usize),
    size: Option<u64>,
) -> String {
    let all = match (merged, closed) {
        (merged, 0) => format!("{merged} merged"),
        (0, closed) => format!("{closed} closed"),
        (merged, closed) => format!("{} merged or closed", merged + closed),
    };
    match (found, size) {
        (Some(found), _) => format!("{found} of {all}"),
        (None, Some(size)) => format!("{all}, {}", size_words(size)),
        (None, None) => all,
    }
}

/// How many there are of a kind, which opens and closes them.
struct HeadRow {
    words: Rc<dyn Fn() -> String>,
    is_open: Rc<dyn Fn() -> bool>,
    has_keys: Box<dyn Fn() -> bool>,
    on_press: Box<dyn Fn()>,
    /// Stands at its end.
    clean_up: Option<CleanUpButton>,
    config: Config,
}

impl HeadRow {
    fn new(words: impl Fn() -> String + 'static, config: Config) -> Self {
        Self {
            words: Rc::new(words),
            is_open: Rc::new(|| false),
            has_keys: Box::new(|| false),
            on_press: Box::new(|| {}),
            clean_up: None,
            config,
        }
    }

    /// A button for Clean Up at its end, while `has_any` to delete.
    fn clean_up(
        mut self,
        has_any: impl Fn() -> bool + 'static,
        on_press: impl Fn() + 'static,
    ) -> Self {
        self.clean_up = Some(CleanUpButton {
            has_any: Box::new(has_any),
            on_press: Box::new(on_press),
            config: self.config,
        });
        self
    }

    fn open(mut self, is_open: impl Fn() -> bool + 'static) -> Self {
        self.is_open = Rc::new(is_open);
        self
    }

    fn has_keys(mut self, has_keys: impl Fn() -> bool + 'static) -> Self {
        self.has_keys = Box::new(has_keys);
        self
    }

    fn on_press(mut self, on_press: impl Fn() + 'static) -> Self {
        self.on_press = Box::new(on_press);
        self
    }
}

impl IntoView for HeadRow {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self {
            words,
            is_open,
            has_keys,
            on_press,
            clean_up,
            config,
        } = self;
        let (label, chevron) = (words.clone(), is_open.clone());
        let clean_up = match clean_up {
            Some(button) => button.into_any(),
            None => Empty::new().into_any(),
        };
        Stack::horizontal()
            .children((
                bar_of_keys(has_keys, config),
                Svg::new(move || {
                    config.get().ui_svg(match chevron() {
                        true => LapceIcons::ITEM_OPENED,
                        false => LapceIcons::ITEM_CLOSED,
                    })
                })
                .style(move |s| {
                    icon_style(s, &config.get(), LapceColor::LAPCE_ICON_ACTIVE)
                }),
                Label::new(move || label())
                    .style(|s| s.min_width(0.0).margin_right(GAP).text_ellipsis()),
                clean_up,
            ))
            .on_event_stop(listener::Click, move |_, _| on_press())
            .semantics(move |node| {
                node.set_role(Role::ListBoxOption);
                node.set_label(words());
                node.set_expanded(is_open());
            })
            .style(move |s| {
                let config = config.get();
                row_style(s, &config, false)
                    .items_center()
                    .border_top(1.0)
                    .border_color(config.color(LapceColor::LAPCE_BORDER))
            })
    }
}

struct CleanUpButton {
    has_any: Box<dyn Fn() -> bool>,
    on_press: Box<dyn Fn()>,
    config: Config,
}

impl IntoView for CleanUpButton {
    type V = Label;
    type Intermediate = Label;

    fn into_intermediate(self) -> Label {
        let Self {
            has_any,
            on_press,
            config,
        } = self;
        Label::new(|| "Clean Up...")
            .on_event_stop(listener::Click, move |_, _| on_press())
            .semantics(|node| {
                node.set_role(Role::Button);
                node.set_label("Clean Up...");
            })
            .style(move |s| {
                let config = config.get();
                let hovered = config.color(LapceColor::PANEL_HOVERED_BACKGROUND);
                navigable(s, &config)
                    .margin_left(floem::unit::LengthAuto::Auto)
                    .flex_shrink(0.0f32)
                    .padding_horiz(6.0)
                    .padding_vert(1.0)
                    .border(1.0)
                    .border_radius(6.0)
                    .border_color(config.color(LapceColor::LAPCE_BORDER))
                    .selectable(false)
                    .cursor(CursorStyle::Pointer)
                    .hover(|s| s.background(hovered))
                    .apply_if(!has_any(), |s| s.hide())
            })
    }
}

/// Asks for more of the pull requests of others each time that it is to be seen, and says why where
/// they do not come.
struct MoreRow {
    /// How many are known before it.
    after: usize,
    all_work: AllWorkData,
    /// Of what says why, and of nothing where it asks.
    height: RwSignal<f64>,
    has_keys: Box<dyn Fn() -> bool>,
    on_press: Box<dyn Fn()>,
    config: Config,
}

impl MoreRow {
    fn new(
        after: usize,
        all_work: AllWorkData,
        height: RwSignal<f64>,
        config: Config,
    ) -> Self {
        Self {
            after,
            all_work,
            height,
            has_keys: Box::new(|| false),
            on_press: Box::new(|| {}),
            config,
        }
    }

    fn has_keys(mut self, has_keys: impl Fn() -> bool + 'static) -> Self {
        self.has_keys = Box::new(has_keys);
        self
    }

    /// Beside asking once more.
    fn on_press(mut self, on_press: impl Fn() + 'static) -> Self {
        self.on_press = Box::new(on_press);
        self
    }
}

impl IntoView for MoreRow {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self {
            after,
            all_work,
            height,
            has_keys,
            on_press,
            config,
        } = self;
        let others = all_work.others;
        let is_to_ask = Memo::new(move |_| {
            // The one before it is still there as some come.
            others.with(|of| of.more == Some(More::ToAsk) && of.known == after)
        });
        let asks = all_work.clone();
        Effect::new(move |_| {
            if is_to_ask.get() {
                asks.ask_for_others();
            }
        });
        let why = Memo::new(move |_| {
            others.with(|others| match &others.more {
                Some(More::Failed(err)) => Some(github_note::why(err)),
                _ => None,
            })
        });
        let note = move || match why.get() {
            Some(why) => RowNote::told(why, Some("Try Again")),
            None => RowNote::waits("Asking GitHub...".to_string()).dim(),
        };
        NoteRow::new(note, height, config)
            .has_keys(has_keys)
            .on_press(move || {
                on_press();
                all_work.try_for_others();
            })
            .into_intermediate()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct RowNote {
    text: String,
    /// Whether something is waited for.
    waits: bool,
    is_dim: bool,
    /// The name of what helps.
    button: Option<&'static str>,
}

impl RowNote {
    fn waits(text: String) -> Self {
        Self {
            text,
            waits: true,
            is_dim: false,
            button: None,
        }
    }

    fn dim(mut self) -> Self {
        self.is_dim = true;
        self
    }

    fn told(text: String, button: Option<&'static str>) -> Self {
        Self {
            text,
            waits: false,
            is_dim: false,
            button,
        }
    }
}

/// A row that says something about the list, with what helps.
struct NoteRow {
    note: Memo<RowNote>,
    /// Of what is told, and of nothing where it waits.
    height: RwSignal<f64>,
    has_keys: Box<dyn Fn() -> bool>,
    on_press: Box<dyn Fn()>,
    config: Config,
}

impl NoteRow {
    fn new(
        note: impl Fn() -> RowNote + 'static,
        height: RwSignal<f64>,
        config: Config,
    ) -> Self {
        Self {
            note: Memo::new(move |_| note()),
            height,
            has_keys: Box::new(|| false),
            on_press: Box::new(|| {}),
            config,
        }
    }

    fn has_keys(mut self, has_keys: impl Fn() -> bool + 'static) -> Self {
        self.has_keys = Box::new(has_keys);
        self
    }

    fn on_press(mut self, on_press: impl Fn() + 'static) -> Self {
        self.on_press = Box::new(on_press);
        self
    }
}

impl IntoView for NoteRow {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self {
            note,
            height,
            has_keys,
            on_press,
            config,
        } = self;
        let is_told = move || note.with(|note| !note.waits);
        let words = move || note.with(|note| note.text.clone());
        let press: Rc<dyn Fn()> = on_press.into();
        let of_button = press.clone();
        // Not for Tab: the list has the keys, and Enter in it does the same.
        let button = MessageButton::new(
            move || note.with(|note| note.button.unwrap_or_default().to_string()),
            move || of_button(),
            config,
        )
        .into_view()
        .style(move |s| {
            let has_none = note.with(|note| note.button.is_none());
            s.focus_none().apply_if(has_none, |s| s.hide())
        });
        let text = Label::new(words).style(move |s| match is_told() {
            true => wrapped(s).line_height(1.4).max_width_full(),
            false => s.max_width_full().text_ellipsis(),
        });
        let content = Stack::vertical()
            .children((text, button))
            .on_event_cont(listener::LayoutChanged, move |_, event| {
                let now = match note.with_untracked(|note| note.waits) {
                    true => 0.0,
                    false => event.new_box.height(),
                };
                if height.get_untracked() != now {
                    height.set(now);
                }
            })
            .style(move |s| {
                s.width_full()
                    .min_width(0.0)
                    .items_start()
                    .apply_if(is_told(), |s| s.padding_top(2.0).padding_bottom(6.0))
            });
        Stack::horizontal()
            .children((bar_of_keys(has_keys, config), content))
            .on_event_stop(listener::Click, move |_, _| press())
            .semantics(move |node| {
                node.set_role(Role::ListBoxOption);
                node.set_label(words().replace('\n', " "));
            })
            .style(move |s| {
                let config = config.get();
                let icon = config.ui.icon_size() as f64;
                let color = match note.with(|note| note.is_dim) {
                    true => LapceColor::PANEL_FOREGROUND_DIM,
                    false => LapceColor::PANEL_FOREGROUND,
                };
                row_style(s, &config, false)
                    .items_center()
                    .padding_left(EDGE + icon + AFTER_ICON)
                    .color(config.color(color))
            })
    }
}

fn icon_style(s: Style, config: &LapceConfig, color: &str) -> Style {
    let size = config.ui.icon_size() as f32;
    s.size(size, size)
        .flex_shrink(0.0f32)
        .margin_right(AFTER_ICON)
        .color(config.color(color))
}

fn row_style(s: Style, config: &LapceConfig, is_filled: bool) -> Style {
    s.width_full()
        .padding_left(EDGE)
        .padding_right(PADDING)
        .selectable(false)
        .cursor(CursorStyle::Pointer)
        .color(config.color(LapceColor::PANEL_FOREGROUND))
        .apply_if(is_filled, |s| {
            s.background(config.color(LapceColor::PANEL_CURRENT_BACKGROUND))
        })
        .hover(|s| s.background(config.color(LapceColor::PANEL_HOVERED_BACKGROUND)))
}

/// Where the branch of a row is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Place {
    Worktree,
    #[default]
    Branch,
    /// At GitHub alone.
    NotHere,
}

impl Place {
    fn icon(self) -> &'static str {
        match self {
            Self::Worktree => LapceIcons::WORKTREE,
            Self::Branch => LapceIcons::BRANCH,
            Self::NotHere => LapceIcons::NOT_HERE,
        }
    }

    fn tip(self) -> &'static str {
        match self {
            Self::Worktree => "Worktree",
            Self::Branch => "Branch without a worktree",
            Self::NotHere => "Pull request without a branch here",
        }
    }
}

/// What came of the checks of an open pull request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CheckState {
    Passed,
    Failed,
    /// None has failed, and still not all can pass.
    Cancelled,
    Running,
}

impl CheckState {
    /// They have failed as soon as one has, though others still run.
    fn from_checks(checks: &Checks) -> Option<Self> {
        match checks {
            Checks { failed: 1.., .. } => Some(Self::Failed),
            Checks { cancelled: 1.., .. } => Some(Self::Cancelled),
            Checks { running: 1.., .. } => Some(Self::Running),
            Checks { passed: 1.., .. } => Some(Self::Passed),
            _ => None,
        }
    }

    fn words(self) -> &'static str {
        match self {
            Self::Passed => "Checks passed",
            Self::Failed => "Checks failed",
            Self::Cancelled => "Checks not passed",
            Self::Running => "Checks running",
        }
    }

    /// The icon and its color.
    fn sign(self) -> (&'static str, &'static str) {
        match self {
            Self::Passed => {
                (LapceIcons::CHECKS_PASSED, LapceColor::SOURCE_CONTROL_ADDED)
            }
            Self::Failed | Self::Cancelled => {
                (LapceIcons::CHECKS_FAILED, LapceColor::LAPCE_ERROR)
            }
            Self::Running => {
                (LapceIcons::CHECKS_RUNNING, LapceColor::PANEL_FOREGROUND)
            }
        }
    }
}

/// What a row says of its pull request.
#[derive(Clone, Debug, PartialEq)]
struct PrWords {
    number: u64,
    state: PrState,
    checks: Option<CheckState>,
    /// How many of them were cancelled and did not run again.
    cancelled: usize,
    /// How many commits of the branch the checks do not cover.
    not_pushed: usize,
}

impl From<&PullRequestOfRow> for PrWords {
    fn from(pr: &PullRequestOfRow) -> Self {
        let is_open = pr.of.state == PullRequestState::Open;
        Self {
            number: pr.of.number,
            state: PrState::from(&pr.of),
            checks: CheckState::from_checks(&pr.of.checks).filter(|_| is_open),
            cancelled: pr.of.checks.cancelled,
            not_pushed: pr.not_pushed.unwrap_or(0),
        }
    }
}

impl PrWords {
    /// None for one that is open and no draft.
    fn state(&self) -> Option<&'static str> {
        (self.state != PrState::Open).then(|| self.state.word())
    }

    /// "Checks failed, 1 cancelled, 1 commit not pushed".
    fn of_checks(&self) -> Option<String> {
        let mut words = self.checks?.words().to_string();
        if self.cancelled > 0 {
            words = format!("{words}, {} cancelled", self.cancelled);
        }
        Some(match self.not_pushed {
            0 => words,
            1 => format!("{words}, 1 commit not pushed"),
            count => format!("{words}, {count} commits not pushed"),
        })
    }
}

/// What a row says, but for its time.
#[derive(Clone, Debug, Default, PartialEq)]
struct Words {
    pr: Option<PrWords>,
    /// The branch, or the folder of a worktree without one.
    name: String,
    /// The pull request's, or that of the last commit.
    title: Option<String>,
    /// What is said without one.
    no_title: &'static str,
    /// Who has made the pull request, in the place of the branch, if that is another person.
    by: Option<String>,
    has_no_branch: bool,
    place: Place,
    /// The branch that it stands on.
    on: Option<String>,
    is_merged: bool,
    /// Not where the row that it is under or its pull request says it.
    shows_merged: bool,
    is_here: bool,
    /// Whether git makes a worktree of it now.
    is_made: bool,
    lines: Option<ChangedLines>,
    has_changed: bool,
    is_reviewed: bool,
    /// Who has made the pull request, also where the row does not say it.
    author: Option<String>,
    /// Where the words that are searched for are.
    marks: Marks,
}

impl From<&WorkRow> for Words {
    fn from(row: &WorkRow) -> Self {
        let mut words = row.git.as_ref().map(Self::from).unwrap_or_default();
        words.is_made = row.makes_worktree;
        words.has_changed = row.has_changed;
        words.is_reviewed = row.is_reviewed;
        let Some(pr) = &row.pull_request else {
            return words;
        };
        words.pr = Some(PrWords::from(pr));
        if row.git.is_none() {
            (words.place, words.name) = match &pr.branch {
                Some(name) if pr.is_checked_out => (Place::Worktree, clean(name)),
                Some(name) => (Place::Branch, clean(name)),
                None => (Place::NotHere, clean(&pr.of.head)),
            };
            words.on = pr.is_on_another.then(|| clean(&pr.of.base));
            words.lines = pr.of.lines;
        }
        words.title = Some(pr.of.title.clone());
        words.shows_merged = false;
        words.author = pr.of.author.clone();
        words.by = pr.of.author.clone().filter(|_| !pr.is_own);
        words
    }
}

impl From<&ListedWork> for Words {
    fn from(work: &ListedWork) -> Self {
        let ListedWork {
            title,
            short,
            stands_on,
            ..
        } = work;
        let title = title.clone().filter(|title| !title.trim().is_empty());
        let is_on_a_branch = matches!(
            &stands_on.base,
            ReviewBase::Named(name)
                if name.starts_with("refs/heads/")
                    || name.starts_with("refs/remotes/")
        );
        let has_no_branch = matches!(work.name, WorkName::Commit(_));
        let is_new = !work.has_commits && !work.is_default && !has_no_branch;
        Self {
            pr: None,
            name: short.clone(),
            title,
            no_title: match () {
                () if is_new => "no commit yet",
                () if !work.has_commits && work.has_changes => UNCOMMITTED,
                () if work.has_commits && work.title.is_none() => "only merges",
                () => "",
            },
            by: None,
            has_no_branch,
            place: match work.worktree {
                Some(_) => Place::Worktree,
                None => Place::Branch,
            },
            on: is_on_a_branch.then(|| stands_on.short.clone()),
            is_merged: work.is_merged,
            shows_merged: work.is_merged,
            is_here: work.is_this_windows,
            is_made: false,
            lines: work.lines,
            has_changed: false,
            is_reviewed: false,
            author: None,
            marks: Marks::default(),
        }
    }
}

impl Words {
    fn searched_for(mut self, query: &Query) -> Self {
        self.marks = query.marks(&Searched {
            number: self.pr.as_ref().map(|pr| pr.number),
            title: self.title.as_deref().unwrap_or_default(),
            branch: &self.name,
            author: self.author.as_deref().unwrap_or_default(),
        });
        self
    }

    /// What the work is called: a pull request by its title, all else by its branch.
    fn first(&self) -> Line {
        match &self.pr {
            Some(_) => Line {
                text: self.title.clone().unwrap_or_default(),
                marks: self.marks.title.clone(),
                ..Line::default()
            },
            None => self.of_branch(),
        }
    }

    fn second(&self) -> Line {
        let of = |text: &str| Line {
            place: self.pr.is_some().then_some(self.place),
            text: text.to_string(),
            ..Line::default()
        };
        let by = |author: &str| Line {
            marks: moved(&self.marks.author, "by ".len()),
            ..of(&format!("by {author}"))
        };
        let author = self.author.as_ref().filter(|_| self.marks.needs_author);
        match (&self.pr, self.by.as_ref().or(author), &self.title) {
            _ if self.is_made => of(MAKING),
            // What matches is to be seen.
            (Some(_), Some(author), _) if self.marks.needs_branch => {
                let before = author.len() + 1;
                let mut marks = self.marks.author.clone();
                marks.extend(moved(&self.marks.branch, before));
                Line {
                    marks,
                    ..of(&format!("{author}:{}", self.name))
                }
            }
            (Some(_), Some(author), _) => by(author),
            (Some(_), None, _) => self.of_branch(),
            (None, _, Some(title)) => Line {
                marks: self.marks.title.clone(),
                ..of(title)
            },
            (None, ..) => Line {
                is_dim: true,
                ..of(match self.no_title {
                    UNCOMMITTED => "uncommitted",
                    words => words,
                })
            },
        }
    }

    fn of_branch(&self) -> Line {
        Line {
            place: Some(self.place),
            text: self.name.clone(),
            marks: self.marks.branch.clone(),
            is_name: true,
            is_dim: false,
            has_no_branch: self.has_no_branch,
            on: self.on.as_ref().map(|on| format!("on {on}")),
        }
    }

    fn is_draft(&self) -> bool {
        self.pr
            .as_ref()
            .is_some_and(|pr| pr.state == PrState::Draft)
    }

    /// At the end of the second line.
    fn after(&self) -> impl Iterator<Item = &'static str> {
        [
            (self.shows_merged, "merged"),
            (self.is_draft(), DRAFT),
            (self.is_here, HERE),
        ]
        .into_iter()
        .filter_map(|(is, word)| is.then_some(word))
    }

    /// For a screen reader.
    fn label(&self) -> String {
        match &self.pr {
            Some(pr) => {
                let title = self.title.as_deref().unwrap_or_default();
                format!("Pull request {}, {title}", pr.number)
            }
            None => self.name.clone(),
        }
    }

    /// For a screen reader, after the label.
    fn told(&self, ago: &str) -> String {
        let mut parts = Vec::new();
        let state = self.pr.as_ref().and_then(PrWords::state);
        parts.extend(state.map(str::to_string));
        parts.extend(self.pr.as_ref().and_then(PrWords::of_checks));
        parts.extend(self.by.as_ref().map(|by| format!("by {by}")));
        if self.pr.is_some() {
            parts.push(self.name.clone());
        }
        if self.has_no_branch {
            parts.push("no branch".to_string());
        }
        parts.extend(self.on.as_ref().map(|on| format!("on {on}")));
        if self.is_made {
            parts.push(MAKING.to_string());
        } else if self.pr.is_none() {
            let under = self.whole_title();
            parts.extend((!under.is_empty()).then_some(under));
        }
        if self.is_merged && state != Some("merged") {
            parts.push("merged".to_string());
        }
        if self.is_here {
            parts.push("This window".to_string());
        }
        if self.place == Place::NotHere {
            parts.push("pull request only".to_string());
        }
        parts.extend(self.lines.map(|lines| {
            format!("{} added, {} removed", lines.added, lines.removed)
        }));
        parts.extend(self.is_reviewed.then(|| "reviewed".to_string()));
        parts.push(ago.to_string());
        parts.extend(self.has_changed.then(|| CHANGED.to_string()));
        parts.join(", ")
    }

    /// The second line, with the words that it has no room for.
    fn whole_title(&self) -> String {
        match (&self.pr, &self.title) {
            (None, None) if !self.is_made => self.no_title.to_string(),
            _ => self.second().whole(),
        }
    }

    /// With the branch also where the name of a person is in its place.
    fn whole_second(&self) -> String {
        let line = self.whole_title();
        match &self.by {
            Some(_) if !self.is_made => {
                format!("{line} {}", self.of_branch().whole())
            }
            _ => line,
        }
    }
}

fn moved(marks: &[Range<usize>], by: usize) -> Vec<Range<usize>> {
    let marks = marks.iter();
    marks.map(|mark| mark.start + by..mark.end + by).collect()
}

const MAKING: &str = "Making a worktree...";
const DRAFT: &str = "draft";
const HERE: &str = "here";
const REVIEWED: &str = "Reviewed";
const CHANGED: &str = "Changed since you looked";
const UNCOMMITTED: &str = "uncommitted changes";

/// What one of the two lines of a row says before what is at its end.
#[derive(Clone, Debug, Default, PartialEq)]
struct Line {
    /// The sign before the text.
    place: Option<Place>,
    text: String,
    /// What of the text is lit.
    marks: Vec<Range<usize>>,
    /// Whether it is the name of a branch, whose front can go.
    is_name: bool,
    is_dim: bool,
    has_no_branch: bool,
    on: Option<String>,
}

impl Line {
    fn beside(&self) -> impl Iterator<Item = String> + use<> {
        let no_branch = self.has_no_branch.then(|| "no branch".to_string());
        no_branch.into_iter().chain(self.on.clone())
    }

    fn whole(&self) -> String {
        let beside = self.beside();
        std::iter::once(self.text.clone())
            .chain(beside)
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// What of it has room in `room`: what the branch stands on goes first.
    fn that_fits(
        mut self,
        room: f64,
        width: impl Fn(&str) -> f64,
        lit: impl Fn(&str) -> f64,
    ) -> Self {
        let beside = |text: &str| GAP + width(text);
        let no_branch = if self.has_no_branch {
            beside("no branch")
        } else {
            0.0
        };
        let room = room - no_branch;
        let of_all = |text: &str, marks: &[Range<usize>]| {
            let mut at = 0;
            let mut all = 0.0;
            for mark in marks {
                all += width(&text[at..mark.start]) + lit(&text[mark.clone()]);
                at = mark.end;
            }
            all + width(&text[at..])
        };
        let taken = of_all(&self.text, &self.marks);
        self.on = self.on.filter(|on| taken + beside(on) <= room);
        let end = match self.is_name {
            true => end_that_fits(&self.text, room, &width),
            false => &self.text,
        };
        let front = self.text.len() - end.len();
        match self.marks.first() {
            None => self.text = end.to_string(),
            Some(first) => {
                // A name keeps its front if that is what matches.
                let front = if first.start < front { 0 } else { front };
                let back = |at: usize| at - front;
                let marks = self.marks.iter();
                let marks = marks.map(|mark| back(mark.start)..back(mark.end));
                let marks: Vec<_> = marks.collect();
                (self.text, self.marks) =
                    in_sight(&self.text[front..], &marks, room, of_all);
            }
        }
        self
    }
}

/// What of a row there is room for.
#[derive(Clone, Debug, PartialEq)]
struct Fits {
    first: Line,
    second: Line,
    /// The words after the second line.
    after: Vec<&'static str>,
    counts: Option<ChangedLines>,
    /// Whether the time is there.
    time: bool,
}

impl Fits {
    fn from_words(
        words: &Words,
        time: &str,
        icon: f64,
        font: f64,
        panel: f64,
        width: impl Fn(&str) -> f64,
        lit: impl Fn(&str) -> f64,
    ) -> Self {
        let is_wide = panel >= RowParts::LEAST_FOR_COUNTS;
        let beside = |text: &str| GAP + width(text);
        let icon = icon + AFTER_ICON;
        let of_place = |line: &Line| line.place.map_or(0.0, |_| icon);
        let all = panel - EDGE - PADDING;

        // After the checks.
        let first = words.first();
        let of_time = match (is_wide, words.has_changed) {
            (true, false) => beside(time),
            (true, true) => APART + DOT + AFTER_DOT + width(time),
            (false, true) => APART + DOT,
            (false, false) => 0.0,
        };
        let of_pr = words.pr.as_ref().map_or(0.0, |pr| {
            let number = format!("#{}", pr.number);
            let of_number = match words.marks.digits {
                0 => width(&number),
                _ => lit(&number),
            };
            icon + of_number + GAP
        });
        let room = all - icon - of_pr - of_place(&first) - of_time;
        let first = first.that_fits(room, &width, &lit);

        let mut second = words.second();
        let counts = words
            .lines
            .filter(|lines| is_wide && (lines.added > 0 || lines.removed > 0));
        let of_counts =
            |counts: ChangedLines| APART - GAP + counts_width(&counts, &width);
        let of_box = match (words.is_reviewed, counts.is_some()) {
            (true, true) => APART + font + LABEL_SLACK,
            (true, false) => APART + font,
            (false, _) => 0.0,
        };
        let room = all
            - 2.0 * icon
            - of_place(&second)
            - of_box
            - counts.map_or(0.0, of_counts);
        let room = |after: &[&str]| {
            let words = after.iter().map(|word| APART + width(word));
            room - words.sum::<f64>()
        };
        let mut after: Vec<_> = words.after().collect();
        let least = width(&second.text).min(LEAST_OF_NAME);
        // The icon of the pull request says the one, and the colour of the row the other.
        for can_go in [DRAFT, HERE] {
            if room(&after) < least && after.contains(&can_go) {
                after.retain(|word| *word != can_go);
                second.on = None;
            }
        }
        let second = second.that_fits(room(&after), &width, &lit);
        Self {
            first,
            second,
            after,
            counts,
            time: is_wide,
        }
    }
}

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
const MONTH: i64 = 30 * DAY;
const YEAR: i64 = 365 * DAY;

/// How long ago, as it is shown and as it is said.
fn ago(seconds: i64) -> (String, String) {
    let (count, letter, word) = match seconds {
        ..MINUTE => return ("now".to_string(), "now".to_string()),
        MINUTE..HOUR => (seconds / MINUTE, "m", "minute"),
        HOUR..DAY => (seconds / HOUR, "h", "hour"),
        DAY..MONTH => (seconds / DAY, "d", "day"),
        MONTH..YEAR => (seconds / MONTH, "mo", "month"),
        _ => (seconds / YEAR, "y", "year"),
    };
    let s = if count == 1 { "" } else { "s" };
    (format!("{count}{letter}"), format!("{count} {word}{s} ago"))
}

/// "30 Dec 2026, 14:02", of a time in seconds since 1970.
fn date(seconds: i64) -> String {
    let time = DateTime::from_timestamp(seconds, 0);
    let time = time.map(|time| time.with_timezone(&Local));
    time.map_or(String::new(), |time| {
        time.format("%-d %b %Y, %H:%M").to_string()
    })
}

/// One piece of work in two lines.
struct WorkRowView {
    id: RowId,
    rows: Field<Vec<WorkRow>>,
    now: RwSignal<i64>,
    panel_width: RwSignal<f64>,
    selected: Rc<dyn Fn() -> bool>,
    is_under_done: Box<dyn Fn() -> bool>,
    query: Memo<Option<Query>>,
    has_keys: Box<dyn Fn() -> bool>,
    on_open: Box<dyn Fn()>,
    on_menu: Box<dyn Fn()>,
    config: Config,
}

impl WorkRowView {
    fn new(
        id: RowId,
        rows: Field<Vec<WorkRow>>,
        now: RwSignal<i64>,
        query: Memo<Option<Query>>,
        config: Config,
    ) -> Self {
        Self {
            id,
            rows,
            now,
            query,
            panel_width: RwSignal::new(f64::INFINITY),
            selected: Rc::new(|| false),
            is_under_done: Box::new(|| false),
            has_keys: Box::new(|| false),
            on_open: Box::new(|| {}),
            on_menu: Box::new(|| {}),
            config,
        }
    }

    fn panel_width(mut self, width: RwSignal<f64>) -> Self {
        self.panel_width = width;
        self
    }

    /// Whether it is listed under the row that says how many are merged or closed.
    fn under_done(mut self, is_under: impl Fn() -> bool + 'static) -> Self {
        self.is_under_done = Box::new(is_under);
        self
    }

    /// Whether it is the work of the window.
    fn selected(mut self, selected: impl Fn() -> bool + 'static) -> Self {
        self.selected = Rc::new(selected);
        self
    }

    fn has_keys(mut self, has_keys: impl Fn() -> bool + 'static) -> Self {
        self.has_keys = Box::new(has_keys);
        self
    }

    fn on_open(mut self, on_open: impl Fn() + 'static) -> Self {
        self.on_open = Box::new(on_open);
        self
    }

    fn on_menu(mut self, on_menu: impl Fn() + 'static) -> Self {
        self.on_menu = Box::new(on_menu);
        self
    }
}

impl IntoView for WorkRowView {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self {
            id,
            rows,
            now,
            query,
            panel_width,
            selected,
            is_under_done,
            has_keys,
            on_open,
            on_menu,
            config,
        } = self;
        let [of_words, of_time] = [rows.by_key(id.clone()), rows.by_key(id)];
        // The row is drawn once more after its work has gone.
        let words = Memo::new(move |_| {
            let words = of_words.try_with(|row| row.map(Words::from));
            let mut words = words.unwrap_or_default();
            words.shows_merged &= !is_under_done();
            query.with(|query| match query {
                Some(query) => words.searched_for(query),
                None => words,
            })
        });
        let changed = Memo::new(move |_| of_time.try_with(|row| row?.changed()));
        let time = Memo::new(move |_| {
            ago(changed.get().map_or(0, |changed| now.get() - changed))
        });
        let fits = Memo::new(move |_| {
            let config = config.get();
            let icon = config.ui.icon_size() as f64;
            let font = config.ui.font_size() as f64;
            let panel = panel_width.get();
            let width = |text: &str| text_width(text, &config);
            let lit = |text: &str| bold_width(text, &config);
            time.with(|(time, _)| {
                words.with(|words| {
                    Fits::from_words(words, time, icon, font, panel, width, lit)
                })
            })
        });
        let dim = move |s: Style| {
            s.color(config.get().color(LapceColor::PANEL_FOREGROUND_DIM))
        };
        let first = LineView::new(
            move || fits.with(|fits| fits.first.clone()),
            move || words.with_untracked(|words| words.first().whole()),
            config,
        );
        let shown_time = Label::new(move || time.with(|(shown, _)| shown.clone()))
            .style(|s| s.selectable(false));
        let has_changed = Memo::new(move |_| words.with(|words| words.has_changed));
        let has_time = Memo::new(move |_| fits.with(|fits| fits.time));
        let first_line = Stack::horizontal()
            .children((
                ChecksSign::new(
                    move || words.with(|words| words.pr.clone()),
                    config,
                ),
                PrNumber::new(words, config),
                first,
                changed_dot(config).style(move |s| {
                    s.margin_left(APART)
                        .margin_right(if has_time.get() { AFTER_DOT } else { 0.0 })
                        .flex_shrink(0.0f32)
                        .apply_if(!has_changed.get(), |s| s.hide())
                }),
                tooltip_label(config, shown_time, move || {
                    changed.get_untracked().map(date).unwrap_or_default()
                })
                .style(move |s| {
                    dim(s)
                        .margin_left(if has_changed.get() { 0.0 } else { GAP })
                        .flex_shrink(0.0f32)
                        .apply_if(!has_time.get(), |s| s.hide())
                }),
            ))
            .style(move |s| {
                s.width_full()
                    .height(line_height(&config.get()))
                    .items_center()
            });
        let word = move |word: &'static str| {
            let is_shown =
                Memo::new(move |_| fits.with(|fits| fits.after.contains(&word)));
            Label::new(move || word).style(move |s| {
                s.margin_left(APART)
                    .flex_shrink(0.0f32)
                    .apply_if(!is_shown.get(), |s| s.hide())
            })
        };
        let is_reviewed = Memo::new(move |_| words.with(|words| words.is_reviewed));
        let counts = Memo::new(move |_| fits.with(|fits| fits.counts));
        let slack = move || match counts.with(Option::is_some) {
            true => LABEL_SLACK,
            false => 0.0,
        };
        let second = LineView::new(
            move || fits.with(|fits| fits.second.clone()),
            move || words.with_untracked(Words::whole_second),
            config,
        );
        let second_line = Stack::horizontal()
            .children((
                second,
                word("merged"),
                word(DRAFT),
                word(HERE),
                reviewed_box(config).style(move |s| {
                    s.margin_left(APART)
                        .margin_right(slack())
                        .flex_shrink(0.0f32)
                        .apply_if(!is_reviewed.get(), |s| s.hide())
                }),
                Counts::new(move || counts.get(), config).into_view().style(
                    move |s| {
                        let has_none = counts.with(Option::is_none);
                        s.margin_left(APART - GAP).apply_if(has_none, |s| s.hide())
                    },
                ),
            ))
            .style(move |s| {
                let config = config.get();
                // Right of the title, which the sign of a pull request stands before.
                let icon = config.ui.icon_size() as f64;
                s.width_full()
                    .height(line_height(&config))
                    .items_center()
                    .padding_left(2.0 * (icon + AFTER_ICON))
            });
        let is_filled = selected.clone();
        Stack::vertical()
            .children((bar_of_keys(has_keys, config), first_line, second_line))
            .on_event_stop(listener::Click, move |_, _| on_open())
            .on_event_stop(listener::SecondaryClick, move |_, _| on_menu())
            .semantics(move |node| {
                node.set_role(Role::ListBoxOption);
                node.set_label(words.with(Words::label));
                let told = time.with(|(_, ago)| words.with(|words| words.told(ago)));
                node.set_description(told);
                node.set_selected(selected());
            })
            .style(move |s| {
                row_style(s, &config.get(), is_filled()).justify_center()
            })
    }
}

fn changed_dot(config: Config) -> impl View {
    let dot = Svg::new(move || config.get().ui_svg(LapceIcons::COMMENT_NEW)).style(
        move |s| {
            s.size(DOT as f32, DOT as f32)
                .color(config.get().color(LapceColor::EDITOR_CARET))
        },
    );
    tooltip_label(config, dot, || CHANGED)
        .semantics(|node| sign_semantics(node, CHANGED))
}

fn reviewed_box(config: Config) -> impl View {
    // It is a sign here and no button: Space in the list changes it.
    let tick = checkbox(|| true, config)
        .semantics(|node| node.set_role(Role::GenericContainer));
    tooltip_label(config, tick, || REVIEWED)
        .semantics(|node| sign_semantics(node, REVIEWED))
}

fn sign_semantics(node: &mut Node, label: &str) {
    node.set_role(Role::Image);
    node.set_label(label);
}

/// What a line begins with, on all of the room that the words at its end leave.
struct LineView {
    line: Memo<Line>,
    whole: Rc<dyn Fn() -> String>,
    config: Config,
}

impl LineView {
    /// `whole` is told where the pointer rests, as the line can be cut.
    fn new(
        line: impl Fn() -> Line + 'static,
        whole: impl Fn() -> String + 'static,
        config: Config,
    ) -> Self {
        Self {
            line: Memo::new(move |_| line()),
            whole: Rc::new(whole),
            config,
        }
    }
}

impl IntoView for LineView {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self {
            line,
            whole,
            config,
        } = self;
        let place = move || line.with(|line| line.place);
        let icon = Svg::new(move || {
            config.get().ui_svg(place().unwrap_or_default().icon())
        })
        .style(move |s| icon_style(s, &config.get(), LapceColor::PANEL_FOREGROUND));
        let icon =
            tooltip_label(config, icon, move || place().unwrap_or_default().tip())
                .style(move |s| s.apply_if(place().is_none(), |s| s.hide()));
        let dim = move |s: Style, is_shown: bool| {
            s.color(config.get().color(LapceColor::PANEL_FOREGROUND_DIM))
                .flex_shrink(0.0f32)
                .apply_if(!is_shown, |s| s.hide())
        };
        let is_lit = Memo::new(move |_| line.with(|line| !line.marks.is_empty()));
        let plain = Label::new(move || line.with(|line| line.text.clone())).style(
            move |s| {
                s.width_full()
                    .text_ellipsis()
                    .apply_if(is_lit.get(), |s| s.hide())
            },
        );
        let lit = LitText::new(
            move || line.with(|line| (line.text.clone(), line.marks.clone())),
            config,
        )
        .into_view()
        .style(move |s| {
            s.max_width_full()
                .min_width(0.0)
                .apply_if(!is_lit.get(), |s| s.hide())
        });
        let text = Stack::horizontal()
            .children((plain, lit))
            .style(|s| s.max_width_full().min_width(0.0));
        let text = tooltip_label(config, text, move || whole()).style(move |s| {
            let (is_dim, is_empty) =
                line.with(|line| (line.is_dim, line.text.is_empty()));
            s.min_width(0.0)
                .apply_if(is_dim, |s| {
                    s.color(config.get().color(LapceColor::PANEL_FOREGROUND_DIM))
                })
                .apply_if(is_empty, |s| s.hide())
        });
        // The gap is only between those that are shown.
        let words = Stack::horizontal()
            .children((
                text,
                Label::new(|| "no branch")
                    .style(move |s| dim(s, line.with(|line| line.has_no_branch))),
                Label::new(move || {
                    line.with(|line| line.on.clone().unwrap_or_default())
                })
                .style(move |s| dim(s, line.with(|line| line.on.is_some()))),
            ))
            .style(|s| {
                s.items_center()
                    .column_gap(GAP)
                    .flex_grow(1.0f32)
                    .flex_basis(0.0)
                    .min_width(0.0)
            });
        Stack::horizontal().children((icon, words)).style(|s| {
            s.items_center()
                .flex_grow(1.0f32)
                .flex_basis(0.0)
                .min_width(0.0)
        })
    }
}

/// A text with what is searched for in the colour of the focus, as in the palette.
struct LitText {
    text: Memo<(String, Vec<Range<usize>>)>,
    config: Config,
}

impl LitText {
    fn new(
        text: impl Fn() -> (String, Vec<Range<usize>>) + 'static,
        config: Config,
    ) -> Self {
        Self {
            text: Memo::new(move |_| text()),
            config,
        }
    }
}

impl IntoView for LitText {
    type V = FocusText;
    type Intermediate = FocusText;

    fn into_intermediate(self) -> FocusText {
        let Self { text, config } = self;
        focus_text(
            move || text.with(|(text, _)| text.clone()),
            move || {
                text.with(|(text, marks)| {
                    let letters = |mark: &Range<usize>| {
                        let start = mark.start;
                        let all = text[mark.clone()].char_indices();
                        all.map(move |(at, _)| start + at)
                    };
                    marks.iter().flat_map(letters).collect()
                })
            },
            move || config.get().color(LapceColor::EDITOR_FOCUS),
        )
        .semantics(move |node| {
            node.set_role(Role::Label);
            node.set_value(text.with(|(text, _)| text.clone()));
        })
    }
}

/// What came of the checks, in the room that is there for it in each row.
struct ChecksSign {
    pr: Memo<Option<PrWords>>,
    config: Config,
}

impl ChecksSign {
    fn new(pr: impl Fn() -> Option<PrWords> + 'static, config: Config) -> Self {
        Self {
            pr: Memo::new(move |_| pr()),
            config,
        }
    }
}

impl IntoView for ChecksSign {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self { pr, config } = self;
        let sign = move || pr.with(|pr| Some(pr.as_ref()?.checks?.sign()));
        let icon = Svg::new(move || {
            let (icon, _) = sign().unwrap_or((LapceIcons::CHECKS_PASSED, ""));
            config.get().ui_svg(icon)
        })
        .style(move |s| {
            let config = config.get();
            let Some((_, color)) = sign() else {
                return s.hide();
            };
            icon_style(s, &config, color).margin_right(0.0)
        });
        let words = move || {
            pr.with_untracked(|pr| pr.as_ref()?.of_checks())
                .unwrap_or_default()
        };
        let icon = tooltip_label(config, icon, words)
            .style(move |s| s.apply_if(sign().is_none(), |s| s.hide()));
        Stack::horizontal().children(icon).style(move |s| {
            let width = config.get().ui.icon_size() as f64 + AFTER_ICON;
            s.width(width).flex_shrink(0.0f32)
        })
    }
}

/// The icon and the number of a pull request, which a row with one begins with.
struct PrNumber {
    words: Memo<Words>,
    config: Config,
}

impl PrNumber {
    fn new(words: Memo<Words>, config: Config) -> Self {
        Self { words, config }
    }
}

impl IntoView for PrNumber {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self { words, config } = self;
        let pr = Memo::new(move |_| words.with(|words| words.pr.clone()));
        let icon = move || {
            let icon = pr.with(|pr| pr.as_ref().map(|pr| pr.state.icon()));
            config
                .get()
                .ui_svg(icon.unwrap_or(LapceIcons::PULL_REQUEST))
        };
        let digits = Memo::new(move |_| words.with(|words| words.marks.digits));
        let number = move || {
            let number = pr.with(|pr| pr.as_ref().map(|pr| pr.number));
            number
                .map(|number| format!("#{number}"))
                .unwrap_or_default()
        };
        let dim = move |s: Style| {
            s.color(config.get().color(LapceColor::PANEL_FOREGROUND_DIM))
        };
        let of_both = Stack::horizontal()
            .children((
                Svg::new(icon).style(move |s| {
                    icon_style(s, &config.get(), LapceColor::PANEL_FOREGROUND)
                }),
                Label::new(number)
                    .style(move |s| dim(s).apply_if(digits.get() > 0, Style::hide)),
                LitText::new(
                    move || {
                        let mark = Some(digits.get()).filter(|count| *count > 0);
                        let mark = mark.map(|count| 1..1 + count);
                        (number(), mark.into_iter().collect())
                    },
                    config,
                )
                .into_view()
                .style(move |s| dim(s).apply_if(digits.get() == 0, Style::hide)),
            ))
            .style(|s| s.items_center());
        let told = move || {
            words.with_untracked(|words| {
                let state = words.pr.as_ref().and_then(PrWords::state);
                let state = state.map(|state| format!(", {state}"));
                let number = words.pr.as_ref().map_or(0, |pr| pr.number);
                let state = state.unwrap_or_default();
                let title = words.title.as_deref().unwrap_or_default();
                format!("Pull request #{number}{state}: {title}")
            })
        };
        Stack::new()
            .children(tooltip_label(config, of_both, told))
            .style(move |s| {
                s.flex_shrink(0.0f32)
                    .margin_right(GAP)
                    .apply_if(pr.with(Option::is_none), |s| s.hide())
            })
    }
}

#[cfg(test)]
mod tests {
    use chrono::{Local, TimeZone};
    use lapce_rpc::{
        github::{Checks, PullRequest, PullRequestState},
        source_control::{
            ChangedLines, ListedWork, ReviewBase, ReviewError, StandsOn, WorkId,
            WorkName,
        },
    };

    use super::{
        Begins, Fits, Item, Key, Line, Modifiers, Order, Place, PrWords, Shown,
        Words, ago, at, by_others, date, goes_to_the_field, in_place_of_list,
        merged_or_closed,
    };
    use crate::{
        all_work::{PullRequestOfRow, RowId, WorkRow},
        config::icon::LapceIcons,
        panel::review_view::{Kind, Said},
        work_search::Query,
    };

    fn id(name: &str) -> RowId {
        RowId::Work(WorkId::Branch(format!("refs/heads/{name}")))
    }

    fn row(git: ListedWork) -> WorkRow {
        WorkRow {
            id: RowId::Work(git.id.clone()),
            git: Some(git),
            pull_request: None,
            makes_worktree: false,
            is_others: false,
            has_changed: false,
            is_reviewed: false,
        }
    }

    fn work(name: &str) -> ListedWork {
        ListedWork {
            id: WorkId::Branch(format!("refs/heads/{name}")),
            name: WorkName::Branch(format!("refs/heads/{name}")),
            short: name.to_string(),
            worktree: None,
            is_this_windows: false,
            has_commits: true,
            is_default: false,
            title: Some(format!("Title of {name}")),
            stands_on: StandsOn {
                base: ReviewBase::Automatic,
                short: "main".to_string(),
                commit: None,
            },
            changed: 0,
            is_merged: false,
            has_changes: false,
            lines: Some(ChangedLines {
                added: 39,
                removed: 18,
            }),
            content: None,
            read: Default::default(),
        }
    }

    /// Rows by name, those with "-" before it merged and those with "+" others'.
    fn rows(names: &str) -> Vec<WorkRow> {
        let row = |name: &str| {
            let is_merged = name.starts_with('-');
            let mut git = work(name.trim_start_matches(['-', '+']));
            git.is_merged = is_merged;
            WorkRow {
                is_others: name.starts_with('+'),
                ..self::row(git)
            }
        };
        names.split_whitespace().map(row).collect()
    }

    fn name(id: &RowId) -> &str {
        match id {
            RowId::Work(WorkId::Branch(name)) => name.rsplit('/').next().unwrap(),
            _ => unreachable!(),
        }
    }

    fn shown(items: &[Item]) -> String {
        let name = |item: &Item| match item {
            Item::Work(id) => name(id).to_string(),
            Item::Others => "+".to_string(),
            Item::More(after) => format!("...{after}"),
            Item::Done => "|".to_string(),
            Item::Looked => "?".to_string(),
        };
        items.iter().map(name).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn what_is_merged_stands_under_its_row_but_for_the_work_of_the_window() {
        let c = id("c");
        for (names, own, closed, opened) in [
            ("a b", None, "a b", "a b"),
            ("a -b c -d", None, "a c |", "a c | b d"),
            ("-c -b a", Some(&c), "c a |", "c a | b"),
            ("-c", Some(&c), "c", "c"),
            ("-c", None, "|", "| c"),
            ("", Some(&c), "", ""),
        ] {
            let order = Order::from_rows(&rows(names), own);
            assert_eq!(shown(&order.items(CLOSED, own)), closed, "{names}");
            assert_eq!(shown(&order.items(OPEN, own)), opened, "{names}");
        }
    }

    const CLOSED: Shown = Shown {
        has_others: false,
        others: false,
        has_more: false,
        done: false,
        is_looked_through: false,
    };
    const OPEN_ALL: Shown = Shown {
        has_others: true,
        others: true,
        ..OPEN
    };
    const OPEN: Shown = Shown {
        done: true,
        ..CLOSED
    };

    #[test]
    fn those_of_others_stand_under_a_row_of_their_own() {
        let order = Order::from_rows(&rows("+x a -d +y"), None);
        let of = |others, has_more| {
            let shown = Shown {
                has_others: true,
                others,
                has_more,
                ..OPEN
            };
            self::shown(&order.items(shown, None))
        };
        assert_eq!(of(false, true), "a + | d");
        assert_eq!(of(true, true), "a + x y ...2 | d");
        assert_eq!(of(true, false), "a + x y | d");
        let now =
            Order::from_rows(&rows("+n a -d +y +x"), None).keep_places_of(&order);
        let shown = Shown {
            has_others: true,
            others: true,
            ..CLOSED
        };
        assert_eq!(self::shown(&now.items(shown, None)), "a + x y n |");
        assert_eq!(by_others(None, 1), "1 pull request by others");
        assert_eq!(by_others(None, 77), "77 pull requests by others");
    }

    #[test]
    fn an_order_that_stands_still_loses_and_gets_rows() {
        let before = Order::from_rows(&rows("a b c -d -e"), None);
        for (names, items) in [
            ("c b a -e -d", "a b c | d e"),
            ("n c a -e", "a c n | e"),
            ("a b c -n -d -e", "a b c | d e n"),
            // Neither one that is merged now nor one that goes on moves.
            ("d -a b c -e", "a b c | d e"),
            ("", ""),
        ] {
            let now = Order::from_rows(&rows(names), None).keep_places_of(&before);
            assert_eq!(shown(&now.items(OPEN, None)), items, "{names}");
        }
        let d = id("d");
        let now =
            Order::from_rows(&rows("a b c -d -e"), Some(&d)).keep_places_of(&before);
        assert_eq!(shown(&now.items(CLOSED, Some(&d))), "a b c d |");
        assert_eq!(shown(&now.items(OPEN, Some(&d))), "a b c | d e");
    }

    #[test]
    fn the_keys_stay_at_their_row_or_at_its_place() {
        let items = |names: &str| {
            Order::from_rows(&rows(names), None)
                .items(CLOSED, None)
                .to_vec()
        };
        let of = |name: &str| Item::Work(id(name));
        let b = id("b");
        let (first, own_b) = (Begins::AtOwn(None), Begins::AtOwn(Some(&b)));
        assert_eq!(at(&[], None, None, own_b), None);
        let all = items("a b c");
        assert_eq!(at(&all, None, None, first), Some((0, of("a"))));
        let own = at(&all, None, None, own_b);
        assert_eq!(own, Some((1, of("b"))));
        let wanted = at(&all, own.as_ref(), Some(&of("c")), own_b);
        assert_eq!(wanted, Some((2, of("c"))));
        let moved = at(&items("c a b"), wanted.as_ref(), Some(&of("c")), first);
        assert_eq!(moved, Some((0, of("c"))));
        let gone = at(&items("a b"), wanted.as_ref(), Some(&of("c")), first);
        assert_eq!(gone, Some((1, of("b"))), "the last there is");
        let later = at(&items("n b a"), gone.as_ref(), Some(&of("c")), first);
        assert_eq!(later, Some((1, of("b"))), "it stays with that one");
        // As a search is emptied that has found what is not shown without it.
        let hidden = at(&all, None, Some(&of("x")), own_b);
        assert_eq!(hidden, Some((1, of("b"))));
        assert_eq!(at(&all, None, Some(&of("x")), first), Some((0, of("a"))));

        let with_more = |names: &str| {
            let shown = Shown {
                has_others: true,
                others: true,
                has_more: true,
                ..CLOSED
            };
            Order::from_rows(&rows(names), None).items(shown, None)
        };
        let more = Item::More(1);
        let at_more = at(&with_more("a +x"), None, Some(&more), first);
        assert_eq!(at_more, Some((3, more.clone())));
        let came = at(
            &with_more("a +x +y +z"),
            at_more.as_ref(),
            Some(&more),
            first,
        );
        assert_eq!(came, Some((3, of("y"))), "at the first that came");
    }

    #[test]
    fn the_keys_are_at_the_first_that_matches_until_they_move() {
        let of = |name: &str| Item::Work(id(name));
        let all =
            |names: &str| Order::from_rows(&rows(names), None).items(OPEN_ALL, None);
        let begins = Begins::AtMatch;
        let first = at(&all("+x -d"), None, None, begins);
        assert_eq!(first, Some((1, of("x"))), "not at the head over it");
        // It is newer than the one with the keys, which they stay at.
        let more = at(&all("a +x -d"), first.as_ref(), None, begins);
        assert_eq!(more, Some((2, of("x"))));
        let none = at(&[Item::Looked], None, None, begins);
        assert_eq!(none, Some((0, Item::Looked)));
        let came = at(&all("+x"), none.as_ref(), None, begins);
        assert_eq!(came, Some((1, of("x"))), "the first that came");
        let wanted = at(&all("+x -d"), first.as_ref(), Some(&Item::Done), begins);
        assert_eq!(wanted, Some((2, Item::Done)));
    }

    #[test]
    fn a_list_that_is_searched_ends_with_how_far_it_was() {
        let order = Order::from_rows(&rows("a +x -d"), None);
        let looked = Shown {
            is_looked_through: true,
            ..OPEN_ALL
        };
        assert_eq!(shown(&order.items(looked, None)), "a + x | d ?");
        let closed = Shown {
            others: false,
            done: false,
            ..looked
        };
        assert_eq!(shown(&order.items(closed, None)), "a + | ?");
        assert_eq!(
            shown(&Order::default().items(
                Shown {
                    has_others: false,
                    ..looked
                },
                None
            )),
            "?"
        );
    }

    #[test]
    fn the_heads_say_how_many_of_them_match() {
        assert_eq!(by_others(Some(4), 77), "4 of 77 by others");
        assert_eq!(by_others(Some(1), 1), "1 of 1 by others");
        assert_eq!(
            merged_or_closed(Some(2), (5, 4), Some(7)),
            "2 of 9 merged or closed"
        );
        assert_eq!(merged_or_closed(Some(2), (9, 0), None), "2 of 9 merged");
        assert_eq!(merged_or_closed(None, (0, 9), None), "9 closed");
    }

    #[test]
    fn a_row_is_called_by_its_branch() {
        let of = |change: fn(&mut WorkRow, &mut ListedWork)| {
            let mut row = row(work("b"));
            let mut git = work("b");
            change(&mut row, &mut git);
            row.git = Some(git);
            let words = Words::from(&row);
            assert_eq!(words.label(), "b");
            let first = words.first();
            assert!(first.place.is_some() && words.second().place.is_none());
            [first.whole(), words.second().whole(), words.told("now")]
        };
        let lines = "39 added, 18 removed, now";
        assert_eq!(
            of(|_, _| {}),
            ["b", "Title of b", &format!("Title of b, {lines}")]
        );
        let none = ["b", "no commit yet", &format!("no commit yet, {lines}")];
        let no_commit = of(|_, git| {
            git.title = None;
            git.has_commits = false;
        });
        assert_eq!(no_commit, none);
        fn changed(git: &mut ListedWork) {
            git.title = None;
            git.has_commits = false;
            git.has_changes = true;
        }
        let words = "uncommitted changes";
        let mut git = work("b");
        changed(&mut git);
        git.is_default = true;
        assert_eq!(Words::from(&git).whole_second(), words);
        let of_default = of(|_, git| {
            changed(git);
            git.is_default = true;
        });
        assert_eq!(
            of_default,
            ["b", "uncommitted", &format!("{words}, {lines}")]
        );
        let of_none = of(|_, git| {
            changed(git);
            git.name = WorkName::Commit("12".into());
        });
        let told = format!("no branch, {words}, {lines}");
        assert_eq!(of_none, ["b no branch", "uncommitted", &told]);
        let of_empty = of(|_, git| {
            git.title = None;
            git.has_commits = false;
            git.is_default = true;
        });
        assert_eq!(of_empty, ["b", "", lines]);
        let merges = ["b", "only merges", &format!("only merges, {lines}")];
        assert_eq!(of(|_, git| git.title = None), merges);
        // A commit without words.
        assert_eq!(of(|_, git| git.title = Some(" ".into())), ["b", "", lines]);
        let of_all = of(|_, git| {
            git.name = WorkName::Commit("12".into());
            git.stands_on.base = ReviewBase::Named("refs/heads/panel".into());
            git.stands_on.short = "panel".into();
            git.is_merged = true;
            git.is_this_windows = true;
            git.lines = None;
        });
        let told = "no branch, on panel, Title of b, merged, This window, now";
        assert_eq!(of_all, ["b no branch on panel", "Title of b", told]);
        let at_a_remote = of(|_, git| {
            git.stands_on.base =
                ReviewBase::Named("refs/remotes/origin/panel".into());
            git.stands_on.short = "panel".into();
        });
        let told = format!("on panel, Title of b, {lines}");
        assert_eq!(at_a_remote, ["b on panel", "Title of b", &told]);
        let on_a_commit = of(|_, git| {
            git.stands_on.base = ReviewBase::Named("0123456789".into());
            git.stands_on.short = "0123456".into();
        });
        assert_eq!(on_a_commit[0], "b");
        let is_made = of(|row, _| row.makes_worktree = true);
        let making = "Making a worktree...";
        assert_eq!(is_made, ["b", making, &format!("{making}, {lines}")]);
    }

    fn pull_request() -> PullRequestOfRow {
        PullRequestOfRow {
            of: PullRequest {
                number: 12,
                url: String::new(),
                title: "Its title".to_string(),
                state: PullRequestState::Open,
                is_draft: false,
                author: Some("ann".to_string()),
                head: "its\u{202e}/head".to_string(),
                head_commit: String::new(),
                head_repository: None,
                head_owner: None,
                base: "base".to_string(),
                base_commit: String::new(),
                is_from_another: false,
                lines: Some(ChangedLines {
                    added: 1,
                    removed: 2,
                }),
                updated: 0,
                checks: Checks::default(),
                asks_review: false,
                is_reviewed: false,
            },
            is_own: true,
            is_on_another: false,
            not_pushed: Some(0),
            branch: None,
            is_checked_out: false,
        }
    }

    #[test]
    fn a_row_with_a_pull_request_begins_with_that() {
        let of = |git: Option<ListedWork>, change: fn(&mut PullRequestOfRow)| {
            let mut pr = pull_request();
            change(&mut pr);
            let words = Words::from(&WorkRow {
                id: id("any"),
                git,
                pull_request: Some(pr),
                makes_worktree: false,
                is_others: false,
                has_changed: false,
                is_reviewed: false,
            });
            assert_eq!(words.label(), "Pull request 12, Its title");
            let first = words.first();
            assert_eq!((first.whole().as_str(), first.place), ("Its title", None));
            let under = words.second();
            assert_eq!(under.place, Some(words.place));
            let after = words.after().map(Into::into);
            let under = std::iter::once(under.whole()).chain(after);
            (under.collect::<Vec<_>>().join(" "), words.told("now"))
        };
        let both = |shown: &str, told: &str| (shown.to_string(), told.to_string());
        let mut git = work("b");
        let lines = "39 added, 18 removed, now";
        let plain = of(Some(git.clone()), |_| {});
        assert_eq!(
            plain,
            both("b", &format!("b, {lines}")),
            "the branch's lines"
        );
        git.title = None;
        assert_eq!(of(Some(git.clone()), |_| {}), plain, "without a commit");
        let draft = of(Some(git.clone()), |pr| {
            pr.of.is_draft = true;
            pr.of.checks.running = 1;
            pr.not_pushed = Some(2);
        });
        let told =
            format!("draft, Checks running, 2 commits not pushed, b, {lines}");
        assert_eq!(draft, both("b draft", &told));
        let theirs = of(Some(git.clone()), |pr| pr.is_own = false);
        assert_eq!(theirs, both("by ann", &format!("by ann, b, {lines}")));
        git.is_merged = true;
        git.is_this_windows = true;
        let merged = of(Some(git), |pr| {
            pr.of.state = PullRequestState::Merged;
            pr.of.is_draft = true;
            pr.of.checks.passed = 1;
        });
        let told = format!("merged, b, This window, {lines}");
        assert_eq!(merged, both("b here", &told), "its icon says merged");
        let alone = of(None, |pr| {
            pr.is_on_another = true;
            pr.of.checks.passed = 3;
        });
        let told = "Checks passed, its/head, on base, pull request only, \
                    1 added, 2 removed, now";
        assert_eq!(alone, both("its/head on base", told));
        let theirs = of(None, |pr| {
            pr.is_on_another = true;
            pr.is_own = false;
        });
        let told = "by ann, its/head, on base, pull request only, 1 added, \
                    2 removed, now";
        assert_eq!(theirs, both("by ann", told));
    }

    #[test]
    fn a_pull_request_shows_who_has_made_it_and_its_branch_if_both_match() {
        let mut row = row(work("elsewhere"));
        let mut pr = pull_request();
        pr.of.author = Some("me".to_string());
        for is_own in [true, false] {
            pr.is_own = is_own;
            row.pull_request = Some(pr.clone());
            let second = |text: &str| {
                let query = Query::from_text(text).unwrap();
                let line = Words::from(&row).searched_for(&query).second();
                let lit = line.marks.iter().map(|mark| &line.text[mark.clone()]);
                let lit = lit.collect::<Vec<_>>().join(" ");
                (line.text.clone(), lit)
            };
            let of = |text: &str, lit: &str| (text.to_string(), lit.to_string());
            assert_eq!(second("me else"), of("me:elsewhere", "me else"));
            assert_eq!(second("me"), of("by me", "me"));
        }
    }

    #[test]
    fn the_key_of_find_goes_to_the_field_with_caps_lock_on() {
        let of_find = match cfg!(target_os = "macos") {
            true => Modifiers::META,
            false => Modifiers::CONTROL,
        };
        for (letter, more, is_it) in [
            ("f", Modifiers::empty(), true),
            ("F", Modifiers::empty(), true),
            ("F", Modifiers::SHIFT, false),
        ] {
            let key = Key::Character(letter.into());
            assert_eq!(goes_to_the_field(&key, of_find | more), is_it, "{letter}");
        }
    }

    #[test]
    fn a_row_with_a_pull_request_says_that_its_worktree_is_made() {
        let mut row = row(work("b"));
        let mut pr = pull_request();
        pr.is_own = false;
        row.pull_request = Some(pr);
        let told = |row: &WorkRow| {
            let words = Words::from(row);
            (words.whole_second(), words.told("now"))
        };
        let lines = "39 added, 18 removed, now";
        // The branch of another person's is nowhere else.
        let all = ("by ann b".to_string(), format!("by ann, b, {lines}"));
        assert_eq!(told(&row), all);
        row.makes_worktree = true;
        let making = "Making a worktree...";
        let all = (making.to_string(), format!("by ann, b, {making}, {lines}"));
        assert_eq!(told(&row), all);
    }

    #[test]
    fn the_place_of_a_branch_has_a_sign() {
        let mut row = row(work("b"));
        assert_eq!(Words::from(&row).place, Place::Branch);
        row.git.as_mut().unwrap().worktree = Some("/b".into());
        row.pull_request = Some(pull_request());
        assert_eq!(Words::from(&row).place, Place::Worktree);
        row.git = None;
        assert_eq!(Words::from(&row).place, Place::NotHere);
        // Git lists no branch without commits of its own.
        row.pull_request.as_mut().unwrap().branch = Some("mine".to_string());
        let words = Words::from(&row);
        assert_eq!(words.place, Place::Branch);
        assert_eq!(words.second().text, "mine");
        assert!(!words.told("now").contains("pull request only"));
        row.pull_request.as_mut().unwrap().is_checked_out = true;
        assert_eq!(Words::from(&row).place, Place::Worktree);
    }

    #[test]
    fn the_checks_have_failed_as_soon_as_one_has() {
        let of = |[failed, cancelled, running, passed]: [usize; 4], state| {
            let mut pr = pull_request();
            pr.not_pushed = None;
            pr.of.checks = Checks {
                failed,
                cancelled,
                running,
                passed,
            };
            pr.of.state = state;
            let words = PrWords::from(&pr);
            let icon = words.checks.map(|checks| checks.sign().0);
            Some((icon?, words.of_checks()?))
        };
        let open = PullRequestState::Open;
        let said = |icon, words: &str| Some((icon, words.to_string()));
        let failed = LapceIcons::CHECKS_FAILED;
        assert_eq!(of([0, 0, 0, 0], open), None);
        let passed = said(LapceIcons::CHECKS_PASSED, "Checks passed");
        assert_eq!(of([0, 0, 0, 5], open), passed);
        let running = said(LapceIcons::CHECKS_RUNNING, "Checks running");
        assert_eq!(of([0, 0, 1, 5], open), running);
        assert_eq!(of([1, 0, 1, 5], open), said(failed, "Checks failed"));
        let not_passed = said(failed, "Checks not passed, 1 cancelled");
        assert_eq!(of([0, 1, 1, 5], open), not_passed);
        let both = said(failed, "Checks failed, 2 cancelled");
        assert_eq!(of([1, 2, 0, 5], open), both);
        assert_eq!(of([1, 0, 0, 0], PullRequestState::Closed), None);
    }

    #[test]
    fn a_narrow_panel_leaves_out_the_lines_and_then_the_name_after_on() {
        let mut work = work("review");
        work.stands_on.base = ReviewBase::Named("refs/heads/panel".into());
        work.stands_on.short = "panel".into();
        let mut row = row(work);
        row.pull_request = Some(pull_request());
        let words = Words::from(&row);
        // Ten points for each letter.
        let width = |text: &str| text.len() as f64 * 10.0;
        let fits = |panel| {
            let fits =
                Fits::from_words(&words, "2d", 13.0, 13.0, panel, width, width);
            (fits.second.on.is_some(), fits.time)
        };
        // 65 at the sides, 60, 85, and 72 of the counts.
        assert_eq!(fits(282.0), (true, true));
        assert_eq!(fits(281.0), (false, true));
        assert_eq!(fits(229.0), (false, true));
        assert_eq!(fits(228.0), (true, false), "in the place of the lines");
        assert_eq!(fits(210.0), (true, false));
        assert_eq!(fits(209.0), (false, false));
    }

    #[test]
    fn the_front_of_a_branch_goes_after_what_it_stands_on() {
        let mut work = work("feature/login/ui");
        work.stands_on.base = ReviewBase::Named("refs/heads/a".into());
        work.stands_on.short = "a".into();
        work.lines = None;
        let width = |text: &str| text.len() as f64 * 10.0;
        let mut row = row(work);
        let fits = |row: &WorkRow, panel| {
            Fits::from_words(
                &Words::from(row),
                "2d",
                13.0,
                13.0,
                panel,
                width,
                width,
            )
        };
        let both = |line: Line| (line.text, line.on.is_some());
        let named = |branch: &str, on| (branch.to_string(), on);
        // 48 at the sides, 25 of the time, 160 and 45.
        let first = |panel| {
            let fits = fits(&row, panel);
            assert_eq!(fits.second.text, "Title of feature/login/ui");
            both(fits.first)
        };
        assert_eq!(first(278.0), named("feature/login/ui", true));
        assert_eq!(first(277.0), named("feature/login/ui", false));
        assert_eq!(first(233.0), named("feature/login/ui", false));
        assert_eq!(first(232.0), named("login/ui", false));
        assert_eq!(first(127.0), named("ui", false), "without the time");
        // 95 for "no branch".
        let mut without = row.clone();
        without.git.as_mut().unwrap().name = WorkName::Commit("12".into());
        let first = |panel| both(fits(&without, panel).first);
        assert_eq!(first(373.0), named("feature/login/ui", true));
        assert_eq!(first(372.0), named("feature/login/ui", false));
        assert_eq!(first(327.0), named("login/ui", false));

        // 65 at the sides.
        row.pull_request = Some(pull_request());
        let second = |panel| {
            let fits = fits(&row, panel);
            assert_eq!(both(fits.first), named("Its title", false));
            both(fits.second)
        };
        assert_eq!(second(270.0), named("feature/login/ui", true));
        assert_eq!(second(269.0), named("feature/login/ui", false));
        assert_eq!(second(224.0), named("login/ui", false));
        assert_eq!(second(144.0), named("ui", false));
    }

    #[test]
    fn the_dot_takes_its_room_from_the_name() {
        let mut work = work("feature/login/ui");
        work.lines = None;
        let mut row = row(work);
        let width = |text: &str| text.len() as f64 * 10.0;
        let first = |row: &WorkRow, panel| {
            let words = Words::from(row);
            Fits::from_words(&words, "2d", 13.0, 13.0, panel, width, width)
                .first
                .text
        };
        assert_eq!(first(&row, 233.0), "feature/login/ui");
        row.has_changed = true;
        // 48 at the sides, 39 of the dot and the time, and 160.
        assert_eq!(first(&row, 247.0), "feature/login/ui");
        assert_eq!(first(&row, 246.0), "login/ui");
        // 15 of the dot alone.
        assert_eq!(first(&row, 223.0), "feature/login/ui");
        assert_eq!(first(&row, 222.0), "login/ui");
    }

    #[test]
    fn the_words_go_before_a_name_is_left_without_room_and_the_box_stays() {
        let mut work = work("feature/login/ui");
        work.stands_on.base = ReviewBase::Named("refs/heads/a".into());
        work.stands_on.short = "a".into();
        work.is_this_windows = true;
        let mut row = row(work);
        let mut pr = pull_request();
        pr.of.is_draft = true;
        row.pull_request = Some(pr);
        row.is_reviewed = true;
        let width = |text: &str| text.len() as f64 * 10.0;
        let fits = |panel| {
            let words = Words::from(&row);
            let fits =
                Fits::from_words(&words, "2d", 13.0, 13.0, panel, width, width);
            (fits.second.on.is_some(), fits.after)
        };
        let both = vec!["draft", "here"];
        // 65 at the sides, 57 and 47 of the words, 21 of the box, 72 of the lines, 160 and 45.
        assert_eq!(fits(467.0), (true, both.clone()));
        assert_eq!(fits(466.0), (false, both.clone()));
        assert_eq!(fits(302.0), (false, both.clone()));
        assert_eq!(fits(301.0), (false, vec!["here"]));
        assert_eq!(fits(245.0), (false, vec!["here"]));
        assert_eq!(fits(244.0), (false, vec![]));
        // Without the lines, and 20 of the box.
        assert_eq!(fits(228.0), (false, vec!["here"]));

        // A short name keeps what it needs, and what it stands on does not come back.
        let mut short = row.clone();
        short.git.as_mut().unwrap().short = "ui".into();
        let fits = |panel| {
            let words = Words::from(&short);
            let fits =
                Fits::from_words(&words, "2d", 13.0, 13.0, panel, width, width);
            (fits.second.on.is_some(), fits.after)
        };
        assert_eq!(fits(282.0), (false, both));
        assert_eq!(fits(281.0), (false, vec!["here"]));
    }

    /// The end of a title is cut by its label.
    #[test]
    fn the_front_of_a_title_goes_where_it_hides_what_matches() {
        let mut row = row(work("b"));
        let mut pull_request = pull_request();
        pull_request.of.title = "Its title is cut".to_string();
        row.pull_request = Some(pull_request);
        let first = |text: &str, panel| {
            let words =
                Words::from(&row).searched_for(&Query::from_text(text).unwrap());
            let width = |text: &str| text.len() as f64 * 10.0;
            Fits::from_words(&words, "2d", 13.0, 13.0, panel, width, width)
                .first
                .text
        };
        // 48 at the sides, 35 of the number, 25 of the time and 160.
        assert_eq!(first("cut", 268.0), "Its title is cut");
        assert_eq!(first("cut", 267.0), "...title is cut");
        assert_eq!(first("title", 227.0), "Its title is cut");
    }

    #[test]
    fn a_branch_keeps_its_front_where_that_is_what_matches() {
        let row = row(work("panels/tabs/keep-their-height"));
        let first = |text: &str| {
            let words =
                Words::from(&row).searched_for(&Query::from_text(text).unwrap());
            let width = |text: &str| text.len() as f64 * 10.0;
            Fits::from_words(&words, "2d", 13.0, 13.0, 240.0, width, width).first
        };
        let at_end = first("height");
        assert!(at_end.text.ends_with("height"), "{at_end:?}");
        assert!(!at_end.text.contains("panels"), "it is cut: {at_end:?}");
        assert_eq!(&at_end.text[at_end.marks[0].clone()], "height");
        let at_front = first("panels");
        assert!(at_front.text.starts_with("panels"), "{at_front:?}");
        assert_eq!(&at_front.text[at_front.marks[0].clone()], "panels");
    }

    #[test]
    fn the_date_has_the_year() {
        let time = Local.with_ymd_and_hms(2024, 3, 9, 14, 2, 0).unwrap();
        assert_eq!(date(time.timestamp()), "9 Mar 2024, 14:02");
    }

    #[test]
    fn the_time_is_in_the_largest_unit_that_has_one() {
        let hour = 3600;
        for (seconds, shown, said) in [
            (-5, "now", "now"),
            (59, "now", "now"),
            (60, "1m", "1 minute ago"),
            (12 * 60, "12m", "12 minutes ago"),
            (hour - 1, "59m", "59 minutes ago"),
            (hour, "1h", "1 hour ago"),
            (24 * hour - 1, "23h", "23 hours ago"),
            (48 * hour, "2d", "2 days ago"),
            (30 * 24 * hour - 1, "29d", "29 days ago"),
            (30 * 24 * hour, "1mo", "1 month ago"),
            (90 * 24 * hour, "3mo", "3 months ago"),
            (365 * 24 * hour - 1, "12mo", "12 months ago"),
            (365 * 24 * hour, "1y", "1 year ago"),
            (800 * 24 * hour, "2y", "2 years ago"),
        ] {
            let ago = ago(seconds);
            assert_eq!((ago.0.as_str(), ago.1.as_str()), (shown, said));
        }
    }

    #[test]
    fn it_says_that_there_are_no_branches_only_once_it_is_told() {
        let repository = Ok("/repo/.git".into());
        let plain = |text: &str| Said::new(Kind::Plain, text);
        assert_eq!(in_place_of_list(true, None, true), Some(None));
        assert_eq!(in_place_of_list(true, Some(&repository), false), None);
        assert_eq!(
            in_place_of_list(true, Some(&repository), true),
            Some(Some(plain("No branches yet.").more(
                "A branch, a worktree or a pull request is listed here once it \
                 changes something."
            )))
        );
        assert_eq!(
            in_place_of_list(true, Some(&Err(ReviewError::NoRepository)), true),
            Some(Some(plain("This folder is not in a git repository.")))
        );
        assert_eq!(
            in_place_of_list(false, None, true),
            Some(Some(plain("No folder is open.")))
        );
    }
}
