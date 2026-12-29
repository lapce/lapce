//! The box of a comment under its line, in the rows that the difference leaves for it.

use floem::{
    AnyView, IntoView, ParentView, View,
    accesskit::Role,
    event::{EventPropagation, listener},
    kurbo::Vec2,
    reactive::{
        Effect, Memo, RwSignal, SignalGet, SignalTrack, SignalUpdate, SignalWith,
    },
    style::{CursorStyle, TextOverflow},
    text::{
        Attrs, AttrsList, FamilyOwned, LineHeightValue, OverflowWrap, TextLayout,
        WordBreak,
    },
    ui_events::keyboard::{Key, KeyboardEvent, Modifiers, NamedKey},
    views::{
        Clip, Decorators, Empty, Label, PlaceholderTextClass, Scroll, Stack,
        editor::visual_line::RVLine, scroll::PropagatePointerWheel,
    },
};
use lapce_core::mode::Mode;

use super::commented::{CommentsShown, ShownComment};
use crate::{
    app::clickable_icon,
    command::{CommandExecuted, LapceCommand, LapceWorkbenchCommand},
    config::{LapceConfig, color::LapceColor, icon::LapceIcons},
    editor::{CommentAt, EditorData, view::after_layout},
    focus_target::FocusTarget,
    keyed_stack::keyed_stack,
    keypress::{KeyPressFocus, condition::Condition},
    text_field::TextField,
};

/// A box is no higher than this many rows of text, and scrolls from there on.
const MOST_ROWS: usize = 10;
const RIGHT_OF_BOX: f64 = 4.0;
const LEFT_OF_TEXT: f64 = 34.0;
/// Where the buttons are.
const RIGHT_OF_TEXT: f64 = 66.0;
/// The part of that which the scroll bar of a long text has.
const BAR: f64 = 10.0;
/// The line around a box.
const BORDER: f64 = 1.0;
/// What a field leaves for the caret at the end of a full row.
const CARET_ROOM: f64 = 2.0;

/// How many rows the box of a comment has whose text has `text` of them.
pub fn box_rows(comment: &ShownComment, text: impl FnOnce() -> usize) -> usize {
    // Half a row over the text and half a row under it.
    if comment.is_deleted {
        return 2;
    }
    let over = has_head(comment) as usize + comment.old_line().is_some() as usize;
    let under = comment.is_open as usize;
    1 + over + text() + under
}

/// How many rows of a box a text has, without a view. `width` is that of the editor's text.
pub fn text_rows(text: &str, width: f64, config: &LapceConfig) -> usize {
    let width = text_width(width) - CARET_ROOM;
    let rows = text.split('\n').map(|line| rows_of(line, width, config));
    rows.sum::<usize>().clamp(1, MOST_ROWS)
}

fn text_width(width: f64) -> f64 {
    let around = RIGHT_OF_BOX + 2.0 * BORDER + LEFT_OF_TEXT + RIGHT_OF_TEXT;
    (width - around).max(40.0)
}

fn rows_of(line: &str, width: f64, config: &LapceConfig) -> usize {
    let family: Vec<FamilyOwned> =
        FamilyOwned::parse_list(&config.ui.font_family).collect();
    let attrs = Attrs::new()
        .family(&family)
        .font_size(config.ui.font_size() as f32);
    let mut layout = TextLayout::new();
    layout.set_overflow_wrap(OverflowWrap::BreakWord);
    layout.set_size(width as f32, f32::MAX);
    layout.set_text(line, AttrsList::new(attrs), None);
    layout.visual_line_count().max(1)
}

/// The lines it is about stand over it if they are several, or not of the text that is there.
fn has_head(comment: &ShownComment) -> bool {
    !comment.is_about_one_line()
}

/// The boxes over the text of an editor.
pub struct CommentLayer {
    editor: EditorData,
}

impl CommentLayer {
    pub fn new(editor: EditorData) -> Self {
        Self { editor }
    }
}

impl IntoView for CommentLayer {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let comments = self.editor.comments;
        let has_comments = Memo::new(move |_| comments.with(Option::is_some));
        Stack::new()
            // A file has none while review is off.
            .children_from(
                move || has_comments.get(),
                move |has_comments| match has_comments {
                    true => self.boxes().into_any(),
                    false => Empty::new().into_any(),
                },
            )
            .style(|s| s.absolute().size_full().pointer_events_none())
            .debug_name("Comments")
    }
}

impl CommentLayer {
    fn boxes(&self) -> impl View + use<> {
        let editor = self.editor.clone();
        let of = editor.clone();
        let each = move || {
            let Some((rows, side)) = of.tracked_diff_rows() else {
                return Vec::new();
            };
            let Some(comments) = of.comments.get() else {
                return Vec::new();
            };
            let shown = comments.shown();
            let is_one = of.doc_signal().get().is_of_both();
            let indices = rows.with(|rows| {
                let own = rows.boxes().filter(|at| is_one || at.side == side);
                own.map(|at| at.index).collect::<Vec<_>>()
            });
            shown.with(|shown| {
                let ids = indices.into_iter().filter_map(|i| shown.get(i));
                let ids = ids.map(|of| (of.id.clone(), comments.clone()));
                ids.collect::<Vec<_>>()
            })
        };
        let viewport = editor.viewport();
        let button = CommentButton(editor.clone());
        let header = {
            let editor = editor.clone();
            Memo::new(move |_| editor.header_height())
        };
        let boxes = Stack::new()
            .children((
                keyed_stack(
                    each,
                    |(id, _)| id.clone(),
                    move |(id, comments)| CommentBox {
                        editor: editor.clone(),
                        comments,
                        id,
                        typed: RwSignal::new(()),
                    },
                )
                .style(|s| s.size_full()),
                button,
            ))
            .style(move |s| {
                s.absolute()
                    .inset_top(-header.get())
                    .width_full()
                    .height(viewport.get().height())
                    .pointer_events_none()
            });
        Clip::new().children(boxes).style(move |s| {
            let is_there = viewport.with(|viewport| viewport.width() > 0.0);
            s.absolute()
                .inset_top(header.get())
                .inset_bottom(0.0)
                .width_full()
                .pointer_events_none()
                .apply_if(!is_there, |s| s.hide())
        })
    }
}

/// Scrolls the box at `place` into view once what is laid out now is.
fn show_box(
    editor: &EditorData,
    place: Memo<Option<(f64, f64)>>,
    header: Memo<f64>,
) {
    let of = editor.clone();
    after_layout(editor, move || {
        // The first box of a file has its view go to where it was.
        if of
            .scroll_of_comments()
            .is_some_and(|scroll| scroll.is_going())
        {
            return show_box(&of, place, header);
        }
        let view = of.viewport().get_untracked();
        let Some((top, height)) = place.get_untracked() else {
            return;
        };
        // The line that it stands under is in view too, if there is room.
        let line = of.line_height();
        let header = header.get_untracked();
        let above = if header + line + height <= view.height() {
            header + line
        } else {
            header
        };
        let y = view
            .y0
            .max(top + height - view.height())
            .min(top - above)
            .max(0.0);
        if y != view.y0 {
            of.scroll_to().set(Some(Vec2::new(view.x0, y)));
        }
    });
}

/// Begins a comment on the line at whose end it is: that of the pointer, or after a key that of the
/// caret.
struct CommentButton(EditorData);

impl CommentButton {
    fn line(editor: &EditorData) -> Option<usize> {
        let commented = editor.common.commented;
        match Effect::untrack(|| commented.button_in(editor.id()))? {
            CommentAt::Line(line) => Some(line),
            CommentAt::Caret => {
                let offset = editor.cursor().with_untracked(|c| c.offset());
                Some(editor.editor.line_of_offset(offset))
            }
        }
    }

    /// The top of its row in the view.
    fn top(&self) -> Memo<Option<f64>> {
        let editor = self.0.clone();
        Memo::new(move |_| {
            editor.common.commented.button_in(editor.id())?;
            editor.cursor().track();
            editor.screen_lines().track();
            editor.doc_signal().track();
            let common = &editor.common;
            if !common.is_reviewing() || common.commented.open().is_some() {
                return None;
            }
            if let Some((rows, _)) = editor.tracked_diff_rows() {
                rows.track();
            }
            let view = editor.viewport().get();
            let line = Self::line(&editor)?;
            let row = editor.drawn_row(RVLine::new(line, 0))?;
            let height = common.config.get().editor.line_height() as f64;
            let top = row as f64 * height - view.y0;
            (top > -height && top < view.height()).then_some(top)
        })
    }
}

impl IntoView for CommentButton {
    type V = AnyView;
    type Intermediate = AnyView;

    fn into_intermediate(self) -> AnyView {
        let top = self.top();
        let editor = self.0;
        let config = editor.common.config;
        let viewport = editor.viewport();
        let button = move || {
            let editor = editor.clone();
            let press = move || {
                if let Some(line) = Self::line(&editor) {
                    editor.comment_on_line(line);
                }
            };
            clickable_icon(
                || LapceIcons::COMMENT,
                press,
                || false,
                || false,
                || "Comment",
                config,
            )
        };
        let is_there = Memo::new(move |_| top.with(Option::is_some));
        Stack::new()
            // Every editor has one, and few ever show it.
            .children_from(
                move || is_there.get(),
                move |is_there| match is_there {
                    true => button().into_any(),
                    false => Empty::new().into_any(),
                },
            )
            .style(move |s| {
                let Some(top) = top.get() else {
                    return s.hide();
                };
                let config = config.get();
                let width = config.ui.icon_size() as f64 + 12.0;
                s.absolute()
                    .margin_top(top)
                    .margin_left((viewport.get().width() - width).max(0.0))
                    .height(config.editor.line_height() as f32)
                    .items_center()
                    .border_radius(6.0)
                    .background(config.color(LapceColor::PANEL_BACKGROUND))
                    .cursor(CursorStyle::Default)
                    .pointer_events_auto()
            })
            .into_any()
    }
}

/// What of a comment is shown.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Written,
    Open,
    Deleted,
}

/// The box of one comment.
struct CommentBox {
    editor: EditorData,
    comments: CommentsShown,
    id: String,
    /// Told of each change that is made in its field.
    typed: RwSignal<()>,
}

impl CommentBox {
    /// The comment while it is shown.
    fn comment(&self) -> Memo<Option<ShownComment>> {
        let (shown, id) = (self.comments.shown(), self.id.clone());
        Memo::new(move |_| {
            shown.with(|shown| shown.iter().find(|of| of.id == id).cloned())
        })
    }

    /// The top of its rows in the editor's content, and how high they are.
    fn place(&self) -> Memo<Option<(f64, f64)>> {
        let editor = self.editor.clone();
        let (shown, id) = (self.comments.shown(), self.id.clone());
        let config = editor.common.config;
        Memo::new(move |_| {
            let index =
                shown.with(|shown| shown.iter().position(|of| of.id == id))?;
            let (rows, _) = editor.tracked_diff_rows()?;
            let at = rows.with(|rows| rows.boxes().find(|at| at.index == index))?;
            let line = config.get().editor.line_height() as f64;
            Some((at.top as f64 * line, at.height as f64 * line))
        })
    }

    /// Scrolls the box into view as it is opened, as it grows and as one types in it.
    fn keep_open_in_view(
        &self,
        state: Memo<State>,
        place: Memo<Option<(f64, f64)>>,
    ) {
        let height = Memo::new(move |_| {
            let is_open = state.get() == State::Open;
            place.get().map(|(_, height)| height).filter(|_| is_open)
        });
        let editor = self.editor.clone();
        let header = {
            let editor = editor.clone();
            Memo::new(move |_| editor.header_height())
        };
        let typed = self.typed;
        Effect::new(move |_| {
            typed.track();
            if height.get().is_none() {
                return;
            }
            show_box(&editor, place, header);
        });
    }

    fn head(&self, comment: Memo<Option<ShownComment>>) -> impl View + use<> {
        let config = self.editor.common.config;
        let row = move |text: Memo<Option<String>>| {
            Label::new(move || text.get().unwrap_or_default()).style(move |s| {
                let config = config.get();
                s.color(config.color(LapceColor::PANEL_FOREGROUND_DIM))
                    .height(config.editor.line_height() as f32)
                    .text_ellipsis()
                    .apply_if(text.get().is_none(), |s| s.hide())
            })
        };
        let lines = Memo::new(move |_| {
            comment.with(|comment| {
                let comment = comment.as_ref().filter(|of| has_head(of))?;
                Some(comment.lines())
            })
        });
        let old = Memo::new(move |_| {
            comment.with(|comment| {
                let comment = comment.as_ref()?;
                let line = comment.old_line()?;
                Some(match has_head(comment) {
                    true => format!("The first line was: {line}"),
                    false => format!("The line was: {line}"),
                })
            })
        });
        Stack::vertical()
            .children((row(lines), row(old)))
            .style(|s| s.min_width(0.0).max_width_full())
    }

    fn number(&self) -> impl View + use<> {
        let config = self.editor.common.config;
        let (work, id) = (self.editor.common.commented, self.id.clone());
        Label::new(move || {
            let number = work.number_of(&id);
            number.map(|number| number.to_string()).unwrap_or_default()
        })
        .style(move |s| {
            let config = config.get();
            s.color(config.color(LapceColor::PANEL_FOREGROUND_DIM))
                .width(LEFT_OF_TEXT)
                .justify_center()
                .height(config.editor.line_height() as f32)
        })
    }

    fn written(&self) -> AnyView {
        let config = self.editor.common.config;
        let (work, id) = (self.editor.common.commented, self.id.clone());
        // As the field has them: each line by itself.
        let lines = Memo::new(move |_| {
            let text = work.with_text(&id, str::to_string);
            let lines = text.split('\n').map(str::to_string).enumerate();
            lines.collect::<Vec<_>>()
        });
        let text = keyed_stack(
            move || lines.get(),
            |line| line.clone(),
            move |(_, line)| {
                Label::new(move || line.clone()).style(move |s| {
                    let line = config.get().editor.line_height();
                    s.min_height(line as f32).width_full().text_overflow(
                        TextOverflow::Wrap {
                            overflow_wrap: OverflowWrap::BreakWord,
                            word_break: WordBreak::Normal,
                        },
                    )
                })
            },
        )
        .style(|s| s.flex_col().width_full().padding_right(CARET_ROOM + BAR));
        Scroll::new(text)
            .style(|s| {
                s.margin_right(-BAR)
                    .flex_grow(1.0)
                    .flex_basis(0.0)
                    .min_height(0.0)
                    .set(PropagatePointerWheel, true)
            })
            .into_any()
    }

    fn field(&self) -> AnyView {
        let common = self.editor.common.clone();
        let config = common.config;
        let Some(open) = Effect::untrack(|| common.commented.open()) else {
            return Empty::new().into_any();
        };
        let target = FocusTarget::Comment(open.editor);
        let (typed, of) = (self.typed, open.clone());
        let field = TextField::following(
            move || open.text(),
            move |text| {
                of.set_text(text);
                typed.set(());
            },
            "Comment",
            target,
            common.clone(),
        )
        .multiline()
        .caret_at_end()
        .style(move |s| {
            let config = config.get();
            let dim = config.color(LapceColor::PANEL_FOREGROUND_DIM);
            s.width_full()
                .flex_grow(1.0)
                .flex_basis(0.0)
                .min_height(0.0)
                .border(0.0)
                .padding(0.0)
                .outline(0.0)
                .background(config.color(LapceColor::PANEL_BACKGROUND))
                .color(config.color(LapceColor::PANEL_FOREGROUND))
                .class(PlaceholderTextClass, move |s| s.color(dim))
        });
        let done = Stack::horizontal()
            .children((
                Label::new("Done"),
                Label::new("Esc").style(move |s| {
                    let dim = LapceColor::PANEL_FOREGROUND_DIM;
                    s.margin_left(6.0).color(config.get().color(dim))
                }),
            ))
            .on_event_stop(listener::Click, move |_, _| common.commented.close())
            .semantics(|node| {
                node.set_role(Role::Button);
                node.set_label("Done");
            })
            .style(move |s| {
                s.height(config.get().editor.line_height() as f32)
                    .items_center()
                    .selectable(false)
                    .cursor(CursorStyle::Pointer)
            });
        Stack::vertical()
            .children((field, done))
            .style(|s| s.size_full().min_height(0.0))
            .into_any()
    }

    fn buttons(&self) -> impl View + use<> {
        let config = self.editor.common.config;
        let work = self.editor.common.commented;
        let edit = {
            let (id, editor) = (self.id.clone(), self.editor.id());
            let comments = self.comments.clone();
            move || comments.open(&id, editor)
        };
        let id = self.id.clone();
        let delete = move || work.change(&id, |comment| comment.delete());
        Stack::horizontal()
            .children((
                clickable_icon(
                    || LapceIcons::COMMENT_EDIT,
                    edit,
                    || false,
                    || false,
                    || "Edit Comment",
                    config,
                ),
                clickable_icon(
                    || LapceIcons::COMMENT_DELETE,
                    delete,
                    || false,
                    || false,
                    || "Delete Comment",
                    config,
                ),
            ))
            .style(move |s| {
                s.absolute()
                    .inset_right(8.0)
                    .height(config.get().editor.line_height() as f32)
                    .items_center()
            })
    }

    fn deleted(&self) -> AnyView {
        let config = self.editor.common.config;
        let keypress = self.editor.common.keypress;
        let work = self.editor.common.commented;
        let id = self.id.clone();
        let key = move || {
            keypress.with(|keypress| {
                let command: &'static str =
                    LapceWorkbenchCommand::UndoDeleteComment.into();
                let keymaps = keypress.command_keymaps.get(command)?;
                let keys = keymaps.first()?.key.iter().map(|key| key.label());
                Some(keys.collect::<Vec<_>>().join(" "))
            })
        };
        let undo = Stack::horizontal()
            .children((
                Label::new("Undo"),
                Label::new(move || key().unwrap_or_default()).style(move |s| {
                    let dim = LapceColor::PANEL_FOREGROUND_DIM;
                    s.margin_left(6.0).color(config.get().color(dim))
                }),
            ))
            .on_event_stop(listener::Click, move |_, _| {
                work.change(&id, |comment| comment.bring_back());
            })
            .semantics(|node| {
                node.set_role(Role::Button);
                node.set_label("Undo");
            })
            .style(move |s| {
                let config = config.get();
                s.margin_left(12.0)
                    .flex_shrink(0.0)
                    .padding_horiz(6.0)
                    .border_radius(6.0)
                    .selectable(false)
                    .cursor(CursorStyle::Pointer)
                    .hover(|s| {
                        s.background(
                            config.color(LapceColor::PANEL_HOVERED_BACKGROUND),
                        )
                    })
            });
        Stack::horizontal()
            .children((
                Label::new("Comment deleted.")
                    .style(|s| s.min_width(0.0).text_ellipsis()),
                undo,
            ))
            .style(move |s| {
                s.items_center()
                    .height(config.get().editor.line_height() as f32)
            })
            .into_any()
    }

    fn body(&self, state: State, comment: Memo<Option<ShownComment>>) -> AnyView {
        let text = match state {
            State::Deleted => self.deleted(),
            State::Written => self.written(),
            State::Open => self.field(),
        };
        let is_deleted = state == State::Deleted;
        let head = (!is_deleted).then(|| self.head(comment).into_any());
        let buttons = (state == State::Written).then(|| self.buttons().into_any());
        let column = Stack::vertical()
            .children(Vec::from_iter(head))
            .children(text)
            .style(move |s| {
                // The way back is there without the buttons.
                let right = if is_deleted { 0.0 } else { RIGHT_OF_TEXT };
                s.height_full()
                    .flex_grow(1.0)
                    .flex_basis(0.0)
                    .min_width(0.0)
                    .padding_right(right)
            });
        Stack::horizontal()
            .children(self.number())
            .children(column)
            .children(Vec::from_iter(buttons))
            .style(|s| s.size_full())
            .into_any()
    }
}

/// Whether a key in the open box is done with it.
pub fn closes(key: &KeyboardEvent) -> bool {
    match &key.key {
        Key::Named(NamedKey::Escape) => key.modifiers.is_empty(),
        Key::Named(NamedKey::Enter) => {
            key.modifiers == Modifiers::CONTROL
                || cfg!(target_os = "macos") && key.modifiers == Modifiers::META
        }
        _ => false,
    }
}

impl IntoView for CommentBox {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let comment = self.comment();
        let place = self.place();
        let state = Memo::new(move |_| {
            comment.with(|comment| match comment {
                Some(of) if of.is_deleted => State::Deleted,
                Some(of) if of.is_open => State::Open,
                _ => State::Written,
            })
        });
        let config = self.editor.common.config;
        let viewport = self.editor.viewport();
        let text = self.editor.editor.clone();
        let work = self.editor.common.commented;
        let editor = self.editor.id();
        let id = self.id.clone();
        let named = id.clone();
        let comments = self.comments.clone();
        self.keep_open_in_view(state, place);
        Stack::new()
            .children_from(
                move || state.get(),
                move |state| self.body(state, comment),
            )
            // A key that the field has no use for.
            .on_event(listener::KeyDown, move |_, key| {
                match closes(key) && state.get_untracked() == State::Open {
                    true => {
                        work.close();
                        EventPropagation::Stop
                    }
                    false => EventPropagation::Continue,
                }
            })
            .on_event_stop(listener::DoubleClick, move |_, _| {
                if state.get_untracked() == State::Written {
                    comments.open(&id, editor);
                }
            })
            .on_event(listener::PointerWheel, move |cx, _| {
                crate::pointer::wheel_to_text(cx, &text)
            })
            .semantics(move |node| {
                node.set_role(Role::Group);
                node.set_label(comment.with(|of| {
                    let number = work.number_of(&named);
                    of.as_ref()
                        .map(|of| name_of(of, number))
                        .unwrap_or_default()
                }));
            })
            .style(move |s| {
                let Some((top, height)) = place.get() else {
                    return s.hide();
                };
                let config = config.get();
                let viewport = viewport.get();
                let is_open = state.get() == State::Open;
                let is_in_view = top < viewport.y1 && top + height > viewport.y0;
                let line = config.editor.line_height() as f64;
                let border = match is_open {
                    true => LapceColor::EDITOR_CARET,
                    false => LapceColor::LAPCE_BORDER,
                };
                s.absolute()
                    .margin_top(top - viewport.y0)
                    .width((viewport.width() - RIGHT_OF_BOX).max(0.0))
                    .height(height)
                    .padding_vert(line / 2.0 - BORDER)
                    .border(BORDER)
                    .border_radius(6.0)
                    .border_color(config.color(border))
                    .background(config.color(LapceColor::PANEL_BACKGROUND))
                    .color(config.color(LapceColor::PANEL_FOREGROUND))
                    .font_family(config.ui.font_family.clone())
                    .font_size(config.ui.font_size() as f32)
                    .line_height(LineHeightValue::Pt(line as f32))
                    .cursor(CursorStyle::Default)
                    .pointer_events_auto()
                    // The open one keeps the focus out of sight.
                    .apply_if(!is_in_view && !is_open, |s| s.hide())
            })
            .debug_name("Comment")
    }
}

/// What a screen reader calls it: "Comment 2 on lines 99 to 104".
fn name_of(comment: &ShownComment, number: Option<u32>) -> String {
    let mut lines = comment.lines();
    if let Some(first) = lines.get_mut(..1) {
        first.make_ascii_lowercase();
    }
    let lines = match lines.starts_with("removed") {
        true => {
            let word = if comment.is_about_one_line() {
                "line"
            } else {
                "lines"
            };
            lines.replacen("removed", &format!("removed {word}"), 1)
        }
        false => lines,
    };
    let number = number.map(|number| format!(" {number}"));
    format!("Comment{} on {lines}", number.unwrap_or_default())
}

/// Hears the keys that the field of an open comment leaves. They run commands of the window tab, and
/// none of the text behind it.
#[derive(Debug)]
pub struct OpenBoxKeys;

impl KeyPressFocus for OpenBoxKeys {
    fn get_mode(&self) -> Mode {
        Mode::Insert
    }

    fn check_condition(&self, _condition: Condition) -> bool {
        false
    }

    fn run_command(
        &self,
        _command: &LapceCommand,
        _count: Option<usize>,
        _mods: Modifiers,
    ) -> CommandExecuted {
        CommandExecuted::No
    }

    fn receive_char(&self, _c: &str) {}

    fn takes_text(&self) -> bool {
        false
    }
}
