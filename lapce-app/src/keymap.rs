use std::{rc::Rc, sync::Arc};

use floem::{
    ParentView, View,
    accesskit::Role,
    event::listener,
    reactive::{
        Effect, Memo, ReadSignal, RwSignal, Scope, SignalGet, SignalUpdate,
        SignalWith,
    },
    style::CursorStyle,
    views::{Decorators, Label, Scroll, Stack, VirtualStack},
};
use lapce_core::mode::Modes;

use crate::{
    app::tooltip_label,
    command::LapceCommand,
    config::{LapceConfig, color::LapceColor},
    keyed_stack::keyed_stack,
    keypress::{
        KeyPress, KeyPressData,
        keymap::{KeyMap, KeyMapPress, Os},
    },
    main_split::Editors,
    text_input::TextInputBuilder,
    window_tab::CommonData,
};

#[derive(Clone)]
pub struct KeymapPicker {
    cmd: RwSignal<Option<LapceCommand>>,
    keymap: RwSignal<Option<KeyMap>>,
    keys: RwSignal<Vec<(KeyMapPress, bool)>>,
}

pub fn keymap_view(editors: Editors, common: Rc<CommonData>) -> impl View {
    let config = common.config;
    let keypress = common.keypress;
    let ui_line_height_memo = common.ui_line_height;
    let ui_line_height = move || ui_line_height_memo.get() * 1.2;
    let modal = Memo::new(move |_| config.get().core.modal);
    let picker = KeymapPicker {
        cmd: RwSignal::new(None),
        keymap: RwSignal::new(None),
        keys: RwSignal::new(Vec::new()),
    };

    let cx = Scope::current();
    let text_input_view = TextInputBuilder::new().build(cx, editors, common.clone());
    let doc = text_input_view.doc_signal();

    let items = move || {
        let doc = doc.get();
        let pattern = doc.buffer.with(|b| b.to_string().to_lowercase());
        let keypress = keypress.get();
        let mut items = keypress
            .commands_with_keymap
            .iter()
            .filter_map(|keymap| {
                let cmd = keypress.commands.get(&keymap.command).cloned()?;

                let cmd_name_contains_pattern =
                    cmd.kind.str().replace('_', " ").contains(&pattern);
                let cmd_desc_contains_pattern = cmd
                    .kind
                    .desc()
                    .map(|desc| desc.to_lowercase().contains(&pattern))
                    .unwrap_or(false);
                let shortcut_contains_pattern =
                    keymap.keys_match_on(&pattern, Os::CURRENT);
                let when_contains_pattern = keymap
                    .when
                    .as_ref()
                    .map(|when| when.to_lowercase().contains(&pattern))
                    .unwrap_or(false);

                if cmd_name_contains_pattern
                    || cmd_desc_contains_pattern
                    || shortcut_contains_pattern
                    || when_contains_pattern
                {
                    Some((cmd, Some(keymap.clone())))
                } else {
                    None
                }
            })
            .collect::<im::Vector<(LapceCommand, Option<KeyMap>)>>();
        items.extend(keypress.commands_without_keymap.iter().filter_map(|cmd| {
            let match_pattern = cmd.kind.str().replace('_', " ").contains(&pattern)
                || cmd
                    .kind
                    .desc()
                    .map(|desc| desc.to_lowercase().contains(&pattern))
                    .unwrap_or(false);
            if !match_pattern {
                return None;
            }
            Some((cmd.clone(), None))
        }));
        items
            .into_iter()
            .enumerate()
            .collect::<floem::imbl::Vector<(usize, (LapceCommand, Option<KeyMap>))>>(
            )
    };

    let view_fn =
        move |(i, (cmd, keymap)): (usize, (LapceCommand, Option<KeyMap>))| {
            let local_keymap = keymap.clone();
            let local_cmd = cmd.clone();
            let name = cmd
                .kind
                .desc()
                .map(|desc| desc.to_string())
                .unwrap_or_else(|| cmd.kind.str().replace('_', " "));
            let row_name = name.clone();
            Stack::new()
                .children((
                    Stack::new()
                        .children(Label::new(name).style(|s| {
                            s.text_ellipsis()
                                .absolute()
                                .items_center()
                                .min_width(0.0)
                                .padding_horiz(10.0)
                                .size_pct(100.0, 100.0)
                        }))
                        .style(move |s| {
                            s.height_pct(100.0)
                                .min_width(0.0)
                                .flex_basis(0.0)
                                .flex_grow(1.0f32)
                                .border_right(1.0)
                                .border_color(
                                    config.get().color(LapceColor::LAPCE_BORDER),
                                )
                        }),
                    {
                        let keymap = keymap.clone();
                        keyed_stack(
                            move || {
                                keymap
                                    .as_ref()
                                    .map(|keymap| {
                                        let text = keymap.text();
                                        keymap
                                            .key
                                            .iter()
                                            .map(|key| key.label())
                                            .filter(|l| !l.is_empty())
                                            .map(|l| (l, text.clone()))
                                            .collect::<Vec<(String, String)>>()
                                    })
                                    .unwrap_or_default()
                            },
                            |k| k.clone(),
                            move |(label, text)| {
                                tooltip_label(
                                    config,
                                    Label::new(label).style(move |s| {
                                        s.padding_horiz(5.0)
                                            .padding_vert(1.0)
                                            .border(1.0)
                                            .border_radius(3.0)
                                            .border_color(
                                                config
                                                    .get()
                                                    .color(LapceColor::LAPCE_BORDER),
                                            )
                                    }),
                                    move || text.clone(),
                                )
                                .style(|s| s.margin_right(5.0))
                            },
                        )
                        .style(move |s| {
                            s.items_center()
                                .padding_horiz(10.0)
                                .min_width(200.0)
                                .height_pct(100.0)
                                .border_right(1.0)
                                .border_color(
                                    config.get().color(LapceColor::LAPCE_BORDER),
                                )
                        })
                    },
                    {
                        let keymap = keymap.clone();
                        let bits = [
                            (Modes::INSERT, "Insert"),
                            (Modes::NORMAL, "Normal"),
                            (Modes::VISUAL, "Visual"),
                            (Modes::TERMINAL, "Terminal"),
                        ];
                        let modes = keymap
                            .as_ref()
                            .map(|keymap| {
                                bits.iter()
                                    .filter_map(|(bit, mode)| {
                                        if keymap.modes.contains(*bit) {
                                            Some(mode.to_string())
                                        } else {
                                            None
                                        }
                                    })
                                    .collect::<Vec<String>>()
                            })
                            .unwrap_or_default();
                        keyed_stack(
                            move || modes.clone(),
                            |m| m.clone(),
                            move |mode| {
                                Label::new(mode.clone()).style(move |s| {
                                    s.padding_horiz(5.0)
                                        .padding_vert(1.0)
                                        .margin_right(5.0)
                                        .border(1.0)
                                        .border_radius(3.0)
                                        .border_color(
                                            config
                                                .get()
                                                .color(LapceColor::LAPCE_BORDER),
                                        )
                                })
                            },
                        )
                        .style(move |s| {
                            s.items_center()
                                .padding_horiz(10.0)
                                .min_width(200.0)
                                .height_pct(100.0)
                                .border_right(1.0)
                                .border_color(
                                    config.get().color(LapceColor::LAPCE_BORDER),
                                )
                                .apply_if(!modal.get(), |s| s.hide())
                        })
                    },
                    Stack::new()
                        .children(
                            Label::new(
                                keymap
                                    .as_ref()
                                    .and_then(|keymap| keymap.when.clone())
                                    .unwrap_or_default(),
                            )
                            .style(|s| {
                                s.text_ellipsis()
                                    .absolute()
                                    .items_center()
                                    .min_width(0.0)
                                    .padding_horiz(10.0)
                                    .size_pct(100.0, 100.0)
                            }),
                        )
                        .style(move |s| {
                            s.height_pct(100.0)
                                .min_width(0.0)
                                .flex_basis(0.0)
                                .flex_grow(1.0f32)
                        }),
                ))
                .on_event_stop(listener::Click, move |_, _| {
                    let keymap = if let Some(keymap) = local_keymap.clone() {
                        keymap
                    } else {
                        KeyMap {
                            command: local_cmd.kind.str().to_string(),
                            key: Vec::new(),
                            modes: Modes::empty(),
                            when: None,
                        }
                    };
                    picker.keymap.set(Some(keymap));
                    picker.cmd.set(Some(local_cmd.clone()));
                    picker.keys.update(|keys| {
                        keys.clear();
                    });
                })
                .semantics(move |node| {
                    node.set_role(Role::ListItem);
                    node.set_label(row_name.clone());
                })
                .style(move |s| {
                    let config = config.get();
                    s.items_center()
                        .height(ui_line_height() as f32)
                        .width_pct(100.0)
                        .apply_if(i % 2 > 0, |s| {
                            s.background(
                                config.color(LapceColor::EDITOR_CURRENT_LINE),
                            )
                        })
                        .border_bottom(1.0)
                        .border_color(config.color(LapceColor::LAPCE_BORDER))
                })
        };

    Stack::new()
        .children((
            Stack::new()
                .children(
                    text_input_view
                        .placeholder(|| "Search Key Bindings".to_string())
                        .style(|s| s.keyboard_navigable())
                        .request_focus(|| {})
                        .style(move |s| {
                            s.width_pct(100.0)
                                .border_radius(6.0)
                                .border(1.0)
                                .border_color(
                                    config.get().color(LapceColor::LAPCE_BORDER),
                                )
                        }),
                )
                .style(|s| s.padding_bottom(10.0).width_pct(100.0)),
            Stack::new()
                .children((
                    Stack::new()
                        .children(Label::new("Command").style(move |s| {
                            s.text_ellipsis().padding_horiz(10.0).min_width(0.0)
                        }))
                        .style(move |s| {
                            s.items_center()
                                .height_pct(100.0)
                                .min_width(0.0)
                                .flex_basis(0.0)
                                .flex_grow(1.0f32)
                                .border_right(1.0)
                                .border_color(
                                    config.get().color(LapceColor::LAPCE_BORDER),
                                )
                        }),
                    Label::new("Key Binding").style(move |s| {
                        s.width(200.0)
                            .items_center()
                            .padding_horiz(10.0)
                            .height_pct(100.0)
                            .border_right(1.0)
                            .border_color(
                                config.get().color(LapceColor::LAPCE_BORDER),
                            )
                    }),
                    Label::new("Modes").style(move |s| {
                        s.width(200.0)
                            .items_center()
                            .padding_horiz(10.0)
                            .height_pct(100.0)
                            .border_right(1.0)
                            .border_color(
                                config.get().color(LapceColor::LAPCE_BORDER),
                            )
                            .apply_if(!modal.get(), |s| s.hide())
                    }),
                    Stack::new()
                        .children(Label::new("When").style(move |s| {
                            s.text_ellipsis().padding_horiz(10.0).min_width(0.0)
                        }))
                        .style(move |s| {
                            s.items_center()
                                .height_pct(100.0)
                                .min_width(0.0)
                                .flex_basis(0.0)
                                .flex_grow(1.0f32)
                        }),
                ))
                .style(move |s| {
                    let config = config.get();
                    s.font_bold()
                        .height(ui_line_height() as f32)
                        .width_pct(100.0)
                        .border_top(1.0)
                        .border_bottom(1.0)
                        .border_color(config.color(LapceColor::LAPCE_BORDER))
                        .background(config.color(LapceColor::EDITOR_CURRENT_LINE))
                }),
            Stack::new()
                .children(
                    Scroll::new(
                        VirtualStack::full(
                            items,
                            |(i, (cmd, keymap)): &(
                                usize,
                                (LapceCommand, Option<KeyMap>),
                            )| {
                                (*i, cmd.kind.str(), keymap.clone())
                            },
                            view_fn,
                        )
                        .item_size_fixed(ui_line_height)
                        .accessible_role(Role::List)
                        .style(|s| s.flex_col().width_pct(100.0)),
                    )
                    .style(|s| s.overflow_x(floem::taffy::Overflow::Hidden))
                    .style(|s| s.absolute().size_pct(100.0, 100.0)),
                )
                .style(|s| s.width_pct(100.0).flex_basis(0.0).flex_grow(1.0f32)),
            keyboard_picker_view(picker, common.ui_line_height, config),
        ))
        .style(|s| {
            s.absolute()
                .size_pct(100.0, 100.0)
                .flex_col()
                .padding_top(20.0)
                .padding_left(20.0)
                .padding_right(20.0)
        })
}

fn keyboard_picker_view(
    picker: KeymapPicker,
    ui_line_height: Memo<f64>,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let picker_cmd = picker.cmd;
    let view = Stack::new()
        .children(
            Stack::new()
                .children((
                    Label::new(move || {
                        picker_cmd.with(|cmd| {
                            cmd.as_ref()
                                .map(|cmd| {
                                    cmd.kind
                                        .desc()
                                        .map(|desc| desc.to_string())
                                        .unwrap_or_else(|| {
                                            cmd.kind.str().replace('_', " ")
                                        })
                                })
                                .unwrap_or_default()
                        })
                    }),
                    keyed_stack(
                        move || {
                            picker
                                .keys
                                .get()
                                .iter()
                                .map(|(key, _)| key.label())
                                .filter(|l| !l.is_empty())
                                .enumerate()
                                .collect::<Vec<(usize, String)>>()
                        },
                        |(i, k)| (*i, k.clone()),
                        move |(_, key)| {
                            Label::new(key.clone()).style(move |s| {
                                s.padding_horiz(5.0)
                                    .padding_vert(1.0)
                                    .margin_right(5.0)
                                    .height(ui_line_height.get() as f32)
                                    .border(1.0)
                                    .border_radius(6.0)
                                    .border_color(
                                        config.get().color(LapceColor::LAPCE_BORDER),
                                    )
                            })
                        },
                    )
                    .style(move |s| {
                        let config = config.get();
                        s.items_center()
                            .justify_center()
                            .width_pct(100.0)
                            .margin_top(20.0)
                            .height((ui_line_height.get() as f32) * 1.2)
                            .border(1.0)
                            .border_radius(6.0)
                            .border_color(config.color(LapceColor::LAPCE_BORDER))
                            .background(config.color(LapceColor::EDITOR_BACKGROUND))
                    }),
                    Stack::new()
                        .children((
                            Label::new("Save")
                                .style(move |s| {
                                    let config = config.get();
                                    s.width(100.0)
                                        .justify_center()
                                        .padding_vert(8.0)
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
                                })
                                .on_event_stop(listener::Click, move |_, _| {
                                    let keymap = picker.keymap.get_untracked();
                                    if let Some(keymap) = keymap {
                                        let keys = picker.keys.get_untracked();
                                        let Some(keys) = to_save(&keys) else {
                                            return;
                                        };
                                        picker.keymap.set(None);
                                        KeyPressData::update_file(&keymap, &keys);
                                    }
                                }),
                            Label::new("Cancel")
                                .style(move |s| {
                                    let config = config.get();
                                    s.margin_left(20.0)
                                        .width(100.0)
                                        .justify_center()
                                        .padding_vert(8.0)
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
                                })
                                .on_event_stop(listener::Click, move |_, _| {
                                    picker.keymap.set(None);
                                }),
                        ))
                        .style(move |s| {
                            let config = config.get();
                            s.items_center()
                                .justify_center()
                                .width_pct(100.0)
                                .margin_top(20.0)
                                .border_color(config.color(LapceColor::LAPCE_BORDER))
                        }),
                ))
                .on_event_stop(listener::PointerDown, |_, _| {})
                .style(move |s| {
                    let config = config.get();
                    s.items_center()
                        .flex_col()
                        .padding(20.0)
                        .width(400.0)
                        .border(1.0)
                        .border_radius(6.0)
                        .border_color(config.color(LapceColor::LAPCE_BORDER))
                        .background(config.color(LapceColor::PANEL_BACKGROUND))
                }),
        )
        .style(|s| s.keyboard_navigable())
        .on_event_stop(listener::KeyDown, move |cx, event| {
            // The picker records every key, Tab and Alt+Arrow included, so floem's focus moves
            // stay off.
            cx.prevent_default();
            let key_event = event;
            if let Some(keypress) = KeyPressData::keypress(key_event) {
                let by_position = config.get_untracked().core.shortcuts_by_position;
                let clears = picker
                    .keys
                    .try_update(|keys| record(keys, &keypress, by_position))
                    .unwrap_or(false);
                if clears {
                    floem::action::reset_dead_keys();
                }
            }
        })
        .on_event_stop(listener::KeyUp, move |_, event| {
            let _key_event = event;
            picker.keys.update(|keys| {
                if let Some((_last_key, last_key_confirmed)) = keys.last_mut() {
                    *last_key_confirmed = true;
                }
            })
        })
        .style(move |s| {
            s.absolute()
                .size_pct(100.0, 100.0)
                .items_center()
                .justify_center()
                .apply_if(picker.keymap.with(|keymap| keymap.is_none()), |s| {
                    s.hide()
                })
        })
        .debug_name("keyboard picker");

    let id = view.id();
    Effect::new(move |_| {
        if picker.keymap.with(|k| k.is_some()) {
            id.request_focus();
        }
    });

    view
}

/// Adds a press to the picker's presses, starting over after two. Returns whether the press is a
/// dead key, whose accent must not compose with the next press.
fn record(
    keys: &mut Vec<(KeyMapPress, bool)>,
    keypress: &KeyPress,
    by_position: bool,
) -> bool {
    if let Some(recorded) = keypress.recorded(by_position) {
        if let Some((last_key, last_key_confirmed)) = keys.last() {
            if !*last_key_confirmed && last_key.is_modifiers() {
                keys.pop();
            }
        }
        if keys.len() == 2 {
            keys.clear();
        }
        keys.push((recorded, false));
    }
    keypress.is_dead()
}

/// The recorded presses to save, or `None` when one of them would not load back as itself.
fn to_save(keys: &[(KeyMapPress, bool)]) -> Option<Vec<KeyMapPress>> {
    keys.iter()
        .map(|(key, _)| key.reads_back().then(|| key.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use floem::{
        event::KeyEvent,
        ui_events::keyboard::{
            Code, Key, KeyboardEvent, Location, Modifiers, NamedKey,
        },
    };

    use super::{record, to_save};
    use crate::keypress::{
        KeyPressData,
        keymap::{KeyMapKey, KeyMapPress},
    };

    fn press(key: Key, code: Code, own: Key, dead_char: Option<char>) -> KeyEvent {
        KeyEvent {
            event: KeyboardEvent {
                key,
                code,
                location: Location::Standard,
                ..Default::default()
            },
            key_without_modifiers: own,
            dead_char,
        }
    }

    #[test]
    fn recording_a_dead_key_writes_its_code_and_clears_its_accent() {
        let de_dead = press(
            Key::Named(NamedKey::Dead),
            Code::Backquote,
            Key::Named(NamedKey::Unidentified),
            Some('^'),
        );
        let e = press(
            Key::Character("e".into()),
            Code::KeyE,
            Key::Character("e".into()),
            None,
        );
        let mut keys = Vec::new();
        let clears: Vec<bool> = [de_dead, e]
            .iter()
            .map(|event| {
                let press = KeyPressData::keypress(event).unwrap();
                record(&mut keys, &press, false)
            })
            .collect();
        assert_eq!(clears, [true, false]);
        let saved: Vec<String> = to_save(&keys)
            .unwrap()
            .iter()
            .map(|press| press.to_string())
            .collect();
        assert_eq!(saved, ["[Backquote]", "e"]);
    }

    #[test]
    fn a_held_modifier_gives_way_to_the_press_it_starts() {
        let ctrl_down = || {
            let mut ctrl = press(
                Key::Named(NamedKey::Control),
                Code::ControlLeft,
                Key::Named(NamedKey::Control),
                None,
            );
            ctrl.event.modifiers = Modifiers::CONTROL;
            ctrl
        };
        let k = |modifiers| {
            let mut k = press(
                Key::Character("k".into()),
                Code::KeyK,
                Key::Character("k".into()),
                None,
            );
            k.event.modifiers = modifiers;
            k
        };
        let recorded = |presses: &[(KeyEvent, bool)]| {
            let mut keys = Vec::new();
            for (event, released) in presses {
                let press = KeyPressData::keypress(event).unwrap();
                record(&mut keys, &press, false);
                if *released && let Some((_, confirmed)) = keys.last_mut() {
                    *confirmed = true;
                }
            }
            keys.iter()
                .map(|(key, _)| key.to_string())
                .collect::<Vec<_>>()
        };
        // Ctrl held into Ctrl+K: the lone Ctrl was only shown while held.
        assert_eq!(
            recorded(&[(ctrl_down(), false), (k(Modifiers::CONTROL), false)]),
            ["Ctrl+k"]
        );
        // Ctrl pressed and released, then K: both presses stay.
        assert_eq!(
            recorded(&[(ctrl_down(), true), (k(Modifiers::empty()), false)]),
            ["Control", "k"]
        );
    }

    #[test]
    fn recorded_presses_save_only_when_each_loads_back() {
        let ctrl_slash = KeyMapPress::parse("ctrl+/").unwrap().remove(0);
        // Turkish `İ` lower-cases to two characters, so no binding can name it.
        let dotted_i = KeyMapPress {
            key: KeyMapKey::Logical(Key::Character("İ".into())),
            mods: Modifiers::empty(),
        };
        assert_eq!(
            to_save(&[(ctrl_slash.clone(), true)]),
            Some(vec![ctrl_slash.clone()])
        );
        assert_eq!(to_save(&[(ctrl_slash, true), (dotted_i, true)]), None);
    }
}
