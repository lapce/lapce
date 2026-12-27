//! A line under the caret for a command that can't do what it is for.

use std::rc::Rc;

use floem::{
    IntoView, ParentView,
    accesskit::{Live, Role},
    event::listener,
    peniko::kurbo::{Point, Size, Vec2},
    reactive::{RwSignal, SignalGet, SignalUpdate, SignalWith},
    style::CursorStyle,
    taffy::FlexWrap,
    views::{Decorators, Label, Stack, editor::id::EditorId},
};
use lapce_core::cursor::CursorAffinity;

use crate::{
    command::LapceWorkbenchCommand, config::color::LapceColor,
    window_tab::WindowTabData,
};

/// Why a text takes no edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadOnly {
    /// Review is on.
    InReview,
    /// The text is a side of the difference of a file that is deleted.
    Deleted,
    /// The text is the old side of a difference, which takes no edit with review off either.
    Old,
    /// The text is that of git's index, of a file that a sparse checkout leaves out.
    NotOnDisk,
}

impl ReadOnly {
    pub const fn words(self) -> &'static str {
        match self {
            ReadOnly::InReview => "Read only in review.",
            ReadOnly::Deleted => "Read only: this file is deleted.",
            ReadOnly::Old => "Read only: this is the old text.",
            ReadOnly::NotOnDisk => "Read only: this file is not on disk.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaretNote {
    pub editor_id: EditorId,
    pub why: ReadOnly,
}

/// The [`CaretNote`] of a window tab, while there is one.
pub struct CaretNoteView {
    tab: Rc<WindowTabData>,
    size: RwSignal<Size>,
}

impl CaretNoteView {
    pub fn new(tab: Rc<WindowTabData>) -> Self {
        Self {
            size: RwSignal::new(Size::ZERO),
            tab,
        }
    }

    /// Under the caret's row, or over it where the window ends, and the width it can have.
    fn place(&self) -> impl Fn() -> Option<(Point, f64)> + 'static {
        let tab = self.tab.clone();
        let size = self.size;
        move || {
            let note = tab.common.caret_note.get()?;
            let editor = tab.main_split.active_editor.get()?;
            if editor.id() != note.editor_id {
                return None;
            }
            let viewport = editor.viewport().get();
            let offset = editor.cursor().with(|cursor| cursor.offset());
            let (above, below) = editor
                .editor
                .points_of_offset(offset, CursorAffinity::Forward);
            if below.y <= viewport.y0 || above.y >= viewport.y1 {
                return None;
            }
            let origin = editor.window_origin().get()
                - tab.common.window_origin.get().to_vec2();
            let size = size.get();
            let window = tab.layout_rect.get().size();
            let mut place =
                origin + Vec2::new(below.x - viewport.x0, below.y - viewport.y0);
            if place.y + size.height > window.height {
                place.y = origin.y + above.y - viewport.y0 - size.height;
            }
            let end = (origin.x + viewport.width()).min(window.width);
            place.x = place.x.min(end - size.width - 1.0).max(origin.x);
            Some((place, viewport.width()))
        }
    }
}

impl IntoView for CaretNoteView {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Self::Intermediate {
        let place = self.place();
        let Self { tab, size } = self;
        let rect_in_window = tab.common.caret_note_rect;
        let config = tab.common.config;
        let note = tab.common.caret_note;
        let words = Label::new(move || {
            note.get().map(|note| note.why.words()).unwrap_or_default()
        })
        .style(|s| s.selectable(false));
        let keypress = tab.common.keypress;
        let key = Label::new(move || {
            keypress.with(|keypress| {
                let command: &str = (&LapceWorkbenchCommand::ToggleReview).into();
                let keymaps = keypress.command_keymaps.get(command);
                let keymap = keymaps.and_then(|keymaps| keymaps.first());
                keymap
                    .map(|keymap| {
                        let keys: Vec<_> =
                            keymap.key.iter().map(|key| key.label()).collect();
                        keys.join(" ")
                    })
                    .unwrap_or_default()
            })
        })
        .style(move |s| {
            s.margin_left(6.0)
                .color(config.get().color(LapceColor::PANEL_FOREGROUND_DIM))
        });
        let turn_off = Stack::horizontal()
            .children((Label::new("Turn Off"), key))
            .on_event_stop(listener::Click, move |_, _| tab.turn_review_off(false))
            .semantics(|node| {
                node.set_role(Role::Button);
                node.set_label("Turn Off");
            })
            .style(move |s| {
                let config = config.get();
                let is_in_review = note
                    .get()
                    .is_some_and(|note| note.why == ReadOnly::InReview);
                s.padding_horiz(8.0)
                    .padding_vert(2.0)
                    .border(1.0)
                    .border_radius(6.0)
                    .border_color(config.color(LapceColor::LAPCE_BORDER))
                    .selectable(false)
                    .cursor(CursorStyle::Pointer)
                    .hover(|s| {
                        s.background(
                            config.color(LapceColor::PANEL_HOVERED_BACKGROUND),
                        )
                    })
                    .apply_if(!is_in_review, |s| s.hide())
            });
        Stack::new()
            .children((words, turn_off))
            .on_event_stop(listener::LayoutChanged, move |_, event| {
                size.set(event.new_box.size());
            })
            .on_event_stop(listener::VisualChanged, move |_, event| {
                rect_in_window.set(event.new_visual_aabb);
            })
            .on_event_stop(listener::PointerMove, |_, _| {})
            .on_event_stop(listener::PointerDown, |_, _| {})
            .semantics(|node| node.set_live(Live::Polite))
            .style(move |s| {
                let Some((place, width)) = place() else {
                    return s.hide();
                };
                let config = config.get();
                s.absolute()
                    .margin_left(place.x)
                    .margin_top(place.y)
                    .max_width(width)
                    .items_center()
                    .flex_wrap(FlexWrap::Wrap)
                    .gap(8.0)
                    .padding(6.0)
                    .padding_left(10.0)
                    .border(1.0)
                    .border_radius(6.0)
                    .border_color(config.color(LapceColor::LAPCE_BORDER))
                    .color(config.color(LapceColor::PANEL_FOREGROUND))
                    .background(config.color(LapceColor::HOVER_BACKGROUND))
            })
            .debug_name("Caret Note Layer")
    }
}
