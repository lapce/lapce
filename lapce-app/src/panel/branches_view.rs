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
    all_work::{AllWorkData, WorkRow},
    app::tooltip_label,
    command::WindowCommand,
    config::{LapceConfig, color::LapceColor, icon::LapceIcons},
    focus_target::focused_by_a_press,
    review::{ReviewData, Step, comment_list::bar_of_keys},
    window_tab::{CommonData, Focus, WindowTabData},
    workspace::LapceWorkspace,
};

type Config = ReadSignal<Arc<LapceConfig>>;

const OPEN_IN_TAB: &str = "Open in New Window Tab";
/// Between the icon at the start of a row and what comes after it.
const AFTER_ICON: f64 = 4.0;

/// Every branch and worktree with changes, the newest first.
pub struct BranchesPanel {
    all_work: AllWorkData,
    review: ReviewData,
    common: Rc<CommonData>,
}

impl BranchesPanel {
    pub fn new(window_tab_data: &WindowTabData) -> Self {
        Self {
            all_work: window_tab_data.all_work.clone(),
            review: window_tab_data.review.clone(),
            common: window_tab_data.common.clone(),
        }
    }
}

impl IntoView for BranchesPanel {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self {
            all_work,
            review,
            common,
        } = self;
        let config = common.config;
        let focus = common.focus;
        let width = RwSignal::new(0.0);
        let is_folder_open = common.workspace.path.is_some();
        let in_place_of_list = {
            let all_work = all_work.clone();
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
        let list = WorkList::new(all_work, review, common)
            .panel_width(width)
            .into_view();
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
    list: Vec<WorkId>,
    /// Those under the row that opens and closes.
    merged: Vec<WorkId>,
}

impl Order {
    /// What is shown stands in the list, merged or not.
    fn of(rows: &[WorkRow], shown: Option<&WorkId>) -> Self {
        let mut order = Self::default();
        for row in rows {
            let Some(git) = &row.git else {
                continue;
            };
            match git.is_merged && shown != Some(&row.id) {
                true => order.merged.push(row.id.clone()),
                false => order.list.push(row.id.clone()),
            }
        }
        order
    }

    /// The rows of `self` where they stood in `before`, and the new ones at the end.
    fn as_it_stood(self, before: &Order) -> Self {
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

    fn items(&self, is_open: bool, shown: Option<&WorkId>) -> Rc<[Item]> {
        let work = |id: &WorkId| Item::Work(id.clone());
        let mut items: Vec<_> = self.list.iter().map(work).collect();
        if !is_open {
            // It was shown while the order stood still.
            let shown = self.merged.iter().filter(|id| Some(*id) == shown);
            items.extend(shown.map(work));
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
/// what is shown.
fn at(
    items: &[Item],
    before: Option<&(usize, Item)>,
    wanted: Option<&Item>,
    shown: Option<&WorkId>,
) -> Option<(usize, Item)> {
    let place = |of: &Item| items.iter().position(|item| item == of);
    let last = items.len().checked_sub(1)?;
    let at = match wanted {
        Some(wanted) => place(wanted)
            .or_else(|| before.and_then(|(_, item)| place(item)))
            .or(before.map(|(at, _)| *at))
            .unwrap_or(0),
        None => shown
            .and_then(|shown| place(&Item::Work(shown.clone())))
            .unwrap_or(0),
    }
    .min(last);
    Some((at, items[at].clone()))
}

#[derive(Clone)]
struct WorkList {
    all_work: AllWorkData,
    review: ReviewData,
    common: Rc<CommonData>,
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
    fn new(
        all_work: AllWorkData,
        review: ReviewData,
        common: Rc<CommonData>,
    ) -> Self {
        Self {
            all_work,
            review,
            common,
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
        let git = self.all_work.rows.by_key(id.clone()).git();
        git.try_get_untracked().flatten()
    }

    fn show(&self, id: &WorkId) {
        if let Some(work) = self.work(id) {
            self.review.show_work(&work);
        }
    }

    fn open_in_tab(&self, id: &WorkId) {
        let work = self.work(id);
        let Some(path) = work.and_then(|work| worktree_elsewhere(&work)) else {
            return;
        };
        let commands = self.common.window_common.window_command;
        commands.send(WindowCommand::GoToWorkspace {
            workspace: LapceWorkspace {
                kind: self.common.workspace.kind.clone(),
                path: Some(path),
                last_open: 0,
            },
        });
    }

    fn menu(&self, id: &WorkId) -> Menu {
        let has_worktree = self
            .work(id)
            .and_then(|work| worktree_elsewhere(&work))
            .is_some();
        let (it, id) = (self.clone(), id.clone());
        Menu::new().item(OPEN_IN_TAB, move |item| {
            item.enabled(has_worktree)
                .action(move || it.open_in_tab(&id))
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
        let is_enter = *key == Key::Named(NamedKey::Enter);
        let command = match cfg!(target_os = "macos") {
            true => Modifiers::META,
            false => Modifiers::CONTROL,
        };
        if is_enter && modifiers == command {
            if let Item::Work(id) = &item {
                self.open_in_tab(id);
            }
            return EventPropagation::Stop;
        }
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
                    Item::Work(id) => self.show(id),
                    Item::Merged => self.toggle(),
                }
            }
            ListKey::Waits => {}
            ListKey::Other => return EventPropagation::Continue,
        }
        EventPropagation::Stop
    }
}

/// The folder of its worktree, if that is not the one of the window.
fn worktree_elsewhere(work: &ListedWork) -> Option<std::path::PathBuf> {
    work.worktree.clone().filter(|_| !work.is_this_windows)
}

impl IntoView for WorkList {
    type V = Scroll;
    type Intermediate = Scroll;

    fn into_intermediate(self) -> Scroll {
        let line_height = self.common.ui_line_height;
        let config = self.common.config;
        let rows = self.all_work.rows;
        let (has_keys, under) = (self.has_keys, self.is_under_pointer);
        let has_used_keys = self.has_used_keys;
        let shown = {
            let review = self.review.clone();
            Memo::new(move |_| review.shown_work())
        };
        let order = Memo::new(move |before: Option<&Order>| {
            let now = rows.with(|rows| Order::of(rows, shown.get().as_ref()));
            match before.filter(|_| has_used_keys.get() || under.get()) {
                Some(before) => now.as_it_stood(before),
                None => now,
            }
        });
        let is_open = self.is_open;
        let items = Memo::new(move |_| {
            let shown = shown.get();
            order.with(|order| order.items(is_open.get(), shown.as_ref()))
        });
        let merged = Memo::new(move |_| {
            let merged = order.with(|order| order.merged.len());
            let is_open = is_open.get();
            let shown = shown.get();
            // One that is shown while the row is closed stands in the list.
            let is_out = |order: &Order| {
                let is_it = |id| Some(id) == shown.as_ref();
                !is_open && order.merged.iter().any(is_it)
            };
            merged - usize::from(order.with(is_out))
        });
        let wanted = self.wanted;
        let at = Memo::new(move |before: Option<&Option<(usize, Item)>>| {
            let (wanted, shown) = (wanted.get(), shown.get());
            let before = before.and_then(Option::as_ref);
            items.with(|items| at(items, before, wanted.as_ref(), shown.as_ref()))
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
                    let [of_show, of_menu, of_shown] =
                        [id.clone(), id.clone(), id.clone()];
                    let (show, menu) = (it.clone(), it.clone());
                    WorkRowView::new(id, rows, it.all_work.now, config)
                        .panel_width(it.panel_width)
                        .selected(move || {
                            shown.with(|shown| shown.as_ref() == Some(&of_shown))
                        })
                        .has_keys(move || is_at(&item))
                        .on_show(move || {
                            show.wanted.set(Some(Item::Work(of_show.clone())));
                            show.show(&of_show);
                        })
                        .on_menu(move || {
                            let menu = menu.menu(&of_menu);
                            Window::current().show_context_menu(menu, None);
                        })
                        .into_view()
                        .style(move |s| s.height(2.0 * line_height.get() as f32))
                }
            }
        };
        let list = VirtualStack::full(move || Items(items.get()), Item::clone, row)
            .item_size_fn(move |item| match item {
                Item::Work(_) => 2.0 * line_height.get(),
                Item::Merged => line_height.get(),
            })
            .scroll_to_item(move || {
                let at = at.get().filter(|_| has_keys.get());
                at.map(|(at, _)| at)
            })
            .style(|s| s.flex_col().width_full());
        let had_g = Cell::new(false);
        focused_by_a_press(Scroll::new(list))
            .on_event(listener::KeyDown, move |_, key| {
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
            .style(move |s| row_style(s, &config.get(), false).items_center())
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
        .padding_horiz(PADDING)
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
            is_here: work.is_this_windows,
            lines: work.lines,
        }
    }

    /// After the branch and what it stands on.
    fn after(&self) -> impl Iterator<Item = &'static str> {
        [(self.is_merged, "merged"), (self.is_here, "here")]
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

/// The parts of the second line that show beside its words.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fits {
    on: bool,
    /// The time of the first line too.
    lines: bool,
}

impl Fits {
    fn of(
        words: &Words,
        icon: f64,
        panel: f64,
        width: impl Fn(&str) -> f64,
    ) -> Self {
        let lines = panel >= RowParts::LEAST_FOR_COUNTS;
        let beside = |text: &str| GAP + width(text);
        let branch = words.branch.as_deref().map_or(0.0, &width);
        let no_branch = words.has_no_branch.then(|| beside("no branch"));
        let counts = words.lines.filter(|_| lines);
        let taken = 2.0 * (icon + AFTER_ICON + PADDING)
            + branch
            + no_branch.unwrap_or(0.0)
            + words.after().map(beside).sum::<f64>()
            + counts.map_or(0.0, |counts| counts_width(&counts, &width));
        let on = words.on.as_ref().map(|on| beside(&format!("on {on}")));
        Self {
            on: on.is_some_and(|on| taken + on <= panel),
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
        ..HOUR => (seconds / MINUTE, 'm', "minute"),
        ..DAY => (seconds / HOUR, 'h', "hour"),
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
    has_keys: Box<dyn Fn() -> bool>,
    on_show: Box<dyn Fn()>,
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
            has_keys: Box::new(|| false),
            on_show: Box::new(|| {}),
            on_menu: Box::new(|| {}),
            config,
        }
    }

    fn panel_width(mut self, width: RwSignal<f64>) -> Self {
        self.panel_width = width;
        self
    }

    /// Whether Review shows it.
    fn selected(mut self, selected: impl Fn() -> bool + 'static) -> Self {
        self.selected = Rc::new(selected);
        self
    }

    fn has_keys(mut self, has_keys: impl Fn() -> bool + 'static) -> Self {
        self.has_keys = Box::new(has_keys);
        self
    }

    fn on_show(mut self, on_show: impl Fn() + 'static) -> Self {
        self.on_show = Box::new(on_show);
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
            has_keys,
            on_show,
            on_menu,
            config,
        } = self;
        let [of_words, of_time] = [rows.by_key(id.clone()), rows.by_key(id)];
        // The row is drawn once more after its work has gone.
        let git = of_words.git();
        let words = Memo::new(move |_| {
            git.try_with(|git| git?.as_ref().map(Words::of))
                .unwrap_or_default()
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
            words.with(|words| {
                Fits::of(words, icon, panel, |text| text_width(text, &config))
            })
        });
        let dim = move |s: Style| {
            s.color(config.get().color(LapceColor::PANEL_FOREGROUND_DIM))
        };
        let first = Label::new(move || words.with(|words| words.first.clone()))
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
                            .apply_if(!fits.get().lines, |s| s.hide())
                    },
                ),
            ))
            .style(move |s| {
                // The room of a sign.
                let icon = config.get().ui.icon_size() as f64;
                s.width_full()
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
        let branch =
            Label::new(move || words.with(|w| w.branch.clone().unwrap_or_default()))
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
                word(|words| words.has_no_branch.then(|| "no branch".to_string())),
                word(|words| words.on.as_ref().map(|on| format!("on {on}")))
                    .style(move |s| s.apply_if(!fits.get().on, |s| s.hide())),
                word(|words| words.is_merged.then(|| "merged".to_string())),
                word(|words| words.is_here.then(|| "here".to_string())),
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
                    icon_style(s, &config.get(), LapceColor::PANEL_FOREGROUND_DIM)
                }),
                of_words,
                Counts::new(
                    move || {
                        let lines = words.with(|words| words.lines);
                        lines.filter(|_| fits.get().lines)
                    },
                    config,
                ),
            ))
            .style(move |s| {
                let icon = config.get().ui.icon_size() as f64;
                dim(s)
                    .width_full()
                    .items_center()
                    .padding_left(icon + AFTER_ICON)
            });
        let is_filled = selected.clone();
        Stack::vertical()
            .children((bar_of_keys(has_keys, config), first_line, second_line))
            .on_event_stop(listener::Click, move |_, _| on_show())
            .on_event_stop(listener::SecondaryClick, move |_, _| on_menu())
            .semantics(move |node| {
                node.set_role(Role::ListBoxOption);
                node.set_label(words.with(|words| words.first.clone()));
                let told = time.with(|(_, ago)| words.with(|words| words.told(ago)));
                node.set_description(told);
                node.set_selected(selected());
            })
            .style(move |s| {
                row_style(s, &config.get(), is_filled())
                    .justify_center()
                    .gap(2.0)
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
    fn what_is_merged_stands_under_its_row_unless_it_is_shown() {
        let c = id("c");
        for (names, is_shown, closed, opened) in [
            ("a b", None, "a b", "a b"),
            ("a -b c -d", None, "a c |", "a c | b d"),
            ("-c -b a", Some(&c), "c a |", "c a | b"),
            ("-c", Some(&c), "c", "c"),
            ("-c", None, "|", "| c"),
            ("", Some(&c), "", ""),
        ] {
            let order = Order::of(&rows(names), is_shown);
            assert_eq!(shown(&order.items(false, is_shown)), closed, "{names}");
            assert_eq!(shown(&order.items(true, is_shown)), opened, "{names}");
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
            let now = Order::of(&rows(names), None).as_it_stood(&before);
            assert_eq!(shown(&now.items(true, None)), items, "{names}");
        }
        let d = id("d");
        let now = Order::of(&rows("a b c -d -e"), Some(&d)).as_it_stood(&before);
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
        let shown = at(&all, None, None, Some(&b));
        assert_eq!(shown, Some((1, of("b"))));
        let wanted = at(&all, shown.as_ref(), Some(&of("c")), Some(&b));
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
        let fits = |panel| {
            let fits =
                Fits::of(&words, 13.0, panel, |text| text.len() as f64 * 10.0);
            (fits.on, fits.lines)
        };
        // 54 at the sides, 60, 85 and two counts of 35.
        assert_eq!(fits(269.0), (true, true));
        assert_eq!(fits(268.0), (false, true));
        assert_eq!(fits(229.0), (false, true));
        assert_eq!(fits(228.0), (true, false), "in the place of the lines");
        assert_eq!(fits(199.0), (true, false));
        assert_eq!(fits(198.0), (false, false));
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
