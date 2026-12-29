//! The button of Review: what it does in words, and its key.

use std::sync::Arc;

use floem::{
    IntoView, ParentView,
    accesskit::Role,
    event::listener,
    reactive::{ReadSignal, RwSignal, SignalGet, SignalWith},
    style::CursorStyle,
    views::{Decorators, Label, Stack},
};

use crate::{
    config::{LapceConfig, color::LapceColor},
    keypress::KeyPressData,
    window_tab::CommonData,
};

pub struct Action {
    pub name: String,
    pub key: ActionKey,
}

#[derive(Clone, Copy)]
pub enum ActionKey {
    /// That of a command, which does the same.
    Of(&'static str),
    Named(&'static str),
    None,
}

/// It is there while there is an action for it.
pub struct ActionButton<A> {
    keypress: RwSignal<KeyPressData>,
    config: ReadSignal<Arc<LapceConfig>>,
    action: A,
    on_press: Box<dyn Fn()>,
}

impl<A: Fn() -> Option<Action> + Copy + 'static> ActionButton<A> {
    pub fn new(common: &CommonData, action: A) -> Self {
        Self {
            keypress: common.keypress,
            config: common.config,
            action,
            on_press: Box::new(|| {}),
        }
    }

    pub fn on_press(mut self, on_press: impl Fn() + 'static) -> Self {
        self.on_press = Box::new(on_press);
        self
    }
}

impl<A: Fn() -> Option<Action> + Copy + 'static> IntoView for ActionButton<A> {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Self::Intermediate {
        let Self {
            keypress,
            config,
            action,
            on_press,
        } = self;
        let name = move || action().map(|action| action.name).unwrap_or_default();
        let key = move || match action()?.key {
            ActionKey::Named(key) => Some(key.to_string()),
            ActionKey::Of(command) => keypress.with(|keypress| {
                let keymap = keypress.command_keymaps.get(command)?.first()?;
                let keys = keymap.key.iter().map(|key| key.label());
                Some(keys.collect::<Vec<_>>().join(" "))
            }),
            ActionKey::None => None,
        };
        let key_label =
            Label::new(move || key().unwrap_or_default()).style(move |s| {
                s.margin_left(6.0)
                    .color(config.get().color(LapceColor::PANEL_FOREGROUND_DIM))
                    .apply_if(key().is_none(), |s| s.hide())
            });
        Stack::horizontal()
            .children((Label::new(name), key_label))
            .on_event_stop(listener::Click, move |_, _| on_press())
            .semantics(move |node| {
                node.set_role(Role::Button);
                node.set_label(name());
            })
            .style(move |s| {
                let config = config.get();
                s.padding_horiz(8.0)
                    .padding_vert(2.0)
                    .border(1.0)
                    .border_radius(6.0)
                    .border_color(config.color(LapceColor::LAPCE_BORDER))
                    .color(config.color(LapceColor::PANEL_FOREGROUND))
                    .flex_shrink(0.0f32)
                    .selectable(false)
                    .cursor(CursorStyle::Pointer)
                    .hover(|s| {
                        s.background(
                            config.color(LapceColor::PANEL_HOVERED_BACKGROUND),
                        )
                    })
                    .apply_if(action().is_none(), |s| s.hide())
            })
    }
}
