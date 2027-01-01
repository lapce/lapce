//! The list of the work's comments in the Review panel, over its files.

use std::{borrow::Cow, ops::Range, rc::Rc, sync::Arc};

use floem::{
    AnyView, IntoView, ParentView, View,
    accesskit::{Live, Role},
    event::{EventPropagation, listener},
    menu::Menu,
    peniko::Color,
    reactive::{
        Effect, Memo, ReadSignal, RwSignal, SignalGet, SignalUpdate, SignalWith,
    },
    style::{CursorStyle, Style},
    taffy::Overflow,
    ui_events::keyboard::{Key, Modifiers, NamedKey},
    views::{
        Decorators, Empty, Label, Scroll, Stack, Svg, VirtualStack, VirtualVector,
    },
    window::Window,
};

use super::{
    ReviewData, comment::Given, listed::ListedComment, listed::ListedComments,
    place::Sign,
};
use crate::{
    action_button::{Action, ActionButton, ActionKey},
    alert::wrapped,
    app::tooltip_label,
    caret_note::Why,
    command::LapceWorkbenchCommand,
    config::{LapceConfig, color::LapceColor, icon::LapceIcons},
    focus_target::{focused_by_a_press, navigable},
    listener::Listener,
    panel::review_view::{PADDING, text_width},
    window_tab::CommonData,
};

/// That there are more rows is seen by the half of one.
const ROWS_IN_SIGHT: f64 = 5.5;
const AFTER_NUMBER: f64 = 7.0;
const BEFORE_PLACE: f64 = 8.0;
const BEFORE_SIGN: f64 = 7.0;
const BAR: f64 = 3.0;
/// Below the last row.
const BELOW: f64 = 4.0;

/// What is done with the comments, in words.
#[derive(Clone, Copy, PartialEq)]
enum Gives {
    Send,
    Copy,
}

impl Gives {
    const fn verb(self) -> &'static str {
        match self {
            Gives::Send => "Send",
            Gives::Copy => "Copy",
        }
    }

    /// Whether it was done before with one of them, while none is new.
    fn is_again(self, counts: &Counts) -> bool {
        match self {
            Gives::Send => counts.sent > 0,
            Gives::Copy => true,
        }
    }

    /// The commands for the new ones and for all.
    const fn commands(self) -> [LapceWorkbenchCommand; 2] {
        match self {
            Gives::Send => [
                LapceWorkbenchCommand::SendComments,
                LapceWorkbenchCommand::SendAllComments,
            ],
            Gives::Copy => [
                LapceWorkbenchCommand::CopyComments,
                LapceWorkbenchCommand::CopyAllComments,
            ],
        }
    }
}

/// How many comments there are, and with how many of them what was done.
struct Counts {
    all: usize,
    new: usize,
    sent: usize,
}

/// The comments of the work, while there are any.
pub struct CommentList {
    review: ReviewData,
    common: Rc<CommonData>,
    panel_width: RwSignal<f64>,
}

impl CommentList {
    pub fn new(review: ReviewData, common: Rc<CommonData>) -> Self {
        Self {
            review,
            common,
            panel_width: RwSignal::new(f64::INFINITY),
        }
    }

    pub fn panel_width(mut self, width: RwSignal<f64>) -> Self {
        self.panel_width = width;
        self
    }
}

/// What is told in the panel: under the head of the comments what is of them, and over the list of
/// the files what is of those.
pub struct NoteInPanel {
    note: Memo<Option<Cow<'static, str>>>,
    is_of_files: bool,
    config: ReadSignal<Arc<LapceConfig>>,
}

impl NoteInPanel {
    pub fn new(
        review: &ReviewData,
        is_of_files: bool,
        config: ReadSignal<Arc<LapceConfig>>,
    ) -> Self {
        let review = review.clone();
        let is_its = move |why: &Why| matches!(why, Why::UndoneIn(_)) == is_of_files;
        let note = move || Some(review.note_in_panel().filter(is_its)?.words());
        Self {
            note: Memo::new(move |_| note()),
            is_of_files,
            config,
        }
    }

    /// Over another list than those of Review.
    pub fn over(
        note: impl Fn() -> Option<Cow<'static, str>> + 'static,
        config: ReadSignal<Arc<LapceConfig>>,
    ) -> Self {
        Self {
            note: Memo::new(move |_| note()),
            is_of_files: true,
            config,
        }
    }
}

impl IntoView for NoteInPanel {
    type V = Label;
    type Intermediate = Label;

    fn into_intermediate(self) -> Label {
        let Self {
            note,
            is_of_files,
            config,
        } = self;
        Label::new(move || note.get().unwrap_or_default())
            .style(move |s| {
                wrapped(s)
                    .width_full()
                    .flex_shrink(0.0f32)
                    .line_height(1.4)
                    .padding_horiz(PADDING)
                    .apply_if(is_of_files, |s| s.padding_top(5.0))
                    .padding_bottom(5.0)
                    .selectable(false)
                    .color(config.get().color(LapceColor::PANEL_FOREGROUND))
                    .apply_if(note.with(Option::is_none), |s| s.hide())
            })
            .semantics(|node| node.set_live(Live::Polite))
    }
}

/// Between the sign of the list and its words.
const BEFORE_WORDS: f64 = 6.0;

fn count(comments: usize) -> String {
    match comments {
        1 => "1 comment".to_string(),
        count => format!("{count} comments"),
    }
}

impl IntoView for CommentList {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let config = self.common.config;
        let review = self.review.clone();
        let is_there = Memo::new(move |_| {
            let listed = review.listed();
            listed.is_some_and(|listed| listed.listed().with(|all| !all.is_empty()))
        });
        Stack::new()
            .children_from(
                move || is_there.get(),
                move |is_there| {
                    let listed = self.review.listed.get_untracked();
                    match listed.filter(|_| is_there) {
                        Some(listed) => ListOf {
                            listed,
                            review: self.review.clone(),
                            common: self.common.clone(),
                            panel_width: self.panel_width,
                            current: self.review.at_comment,
                            has_keys: RwSignal::new(false),
                        }
                        .view(),
                        None => Empty::new().into_any(),
                    }
                },
            )
            .style(move |s| {
                s.flex_col()
                    .width_full()
                    .flex_shrink(0.0f32)
                    .border_bottom(1.0)
                    .border_color(config.get().color(LapceColor::LAPCE_BORDER))
                    .apply_if(!is_there.get(), |s| s.hide())
            })
            .debug_name("Comment List")
    }
}

#[derive(Clone)]
struct ListOf {
    listed: ListedComments,
    review: ReviewData,
    common: Rc<CommonData>,
    panel_width: RwSignal<f64>,
    /// The row that the keys are at, by its comment.
    current: RwSignal<Option<String>>,
    has_keys: RwSignal<bool>,
}

impl ListOf {
    fn view(self) -> AnyView {
        let review = self.review.clone();
        let is_open = Memo::new(move |_| review.is_comment_list_open());
        Stack::vertical()
            .children((
                self.head(),
                NoteInPanel::new(&self.review, false, self.common.config)
                    .into_view(),
                self.rows()
                    .style(move |s| s.apply_if(!is_open.get(), |s| s.hide())),
            ))
            .style(|s| s.width_full())
            .into_any()
    }

    fn all(&self) -> Memo<usize> {
        let all = self.listed.listed();
        Memo::new(move |_| all.with(Vec::len))
    }

    fn head(&self) -> impl View + use<> {
        let config = self.common.config;
        let all = self.all();
        let review = self.review.clone();
        let is_open = move || review.is_comment_list_open();
        let chevron = is_open.clone();
        let review = self.review.clone();
        let toggle = move || {
            let is_open = review.is_list_open.get_untracked();
            review.open_comment_list(!is_open);
        };
        let review = self.review.clone();
        let icon = move |s: Style| {
            let config = config.get();
            let size = config.ui.icon_size() as f32;
            s.size(size, size)
                .flex_shrink(0.0f32)
                .color(config.color(LapceColor::LAPCE_ICON_ACTIVE))
        };
        // Of the words it has none of its own: it is as wide as the button beside it leaves it.
        let room = RwSignal::new(f64::INFINITY);
        let is_short = Memo::new(move |_| {
            let config = config.get();
            let sign = config.ui.icon_size() as f64 + BEFORE_WORDS;
            sign + text_width(&count(all.get()), &config) > room.get()
        });
        let words = Stack::horizontal()
            .children((
                Svg::new(move || {
                    config.get().ui_svg(match chevron() {
                        true => LapceIcons::ITEM_OPENED,
                        false => LapceIcons::ITEM_CLOSED,
                    })
                })
                .style(icon),
                Svg::new(move || config.get().ui_svg(LapceIcons::COMMENT)).style(
                    move |s| {
                        icon(s)
                            .margin_left(BEFORE_WORDS)
                            .apply_if(!is_short.get(), |s| s.hide())
                    },
                ),
                Label::new(move || match is_short.get() {
                    true => all.get().to_string(),
                    false => count(all.get()),
                })
                .style(move |s| {
                    let before = if is_short.get() { 3.0 } else { BEFORE_WORDS };
                    s.margin_left(before).min_width(0.0).text_ellipsis()
                }),
            ))
            .on_event_cont(listener::LayoutChanged, move |_, e| {
                room.set(e.new_box.width());
            })
            .on_event_stop(listener::Click, move |_, _| toggle())
            .on_event(listener::KeyDown, move |_, key| {
                let to = match &key.key {
                    Key::Named(NamedKey::ArrowLeft) => false,
                    Key::Named(NamedKey::ArrowRight) => true,
                    _ => return EventPropagation::Continue,
                };
                review.open_comment_list(to);
                EventPropagation::Stop
            })
            .semantics(move |node| {
                node.set_role(Role::Button);
                node.set_label(count(all.get()));
                node.set_expanded(is_open());
            })
            .style(move |s| {
                navigable(s, &config.get())
                    .size_full()
                    .min_width(0.0)
                    .items_center()
                    .selectable(false)
                    .cursor(CursorStyle::Pointer)
            });
        let words =
            tooltip_label(config, words, move || count(all.get())).style(|s| {
                s.flex_grow(1.0f32)
                    .flex_basis(0.0)
                    .min_width(0.0)
                    .margin_right(6.0)
                    .height_full()
            });
        Stack::horizontal()
            .children((words, self.button(), self.more()))
            .style(|s| {
                s.width_full()
                    .height(29.0)
                    .items_center()
                    .padding_left(PADDING)
                    .padding_right(6.0)
            })
    }

    /// Counted with each call: a memo that nobody follows is not told that a comment has gone, and
    /// keeps its number.
    fn counts(&self) -> impl Fn() -> Counts + Clone + use<> {
        let listed = self.listed.clone();
        move || {
            let ids = listed
                .listed()
                .with(|all| all.iter().map(|of| of.id.clone()).collect::<Vec<_>>());
            let count = |given| {
                let of = ids.iter().filter(|id| listed.given(id) == given);
                of.count()
            };
            Counts {
                all: ids.len(),
                new: count(Given::New),
                sent: count(Given::Sent),
            }
        }
    }

    /// What the button does, tracked.
    fn gives(&self) -> impl Fn() -> Gives + Clone + use<> {
        let sending = self.common.window_common.sending.clone();
        move || match sending.can_send() {
            true => Gives::Send,
            false => Gives::Copy,
        }
    }

    fn button(&self) -> impl View + use<> {
        let config = self.common.config;
        let counts = self.counts();
        let review = self.review.clone();
        let gives = Memo::new({
            let gives = self.gives();
            move |_| gives()
        });
        let word = Memo::new(move |_| {
            if review.has_just_copied() {
                return "Copied".to_string();
            }
            let gives = gives.get();
            let (verb, counts) = (gives.verb(), counts());
            match counts.new {
                0 if gives.is_again(&counts) => format!("{verb} Again"),
                new if new > 0 && new < counts.all => format!("{verb} {new} New"),
                _ => verb.to_string(),
            }
        });
        let commands = self.common.workbench_command;
        let button = ActionButton::new(&self.common, move || {
            Some(Action {
                name: word.get(),
                key: ActionKey::None,
            })
        })
        .on_press(move || {
            let [new, _] = gives.get_untracked().commands();
            commands.send(new);
        })
        .into_view()
        .style(move |s| {
            navigable(s, &config.get())
                .padding_vert(1.0)
                .border_top_right_radius(0.0)
                .border_bottom_right_radius(0.0)
        });
        let (review, sending) = (
            self.review.clone(),
            self.common.window_common.sending.clone(),
        );
        tooltip_label(config, button, move || match gives.get() {
            Gives::Copy => "To the clipboard".to_string(),
            Gives::Send => match sending.went_to(&review) {
                Some(to) => format!("To {to}"),
                None => "To a terminal of your choice".to_string(),
            },
        })
    }

    fn more(&self) -> impl View + use<> {
        let config = self.common.config;
        let counts = self.counts();
        let gives = self.gives();
        let commands: Listener<LapceWorkbenchCommand> =
            self.common.workbench_command;
        let menu = move || {
            let (counts, can_send) =
                Effect::untrack(|| (counts(), gives() == Gives::Send));
            let Counts { all, new, .. } = counts;
            let send = move |command: LapceWorkbenchCommand| {
                move || commands.send(command.clone())
            };
            let add = |menu: Menu, gives: Gives| {
                let verb = gives.verb();
                let [of_new, of_all] = gives.commands();
                let first = match new {
                    0 if gives.is_again(&counts) => format!("{verb} Again"),
                    new if new > 0 && new < all => format!("{verb} {new} New"),
                    _ if all == 1 => format!("{verb} 1 Comment"),
                    _ => format!("{verb} {all} Comments"),
                };
                let menu = menu.item(first, |item| item.action(send(of_new)));
                match new > 0 && new < all {
                    true => menu.item(format!("{verb} All {all}"), |item| {
                        item.action(send(of_all))
                    }),
                    false => menu,
                }
            };
            let menu = match can_send {
                true => add(Menu::new(), Gives::Send).item("Send To...", |item| {
                    item.action(send(LapceWorkbenchCommand::SendCommentsTo))
                }),
                false => Menu::new(),
            };
            add(menu, Gives::Copy)
        };
        let arrow =
            Svg::new(move || config.get().ui_svg(LapceIcons::DROPDOWN_ARROW)).style(
                move |s| {
                    let config = config.get();
                    let size = config.ui.icon_size() as f32;
                    s.size(size, size)
                        .color(config.color(LapceColor::LAPCE_ICON_ACTIVE))
                },
            );
        Stack::new()
            .children(arrow)
            .on_event_stop(listener::Click, move |_, _| {
                Window::current().show_context_menu(menu(), None);
            })
            .semantics(|node| {
                node.set_role(Role::Button);
                node.set_label("More Ways");
            })
            .style(move |s| {
                let config = config.get();
                navigable(s, &config)
                    .items_center()
                    .padding_horiz(4.0)
                    .flex_shrink(0.0f32)
                    .border(1.0)
                    .border_left(0.0)
                    .border_top_right_radius(6.0)
                    .border_bottom_right_radius(6.0)
                    .border_color(config.color(LapceColor::LAPCE_BORDER))
                    .cursor(CursorStyle::Pointer)
                    .hover(|s| {
                        s.background(
                            config.color(LapceColor::PANEL_HOVERED_BACKGROUND),
                        )
                    })
            })
    }

    /// The comment `by` rows from the one that the keys are at.
    fn go_by(&self, by: impl FnOnce(Option<usize>, usize) -> usize) {
        let now = self.current.get_untracked();
        let to = self.listed.listed().with_untracked(|all| {
            let at = all.iter().position(|of| Some(&of.id) == now.as_ref());
            let last = all.len().checked_sub(1)?;
            Some(all[by(at, last).min(last)].id.clone())
        });
        if to != now {
            self.current.set(to);
        }
    }

    fn current(&self) -> Option<ListedComment> {
        let id = self.current.get_untracked()?;
        self.listed
            .listed()
            .with_untracked(|all| all.iter().find(|of| of.id == id).cloned())
    }

    /// Takes the one away that the keys are at, and goes to the one that comes in its place.
    fn delete(&self) {
        let Some(now) = self.current() else {
            return;
        };
        let next = self.listed.listed().with_untracked(|all| {
            let at = all.iter().position(|of| of.id == now.id)?;
            let next = all.get(at + 1).or_else(|| all.get(at.checked_sub(1)?));
            next.map(|of| of.id.clone())
        });
        self.current.set(next);
        self.review.commented.delete(&now.id);
    }

    fn key(&self, key: &Key, modifiers: Modifiers) -> EventPropagation {
        if !modifiers.is_empty() {
            return EventPropagation::Continue;
        }
        match key {
            Key::Named(NamedKey::ArrowDown) => {
                self.go_by(|at, _| at.map_or(0, |at| at + 1));
            }
            Key::Named(NamedKey::ArrowUp) => {
                self.go_by(|at, last| at.map_or(last, |at| at.saturating_sub(1)));
            }
            Key::Named(NamedKey::Home) => self.go_by(|_, _| 0),
            Key::Named(NamedKey::End) => self.go_by(|_, last| last),
            Key::Named(NamedKey::Enter) => {
                if let Some(of) = self.current() {
                    self.review.go_to_comment(&of);
                }
            }
            // The key that a Mac calls Delete is Backspace.
            Key::Named(NamedKey::Delete | NamedKey::Backspace) => self.delete(),
            Key::Named(NamedKey::ArrowLeft) => self.review.open_comment_list(false),
            Key::Character(key) if key == "u" => self.review.undo(),
            _ => return EventPropagation::Continue,
        }
        EventPropagation::Stop
    }

    fn rows(&self) -> impl View + use<> {
        let line_height = self.common.ui_line_height;
        let listed = self.listed.listed();
        let ids = Memo::new(move |_| {
            listed
                .with(|all| all.iter().map(|of| of.id.clone()).collect::<Rc<[_]>>())
        });
        let (it, current) = (self.clone(), self.current);
        let list = VirtualStack::full(
            move || Ids(ids.get()),
            |id| id.clone(),
            move |id| {
                let of = it.clone();
                CommentRow { of, id }
                    .into_view()
                    .style(move |s| s.height(line_height.get() as f32))
            },
        )
        .item_size_fixed(move || line_height.get())
        .scroll_to_item(move || {
            let current = current.get()?;
            ids.with(|ids| ids.iter().position(|id| *id == current))
        })
        .style(|s| s.flex_col().width_full());
        let (it, has_keys) = (self.clone(), self.has_keys);
        let list = focused_by_a_press(Scroll::new(list));
        let (list_id, review) = (list.id(), self.review.clone());
        Effect::new(move |_| {
            let has_row = current.with(|current| {
                current
                    .as_ref()
                    .is_some_and(|id| ids.with(|ids| ids.contains(id)))
            });
            if let Some(act) = review.keys_to_comments.get().filter(|_| has_row) {
                review.keys_to_comments.set(None);
                if act.is_last() {
                    list_id.request_focus();
                }
            }
        });
        list.on_event(listener::KeyDown, move |_, key| {
            it.key(&key.key, key.modifiers)
        })
        .on_event_cont(listener::FocusGained, {
            let it = self.clone();
            move |_, _| {
                has_keys.set(true);
                if it.current().is_none() {
                    it.go_by(|_, _| 0);
                }
            }
        })
        .on_event_cont(listener::FocusLost, move |_, _| has_keys.set(false))
        .semantics(|node| {
            node.set_role(Role::ListBox);
            node.set_label("Comments");
        })
        .style(move |s| {
            let rows = ids.with(|ids| ids.len()) as f64;
            // The bar of the current row says that the list has the keys.
            s.keyboard_navigable()
                .focus_visible(|s| s.outline(0.0))
                .width_full()
                .margin_bottom(BELOW)
                .height(rows.min(ROWS_IN_SIGHT) * line_height.get())
                .overflow_x(Overflow::Hidden)
        })
    }
}

struct Ids(Rc<[String]>);

impl VirtualVector<String> for Ids {
    fn total_len(&self) -> usize {
        self.0.len()
    }

    fn slice(&self, range: Range<usize>) -> impl Iterator<Item = String> {
        self.0.get(range).unwrap_or_default().to_vec().into_iter()
    }
}

/// The bar at the left of the row of a list that the keys are at.
pub fn bar_of_keys(
    is_there: impl Fn() -> bool + 'static,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    Empty::new().style(move |s| {
        s.absolute()
            .inset_left(0.0)
            .inset_top(0.0)
            .height_full()
            .width(BAR)
            .background(config.get().color(LapceColor::EDITOR_CARET))
            .apply_if(!is_there(), |s| s.hide())
    })
}

/// One comment: its number, how its text begins, its place, and what became of that.
struct CommentRow {
    of: ListOf,
    id: String,
}

/// What stands at the end of a row, and what it means.
#[derive(Clone, Copy, PartialEq)]
enum RowSign {
    FileGone,
    NoChanges,
    Gone,
    Changed,
    New,
}

impl RowSign {
    fn from_comment(comment: &ListedComment, is_new: bool) -> Option<Self> {
        match comment.sign() {
            _ if comment.is_file_gone => Some(RowSign::FileGone),
            _ if comment.has_no_changes_now => Some(RowSign::NoChanges),
            Some(Sign::Gone) => Some(RowSign::Gone),
            Some(Sign::Changed) => Some(RowSign::Changed),
            None => is_new.then_some(RowSign::New),
        }
    }

    const fn words(self) -> &'static str {
        match self {
            RowSign::FileGone => "Its file is gone",
            RowSign::NoChanges => "Its file has no changes any more",
            RowSign::Gone => "Its line is gone",
            RowSign::Changed => "Its line has changed",
            RowSign::New => "Not sent or copied yet",
        }
    }

    const fn icon(self) -> (&'static str, &'static str) {
        match self {
            RowSign::FileGone | RowSign::NoChanges | RowSign::Gone => (
                LapceIcons::SCM_DIFF_REMOVED,
                LapceColor::SOURCE_CONTROL_REMOVED,
            ),
            RowSign::Changed => (
                LapceIcons::SCM_DIFF_MODIFIED,
                LapceColor::SOURCE_CONTROL_MODIFIED,
            ),
            RowSign::New => (LapceIcons::COMMENT_NEW, LapceColor::EDITOR_CARET),
        }
    }
}

impl IntoView for CommentRow {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self { of, id } = self;
        let config: ReadSignal<Arc<LapceConfig>> = of.common.config;
        let work = of.review.commented;
        let comment = {
            let (listed, id) = (of.listed.clone(), id.clone());
            Memo::new(move |_| listed.one(&id))
        };
        let sign = {
            let (listed, id) = (of.listed.clone(), id.clone());
            Memo::new(move |_| {
                comment.with(|of| {
                    RowSign::from_comment(of.as_ref()?, listed.is_new(&id))
                })
            })
        };
        let given = {
            let (listed, id) = (of.listed.clone(), id.clone());
            Memo::new(move |_| listed.given(&id))
        };
        let number = {
            let id = id.clone();
            Memo::new(move |_| {
                let number = work.number_of(&id);
                number.map(|number| number.to_string()).unwrap_or_default()
            })
        };
        let first_line = {
            let id = id.clone();
            Memo::new(move |_| {
                work.with_text(&id, |text| {
                    text.trim().lines().next().unwrap_or("").to_string()
                })
            })
        };
        let file = Memo::new(move |_| {
            comment.with(|of| of.as_ref().map(|of| of.file.clone()))
        });
        let name = Memo::new(move |_| {
            let file = file.get().unwrap_or_default();
            file.rsplit('/').next().unwrap_or("").to_string()
        });
        let lines = Memo::new(move |_| {
            let lines = comment.with(|of| of.as_ref()?.lines());
            match lines {
                Some(lines) if lines.len() == 1 => format!("{}", lines.end),
                Some(lines) => format!("{}-{}", lines.start + 1, lines.end),
                None => String::new(),
            }
        });
        let panel_width = of.panel_width;
        // The name goes where the text would be cut. The line never does.
        let has_name = Memo::new(move |_| {
            let config = config.get();
            let width = |text: &str| text_width(text, &config);
            let icon = config.ui.icon_size() as f64;
            let taken = number.with(|number| width(number)).max(icon)
                + AFTER_NUMBER
                + first_line.with(|line| width(line))
                + BEFORE_PLACE
                + name.with(|name| width(name))
                + lines.with(|lines| width(&format!(":{lines}")))
                + BEFORE_SIGN
                + icon;
            taken + 2.0 * PADDING <= panel_width.get()
        });
        let dim = move |s: Style| {
            s.color(config.get().color(LapceColor::PANEL_FOREGROUND_DIM))
                .flex_shrink(0.0f32)
        };
        let text = {
            let id = id.clone();
            let label = Label::new(move || first_line.get())
                .style(|s| s.width_full().text_ellipsis());
            tooltip_label(config, label, move || {
                floem::reactive::Effect::untrack(|| {
                    work.with_text(&id, |text| text.trim().to_string())
                })
            })
            .style(|s| s.flex_grow(1.0f32).flex_basis(0.0).min_width(0.0))
        };
        let place = Label::new(move || match has_name.get() {
            true => format!("{}:{}", name.get(), lines.get()),
            false => format!(":{}", lines.get()),
        });
        let place = tooltip_label(config, place, move || {
            let file = file.get_untracked().unwrap_or_default();
            format!("{file}:{}", lines.get_untracked())
        })
        .style(move |s| dim(s).margin_left(BEFORE_PLACE));
        let icon = Svg::new(move || {
            let sign = sign.get().unwrap_or(RowSign::New);
            config.get().ui_svg(sign.icon().0)
        })
        .style(move |s| {
            let config = config.get();
            let size = config.ui.icon_size() as f32;
            let Some(sign) = sign.get() else {
                return s.size(size, size).color(Color::TRANSPARENT);
            };
            // The dot is a small one.
            let is_dot = sign == RowSign::New;
            let gap = if is_dot { size * 0.2 } else { 0.0 };
            s.size(size - 2.0 * gap, size - 2.0 * gap)
                .margin(gap)
                .color(config.color(sign.icon().1))
        });
        let icon = tooltip_label(config, icon, move || match sign.get_untracked() {
            Some(sign) => sign.words(),
            None if given.get_untracked() == Given::Sent => {
                "Sent. Its line is as it was"
            }
            None => "Copied. Its line is as it was",
        })
        .style(|s| s.margin_left(BEFORE_SIGN).flex_shrink(0.0f32));
        let described = move || {
            let number = number.get();
            let lines = lines.get();
            let word = if lines.contains('-') { "lines" } else { "line" };
            let sign = match sign.get() {
                Some(sign) => sign.words().to_lowercase(),
                None => {
                    let given = match given.get() {
                        Given::Sent => "sent",
                        _ => "copied",
                    };
                    format!("{given}, its line is as it was")
                }
            };
            let text = first_line.get();
            format!("{number}, {text}, {} {word} {lines}, {sign}", name.get())
        };
        let is_current = {
            let (current, id) = (of.current, id.clone());
            Memo::new(move |_| current.with(|current| current.as_ref() == Some(&id)))
        };
        let has_keys = of.has_keys;
        let bar = bar_of_keys(move || is_current.get() && has_keys.get(), config);
        Stack::horizontal()
            .children((
                bar,
                Label::new(move || number.get()).style(move |s| {
                    dim(s)
                        .min_width(config.get().ui.icon_size() as f32)
                        .justify_end()
                        .margin_right(AFTER_NUMBER)
                }),
                text,
                place,
                icon,
            ))
            .on_event_stop(listener::Click, move |_, _| {
                of.current.set(Some(id.clone()));
                if let Some(comment) = comment.get_untracked() {
                    of.review.go_to_comment(&comment);
                }
            })
            .semantics(move |node| {
                node.set_role(Role::ListBoxOption);
                node.set_label(described());
                node.set_selected(is_current.get());
            })
            .style(move |s| {
                let config = config.get();
                s.width_full()
                    .items_center()
                    .padding_horiz(PADDING)
                    .selectable(false)
                    .cursor(CursorStyle::Pointer)
                    .hover(|s| {
                        s.background(
                            config.color(LapceColor::PANEL_HOVERED_BACKGROUND),
                        )
                    })
            })
    }
}
