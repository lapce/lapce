use std::{
    fmt,
    rc::Rc,
    sync::{Arc, atomic::AtomicU64},
};

use floem::{
    ParentView, View,
    accesskit::Role,
    event::{EventPropagation, Phase, listener},
    reactive::{
        Effect, ReadSignal, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith,
    },
    style::{CursorStyle, Style, TextOverflow},
    text::{OverflowWrap, WordBreak},
    ui_events::keyboard::{Key, NamedKey},
    views::{Decorators, Label, Stack, Svg},
};

use crate::{
    config::{LapceConfig, color::LapceColor, icon::LapceIcons},
    focus_target::{FocusTarget, FocusTargets, focus_target_view, navigable},
    keyed_stack::keyed_stack,
    typing::Typing,
    window_tab::CommonData,
};

#[derive(Clone)]
pub struct AlertButton {
    pub text: String,
    pub action: Rc<dyn Fn()>,
}

impl fmt::Debug for AlertButton {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = f.debug_struct("AlertButton");
        s.field("text", &self.text);
        s.finish()
    }
}

/// Text that takes as many lines as it needs. A word that is too long for one, as a path can be, is
/// broken.
pub fn wrapped(s: Style) -> Style {
    s.text_overflow(TextOverflow::Wrap {
        overflow_wrap: OverflowWrap::Anywhere,
        word_break: WordBreak::Normal,
    })
}

#[derive(Clone)]
pub struct AlertBoxData {
    pub active: RwSignal<bool>,
    pub title: RwSignal<String>,
    pub msg: RwSignal<String>,
    pub buttons: RwSignal<Vec<AlertButton>>,
    /// Whether something is lost by an answer, or has gone wrong.
    pub is_warning: RwSignal<bool>,
    /// Whether Enter gives the first answer.
    pub enter_answers: RwSignal<bool>,
    /// Whether it asks about unsaved text as Lapce is about to leave.
    pub is_leaving: RwSignal<bool>,
    /// Runs as Cancel or Escape ends it.
    pub on_cancel: RwSignal<Option<Rc<dyn Fn()>>>,
    pub config: ReadSignal<Arc<LapceConfig>>,
    typing: Typing,
}

impl AlertBoxData {
    pub fn new(cx: Scope, common: Rc<CommonData>) -> Self {
        Self {
            active: cx.create_rw_signal(false),
            title: cx.create_rw_signal("".to_string()),
            msg: cx.create_rw_signal("".to_string()),
            buttons: cx.create_rw_signal(Vec::new()),
            is_warning: cx.create_rw_signal(false),
            enter_answers: cx.create_rw_signal(false),
            is_leaving: cx.create_rw_signal(false),
            on_cancel: cx.create_rw_signal(None),
            config: common.config,
            typing: common.window_common.typing.clone(),
        }
    }
}

pub fn alert_box(
    alert_data: AlertBoxData,
    focus_targets: FocusTargets,
) -> impl View {
    let config = alert_data.config;
    let active = alert_data.active;
    let title = alert_data.title;
    let msg = alert_data.msg;
    let buttons = alert_data.buttons;
    let is_warning = alert_data.is_warning;
    let enter_answers = alert_data.enter_answers;
    let on_cancel = alert_data.on_cancel;
    let typing = alert_data.typing;
    let cancel = move || {
        let then = on_cancel.get_untracked();
        active.set(false);
        if let Some(then) = then {
            then();
        }
    };
    let button_id = AtomicU64::new(0);
    // An answer can hold what has to end with the question.
    Effect::new(move |was_active| {
        let is_active = active.get();
        if !is_active {
            buttons.set(Vec::new());
            on_cancel.set(None);
            if was_active == Some(true) {
                typing.key();
            }
        }
        is_active
    });

    Stack::new()
        .children({
            let alert = Stack::new()
                .children({
                    Stack::new()
                        .children((
                            Svg::new(move || {
                                config.get().ui_svg(LapceIcons::WARNING)
                            })
                            .style(move |s| {
                                s.size(50.0, 50.0)
                                    .margin_bottom(20.0)
                                    .color(
                                        config.get().color(LapceColor::LAPCE_WARN),
                                    )
                                    .apply_if(!is_warning.get(), |s| s.hide())
                            }),
                            Label::new(move || title.get()).style(move |s| {
                                wrapped(s)
                                    .line_height(1.4)
                                    .width_full()
                                    .font_bold()
                                    .font_size(
                                        (config.get().ui.font_size() + 1) as f32,
                                    )
                            }),
                            Label::new(move || msg.get()).style(move |s| {
                                wrapped(s)
                                    .line_height(1.4)
                                    .width_full()
                                    .margin_top(10.0)
                            }),
                            keyed_stack(
                                move || {
                                    buttons.get().into_iter().enumerate()
                                },
                                move |_button| {
                                    button_id.fetch_add(
                                        1,
                                        std::sync::atomic::Ordering::Relaxed,
                                    )
                                },
                                move |(at, button)| {
                                    let is_enters =
                                        move || at == 0 && enter_answers.get();
                                    Label::new(move || button.text.clone())
                                        .on_event_stop(
                                            listener::Click,
                                            move |_, _| {
                                                (button.action)();
                                            },
                                        )
                                        .style(move |s| navigable(s, &config.get()))
                                        .style(move |s| {
                                            let config = config.get();
                                            s.margin_top(10.0)
                                    .width_full()
                                    .justify_center()
                                    .font_size((config.ui.font_size() + 1) as f32)
                                    .line_height(1.6)
                                    .border(1.0)
                                    .border_radius(6.0)
                                    .border_color(
                                        config.color(LapceColor::LAPCE_BORDER),
                                    )
                                    .hover(|s| {
                                        s.cursor(CursorStyle::Pointer).background(
                                            config.color(
                                                LapceColor::PANEL_HOVERED_BACKGROUND,
                                            ),
                                        )
                                    })
                                    .active(|s| {
                                        s.background(config.color(
                                    LapceColor::PANEL_HOVERED_ACTIVE_BACKGROUND,
                                ))
                                    })
                                    .apply_if(is_enters(), |s| {
                                        let ground = config.color(
                                            LapceColor::LAPCE_BUTTON_PRIMARY_BACKGROUND,
                                        );
                                        s.color(config.color(
                                            LapceColor::LAPCE_BUTTON_PRIMARY_FOREGROUND,
                                        ))
                                        .border_color(ground)
                                        .background(ground)
                                        .hover(|s| {
                                            s.background(ground.multiply_alpha(0.8))
                                        })
                                        .active(|s| {
                                            s.background(ground.multiply_alpha(0.6))
                                        })
                                    })
                                        })
                                },
                            )
                            .style(|s| s.flex_col().width_full().margin_top(10.0)),
                            Label::new(|| "Cancel".to_string())
                                .on_event_stop(listener::Click, move |_, _| cancel())
                                .style(move |s| navigable(s, &config.get()))
                                .style(move |s| {
                                    let config = config.get();
                                    s.margin_top(20.0)
                                        .width_full()
                                        .justify_center()
                                        .font_size(
                                            (config.ui.font_size() + 1) as f32,
                                        )
                                        .line_height(1.5)
                                        .border(1.0)
                                        .border_radius(6.0)
                                        .border_color(
                                            config.color(LapceColor::LAPCE_BORDER),
                                        )
                                        .hover(|s| {
                                            s.cursor(CursorStyle::Pointer)
                                                .background(config.color(
                                                LapceColor::PANEL_HOVERED_BACKGROUND,
                                            ))
                                        })
                                        .active(|s| {
                                            s.background(config.color(
                                    LapceColor::PANEL_HOVERED_ACTIVE_BACKGROUND,
                                ))
                                        })
                                }),
                        ))
                        .style(|s| s.flex_col().items_center().width_full())
                })
                .on_event_stop(listener::PointerDown, |_, _| {})
                .style(move |s| {
                    let config = config.get();
                    s.padding(20.0)
                        .width(250.0)
                        .border(1.0)
                        .border_radius(6.0)
                        .border_color(config.color(LapceColor::LAPCE_BORDER))
                        .color(config.color(LapceColor::EDITOR_FOREGROUND))
                        .background(config.color(LapceColor::PANEL_BACKGROUND))
                });
            focus_target_view(
                alert,
                focus_targets,
                FocusTarget::Alert,
                Role::AlertDialog,
                move || title.get(),
            )
            .on_event(listener::KeyDown, move |cx, event| {
                match event.key {
                    Key::Named(NamedKey::Escape) => {
                        cancel();
                        EventPropagation::Stop
                    }
                    // On an answer that has the focus it is that one's.
                    Key::Named(NamedKey::Enter)
                        if cx.phase == Phase::Target
                            && !event.repeat
                            && enter_answers.get_untracked() =>
                    {
                        let first = buttons.with_untracked(|b| b.first().cloned());
                        if let Some(first) = first {
                            (first.action)();
                        }
                        EventPropagation::Stop
                    }
                    _ => EventPropagation::Continue,
                }
            })
        })
        .on_event_stop(listener::PointerDown, move |_, _| {})
        .style(move |s| {
            s.absolute()
                .size_full()
                .items_center()
                .justify_center()
                .apply_if(!active.get(), |s| s.hide())
                .background(
                    config
                        .get()
                        .color(LapceColor::LAPCE_DROPDOWN_SHADOW)
                        .multiply_alpha(0.5),
                )
        })
        .debug_name("Alert Box")
}
