//! The panel of all the work there is in the repository.

use std::{cell::Cell, ops::Range, rc::Rc, sync::Arc};

use floem::{
    IntoView, ParentView, View,
    accesskit::Role,
    event::{EventCallbackConfig, EventPropagation, Phases, listener},
    menu::Menu,
    reactive::{
        Effect, Memo, ReadSignal, RwSignal, SignalGet, SignalUpdate, SignalWith,
    },
    style::{CursorStyle, Style},
    ui_events::keyboard::{Key, Modifiers, NamedKey},
    views::{Decorators, Label, Scroll, Stack, Svg, VirtualStack, VirtualVector},
    window::Window,
};
use floem_store::Store;
use lapce_rpc::source_control::{
    ChangedLines, ListedWork, ReviewBase, ReviewError, WorkId, WorkName,
};

use super::{
    kind::PanelKind,
    review_view::{
        Counts, GAP, Kind, ListKey, Message, PADDING, RowParts, Said, counts_width,
        list_key, text_width,
    },
};
use crate::{
    all_work::WorkRow,
    app::tooltip_label,
    config::{LapceConfig, color::LapceColor, icon::LapceIcons},
    focus_target::focused_by_a_press,
    review::{Step, comment_list::bar_of_keys},
    short_name::end_that_fits,
    window_tab::{Focus, WindowTabData},
};

type Config = ReadSignal<Arc<LapceConfig>>;

/// Before the first icon of a row.
const EDGE: f64 = 4.0;
/// Between the icon at the start of a row and what comes after it.
const AFTER_ICON: f64 = 4.0;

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
                let is_empty = all_work.rows.is_empty();
                all_work.repository.with(|repository| {
                    in_place_of_list(is_folder_open, repository.as_ref(), is_empty)
                })
            })
        };
        let message = Message::new(move || in_place_of_list.get().flatten(), config)
            .into_view()
            .style(|s| s.padding(PADDING));
        let has_list = move || in_place_of_list.with(Option::is_none);
        let list = WorkList::new(tab).panel_width(width).into_view();
        let list_id = list.id();
        let is_focused = RwSignal::new(false);
        // The keys that come to the panel are the list's, also once there is one.
        Effect::new(move |_| {
            if has_list() && is_focused.get() {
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
                .apply_if(!has_list(), |s| s.hide())
        });
        Stack::new()
            .children((message, list))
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
            "A branch or a worktree is listed here once it changes something.",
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
    list: Vec<WorkId>,
    /// Those under the row that opens and closes.
    merged: Vec<WorkId>,
}

impl Order {
    /// The work of the window stands in the list, merged or not.
    fn of(rows: &[WorkRow], own: Option<&WorkId>) -> Self {
        let mut order = Self::default();
        for row in rows {
            let Some(git) = &row.git else {
                continue;
            };
            match git.is_merged && own != Some(&row.id) {
                true => order.merged.push(row.id.clone()),
                false => order.list.push(row.id.clone()),
            }
        }
        order
    }

    /// The rows of `self` where they stood in `before`, and the new ones at the end.
    fn keep_places_of(self, before: &Order) -> Self {
        let has = |order: &Order, id: &WorkId| {
            order.list.contains(id) || order.merged.contains(id)
        };
        let stay = |of: &[WorkId]| {
            let stay = of.iter().filter(|id| has(&self, id));
            stay.cloned().collect::<Vec<_>>()
        };
        let mut order = Self {
            list: stay(&before.list),
            merged: stay(&before.merged),
        };
        let is_new = |id: &WorkId| !has(before, id);
        order.list.extend(self.list.into_iter().filter(is_new));
        order.merged.extend(self.merged.into_iter().filter(is_new));
        order
    }

    fn items(&self, is_open: bool, own: Option<&WorkId>) -> Rc<[Item]> {
        let work = |id: &WorkId| Item::Work(id.clone());
        let mut items: Vec<_> = self.list.iter().map(work).collect();
        if !is_open {
            // It became the window's while the order stood still.
            let own = self.merged.iter().filter(|id| Some(*id) == own);
            items.extend(own.map(work));
        }
        if !self.merged.is_empty() {
            items.push(Item::Merged);
        }
        if is_open {
            items.extend(self.merged.iter().map(work));
        }
        items.into()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Item {
    Work(WorkId),
    /// The row that opens and closes what is merged.
    Merged,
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

/// Where the keys are: at `wanted`, or where that was if it has gone, and before any was wanted at
/// the work of the window.
fn at(
    items: &[Item],
    before: Option<&(usize, Item)>,
    wanted: Option<&Item>,
    own: Option<&WorkId>,
) -> Option<(usize, Item)> {
    let place = |of: &Item| items.iter().position(|item| item == of);
    let last = items.len().checked_sub(1)?;
    let at = match wanted {
        Some(wanted) => place(wanted)
            .or_else(|| before.and_then(|(_, item)| place(item)))
            .or(before.map(|(at, _)| *at))
            .unwrap_or(0),
        None => own
            .and_then(|own| place(&Item::Work(own.clone())))
            .unwrap_or(0),
    }
    .min(last);
    Some((at, items[at].clone()))
}

#[derive(Clone)]
struct WorkList {
    tab: Rc<WindowTabData>,
    panel_width: RwSignal<f64>,
    /// Whether what is merged is listed.
    is_open: RwSignal<bool>,
    wanted: RwSignal<Option<Item>>,
    has_keys: RwSignal<bool>,
    /// Whether a key was used since the list has them. A panel that opens has them before the
    /// worktrees are told, which then go to their places.
    has_used_keys: RwSignal<bool>,
    /// Whether the pointer moved here and is here still.
    is_under_pointer: RwSignal<bool>,
}

impl WorkList {
    fn new(tab: Rc<WindowTabData>) -> Self {
        Self {
            tab,
            panel_width: RwSignal::new(f64::INFINITY),
            is_open: RwSignal::new(false),
            wanted: RwSignal::new(None),
            has_keys: RwSignal::new(false),
            has_used_keys: RwSignal::new(false),
            is_under_pointer: RwSignal::new(false),
        }
    }

    fn panel_width(mut self, width: RwSignal<f64>) -> Self {
        self.panel_width = width;
        self
    }

    fn work(&self, id: &WorkId) -> Option<ListedWork> {
        let git = self.tab.all_work.rows.by_key(id.clone()).git();
        git.try_get_untracked().flatten()
    }

    fn open(&self, id: &WorkId, in_new_window: bool) {
        if let Some(work) = self.work(id) {
            self.tab.open_work(&work, in_new_window);
        }
    }

    fn menu(&self, id: &WorkId) -> Menu {
        let work = self.work(id);
        let has_folder = work.as_ref().is_some_and(|work| work.worktree.is_some());
        let can_have_one = matches!(id, WorkId::Branch(_)) && work.is_some();
        let is_elsewhere = work.is_some_and(|work| !work.is_this_windows);
        let open = |in_new_window| {
            let (it, id) = (self.clone(), id.clone());
            move || it.open(&id, in_new_window)
        };
        Menu::new()
            .item("Open", |item| {
                let can_open = has_folder || can_have_one;
                item.enabled(can_open).action(open(false))
            })
            .item("Open in New Window", |item| {
                item.enabled(has_folder && is_elsewhere).action(open(true))
            })
    }

    fn toggle(&self) {
        self.is_open.update(|is_open| *is_open = !*is_open);
    }

    fn key(
        &self,
        key: &Key,
        modifiers: Modifiers,
        had_g: &Cell<bool>,
        items: &[Item],
        now: Option<(usize, Item)>,
    ) -> EventPropagation {
        let Some((at, item)) = now else {
            return EventPropagation::Continue;
        };
        let go = |to: usize| self.wanted.set(items.get(to).cloned());
        let arrow = match key {
            Key::Named(NamedKey::ArrowLeft) => Some(false),
            Key::Named(NamedKey::ArrowRight) => Some(true),
            _ => None,
        };
        if let Some(opens) = arrow.filter(|_| modifiers.is_empty()) {
            let merged = items.iter().position(|item| *item == Item::Merged);
            match merged {
                Some(merged) if at == merged => self.is_open.set(opens),
                Some(merged) if at > merged && !opens => go(merged),
                _ => return EventPropagation::Continue,
            }
            return EventPropagation::Stop;
        }
        match list_key(key, modifiers, had_g) {
            ListKey::Step(Step::Next) => go((at + 1).min(items.len() - 1)),
            ListKey::Step(Step::Previous) => go(at.saturating_sub(1)),
            ListKey::End { is_first: true } => go(0),
            ListKey::End { is_first: false } => go(items.len() - 1),
            ListKey::Enter => {
                go(at);
                match &item {
                    Item::Work(id) => self.open(id, false),
                    Item::Merged => self.toggle(),
                }
            }
            ListKey::Waits => {}
            ListKey::Other => return EventPropagation::Continue,
        }
        EventPropagation::Stop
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
        let own = Memo::new(move |_| {
            rows.with(|rows| {
                let is_own = |row: &&WorkRow| {
                    row.git.as_ref().is_some_and(|git| git.is_this_windows)
                };
                rows.iter().find(is_own).map(|row| row.id.clone())
            })
        });
        let order = Memo::new(move |before: Option<&Order>| {
            let now = rows.with(|rows| Order::of(rows, own.get().as_ref()));
            match before.filter(|_| has_used_keys.get() || under.get()) {
                Some(before) => now.keep_places_of(before),
                None => now,
            }
        });
        let is_open = self.is_open;
        let items = Memo::new(move |_| {
            let own = own.get();
            order.with(|order| order.items(is_open.get(), own.as_ref()))
        });
        let merged = Memo::new(move |_| {
            let merged = order.with(|order| order.merged.len());
            let is_open = is_open.get();
            let own = own.get();
            // The window's stands in the list while the row is closed.
            let is_out = |order: &Order| {
                let is_it = |id| Some(id) == own.as_ref();
                !is_open && order.merged.iter().any(is_it)
            };
            merged - usize::from(order.with(is_out))
        });
        let wanted = self.wanted;
        let at = Memo::new(move |before: Option<&Option<(usize, Item)>>| {
            let (wanted, own) = (wanted.get(), own.get());
            let before = before.and_then(Option::as_ref);
            items.with(|items| at(items, before, wanted.as_ref(), own.as_ref()))
        });
        let is_at = move |item: &Item| {
            has_keys.get()
                && at.with(|at| at.as_ref().is_some_and(|(_, at)| at == item))
        };
        let row = {
            let it = self.clone();
            move |item: Item| match &item {
                Item::Merged => {
                    let it = it.clone();
                    let of_it = item.clone();
                    MergedRow::new(move || merged.get(), config)
                        .open(move || is_open.get())
                        .has_keys(move || is_at(&item))
                        .on_press(move || {
                            it.wanted.set(Some(of_it.clone()));
                            it.toggle();
                        })
                        .into_view()
                        .style(move |s| s.height(line_height.get() as f32))
                }
                Item::Work(id) => {
                    let id = id.clone();
                    let [of_open, of_own, of_merged] =
                        [id.clone(), id.clone(), id.clone()];
                    let (it, of_menu) = (it.clone(), (it.clone(), id.clone()));
                    WorkRowView::new(id, rows, it.tab.all_work.now, config)
                        .panel_width(it.panel_width)
                        .selected(move || {
                            own.with(|own| own.as_ref() == Some(&of_own))
                        })
                        .under_merged(move || {
                            let is_under =
                                |order: &Order| order.merged.contains(&of_merged);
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
        let list = VirtualStack::full(move || Items(items.get()), Item::clone, row)
            .item_size_fn(move |item| match item {
                Item::Work(_) => row_height(&config.get()),
                Item::Merged => line_height.get(),
            })
            .scroll_to_item(move || {
                let at = at.get().filter(|_| has_keys.get());
                at.map(|(at, _)| at)
            })
            .style(|s| s.flex_col().width_full());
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
                let items = items.get_untracked();
                let at = at.get_untracked();
                self.key(&key.key, key.modifiers, &had_g, &items, at)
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

/// How many are merged, which opens and closes them.
struct MergedRow {
    count: Rc<dyn Fn() -> usize>,
    is_open: Rc<dyn Fn() -> bool>,
    has_keys: Box<dyn Fn() -> bool>,
    on_press: Box<dyn Fn()>,
    config: Config,
}

impl MergedRow {
    fn new(count: impl Fn() -> usize + 'static, config: Config) -> Self {
        Self {
            count: Rc::new(count),
            is_open: Rc::new(|| false),
            has_keys: Box::new(|| false),
            on_press: Box::new(|| {}),
            config,
        }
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

impl IntoView for MergedRow {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self {
            count,
            is_open,
            has_keys,
            on_press,
            config,
        } = self;
        let words = move || format!("{} merged", count());
        let (label, chevron) = (words.clone(), is_open.clone());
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
                Label::new(label).style(|s| s.min_width(0.0).text_ellipsis()),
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

/// What a row says, but for its time.
#[derive(Clone, Debug, Default, PartialEq)]
struct Words {
    first: String,
    /// Under the first line, unless that is it.
    branch: Option<String>,
    has_no_branch: bool,
    has_worktree: bool,
    /// The branch that it stands on.
    on: Option<String>,
    is_merged: bool,
    /// Not where the row that it is under says it.
    shows_merged: bool,
    is_here: bool,
    lines: Option<ChangedLines>,
}

impl Words {
    fn of(work: &ListedWork) -> Self {
        let ListedWork {
            title,
            short,
            stands_on,
            ..
        } = work;
        let title = title.clone().filter(|title| !title.trim().is_empty());
        let is_on_a_branch = matches!(
            &stands_on.base,
            ReviewBase::Named(name) if name.starts_with("refs/heads/")
        );
        Self {
            branch: title.is_some().then(|| short.clone()),
            first: title.unwrap_or_else(|| short.clone()),
            has_no_branch: matches!(work.name, WorkName::Commit(_)),
            has_worktree: work.worktree.is_some(),
            on: is_on_a_branch.then(|| stands_on.short.clone()),
            is_merged: work.is_merged,
            shows_merged: work.is_merged,
            is_here: work.is_this_windows,
            lines: work.lines,
        }
    }

    /// Those of a branch while git makes a worktree of it.
    fn while_made(self) -> Self {
        Self {
            branch: Some("Making a worktree...".to_string()),
            on: None,
            ..self
        }
    }

    /// After the branch and what it stands on.
    fn after(&self) -> impl Iterator<Item = &'static str> {
        [(self.shows_merged, "merged"), (self.is_here, "here")]
            .into_iter()
            .filter_map(|(is, word)| is.then_some(word))
    }

    /// For a screen reader, after the first line.
    fn told(&self, ago: &str) -> String {
        let mut parts: Vec<String> = self.branch.iter().cloned().collect();
        if self.has_no_branch {
            parts.push("no branch".to_string());
        }
        parts.extend(self.on.as_ref().map(|on| format!("on {on}")));
        if self.is_merged {
            parts.push("merged".to_string());
        }
        if self.is_here {
            parts.push("This window".to_string());
        }
        parts.extend(self.lines.map(|lines| {
            format!("{} added, {} removed", lines.added, lines.removed)
        }));
        parts.push(ago.to_string());
        parts.join(", ")
    }
}

/// What of a row there is room for.
#[derive(Clone, Debug, PartialEq)]
struct Fits {
    first: String,
    branch: String,
    on: bool,
    /// The time of the first line too.
    lines: bool,
}

impl Fits {
    fn of(
        words: &Words,
        time: &str,
        icon: f64,
        panel: f64,
        width: impl Fn(&str) -> f64,
    ) -> Self {
        let lines = panel >= RowParts::LEAST_FOR_COUNTS;
        let beside = |text: &str| GAP + width(text);
        let icon = icon + AFTER_ICON;
        let all = panel - EDGE - PADDING;
        let of_time = if lines { beside(time) } else { 0.0 };
        let first = match words.branch {
            // The title of a pull request or a commit.
            Some(_) => &words.first,
            None => {
                let room = all - icon - of_time;
                end_that_fits(&words.first, room, &width)
            }
        };
        let branch = words.branch.as_deref().unwrap_or_default();
        let no_branch = words.has_no_branch.then(|| beside("no branch"));
        let counts = words.lines.filter(|_| lines);
        let taken = 3.0 * icon
            + no_branch.unwrap_or(0.0)
            + words.after().map(beside).sum::<f64>()
            + counts.map_or(0.0, |counts| counts_width(&counts, &width));
        let room = all - taken;
        let of_branch = if branch.is_empty() {
            0.0
        } else {
            width(branch)
        };
        let on = words.on.as_ref().map(|on| beside(&format!("on {on}")));
        Self {
            first: first.to_string(),
            branch: end_that_fits(branch, room, &width).to_string(),
            on: on.is_some_and(|on| of_branch + on <= room),
            lines,
        }
    }
}

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// How long ago, as it is shown and as it is said.
fn ago(seconds: i64) -> (String, String) {
    let (count, letter, word) = match seconds {
        ..MINUTE => return ("now".to_string(), "now".to_string()),
        MINUTE..HOUR => (seconds / MINUTE, 'm', "minute"),
        HOUR..DAY => (seconds / HOUR, 'h', "hour"),
        _ => (seconds / DAY, 'd', "day"),
    };
    let s = if count == 1 { "" } else { "s" };
    (format!("{count}{letter}"), format!("{count} {word}{s} ago"))
}

/// One piece of work in two lines.
struct WorkRowView {
    id: WorkId,
    rows: Store<Vec<WorkRow>>,
    now: RwSignal<i64>,
    panel_width: RwSignal<f64>,
    selected: Rc<dyn Fn() -> bool>,
    is_under_merged: Box<dyn Fn() -> bool>,
    has_keys: Box<dyn Fn() -> bool>,
    on_open: Box<dyn Fn()>,
    on_menu: Box<dyn Fn()>,
    config: Config,
}

impl WorkRowView {
    fn new(
        id: WorkId,
        rows: Store<Vec<WorkRow>>,
        now: RwSignal<i64>,
        config: Config,
    ) -> Self {
        Self {
            id,
            rows,
            now,
            panel_width: RwSignal::new(f64::INFINITY),
            selected: Rc::new(|| false),
            is_under_merged: Box::new(|| false),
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

    /// Whether it is listed under the row that says how many are merged.
    fn under_merged(mut self, is_under: impl Fn() -> bool + 'static) -> Self {
        self.is_under_merged = Box::new(is_under);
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
            panel_width,
            selected,
            is_under_merged,
            has_keys,
            on_open,
            on_menu,
            config,
        } = self;
        let [of_words, of_time] = [rows.by_key(id.clone()), rows.by_key(id)];
        // The row is drawn once more after its work has gone.
        let (git, makes) = (of_words.git(), of_words.makes_worktree());
        let words = Memo::new(move |_| {
            let words = git.try_with(|git| git?.as_ref().map(Words::of));
            let mut words = words.unwrap_or_default();
            if makes.try_get() == Some(true) {
                words = words.while_made();
            }
            words.shows_merged &= !is_under_merged();
            words
        });
        let git = of_time.git();
        let time = Memo::new(move |_| {
            let changed = git.try_with(|git| Some(git?.as_ref()?.changed));
            ago(changed.map_or(0, |changed| now.get() - changed))
        });
        let fits = Memo::new(move |_| {
            let config = config.get();
            let icon = config.ui.icon_size() as f64;
            let panel = panel_width.get();
            let width = |text: &str| text_width(text, &config);
            time.with(|(time, _)| {
                words.with(|words| Fits::of(words, time, icon, panel, width))
            })
        });
        let dim = move |s: Style| {
            s.color(config.get().color(LapceColor::PANEL_FOREGROUND_DIM))
        };
        let first = Label::new(move || fits.with(|fits| fits.first.clone()))
            .style(|s| s.width_full().text_ellipsis());
        let first = tooltip_label(config, first, move || {
            words.with_untracked(|words| words.first.clone())
        })
        .style(|s| s.flex_grow(1.0f32).flex_basis(0.0).min_width(0.0));
        let first_line = Stack::horizontal()
            .children((
                first,
                Label::new(move || time.with(|(shown, _)| shown.clone())).style(
                    move |s| {
                        dim(s)
                            .margin_left(GAP)
                            .flex_shrink(0.0f32)
                            .apply_if(!fits.with(|fits| fits.lines), |s| s.hide())
                    },
                ),
            ))
            .style(move |s| {
                let config = config.get();
                // The room of a sign.
                let icon = config.ui.icon_size() as f64;
                s.width_full()
                    .height(line_height(&config))
                    .items_center()
                    .padding_left(icon + AFTER_ICON)
            });
        let word = move |of: fn(&Words) -> Option<String>| {
            let text = Memo::new(move |_| words.with(of));
            Label::new(move || text.get().unwrap_or_default()).style(move |s| {
                s.flex_shrink(0.0f32)
                    .apply_if(text.with(Option::is_none), |s| s.hide())
            })
        };
        let is_named = move || words.with(|words| words.branch.is_some());
        let branch = Label::new(move || fits.with(|fits| fits.branch.clone()))
            .style(|s| s.width_full().text_ellipsis());
        let branch = tooltip_label(config, branch, move || {
            words.with_untracked(|words| {
                let branch = words.branch.clone().unwrap_or_default();
                match &words.on {
                    Some(on) => format!("{branch} on {on}"),
                    None => branch,
                }
            })
        })
        .style(move |s| s.min_width(0.0).apply_if(!is_named(), |s| s.hide()));
        let has_worktree = move || words.with(|words| words.has_worktree);
        // The gap is only between those that are shown.
        let of_words = Stack::horizontal()
            .children((
                branch,
                word(|words| words.has_no_branch.then(|| "no branch".to_string()))
                    .style(dim),
                word(|words| words.on.as_ref().map(|on| format!("on {on}"))).style(
                    move |s| {
                        dim(s).apply_if(!fits.with(|fits| fits.on), |s| s.hide())
                    },
                ),
                word(|words| words.shows_merged.then(|| "merged".to_string())),
            ))
            .style(|s| {
                s.items_center()
                    .column_gap(GAP)
                    .flex_grow(1.0f32)
                    .flex_basis(0.0)
                    .min_width(0.0)
            });
        let second_line = Stack::horizontal()
            .children((
                Svg::new(move || {
                    config.get().ui_svg(match has_worktree() {
                        true => LapceIcons::WORKTREE,
                        false => LapceIcons::BRANCH,
                    })
                })
                .style(move |s| {
                    icon_style(s, &config.get(), LapceColor::PANEL_FOREGROUND)
                }),
                of_words,
                word(|words| words.is_here.then(|| "here".to_string()))
                    .style(|s| s.margin_left(GAP)),
                Counts::new(
                    move || {
                        let lines = words.with(|words| words.lines);
                        lines.filter(|_| fits.with(|fits| fits.lines))
                    },
                    config,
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
                node.set_label(words.with(|words| words.first.clone()));
                let told = time.with(|(_, ago)| words.with(|words| words.told(ago)));
                node.set_description(told);
                node.set_selected(selected());
            })
            .style(move |s| {
                row_style(s, &config.get(), is_filled()).justify_center()
            })
    }
}

#[cfg(test)]
mod tests {
    use lapce_rpc::source_control::{
        ChangedLines, ListedWork, ReviewBase, ReviewError, StandsOn, WorkId,
        WorkName,
    };

    use super::{Fits, Item, Order, Words, ago, at, in_place_of_list};
    use crate::{
        all_work::WorkRow,
        panel::review_view::{Kind, Said},
    };

    fn id(name: &str) -> WorkId {
        WorkId::Branch(format!("refs/heads/{name}"))
    }

    fn work(name: &str) -> ListedWork {
        ListedWork {
            id: id(name),
            name: WorkName::Branch(format!("refs/heads/{name}")),
            short: name.to_string(),
            worktree: None,
            is_this_windows: false,
            title: Some(format!("Title of {name}")),
            stands_on: StandsOn {
                base: ReviewBase::Automatic,
                short: "main".to_string(),
                commit: None,
            },
            changed: 0,
            is_merged: false,
            lines: Some(ChangedLines {
                added: 39,
                removed: 18,
            }),
        }
    }

    /// Rows by name, those with "-" before it merged.
    fn rows(names: &str) -> Vec<WorkRow> {
        let row = |name: &str| {
            let is_merged = name.starts_with('-');
            let mut git = work(name.trim_start_matches('-'));
            git.is_merged = is_merged;
            WorkRow {
                id: git.id.clone(),
                git: Some(git),
                makes_worktree: false,
            }
        };
        names.split_whitespace().map(row).collect()
    }

    fn name(id: &WorkId) -> &str {
        match id {
            WorkId::Branch(name) => name.rsplit('/').next().unwrap(),
            WorkId::Worktree(_) => unreachable!(),
        }
    }

    fn shown(items: &[Item]) -> String {
        let name = |item: &Item| match item {
            Item::Work(id) => name(id).to_string(),
            Item::Merged => "|".to_string(),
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
            let order = Order::of(&rows(names), own);
            assert_eq!(shown(&order.items(false, own)), closed, "{names}");
            assert_eq!(shown(&order.items(true, own)), opened, "{names}");
        }
    }

    #[test]
    fn an_order_that_stands_still_loses_and_gets_rows() {
        let before = Order::of(&rows("a b c -d -e"), None);
        for (names, items) in [
            ("c b a -e -d", "a b c | d e"),
            ("n c a -e", "a c n | e"),
            ("a b c -n -d -e", "a b c | d e n"),
            // Neither one that is merged now nor one that goes on moves.
            ("d -a b c -e", "a b c | d e"),
            ("", ""),
        ] {
            let now = Order::of(&rows(names), None).keep_places_of(&before);
            assert_eq!(shown(&now.items(true, None)), items, "{names}");
        }
        let d = id("d");
        let now = Order::of(&rows("a b c -d -e"), Some(&d)).keep_places_of(&before);
        assert_eq!(shown(&now.items(false, Some(&d))), "a b c d |");
        assert_eq!(shown(&now.items(true, Some(&d))), "a b c | d e");
    }

    #[test]
    fn the_keys_stay_at_their_row_or_at_its_place() {
        let items =
            |names: &str| Order::of(&rows(names), None).items(false, None).to_vec();
        let of = |name: &str| Item::Work(id(name));
        let b = id("b");
        assert_eq!(at(&[], None, None, Some(&b)), None);
        let all = items("a b c");
        assert_eq!(at(&all, None, None, None), Some((0, of("a"))));
        let own = at(&all, None, None, Some(&b));
        assert_eq!(own, Some((1, of("b"))));
        let wanted = at(&all, own.as_ref(), Some(&of("c")), Some(&b));
        assert_eq!(wanted, Some((2, of("c"))));
        let moved = at(&items("c a b"), wanted.as_ref(), Some(&of("c")), None);
        assert_eq!(moved, Some((0, of("c"))));
        let gone = at(&items("a b"), wanted.as_ref(), Some(&of("c")), None);
        assert_eq!(gone, Some((1, of("b"))), "the last there is");
        let later = at(&items("n b a"), gone.as_ref(), Some(&of("c")), None);
        assert_eq!(later, Some((1, of("b"))), "it stays with that one");
    }

    #[test]
    fn a_row_says_the_branch_once() {
        let of = |change: fn(&mut ListedWork)| {
            let mut work = work("b");
            change(&mut work);
            let words = Words::of(&work);
            (words.first.clone(), words.told("2 days ago"))
        };
        let both = |first: &str, told: &str| (first.to_string(), told.to_string());
        let lines = "39 added, 18 removed, 2 days ago";
        assert_eq!(of(|_| {}), both("Title of b", &format!("b, {lines}")));
        assert_eq!(of(|w| w.title = None), both("b", lines));
        assert_eq!(of(|w| w.title = Some(" ".into())), both("b", lines));
        let of_all = of(|w| {
            w.name = WorkName::Commit("12".into());
            w.stands_on.base = ReviewBase::Named("refs/heads/panel".into());
            w.stands_on.short = "panel".into();
            w.is_merged = true;
            w.is_this_windows = true;
            w.lines = None;
        });
        let told = "b, no branch, on panel, merged, This window, 2 days ago";
        assert_eq!(of_all, both("Title of b", told));
        let on_a_commit = of(|w| {
            w.stands_on.base = ReviewBase::Named("0123456789".into());
            w.stands_on.short = "0123456".into();
        });
        assert_eq!(on_a_commit, both("Title of b", &format!("b, {lines}")));
    }

    #[test]
    fn a_narrow_panel_leaves_out_the_lines_and_then_the_name_after_on() {
        let mut work = work("review");
        work.stands_on.base = ReviewBase::Named("refs/heads/panel".into());
        work.stands_on.short = "panel".into();
        let words = Words::of(&work);
        // Ten points for each letter.
        let width = |text: &str| text.len() as f64 * 10.0;
        let fits = |panel| {
            let fits = Fits::of(&words, "2d", 13.0, panel, width);
            (fits.on, fits.lines)
        };
        // 65 at the sides, 60, 85 and two counts of 35.
        assert_eq!(fits(280.0), (true, true));
        assert_eq!(fits(279.0), (false, true));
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
        let fits = |work: &ListedWork, panel| {
            Fits::of(&Words::of(work), "2d", 13.0, panel, width)
        };
        let of_branch = |panel| {
            let fits = fits(&work, panel);
            assert_eq!(fits.first, "Title of feature/login/ui");
            (fits.branch, fits.on)
        };
        let both = |branch: &str, on| (branch.to_string(), on);
        // 65 at the sides, 160 and 45.
        assert_eq!(of_branch(270.0), both("feature/login/ui", true));
        assert_eq!(of_branch(269.0), both("feature/login/ui", false));
        assert_eq!(of_branch(224.0), both("login/ui", false));
        assert_eq!(of_branch(144.0), both("ui", false));

        // Without a title the name is on the first line, with 31 at the sides and 25 of the time.
        let mut untitled = work.clone();
        untitled.title = None;
        let first = |panel| fits(&untitled, panel).first;
        assert_eq!(first(229.0), "feature/login/ui");
        assert_eq!(first(191.0), "feature/login/ui");
        assert_eq!(first(190.0), "login/ui");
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
                "A branch or a worktree is listed here once it changes something."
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
