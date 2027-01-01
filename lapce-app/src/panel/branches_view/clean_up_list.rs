//! The list of Clean Up, which takes the place of that of all work, and what came of each one.

use std::{cell::Cell, ops::Range, rc::Rc};

use floem::{
    IntoView, ParentView, View, ViewId,
    accesskit::{Role, Toggled},
    event::{EventPropagation, listener},
    reactive::{Effect, Memo, RwSignal, SignalGet, SignalUpdate, SignalWith},
    style::{CursorStyle, Style},
    ui_events::keyboard::{Key, NamedKey},
    views::{Decorators, Label, Scroll, Stack, Svg, VirtualStack, VirtualVector},
};
use floem_store::{Field, Store};
use lapce_rpc::{
    clean_up::{How, Piece, Reason, Tick, ToGo, Why, all_of},
    github::clean,
    source_control::WorkId,
};

use super::{
    AFTER_ICON, Config, EDGE, Line, LineView, PrNumber, Words, icon_style,
    line_height, row_height, row_style,
};
use crate::{
    all_work::{RowId, WorkRow},
    app::tooltip_label,
    clean_up::{
        Asked, CleanUpData, GoRow, Line as CleanUpLine, LineId, Sum, size_words,
        some_of,
    },
    config::{color::LapceColor, icon::LapceIcons},
    focus_target::{focused_by_a_press, navigable},
    panel::{
        kind::PanelKind,
        review_view::{
            GAP, Kind, ListKey, Message, MessageButton, PADDING, Paragraph,
            RowParts, Said, Text, list_key, text_width,
        },
    },
    review::{Step, comment_list::bar_of_keys},
    settings::checkbox,
    window_tab::{Focus, WindowTabData},
};

/// Before and after the box of a row.
const BEFORE_BOX: f64 = 9.0;
const AFTER_BOX: f64 = 8.0;

/// How many Clean Ups are told of at once. The next one comes as one is closed.
const MOST_LINES: usize = 3;

const NAME: &str = "Delete merged or closed branches";

const UNDOES: &str = "Brings the branches and worktrees back, without build files";

/// Whether a button has the keys or the pointer, so that it can be pressed next. A pointer that rests
/// has it still if the layout has the button go from under it.
#[derive(Clone)]
struct Hold {
    is_held: RwSignal<bool>,
    keys: Rc<Cell<bool>>,
    pointer: Rc<Cell<bool>>,
    /// Whether the pointer is not on the button any more.
    is_off: Rc<Cell<bool>>,
}

impl Hold {
    fn new(is_held: RwSignal<bool>) -> Self {
        Self {
            is_held,
            keys: Rc::default(),
            pointer: Rc::default(),
            is_off: Rc::default(),
        }
    }

    fn has_keys(&self, has: bool) {
        self.keys.set(has);
        self.is_held.set(has || self.pointer.get());
    }

    fn has_pointer(&self, has: bool) {
        self.is_off.set(!has);
        if self.pointer.replace(has) != has {
            self.is_held.set(has || self.keys.get());
        }
    }

    /// Anywhere around the button.
    fn pointer_moves(&self) {
        if self.is_off.get() {
            self.has_pointer(false);
        }
    }
}

/// One of the buttons over the list, with its key if it has one.
struct HeadButton {
    name: Rc<dyn Fn() -> String>,
    key: &'static str,
    /// What a screen reader says of it, if that is more than its name.
    told: Rc<dyn Fn() -> String>,
    is_enabled: Rc<dyn Fn() -> bool>,
    on_press: Box<dyn Fn()>,
    hold: Option<Hold>,
    /// The least width is that of these words.
    room_for: &'static str,
    config: Config,
}

impl HeadButton {
    fn new(name: impl Fn() -> String + 'static, config: Config) -> Self {
        let name: Rc<dyn Fn() -> String> = Rc::new(name);
        Self {
            told: name.clone(),
            name,
            key: "",
            is_enabled: Rc::new(|| true),
            on_press: Box::new(|| {}),
            hold: None,
            room_for: "",
            config,
        }
    }

    fn hold(mut self, hold: Hold) -> Self {
        self.hold = Some(hold);
        self
    }

    fn room_for(mut self, words: &'static str) -> Self {
        self.room_for = words;
        self
    }

    fn key(mut self, key: &'static str) -> Self {
        self.key = key;
        self
    }

    fn told(mut self, told: impl Fn() -> String + 'static) -> Self {
        self.told = Rc::new(told);
        self
    }

    fn enabled(mut self, is_enabled: impl Fn() -> bool + 'static) -> Self {
        self.is_enabled = Rc::new(is_enabled);
        self
    }

    fn on_press(mut self, on_press: impl Fn() + 'static) -> Self {
        self.on_press = Box::new(on_press);
        self
    }
}

impl IntoView for HeadButton {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self {
            name,
            key,
            told,
            is_enabled,
            on_press,
            hold,
            room_for,
            config,
        } = self;
        let (of_press, of_style) = (is_enabled.clone(), is_enabled.clone());
        let tells = move |has: fn(&Hold)| {
            let hold = hold.clone();
            move || {
                if let Some(hold) = &hold {
                    has(hold);
                }
            }
        };
        let on_keys = tells(|hold| hold.has_keys(true));
        let off_keys = tells(|hold| hold.has_keys(false));
        let on_pointer = tells(|hold| hold.has_pointer(true));
        let off_pointer = tells(|hold| hold.is_off.set(true));
        Stack::horizontal()
            .children((
                Label::new(move || name()).style(move |s| {
                    let least = text_width(room_for, &config.get());
                    s.apply_if(!room_for.is_empty(), |s| s.min_width(least))
                }),
                Label::new(key).style(move |s| {
                    s.margin_left(8.0)
                        .color(config.get().color(LapceColor::PANEL_FOREGROUND_DIM))
                        .apply_if(key.is_empty(), |s| s.hide())
                }),
            ))
            .on_event_stop(listener::Click, move |_, _| {
                if of_press() {
                    on_press();
                }
            })
            .on_event_cont(listener::FocusGained, move |_, _| on_keys())
            .on_event_cont(listener::FocusLost, move |_, _| off_keys())
            .on_event_cont(listener::PointerEnter, move |_, _| on_pointer())
            .on_event_cont(listener::PointerLeave, move |_, _| off_pointer())
            .semantics(move |node| {
                node.set_role(Role::Button);
                node.set_label(told());
                if !is_enabled() {
                    node.set_disabled();
                }
            })
            .style(move |s| {
                let config = config.get();
                let hovered = config.color(LapceColor::PANEL_HOVERED_BACKGROUND);
                let is_enabled = of_style();
                navigable(s, &config)
                    .items_center()
                    .line_height(1.4)
                    .padding_horiz(10.0)
                    .padding_vert(2.0)
                    .border(1.0)
                    .border_radius(6.0)
                    .border_color(config.color(LapceColor::LAPCE_BORDER))
                    .selectable(false)
                    .apply_if(is_enabled, |s| {
                        s.cursor(CursorStyle::Pointer)
                            .hover(|s| s.background(hovered))
                    })
                    .apply_if(!is_enabled, |s| {
                        s.color(config.color(LapceColor::PANEL_FOREGROUND_DIM))
                    })
            })
    }
}

/// What the head says of the ticked ones.
#[derive(Clone, Debug, Default, PartialEq)]
struct Head {
    sum: Sum,
    /// Those of `sum`, so that a press takes what its button has in its words.
    to_go: Vec<ToGo>,
    /// What git leaves out in them.
    to_trash: Vec<String>,
    /// How many folders are still walked through.
    is_walked: usize,
    count: usize,
}

impl From<&[GoRow]> for Head {
    fn from(rows: &[GoRow]) -> Self {
        let mut head = Self {
            count: rows.len(),
            ..Self::default()
        };
        for row in rows {
            head.is_walked += row.tick().is_none() as usize;
            if !row.goes() {
                continue;
            }
            let size = row.walked.as_ref().map_or(0, |walked| walked.size);
            head.sum.add(row.can_go.worktree.is_some(), size);
            head.to_go.push(ToGo {
                can_go: row.can_go.clone(),
                walked: row.walked.clone(),
            });
            for reason in row.against() {
                if let Reason::LeftOut(names) = reason {
                    head.to_trash.extend(names.iter().map(|name| clean(name)));
                }
            }
        }
        head.to_trash.sort();
        head.to_trash.dedup();
        head
    }
}

impl Head {
    fn words(&self, told: Option<&Result<(), String>>) -> String {
        match told {
            None => "Looking at the merged branches.".to_string(),
            Some(Err(_)) => "git can't list the merged branches.".to_string(),
            Some(Ok(())) if self.count == 0 => {
                "There is nothing to delete.".to_string()
            }
            Some(Ok(())) if self.sum.branches == 0 => {
                "Nothing is ticked.".to_string()
            }
            Some(Ok(())) => format!("{}.", self.sum.words_with_size()),
        }
    }

    fn of_trash(&self) -> Option<String> {
        let names = (!self.to_trash.is_empty()).then_some(&self.to_trash)?;
        let goes = if names.len() == 1 { "goes" } else { "go" };
        Some(format!("{} {goes} to the trash.", all_of(names)))
    }

    fn of_walks(&self) -> Option<String> {
        match self.is_walked {
            0 => None,
            1 => Some("Looking through 1 folder.".to_string()),
            count => Some(format!("Looking through {count} folders.")),
        }
    }
}

/// The merged branches that are still in the clone, each with a box, and what is to be deleted.
pub(super) struct CleanUpList {
    tab: Rc<WindowTabData>,
    panel_width: RwSignal<f64>,
    /// The keys that come to the panel are the list's while it is there.
    panel_has_keys: RwSignal<bool>,
}

impl CleanUpList {
    pub(super) fn new(tab: Rc<WindowTabData>) -> Self {
        Self {
            tab,
            panel_width: RwSignal::new(f64::INFINITY),
            panel_has_keys: RwSignal::new(false),
        }
    }

    pub(super) fn panel_width(mut self, width: RwSignal<f64>) -> Self {
        self.panel_width = width;
        self
    }

    pub(super) fn takes_keys_as(mut self, panel_has_keys: RwSignal<bool>) -> Self {
        self.panel_has_keys = panel_has_keys;
        self
    }
}

struct Ids(Rc<[WorkId]>);

impl VirtualVector<WorkId> for Ids {
    fn total_len(&self) -> usize {
        self.0.len()
    }

    fn slice(&self, range: Range<usize>) -> impl Iterator<Item = WorkId> {
        self.0.get(range).unwrap_or_default().to_vec().into_iter()
    }
}

impl IntoView for CleanUpList {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self {
            tab,
            panel_width,
            panel_has_keys,
        } = self;
        let config = tab.common.config;
        let data = tab.clean_up.clone();
        let rows = data.rows;
        let head = Memo::new(move |_| rows.with(|rows| Head::from(rows.as_slice())));

        let hold = Hold::new(data.is_held);
        let delete = {
            let (of_press, is_asked) = (data.clone(), data.is_asked);
            HeadButton::new(
                move || match (is_asked.get(), head.with(|head| head.sum.branches)) {
                    (true, _) => "Deleting...".to_string(),
                    (false, 0) => "Delete".to_string(),
                    (false, count) => format!("Delete {count}"),
                },
                config,
            )
            .told(move || {
                head.with(|head| {
                    if head.sum.branches == 0 {
                        return "Delete".to_string();
                    }
                    let words = format!("Delete {}", head.sum.words_with_size());
                    match head.of_trash() {
                        Some(trash) => format!("{words}. {trash}"),
                        None => words,
                    }
                })
            })
            .enabled(move || {
                !is_asked.get() && head.with(|head| head.sum.branches > 0)
            })
            .on_press(move || {
                of_press.delete(head.with_untracked(|head| head.to_go.clone()));
            })
            .room_for("Delete 100")
            .hold(hold.clone())
            .into_view()
        };
        let delete_id = delete.id();
        let list = GoList {
            data: data.clone(),
            work: tab.all_work.rows,
            panel_width,
            after: delete_id,
            config,
        }
        .into_view();
        let list_id = list.id();
        let is_open = data.is_open;
        Effect::new(move |was_open: Option<bool>| {
            let (is_open, has_keys) = (is_open.get(), panel_has_keys.get());
            if is_open && (was_open == Some(false) || has_keys) {
                list_id.request_focus();
            }
            is_open
        });

        let told = data.told;
        let of_why = data.clone();
        let failed = data.failed;
        let dim = move |s: Style| {
            s.color(config.get().color(LapceColor::PANEL_FOREGROUND_DIM))
        };
        let line = |text: Box<dyn Fn() -> Option<String>>| {
            let text = Memo::new(move |_| text());
            Label::new(move || text.get().unwrap_or_default()).style(move |s| {
                s.width_full()
                    .line_height(1.4)
                    .apply_if(text.with(Option::is_none), |s| s.hide())
            })
        };
        let words = move || {
            Some(told.with(|told| head.with(|head| head.words(told.as_ref()))))
        };
        let is_asked = data.is_asked;
        let close = {
            let (data, focus) = (data.clone(), tab.common.focus);
            move || {
                // It would not stop what is asked for.
                if is_asked.get_untracked() {
                    return;
                }
                data.cancel();
                focus.set(Focus::Panel(PanelKind::Branches));
            }
        };
        let of_key = close.clone();
        let of_failure = Message::new(
            move || {
                let why = failed.get()?;
                Some(Said::new(Kind::Error, "Nothing was deleted.").more(why))
            },
            config,
        )
        .into_view()
        .style(|s| s.margin_top(4.0));
        let head_view = Stack::vertical()
            .children((
                Label::new(NAME).style(|s| s.line_height(1.4)),
                Stack::horizontal()
                    .children((
                        delete,
                        HeadButton::new(|| "Cancel".to_string(), config)
                            .key("Esc")
                            .enabled(move || !is_asked.get())
                            .on_press(close),
                    ))
                    .style(|s| {
                        s.flex_wrap(floem::taffy::FlexWrap::Wrap)
                            .gap(8.0)
                            .margin_vert(8.0)
                    }),
                // Under the buttons, as they come and go while the pointer is on one.
                line(Box::new(words)),
                line(Box::new(move || {
                    let why = told
                        .with(|told| Some(told.as_ref()?.as_ref().err()?.clone()));
                    why.map(|why| of_why.shown(&why))
                })),
                line(Box::new(move || head.with(Head::of_trash))),
                line(Box::new(move || head.with(Head::of_walks))).style(dim),
                line(Box::new(|| {
                    Some("Only in this clone, nothing on GitHub.".to_string())
                }))
                .style(dim),
                of_failure,
            ))
            .style(move |s| {
                s.width_full()
                    .flex_shrink(0.0f32)
                    .padding_horiz(PADDING)
                    .padding_vert(8.0)
                    .border_bottom(1.0)
                    .border_color(config.get().color(LapceColor::LAPCE_BORDER))
            });
        let list = Stack::new()
            .children(list)
            .style(|s| s.width_full().flex_grow(1.0f32).flex_basis(0.0));
        let (moves, leaves) = (hold.clone(), hold);
        Stack::vertical()
            .children((head_view, list))
            .on_event_cont(listener::PointerMove, move |_, _| moves.pointer_moves())
            .on_event_cont(listener::PointerLeave, move |_, _| {
                leaves.has_pointer(false);
            })
            .on_event(listener::KeyDown, move |_, key| {
                let is_escape = key.key == Key::Named(NamedKey::Escape);
                if !is_escape || !key.modifiers.is_empty() {
                    return EventPropagation::Continue;
                }
                of_key();
                EventPropagation::Stop
            })
            .style(move |s| s.size_full().apply_if(!is_open.get(), |s| s.hide()))
    }
}

struct GoList {
    data: CleanUpData,
    work: Field<Vec<WorkRow>>,
    panel_width: RwSignal<f64>,
    /// What Tab leads to.
    after: ViewId,
    config: Config,
}

impl IntoView for GoList {
    type V = Scroll;
    type Intermediate = Scroll;

    fn into_intermediate(self) -> Scroll {
        let Self {
            data,
            work,
            panel_width,
            after,
            config,
        } = self;
        let rows = data.rows;
        let ids = Memo::new(move |_| -> Vec<WorkId> { rows.keys() });
        let has_keys = RwSignal::new(false);
        let wanted = RwSignal::new(None::<WorkId>);
        // Where the keys are, or where that was if it has gone.
        let at = Memo::new(move |before: Option<&Option<usize>>| {
            let wanted = wanted.get();
            ids.with(|ids| {
                let last = ids.len().checked_sub(1)?;
                let place = wanted
                    .and_then(|wanted| ids.iter().position(|id| *id == wanted));
                let before = before.copied().flatten();
                Some(place.or(before).unwrap_or(0).min(last))
            })
        });
        let current = move || {
            let at = at.get()?;
            ids.with(|ids| ids.get(at).cloned())
        };
        let row = {
            let data = data.clone();
            move |id: WorkId| {
                let (of_keys, of_press) = (id.clone(), id.clone());
                let data = data.clone();
                GoRowView {
                    row: rows,
                    work,
                    id,
                    panel_width,
                    has_keys: Box::new(move || {
                        has_keys.get() && current().as_ref() == Some(&of_keys)
                    }),
                    on_press: Box::new(move || {
                        wanted.set(Some(of_press.clone()));
                        data.toggle(&of_press);
                    }),
                    config,
                }
                .into_view()
                .style(move |s| s.height(row_height(&config.get())))
            }
        };
        let list =
            VirtualStack::full(move || Ids(ids.get().into()), Clone::clone, row)
                .item_size_fn(move |_| row_height(&config.get()))
                .scroll_to_item(move || at.get().filter(|_| has_keys.get()))
                .style(|s| s.flex_col().width_full());
        let had_g = Cell::new(false);
        focused_by_a_press(Scroll::new(list))
            .on_event(listener::KeyDown, move |_, key| {
                let Some(now) = at.get_untracked() else {
                    return EventPropagation::Continue;
                };
                let go = |to: usize| {
                    wanted.set(ids.with_untracked(|ids| ids.get(to).cloned()));
                };
                let last = ids.with_untracked(Vec::len).saturating_sub(1);
                let is_plain = key.modifiers.is_empty();
                let is_space =
                    matches!(&key.key, Key::Character(letter) if letter == " ");
                if is_plain && is_space {
                    if let Some(id) = ids.with_untracked(|ids| ids.get(now).cloned())
                    {
                        go(now);
                        data.toggle(&id);
                    }
                    return EventPropagation::Stop;
                }
                if is_plain && key.key == Key::Named(NamedKey::Tab) {
                    after.request_focus();
                    return EventPropagation::Stop;
                }
                match list_key(&key.key, key.modifiers, &had_g) {
                    ListKey::Step(Step::Next) => go((now + 1).min(last)),
                    ListKey::Step(Step::Previous) => go(now.saturating_sub(1)),
                    ListKey::End { is_first: true } => go(0),
                    ListKey::End { is_first: false } => go(last),
                    // It opens a row in the other list, and is not to delete one here.
                    ListKey::Enter | ListKey::Waits => {}
                    ListKey::Other => return EventPropagation::Continue,
                }
                EventPropagation::Stop
            })
            .on_event_cont(listener::FocusGained, move |_, _| has_keys.set(true))
            .on_event_cont(listener::FocusLost, move |_, _| has_keys.set(false))
            .semantics(|node| {
                node.set_role(Role::ListBox);
                node.set_multiselectable();
                node.set_label(NAME);
            })
            .style(|s| s.keyboard_navigable().focus_visible(|s| s.outline(0.0)))
            .style(|s| s.overflow_x(floem::taffy::Overflow::Hidden))
            .style(|s| s.absolute().size_full())
    }
}

/// What the row of `row` has against it, in as many letters as there is room for: a name in it is cut
/// and its words are not.
fn words_that_fit(
    reason: &Reason,
    room: f64,
    width: impl Fn(&str) -> f64,
) -> String {
    let Some(name) = reason.name().map(|name| clean(&name)) else {
        return clean(&reason.words());
    };
    let whole = reason.words_with(&name);
    if width(&whole) <= room {
        return whole;
    }
    let letters: Vec<_> = name.char_indices().map(|(at, _)| at).collect();
    let cut = |at: usize| reason.words_with(&format!("{}\u{2026}", &name[..at]));
    let fits = letters.partition_point(|at| width(&cut(*at)) <= room);
    cut(letters[fits.saturating_sub(1)])
}

/// A branch with its box, in two lines.
struct GoRowView {
    row: Store<Vec<GoRow>>,
    work: Field<Vec<WorkRow>>,
    id: WorkId,
    panel_width: RwSignal<f64>,
    has_keys: Box<dyn Fn() -> bool>,
    on_press: Box<dyn Fn()>,
    config: Config,
}

impl IntoView for GoRowView {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self {
            row,
            work,
            id,
            panel_width,
            has_keys,
            on_press,
            config,
        } = self;
        let of_work = work.by_key(RowId::Work(id.clone()));
        // It is drawn once more after it has gone.
        let words = Memo::new(move |before: Option<&Words>| {
            of_work
                .try_with(|row| row.map(Words::from))
                .or(before.cloned())
                .unwrap_or_default()
        });
        let of_tick = row.by_key(id.clone());
        let tick = Memo::new(move |_| of_tick.try_with(|row| row?.tick()));
        let of_is = row.by_key(id.clone());
        let is_ticked =
            Memo::new(move |_| of_is.try_with(|row| row.is_some_and(GoRow::goes)));
        let of_row = row.by_key(id);
        let told = Memo::new(move |_| {
            of_row.try_with(|row| {
                let row = row?;
                let all: Vec<_> = row.against().into_iter().cloned().collect();
                let has_worktree = row.can_go.worktree.is_some();
                // It would be that of nothing.
                let has_folder = !all.contains(&Reason::NoFolder);
                let size =
                    row.walked.as_ref().filter(|_| has_worktree && has_folder);
                Some((all, size.map(|walked| size_words(walked.size))))
            })
        });
        let can_be = move || {
            let tick = tick.get();
            tick.is_some_and(|tick| tick != Tick::Never)
        };
        let never = move || tick.get() == Some(Tick::Never);
        let more = Memo::new(move |_| {
            told.with(|told| {
                let more = told.as_ref()?.0.len().checked_sub(2)? + 1;
                Some(format!("+{more}"))
            })
        });
        let first_reason = Memo::new(move |_| {
            let config = config.get();
            let icon = config.ui.icon_size() as f64 + AFTER_ICON;
            let before = BEFORE_BOX + config.ui.font_size() as f64 + AFTER_BOX;
            let room = panel_width.get() - before - 2.0 * icon - PADDING;
            let width = |text: &str| text_width(text, &config);
            let of_more = more.with(|more| Some(width(more.as_ref()?) + GAP));
            let room = room - of_more.unwrap_or(0.0);
            told.with(|told| {
                let (all, _) = told.as_ref()?;
                Some(words_that_fit(all.first()?, room, width))
            })
        });
        let shown_size = Memo::new(move |_| {
            let has_room = panel_width.get() >= RowParts::LEAST_FOR_COUNTS;
            let size = told.with(|told| told.as_ref()?.1.clone());
            size.filter(|_| has_room)
        });
        // Each with a line of its own.
        let sentences = move |all: &[Reason]| {
            let all = all.iter().map(|of| clean(&of.sentence()));
            all.collect::<Vec<_>>()
        };
        let hover = move || {
            told.with_untracked(|told| {
                let all = told.as_ref().map(|(all, _)| sentences(all));
                all.unwrap_or_default().join("\n")
            })
        };
        let first = LineView::new(
            move || {
                let line = words.with(Words::first);
                Line {
                    is_dim: never(),
                    on: None,
                    ..line
                }
            },
            move || words.with_untracked(|words| words.first().whole()),
            config,
        );
        let size = Label::new(move || shown_size.get().unwrap_or_default()).style(
            move |s| {
                s.margin_left(GAP)
                    .flex_shrink(0.0f32)
                    .color(config.get().color(LapceColor::PANEL_FOREGROUND_DIM))
                    .apply_if(shown_size.with(Option::is_none), |s| s.hide())
            },
        );
        let first_line = Stack::horizontal()
            .children((PrNumber::new(words, config), first, size))
            .style(move |s| {
                s.width_full()
                    .height(line_height(&config.get()))
                    .items_center()
            });
        let has_reason = move || first_reason.with(Option::is_some);
        let sign = Svg::new(move || config.get().ui_svg(LapceIcons::WARNING))
            .style(move |s| icon_style(s, &config.get(), LapceColor::LAPCE_WARN));
        let reason = Label::new(move || first_reason.get().unwrap_or_default())
            .style(|s| s.min_width(0.0).text_ellipsis());
        let more =
            Label::new(move || more.get().unwrap_or_default()).style(move |s| {
                s.margin_left(GAP)
                    .flex_shrink(0.0f32)
                    .color(config.get().color(LapceColor::PANEL_FOREGROUND_DIM))
                    .apply_if(more.with(Option::is_none), |s| s.hide())
            });
        let reason = Stack::horizontal()
            .children((sign, reason, more))
            .style(|s| s.items_center().width_full().min_width(0.0));
        let reason = tooltip_label(config, reason, hover).style(move |s| {
            s.flex_grow(1.0f32)
                .flex_basis(0.0)
                .min_width(0.0)
                .apply_if(!has_reason(), |s| s.hide())
        });
        let under = LineView::new(
            move || Line {
                on: None,
                ..words.with(Words::second)
            },
            move || words.with_untracked(Words::whole_second),
            config,
        )
        .into_view()
        .style(move |s| s.apply_if(has_reason(), |s| s.hide()));
        let second_line =
            Stack::horizontal()
                .children((reason, under))
                .style(move |s| {
                    let config = config.get();
                    let icon = config.ui.icon_size() as f64 + AFTER_ICON;
                    s.width_full()
                        .height(line_height(&config))
                        .items_center()
                        .padding_left(icon)
                });
        let lines = Stack::vertical()
            .children((first_line, second_line))
            .style(|s| s.flex_grow(1.0f32).flex_basis(0.0).min_width(0.0));
        let square = checkbox(move || is_ticked.get(), config).style(move |s| {
            let dim = config.get().color(LapceColor::PANEL_FOREGROUND_DIM);
            s.margin_left(BEFORE_BOX - EDGE)
                .margin_right(AFTER_BOX)
                .flex_shrink(0.0f32)
                .apply_if(!can_be(), |s| s.border_color(dim).color(dim))
        });
        Stack::horizontal()
            .children((bar_of_keys(has_keys, config), square, lines))
            .on_event_stop(listener::Click, move |_, _| on_press())
            .semantics(move |node| {
                node.set_role(Role::ListBoxOption);
                node.set_label(words.with(Words::label));
                let mut parts = Vec::new();
                words.with(|words| {
                    if words.pr.is_some() {
                        parts.push(format!("{}.", words.name));
                    }
                });
                if let Some((all, size)) = told.get() {
                    parts.extend(sentences(&all));
                    parts.extend(size.map(|size| format!("{size}.")));
                }
                node.set_description(parts.join(" "));
                node.set_toggled(Toggled::from(is_ticked.get()));
                if !can_be() {
                    node.set_disabled();
                }
            })
            .style(move |s| row_style(s, &config.get(), false).items_center())
    }
}

/// What came of each Clean Up that is not closed.
pub(super) struct CleanUpLines {
    tab: Rc<WindowTabData>,
}

impl CleanUpLines {
    pub(super) fn new(tab: Rc<WindowTabData>) -> Self {
        Self { tab }
    }
}

fn short(piece: &Piece) -> String {
    let WorkId::Branch(name) = &piece.id else {
        return String::new();
    };
    clean(name.strip_prefix("refs/heads/").unwrap_or(name))
}

/// Those that say the same, each by its name and why. They are in a row that opens.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Group {
    name: String,
    of: Vec<(String, Text)>,
}

/// What the line of one Clean Up says, and what is too much to say at once.
#[derive(Clone, Debug, PartialEq)]
struct Told {
    said: Said,
    groups: Vec<Group>,
    /// Whether anything waits beside its place, so that the line cannot be closed.
    waits: bool,
}

/// `shown` makes of words from elsewhere what can be shown.
fn told_from_line(line: &CleanUpLine, shown: impl Fn(&str) -> String) -> Told {
    let CleanUpLine {
        of, asked, failed, ..
    } = line;
    let sum = |is_it: fn(&How) -> bool| {
        let mut sum = Sum::default();
        for piece in of.pieces.iter().filter(|piece| is_it(&piece.how)) {
            sum.add(piece.worktree.is_some(), piece.size);
        }
        sum
    };
    let gone = sum(|how| *how == How::Gone);
    let back = sum(|how| *how == How::CameBack);
    let cannot = sum(|how| matches!(how, How::CannotComeBack(_)));
    // After an undo that is told of all.
    let back_at_last = match back.branches {
        0 => sum(|how| *how == How::Stays(Why::IsBack)),
        _ => Sum::default(),
    };
    let waits = of.pieces.iter().any(|piece| piece.waits_in.is_some());
    let are = |sum: Sum| match (sum.branches, sum.worktrees) {
        (1, 0) => "is",
        _ => "are",
    };
    let plain = |text: String| Said::new(Kind::Plain, text);
    let only = |said: Said| Told {
        said,
        groups: Vec::new(),
        waits,
    };
    let of_all =
        |ended: usize, all: usize| format!("{} of {all}...", (ended + 1).min(all));
    if of.is_going_on() {
        let waits = |piece: &&Piece| matches!(piece.how, How::Waits | How::IsGoing);
        let all = of.pieces.len();
        let ended = all - of.pieces.iter().filter(waits).count();
        return only(plain(format!("Deleting {}", of_all(ended, all))));
    }
    if *asked == Some(Asked::Undo) {
        let all = gone.branches + cannot.branches + back.branches;
        let words = of_all(back.branches, all);
        return only(plain(format!("Bringing back {words}")));
    }
    if *asked == Some(Asked::TryAgain) {
        return only(plain("Trying again...".to_string()));
    }

    let each = |why: &dyn Fn(&Piece) -> Option<Text>| -> Vec<(String, Text)> {
        let pieces = of.pieces.iter();
        pieces
            .filter_map(|piece| Some((short(piece), why(piece)?)))
            .collect()
    };
    let stays = each(&|piece| match &piece.how {
        // All is as it was after an undo.
        _ if back.branches > 0 => None,
        How::Stays(Why::ChangedSince) => Some("changed since.".into()),
        How::Stays(Why::Ended) => Some("Lapce ended meanwhile.".into()),
        How::Stays(Why::IsBack) => None,
        How::Stays(Why::Failed(why)) => Some(shown(why).into()),
        _ => None,
    });
    let cannot_yet = each(&|piece| match &piece.how {
        How::CannotComeBack(why) => {
            let first = why.lines().next().unwrap_or_default();
            let Some(folder) = &piece.waits_in else {
                return Some(Text::from(shown(first)).whole(shown(why)));
            };
            let folder = folder.display().to_string();
            let words = format!("{first}\nIt waits in {folder}");
            let rest = why.lines().skip(1).filter(|line| !line.ends_with(&folder));
            let whole = rest.fold(words.clone(), |all, line| all + "\n" + line);
            Some(Text::from(shown(&words)).whole(shown(&whole)))
        }
        _ => None,
    });
    let mut texts: Vec<Text> = Vec::new();
    match () {
        () if back.branches > 0 => {
            texts.push(format!("{} {} back.", back.words(), are(back)).into());
            if gone.branches > 0 {
                let words = gone.words();
                texts.push(format!("{words} {} still deleted.", are(gone)).into());
            }
        }
        () if gone.branches > 0 => {
            texts.push(format!("Deleted {}.", gone.words_with_size()).into());
        }
        () if cannot_yet.is_empty() && back_at_last.branches == 0 => {
            texts.push("Nothing was deleted.".into());
        }
        () => {}
    }
    match back_at_last.branches {
        0 => {}
        1 => {
            let is_it = |piece: &&Piece| piece.how == How::Stays(Why::IsBack);
            let names = of.pieces.iter().filter(is_it).map(short);
            texts.extend(names.map(|name| format!("{name} is back.").into()));
        }
        _ => texts.push(format!("{} are back.", back_at_last.words()).into()),
    }
    let mut names: Vec<_> = of
        .pieces
        .iter()
        .filter(|piece| piece.left_out.is_some())
        .flat_map(|piece| piece.left_out_names.iter().cloned())
        .collect();
    names.sort();
    names.dedup();
    if !names.is_empty() {
        let goes = if names.len() == 1 { "goes" } else { "go" };
        let names = some_of(&names);
        let words = format!("{names} {goes} to the trash when you close this.");
        texts.push(words.into());
    }
    let mut groups = Vec::new();
    let mut group = |of: Vec<(String, Text)>, one: &str, many: &str| match &of[..] {
        [] => {}
        [(name, why)] => {
            texts.push(why.clone().map(|why| format!("{name} {one}: {why}")));
        }
        _ => groups.push(Group {
            name: format!("{} {many}", of.len()),
            of: of
                .into_iter()
                .map(|(name, why)| {
                    (name, why.map(|why| why.trim_end_matches('.').to_string()))
                })
                .collect(),
        }),
    };
    group(stays, "stays", "stay");
    group(cannot_yet, "can't come back yet", "can't come back yet");
    let left_over = of.pieces.iter().filter_map(|of| of.left_over.as_ref());
    texts.extend(left_over.map(|folder| {
        let words = format!("Some build files are left in {}", folder.display());
        shown(&words).into()
    }));
    texts.extend(failed.as_deref().map(|words| shown(words).into()));
    let first = match texts.is_empty() {
        true => "Nothing is back yet.".into(),
        false => texts.remove(0),
    };
    let kind = match failed {
        Some(_) => Kind::Warning,
        None => Kind::Plain,
    };
    let mut said = Said::new(kind, first);
    for text in texts {
        said = said.more(text);
    }
    let for_undo = of.pieces.iter().any(|piece| match piece.how {
        How::Gone => true,
        // The other button is for one that waits.
        How::CannotComeBack(_) => piece.waits_in.is_none(),
        _ => false,
    });
    if asked.is_none() && for_undo {
        said = said.action("Undo");
    }
    Told {
        said,
        groups,
        waits,
    }
}

/// A row that opens on those of a [`Group`].
struct GroupView {
    group: Group,
    config: Config,
}

impl IntoView for GroupView {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self {
            group: Group { name, of },
            config,
        } = self;
        let is_open = RwSignal::new(false);
        let of_row = name.clone();
        let row = Stack::horizontal()
            .children((
                Svg::new(move || {
                    config.get().ui_svg(match is_open.get() {
                        true => LapceIcons::ITEM_OPENED,
                        false => LapceIcons::ITEM_CLOSED,
                    })
                })
                .style(move |s| {
                    icon_style(s, &config.get(), LapceColor::LAPCE_ICON_ACTIVE)
                }),
                Label::new(name).style(|s| s.line_height(1.4)),
            ))
            .on_event_stop(listener::Click, move |_, _| {
                is_open.update(|is_open| *is_open = !*is_open);
            })
            .semantics(move |node| {
                node.set_role(Role::Button);
                node.set_label(of_row.clone());
                node.set_expanded(is_open.get());
            })
            .style(move |s| {
                navigable(s, &config.get())
                    .items_center()
                    .margin_top(4.0)
                    .border_radius(3.0)
                    .selectable(false)
                    .cursor(CursorStyle::Pointer)
            });
        let each = Stack::new()
            .keyed_children(
                move || {
                    let of = is_open.get().then(|| of.clone());
                    of.unwrap_or_default().into_iter().enumerate()
                },
                |(at, _)| *at,
                move |(_, (name, why))| {
                    Stack::vertical()
                        .children((
                            Paragraph {
                                text: name.into(),
                                config,
                            },
                            Paragraph { text: why, config },
                        ))
                        .style(|s| s.width_full().margin_top(4.0))
                },
            )
            .style(move |s| {
                let icon = config.get().ui.icon_size() as f64 + AFTER_ICON;
                s.flex_col().width_full().padding_left(icon)
            });
        Stack::vertical()
            .children((row, each))
            .style(|s| s.width_full().items_start())
    }
}

impl IntoView for CleanUpLines {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let common = &self.tab.common;
        let (config, focus) = (common.config, common.focus);
        let data = self.tab.clean_up.clone();
        let is_open = data.is_open;
        let ids = {
            let data = data.clone();
            Memo::new(move |_| {
                let mut lines = data.lines();
                lines.truncate(MOST_LINES);
                lines
            })
        };
        // What was pressed goes, and it had the keys.
        let to_list = move || focus.set(Focus::Panel(PanelKind::Branches));
        let line = move |id: LineId| {
            let line = data.all.lines.by_key(id.clone());
            let of_words = data.clone();
            let told = Memo::new(move |_| {
                line.try_with(|line| {
                    Some(told_from_line(line?, |words| of_words.shown(words)))
                })
            });
            let said = move || told.with(|told| Some(told.as_ref()?.said.clone()));
            let groups = move || {
                let groups = told.with(|told| Some(told.as_ref()?.groups.clone()));
                groups.unwrap_or_default()
            };
            let groups = Stack::new()
                .keyed_children(groups, Group::clone, move |group| GroupView {
                    group,
                    config,
                })
                .style(|s| s.flex_col().width_full());
            let waits =
                move || told.with(|told| told.as_ref().is_some_and(|of| of.waits));
            let line = data.all.lines.by_key(id.clone());
            let is_at_rest = Memo::new(move |_| {
                line.try_with(|line| {
                    line.is_some_and(|line| {
                        !line.of.is_going_on() && line.asked.is_none()
                    })
                })
            });
            let ([of_undo, of_close, again], [of_id, of_again]) = (
                [data.clone(), data.clone(), data.clone()],
                [id.clone(), id.clone()],
            );
            // A cross would end the line that alone tells where the worktree is.
            let again = MessageButton::new(
                || "Try Again".to_string(),
                move || {
                    again.try_again(&of_again);
                    to_list();
                },
                config,
            )
            .into_view()
            .style(move |s| {
                s.apply_if(!(waits() && is_at_rest.get()), |s| s.hide())
            });
            Message::new(said, config)
                .on_action(move || {
                    of_undo.undo(&id);
                    to_list();
                })
                .on_close(
                    move || {
                        of_close.close(&of_id);
                        to_list();
                    },
                    move || is_at_rest.get() && !waits(),
                )
                .also(again)
                .closes("Close")
                .does(UNDOES)
                .between(groups)
                .into_view()
                .style(move |s| {
                    s.padding_horiz(PADDING)
                        .padding_top(6.0)
                        .padding_bottom(8.0)
                        .border_bottom(1.0)
                        .border_color(config.get().color(LapceColor::LAPCE_BORDER))
                })
        };
        Stack::new()
            .keyed_children(move || ids.get(), Clone::clone, line)
            .style(move |s| {
                s.flex_col()
                    .width_full()
                    .flex_shrink(0.0f32)
                    .apply_if(is_open.get(), |s| s.hide())
            })
    }
}

#[cfg(test)]
mod tests {
    use lapce_rpc::{
        clean_up::{CanGo, CleanedUp, How, Piece, Reason, Walked, Why},
        source_control::WorkId,
    };

    use floem::reactive::{RwSignal, SignalGet};

    use super::{Group, Head, Hold, Told, told_from_line, words_that_fit};
    use crate::{
        clean_up::{Asked, GoRow, Line as CleanUpLine, LineId, Sum},
        panel::review_view::{Kind, Said, Text},
        workspace::LapceWorkspaceType,
    };

    #[test]
    fn a_name_in_a_reason_is_cut_and_its_words_are_not() {
        // Ten points for each letter.
        let fits = |reason: &Reason, letters: u32| {
            let width = |text: &str| text.chars().count() as f64 * 10.0;
            words_that_fit(reason, f64::from(letters) * 10.0, width)
        };
        let stands = Reason::StoodOnBy("tab-order".to_string());
        assert_eq!(fits(&stands, 22), "tab-order stands on it");
        assert_eq!(fits(&stands, 21), "tab-ord\u{2026} stands on it");
        assert_eq!(fits(&stands, 15), "t\u{2026} stands on it");
        assert_eq!(fits(&stands, 1), "\u{2026} stands on it");
        let names = ["größe.toml", "a"].map(str::to_string).to_vec();
        let skipped = Reason::Skipped(names);
        assert_eq!(fits(&skipped, 31), "git skips größe.toml and 1 more");
        assert_eq!(fits(&skipped, 25), "git skips grö\u{2026} and 1 more");
        assert_eq!(fits(&Reason::Closed, 3), "closed without a merge");
        // What turns the text around it, or ends the line.
        let odd = Reason::Runs("a\u{202e}b\nc".to_string());
        assert!(!fits(&odd, 99).contains(['\u{202e}', '\n']));
    }

    #[test]
    fn a_button_is_held_till_neither_the_keys_nor_the_pointer_are_on_it() {
        let is_held = RwSignal::new(false);
        let hold = Hold::new(is_held);
        let mut steps = 0;
        let mut then = |is: bool, step: &dyn Fn()| {
            step();
            steps += 1;
            assert_eq!(is_held.get_untracked(), is, "step {steps}");
        };
        let goes_off = || hold.is_off.set(true);
        then(true, &|| hold.has_keys(true));
        then(true, &|| hold.has_pointer(true));
        then(true, &|| hold.has_keys(false));
        then(true, &|| hold.has_keys(true));
        then(true, &|| hold.has_pointer(false));
        then(false, &|| hold.has_keys(false));
        // The layout can have the button go from under a pointer that rests.
        then(true, &|| hold.has_pointer(true));
        then(true, &|| hold.pointer_moves());
        then(true, &goes_off);
        then(false, &|| hold.pointer_moves());
        then(true, &|| hold.has_pointer(true));
        then(true, &|| hold.has_keys(true));
        then(true, &goes_off);
        then(true, &|| hold.pointer_moves());
        then(false, &|| hold.has_keys(false));
    }

    fn branch(name: &str) -> WorkId {
        WorkId::Branch(format!("refs/heads/{name}"))
    }

    #[test]
    fn the_head_says_what_goes() {
        let row =
            |name: &str, size: Option<u64>, reasons: Vec<Reason>, is_ticked| {
                let can_go = CanGo {
                    id: branch(name),
                    commit: String::new(),
                    worktree: size.map(|_| name.into()),
                    reasons,
                };
                let walked = size.map(|size| Walked {
                    size,
                    ..Walked::default()
                });
                let mut row = GoRow::new(can_go, walked);
                row.is_ticked = is_ticked;
                row
            };
        let env = Reason::LeftOut(vec![".env".to_string()]);
        // Its worktree has another place now, and nobody has walked through it there.
        let mut moved = row("d", Some(3_000_000_000), vec![], true);
        moved.walked = None;
        let head = Head::from(
            [
                moved,
                row("a", Some(2_000_000_000), vec![env], true),
                row("b", None, vec![], true),
                row("c", Some(5_000_000_000), vec![], false),
            ]
            .as_slice(),
        );
        let sum = Sum {
            branches: 2,
            worktrees: 1,
            bytes: 2_000_000_000,
        };
        assert_eq!(head.sum, sum);
        let ids: Vec<_> = head.to_go.iter().map(|of| of.can_go.id.clone()).collect();
        assert_eq!(ids, [branch("a"), branch("b")]);
        let ok = Some(Ok(()));
        assert_eq!(
            head.words(ok.as_ref()),
            "2 branches and 1 worktree, 2\u{a0}GB."
        );
        let trash = head.of_trash();
        assert_eq!(trash.as_deref(), Some(".env goes to the trash."));
        let none = Head::from([row("a", None, vec![], false)].as_slice());
        assert_eq!(none.words(ok.as_ref()), "Nothing is ticked.");
        assert_eq!(none.of_trash(), None);
        let empty = Head::from([].as_slice());
        assert_eq!(empty.words(ok.as_ref()), "There is nothing to delete.");
    }

    fn piece(name: &str, has_worktree: bool, how: How) -> Piece {
        Piece {
            id: branch(name),
            worktree: has_worktree.then(|| name.into()),
            size: 2_000_000_000,
            how,
            left_out: None,
            left_out_names: Vec::new(),
            waits_in: None,
            left_over: None,
        }
    }

    #[track_caller]
    fn is_told(
        pieces: &[Piece],
        asked: Option<Asked>,
        said: Said,
        groups: &[Group],
    ) {
        let line = CleanUpLine {
            id: LineId {
                machine: LapceWorkspaceType::Local,
                repository: "a".into(),
                number: 1,
            },
            of: CleanedUp {
                number: 1,
                changes: 1,
                pieces: pieces.to_vec(),
                unread: None,
            },
            asked,
            failed: None,
        };
        let told = told_from_line(&line, |words| {
            let words = words.replace("/home/ann", "~");
            format!("{}.", words.replace('\n', ". "))
        });
        let groups = groups.to_vec();
        let waits = pieces.iter().any(|piece| piece.waits_in.is_some());
        let expected = Told {
            said,
            groups,
            waits,
        };
        assert_eq!(told, expected);
    }

    fn plain(text: &str) -> Said {
        Said::new(Kind::Plain, text)
    }

    #[test]
    fn a_line_says_what_went_and_what_stays() {
        let gone = |name: &str| piece(name, true, How::Gone);
        let bare = |name: &str, how: How| piece(name, false, how);
        let done = "Deleted 2 branches and 1 worktree, 2\u{a0}GB.";
        let both = [gone("a"), bare("b", How::Gone)];
        is_told(&both, None, plain(done).action("Undo"), &[]);
        let going = [gone("a"), bare("b", How::IsGoing), bare("c", How::Waits)];
        is_told(&going, None, plain("Deleting 2 of 3..."), &[]);

        let stays = |name: &str, why: Why| bare(name, How::Stays(why));
        let since = stays("c", Why::ChangedSince);
        let one = [both[0].clone(), both[1].clone(), since.clone()];
        let said = plain(done).more("c stays: changed since.").action("Undo");
        is_told(&one, None, said, &[]);
        let none = plain("Nothing was deleted.").more("c stays: changed since.");
        is_told(std::slice::from_ref(&since), None, none, &[]);
        let failed = Why::Failed("'/home/ann/a.lock' is in the way".to_string());
        let two = [bare("b", How::Gone), since.clone(), stays("d", failed)];
        let group = Group {
            name: "2 stay".to_string(),
            of: vec![
                ("c".to_string(), "changed since".into()),
                ("d".to_string(), "'~/a.lock' is in the way".into()),
            ],
        };
        is_told(
            &two,
            None,
            plain("Deleted 1 branch.").action("Undo"),
            &[group],
        );

        // What git left out waits for the end of the line.
        let mut with_env = gone("a");
        with_env.left_out = Some("1-a".into());
        with_env.left_out_names = vec![".env".to_string()];
        let done = "Deleted 1 branch and 1 worktree, 2\u{a0}GB.";
        let goes = ".env goes to the trash when you close this.";
        let said = plain(done).more(goes).action("Undo");
        is_told(&[with_env.clone()], None, said, &[]);
        with_env.left_out_names.push("key".to_string());
        let go = ".env and 1 more go to the trash when you close this.";
        let said = plain(done).more(go).action("Undo");
        is_told(&[with_env], None, said, &[]);
        let mut with_files = gone("a");
        with_files.left_over = Some("/home/ann/x".into());
        let some = "Some build files are left in ~/x.";
        let said = plain(done).more(some).action("Undo");
        is_told(&[with_files], None, said, &[]);
    }

    #[test]
    fn a_line_says_what_is_back() {
        let back = |name: &str| piece(name, true, How::CameBack);
        let gone = piece("b", false, How::Gone);
        let undo = Some(Asked::Undo);
        is_told(
            &[back("a"), gone, back("c")],
            undo,
            plain("Bringing back 3 of 3..."),
            &[],
        );
        // Nothing of what had stayed.
        let stays = piece("d", false, How::Stays(Why::ChangedSince));
        let all = [back("a"), back("b"), stays];
        let said = plain("2 branches and 2 worktrees are back.");
        is_told(&all, None, said, &[]);
        let one = piece("a", false, How::CameBack);
        is_told(
            std::slice::from_ref(&one),
            None,
            plain("1 branch is back."),
            &[],
        );

        let why = "/home/ann/b is there again\nIts worktree waits in /home/ann/x";
        let cannot = piece("b", true, How::CannotComeBack(why.to_string()));
        let first = "b can't come back yet: ~/b is there again.";
        let whole = format!("{first} Its worktree waits in ~/x.");
        let words = Text::from(first).whole(whole);
        let said = plain("1 branch is back.")
            .more(words.clone())
            .action("Undo");
        is_told(&[one, cannot.clone()], None, said, &[]);
        let only = Said::new(Kind::Plain, words).action("Undo");
        is_told(std::slice::from_ref(&cannot), None, only, &[]);
        // One that waits is not for an undo.
        let mut waits = cannot.clone();
        waits.waits_in = Some("/home/ann/x".into());
        let both = format!("{first} It waits in ~/x.");
        let words = Text::from(both);
        let only = Said::new(Kind::Plain, words.clone());
        is_told(std::slice::from_ref(&waits), None, only, &[]);
        let gone = piece("a", false, How::Gone);
        let said = plain("Deleted 1 branch.").more(words).action("Undo");
        is_told(&[gone, waits.clone()], None, said, &[]);
        is_told(
            &[waits],
            Some(Asked::TryAgain),
            plain("Trying again..."),
            &[],
        );
        let is_back = piece("a", true, How::Stays(Why::IsBack));
        is_told(
            std::slice::from_ref(&is_back),
            None,
            plain("a is back."),
            &[],
        );
        let two = [is_back.clone(), is_back.clone()];
        let said = plain("2 branches and 2 worktrees are back.");
        is_told(&two, None, said, &[]);
        let gone = piece("b", false, How::Gone);
        let said = plain("Deleted 1 branch.").more("a is back.").action("Undo");
        is_told(&[is_back, gone], None, said, &[]);
        let mut gone = piece("b", true, How::Gone);
        gone.left_out = Some("/home/ann/y".into());
        gone.left_out_names = vec![".env".to_string()];
        let came = piece("a", false, How::CameBack);
        let said = plain("1 branch is back.")
            .more("1 branch and 1 worktree are still deleted.")
            .more(".env goes to the trash when you close this.")
            .action("Undo");
        is_told(&[came.clone(), gone], None, said, &[]);
        let said = plain("1 branch is back.")
            .more("1 branch is still deleted.")
            .action("Undo");
        is_told(&[came, piece("b", false, How::Gone)], None, said, &[]);
        let why = Text::from("~/b is there again")
            .whole("~/b is there again. Its worktree waits in ~/x".to_string());
        let group = Group {
            name: "2 can't come back yet".to_string(),
            of: vec![("b".to_string(), why.clone()), ("b".to_string(), why)],
        };
        let nothing = plain("Nothing is back yet.").action("Undo");
        is_told(&[cannot.clone(), cannot], None, nothing, &[group]);
    }
}
