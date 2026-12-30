use crate::viewport::OnViewport;
use std::{collections::BTreeMap, rc::Rc, sync::Arc, time::Duration};

use floem::{
    HasViewId, IntoView, ParentView, Timer, View, ViewId,
    accesskit::{Role, Toggled},
    event::{Event, EventPropagation, KeyEvent, listener},
    peniko::{
        Color,
        kurbo::{Point, Rect, Size},
    },
    reactive::{
        Effect, Memo, ReadSignal, RwSignal, Scope, SignalGet, SignalUpdate,
        SignalWith,
    },
    style::{AlignItems, CursorStyle},
    text::{Attrs, AttrsList, FamilyOwned, TextBoxEdge, TextLayout},
    ui_events::keyboard::{Key, Modifiers, NamedKey},
    views::{
        Decorators, Empty, Label, Stack, Svg, VirtualStack, VirtualVector,
        scroll::{PropagatePointerWheel, Scroll},
    },
    window::Window,
};
use floem_rope::Rope;
use indexmap::IndexMap;
use inflector::Inflector;
use lapce_core::{buffer::rope_text::RopeText, mode::Mode};
use lapce_rpc::plugin::VoltID;
use serde::Serialize;
use serde_json::Value;

use crate::{
    app::scroll_handle_style,
    command::CommandExecuted,
    config::{
        DropdownInfo, LapceConfig, color::LapceColor, core::CoreConfig,
        editor::EditorConfig, icon::LapceIcons, terminal::TerminalConfig,
        ui::UIConfig,
    },
    focus_target::navigable,
    keyed_stack::keyed_stack,
    keypress::KeyPressFocus,
    main_split::Editors,
    plugin::InstalledVoltData,
    text_input::TextInputBuilder,
    window_tab::CommonData,
};

#[derive(Debug, Clone)]
pub enum SettingsValue {
    Float(f64),
    Integer(i64),
    String(String),
    Bool(bool),
    Dropdown(DropdownInfo),
    Empty,
}

impl From<serde_json::Value> for SettingsValue {
    fn from(v: serde_json::Value) -> Self {
        match v {
            serde_json::Value::Number(n) => {
                if n.is_f64() {
                    SettingsValue::Float(n.as_f64().unwrap())
                } else {
                    SettingsValue::Integer(n.as_i64().unwrap())
                }
            }
            serde_json::Value::String(s) => SettingsValue::String(s),
            serde_json::Value::Bool(b) => SettingsValue::Bool(b),
            _ => SettingsValue::Empty,
        }
    }
}

#[derive(Clone, Debug)]
struct SettingsItem {
    kind: String,
    name: String,
    field: String,
    description: String,
    filter_text: String,
    value: SettingsValue,
    serde_value: Value,
    pos: RwSignal<Point>,
    size: RwSignal<Size>,
    // this is only the header that give an visual separation between different type of settings
    header: bool,
}

#[derive(Clone, Debug)]
struct SettingsData {
    items: RwSignal<im::Vector<SettingsItem>>,
    kinds: RwSignal<im::Vector<(String, RwSignal<Point>)>>,
    plugin_items: RwSignal<im::Vector<SettingsItem>>,
    plugin_kinds: RwSignal<im::Vector<(String, RwSignal<Point>)>>,
    filtered_items: RwSignal<im::Vector<SettingsItem>>,
    common: Rc<CommonData>,
}

impl KeyPressFocus for SettingsData {
    fn get_mode(&self) -> lapce_core::mode::Mode {
        Mode::Insert
    }

    fn check_condition(
        &self,
        _condition: crate::keypress::condition::Condition,
    ) -> bool {
        false
    }

    fn run_command(
        &self,
        _command: &crate::command::LapceCommand,
        _count: Option<usize>,
        _mods: Modifiers,
    ) -> crate::command::CommandExecuted {
        CommandExecuted::No
    }

    fn receive_char(&self, _c: &str) {}

    fn takes_text(&self) -> bool {
        false
    }
}

impl VirtualVector<SettingsItem> for SettingsData {
    fn total_len(&self) -> usize {
        self.filtered_items.get_untracked().len()
    }

    fn slice(
        &self,
        _range: std::ops::Range<usize>,
    ) -> impl Iterator<Item = SettingsItem> {
        Box::new(self.filtered_items.get().into_iter())
    }
}

impl SettingsData {
    pub fn new(
        cx: Scope,
        installed_plugin: RwSignal<IndexMap<VoltID, InstalledVoltData>>,
        common: Rc<CommonData>,
    ) -> Self {
        fn into_settings_map(
            data: &impl Serialize,
        ) -> serde_json::Map<String, serde_json::Value> {
            match serde_json::to_value(data).unwrap() {
                serde_json::Value::Object(h) => h,
                _ => serde_json::Map::default(),
            }
        }

        let config = common.config;
        let plugin_items = cx.create_rw_signal(im::Vector::new());
        let plugin_kinds = cx.create_rw_signal(im::Vector::new());
        let filtered_items = cx.create_rw_signal(im::Vector::new());
        let items = cx.create_rw_signal(im::Vector::new());
        let kinds = cx.create_rw_signal(im::Vector::new());
        cx.create_effect(move |_| {
            let config = config.get();

            let mut data_items = im::Vector::new();
            let mut data_kinds = im::Vector::new();
            let mut item_height_accum = 0.0;
            for (kind, fields, descs, mut settings_map) in [
                (
                    "Core",
                    &CoreConfig::FIELDS[..],
                    &CoreConfig::DESCS[..],
                    into_settings_map(&config.core),
                ),
                (
                    "Editor",
                    &EditorConfig::FIELDS[..],
                    &EditorConfig::DESCS[..],
                    into_settings_map(&config.editor),
                ),
                (
                    "UI",
                    &UIConfig::FIELDS[..],
                    &UIConfig::DESCS[..],
                    into_settings_map(&config.ui),
                ),
                (
                    "Terminal",
                    &TerminalConfig::FIELDS[..],
                    &TerminalConfig::DESCS[..],
                    into_settings_map(&config.terminal),
                ),
            ] {
                let pos = cx.create_rw_signal(Point::new(0.0, item_height_accum));
                data_items.push_back(SettingsItem {
                    kind: kind.to_string(),
                    name: "".to_string(),
                    field: "".to_string(),
                    filter_text: "".to_string(),
                    description: "".to_string(),
                    value: SettingsValue::Empty,
                    serde_value: Value::Null,
                    pos,
                    size: cx.create_rw_signal(Size::ZERO),
                    header: true,
                });
                data_kinds.push_back((kind.to_string(), pos));
                for (name, desc) in fields.iter().zip(descs.iter()) {
                    let field = name.replace('_', "-");

                    let (value, serde_value) = if let Some(dropdown) =
                        config.get_dropdown_info(&kind.to_lowercase(), &field)
                    {
                        // By its entries alone: the box follows the value itself, and
                        // keeps the focus as an entry is picked.
                        let entries = dropdown.items.iter().cloned().collect();
                        (SettingsValue::Dropdown(dropdown), entries)
                    } else {
                        let value = settings_map.remove(&field).unwrap();
                        (SettingsValue::from(value.clone()), value)
                    };

                    let name = format!(
                        "{kind}: {}",
                        name.replace('_', " ").to_title_case()
                    );
                    let kind = kind.to_lowercase();
                    let filter_text = format!("{kind} {name} {desc}").to_lowercase();
                    let filter_text =
                        format!("{filter_text}{}", filter_text.replace(' ', ""));
                    data_items.push_back(SettingsItem {
                        kind,
                        name,
                        field,
                        filter_text,
                        description: desc.to_string(),
                        value,
                        pos: cx.create_rw_signal(Point::ZERO),
                        size: cx.create_rw_signal(Size::ZERO),
                        serde_value,
                        header: false,
                    });
                    item_height_accum += 50.0;
                }
            }

            filtered_items.set(data_items.clone());
            items.set(data_items);

            let plugins = installed_plugin.get();
            let mut setting_items = im::Vector::new();
            let mut plugin_kinds_tmp = im::Vector::new();
            for (_, volt) in plugins {
                let meta = volt.meta.get();
                let kind = meta.name;
                let plugin_config = config.plugins.get(&kind);
                if let Some(config) = meta.config {
                    let pos =
                        cx.create_rw_signal(Point::new(0.0, item_height_accum));
                    setting_items.push_back(SettingsItem {
                        kind: meta.display_name.clone(),
                        name: "".to_string(),
                        field: "".to_string(),
                        filter_text: "".to_string(),
                        description: "".to_string(),
                        value: SettingsValue::Empty,
                        serde_value: Value::Null,
                        pos,
                        size: cx.create_rw_signal(Size::ZERO),
                        header: true,
                    });
                    plugin_kinds_tmp.push_back((meta.display_name.clone(), pos));

                    {
                        let mut local_items = Vec::new();
                        for (name, config) in config {
                            let field = name.clone();

                            let name = format!(
                                "{}: {}",
                                meta.display_name,
                                name.replace('_', " ").to_title_case()
                            );
                            let desc = config.description;
                            let filter_text =
                                format!("{kind} {name} {desc}").to_lowercase();
                            let filter_text = format!(
                                "{filter_text}{}",
                                filter_text.replace(' ', "")
                            );

                            let value = plugin_config
                                .and_then(|config| config.get(&field).cloned())
                                .unwrap_or(config.default);
                            let value = SettingsValue::from(value);

                            let item = SettingsItem {
                                kind: kind.clone(),
                                name,
                                field,
                                filter_text,
                                description: desc.to_string(),
                                value,
                                pos: cx.create_rw_signal(Point::ZERO),
                                size: cx.create_rw_signal(Size::ZERO),
                                serde_value: Value::Null,
                                header: false,
                            };
                            local_items.push(item);
                            item_height_accum += 50.0;
                        }
                        local_items.sort_by_key(|i| i.name.clone());
                        setting_items.extend(local_items.into_iter());
                    }
                }
            }
            plugin_items.set(setting_items);
            plugin_kinds.set(plugin_kinds_tmp);
            kinds.set(data_kinds);
        });

        Self {
            filtered_items,
            plugin_items,
            plugin_kinds,
            items,
            kinds,
            common,
        }
    }
}

pub fn settings_view(
    installed_plugins: RwSignal<IndexMap<VoltID, InstalledVoltData>>,
    editors: Editors,
    common: Rc<CommonData>,
) -> impl View {
    let config = common.config;

    let cx = Scope::current();
    let settings_data = SettingsData::new(cx, installed_plugins, common.clone());
    let view_settings_data = settings_data.clone();
    let plugin_kinds = settings_data.plugin_kinds;

    let search_editor = editors.make_local(cx, common);
    let search_editor_id = search_editor.id();
    let doc = search_editor.doc_signal();

    let items = settings_data.items;
    let kinds = settings_data.kinds;
    let filtered_items_signal = settings_data.filtered_items;
    Effect::new(move |_| {
        let doc = doc.get();
        let pattern = doc.buffer.with(|b| b.to_string().to_lowercase());
        let plugin_items = settings_data.plugin_items.get();
        let mut items = items.get();
        if pattern.is_empty() {
            items.extend(plugin_items);
            filtered_items_signal.set(items);
            return;
        }

        let mut filtered_items = im::Vector::new();
        // A group's title shows above its first match.
        let mut title = None;
        for item in items.iter().chain(&plugin_items) {
            if item.header {
                title = Some(item);
            } else if item.filter_text.contains(&pattern) {
                filtered_items.extend(title.take().cloned());
                filtered_items.push_back(item.clone());
            }
        }
        filtered_items_signal.set(filtered_items);
    });

    let ensure_visible = RwSignal::new(Rect::ZERO);
    let settings_width = RwSignal::new(0.0_f64);
    let is_narrow = move || settings_width.get() < 480.0;
    let horizontal_padding = move || if is_narrow() { 12.0 } else { 50.0 };
    let settings_content_size = RwSignal::new(Size::ZERO);
    let scroll_pos = RwSignal::new(Point::ZERO);

    // The groups whose title is in the list. Another one's place is where it was shown last.
    let shown_kinds = Memo::new(move |_| {
        filtered_items_signal.with(|items| {
            let titles = items.iter().filter(|item| item.header);
            titles
                .map(|item| (item.kind.clone(), item.pos))
                .collect::<Vec<_>>()
        })
    });
    let is_shown = move |pos: RwSignal<Point>| {
        shown_kinds.with(|kinds| kinds.iter().any(|(_, shown)| *shown == pos))
    };
    let current_kind = Memo::new(move |_| {
        let scroll_y = scroll_pos.get().y + 30.0;
        shown_kinds.with(|kinds| {
            let above = kinds.iter().rev().find(|(_, pos)| pos.get().y < scroll_y);
            above.or(kinds.first()).map(|(kind, _)| kind.clone())
        })
    });

    let switcher_item = move |k: String,
                              pos: Rc<dyn Fn() -> Option<RwSignal<Point>>>,
                              margin: f32| {
        let kind = k.clone();
        let pos_of_style = pos.clone();
        Stack::new()
            .children(
                Label::new(move || k.clone())
                    .style(move |s| s.text_ellipsis().padding_left(margin)),
            )
            .on_event_stop(listener::Click, move |_, _| {
                if let Some(pos) = pos() {
                    ensure_visible.set(
                        settings_content_size
                            .get_untracked()
                            .to_rect()
                            .with_origin(pos.get_untracked()),
                    );
                }
            })
            .style(move |s| {
                let config = config.get();
                let s = s.padding_horiz(20.0).width_full().apply_if(
                    current_kind.get().as_ref() == Some(&kind),
                    |s| {
                        s.background(
                            config.color(LapceColor::PANEL_CURRENT_BACKGROUND),
                        )
                    },
                );
                if pos_of_style().is_none() {
                    return s.color(config.color(LapceColor::EDITOR_DIM));
                }
                s.hover(|s| {
                    s.cursor(CursorStyle::Pointer).background(
                        config.color(LapceColor::PANEL_HOVERED_BACKGROUND),
                    )
                })
                .active(|s| {
                    s.background(
                        config.color(LapceColor::PANEL_HOVERED_ACTIVE_BACKGROUND),
                    )
                })
            })
    };

    let switcher = || {
        Stack::new()
            .children((
                keyed_stack(
                    move || kinds.get().clone(),
                    |(k, _)| k.clone(),
                    move |(k, pos)| {
                        switcher_item(
                            k,
                            Rc::new(move || is_shown(pos).then_some(pos)),
                            0.0,
                        )
                    },
                )
                .style(|s| s.flex_col().width_full()),
                Stack::new()
                    .children((
                        switcher_item(
                            "Plugin Settings".to_string(),
                            Rc::new(move || {
                                plugin_kinds.with(|kinds| {
                                    let mut places = kinds.iter().map(|k| k.1);
                                    places.find(|pos| is_shown(*pos))
                                })
                            }),
                            0.0,
                        ),
                        keyed_stack(
                            move || plugin_kinds.get(),
                            |(k, _)| k.clone(),
                            move |(k, pos)| {
                                switcher_item(
                                    k,
                                    Rc::new(move || is_shown(pos).then_some(pos)),
                                    10.0,
                                )
                            },
                        )
                        .style(|s| s.flex_col().width_full()),
                    ))
                    .style(move |s| {
                        s.width_full()
                            .flex_col()
                            .apply_if(plugin_kinds.with(|k| k.is_empty()), |s| {
                                s.hide()
                            })
                    }),
            ))
            .style(move |s| {
                s.width_full()
                    .flex_col()
                    .line_height(1.8)
                    .font_size(config.get().ui.font_size() as f32 + 1.0)
            })
    };

    Stack::new()
        .children((
            Stack::new()
                .children({
                    Scroll::new({
                        Stack::new()
                            .children(switcher())
                            .style(|s| s.padding_vert(20.0).width_full())
                    })
                    .style(|s| s.overflow_x(floem::taffy::Overflow::Hidden))
                    .style(|s| s.absolute().size_full())
                })
                .style(move |s| {
                    s.height_full()
                        .width(200.0)
                        .apply_if(is_narrow(), |s| s.hide())
                        .border_right(1.0)
                        .border_color(config.get().color(LapceColor::LAPCE_BORDER))
                }),
            Stack::new()
                .children((
                    Stack::new()
                        .children({
                            TextInputBuilder::new()
                                .build_editor(search_editor)
                                .placeholder(|| "Search Settings".to_string())
                                .style(move |s| {
                                    s.width_full()
                                        .border_radius(6.0)
                                        .border(1.0)
                                        .border_color(
                                            config
                                                .get()
                                                .color(LapceColor::LAPCE_BORDER),
                                        )
                                })
                                .request_focus(|| {})
                        })
                        .style(move |s| {
                            s.padding_horiz(horizontal_padding()).padding_vert(20.0)
                        }),
                    Stack::new()
                        .children({
                            Scroll::new({
                                keyed_stack(
                                    move || filtered_items_signal.get(),
                                    |item| {
                                        (
                                            item.kind.clone(),
                                            item.name.clone(),
                                            item.serde_value.clone(),
                                        )
                                    },
                                    move |item| {
                                        settings_item_view(
                                            editors,
                                            view_settings_data.clone(),
                                            item,
                                        )
                                    },
                                )
                                .style(move |s| {
                                    s.flex_col()
                                        .padding_horiz(horizontal_padding())
                                        .min_width_full()
                                        .max_width(400.0)
                                })
                            })
                            .on_viewport(move |rect| {
                                scroll_pos.set(rect.origin());
                            })
                            .ensure_visible(move || ensure_visible.get())
                            .on_event_stop(
                                floem::event::listener::LayoutChanged,
                                move |_, e| {
                                    let rect = e.new_box;
                                    settings_content_size.set(rect.size());
                                },
                            )
                            .style(|s| s.absolute().size_full())
                        })
                        .style(|s| s.size_full()),
                ))
                .style(|s| s.flex_col().size_full()),
        ))
        .style(|s| s.absolute().size_full())
        .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
            settings_width.set(e.new_box.width());
        })
        .debug_name("Settings")
        .on_cleanup(move || {
            editors.remove(search_editor_id);
        })
}

fn settings_item_view(
    editors: Editors,
    settings_data: SettingsData,
    item: SettingsItem,
) -> impl View + use<> {
    let config = settings_data.common.config;

    let is_ticked = if let SettingsValue::Bool(is_ticked) = &item.value {
        Some(*is_ticked)
    } else {
        None
    };

    let timer = RwSignal::new(None::<Timer>);

    let editor_value = match &item.value {
        SettingsValue::Float(n) => Some(n.to_string()),
        SettingsValue::Integer(n) => Some(n.to_string()),
        SettingsValue::String(s) => Some(s.to_string()),
        SettingsValue::Bool(_) => None,
        SettingsValue::Dropdown(_) => None,
        SettingsValue::Empty => None,
    };

    let view = {
        let item = item.clone();
        move || {
            let cx = Scope::current();
            if let Some(editor_value) = editor_value {
                let text_input_view = TextInputBuilder::new()
                    .value(editor_value)
                    .build(cx, editors, settings_data.common);

                let doc = text_input_view.doc_signal();

                let kind = item.kind.clone();
                let field = item.field.clone();
                let item_value = item.value.clone();
                Effect::new(move |last| {
                    let doc = doc.get_untracked();
                    let rev = doc.buffer.with(|b| b.rev());
                    if last.is_none() {
                        return rev;
                    }
                    if last == Some(rev) {
                        return rev;
                    }
                    let kind = kind.clone();
                    let field = field.clone();
                    let buffer = doc.buffer;
                    let item_value = item_value.clone();
                    if let Some(earlier) = timer.get_untracked() {
                        earlier.cancel();
                    }
                    let latest =
                        Timer::after(Duration::from_millis(500), move || {
                            if timer.try_get_untracked().is_none() {
                                return;
                            }

                            let value = buffer.with_untracked(|b| b.to_string());
                            // FIXME: Figure out how to block certain keys in inputs and not hate myself
                            let value = value.trim();
                            let value = match &item_value {
                                SettingsValue::Float(_) => {
                                    value.parse::<f64>().ok().and_then(|v| {
                                        serde::Serialize::serialize(
                                            &v,
                                            toml_edit::ser::ValueSerializer::new(),
                                        )
                                        .ok()
                                    })
                                }
                                SettingsValue::Integer(_) => {
                                    value.parse::<i64>().ok().and_then(|v| {
                                        serde::Serialize::serialize(
                                            &v,
                                            toml_edit::ser::ValueSerializer::new(),
                                        )
                                        .ok()
                                    })
                                }
                                _ => serde::Serialize::serialize(
                                    &value,
                                    toml_edit::ser::ValueSerializer::new(),
                                )
                                .ok(),
                            };

                            if let Some(value) = value {
                                LapceConfig::update_file(&kind, &field, value);
                            }
                        });
                    timer.set(Some(latest));

                    rev
                });

                text_input_view
                    .style(move |s| {
                        s.width_full()
                            .max_width(300.0)
                            .border(1.0)
                            .border_radius(6.0)
                            .border_color(
                                config.get().color(LapceColor::LAPCE_BORDER),
                            )
                    })
                    .into_any()
            } else if let SettingsValue::Dropdown(dropdown) = &item.value {
                let expanded = RwSignal::new(false);
                let current_value = RwSignal::new(String::new());
                {
                    let (kind, field) = (item.kind.clone(), item.field.clone());
                    Effect::new(move |_| {
                        let info =
                            config.with(|c| c.get_dropdown_info(&kind, &field));
                        let current = info.and_then(|info| {
                            let items = info.items;
                            items.get(info.active_index).or(items.last()).cloned()
                        });
                        current_value.set(current.unwrap_or_default());
                    });
                }

                dropdown_view(
                    &item,
                    current_value,
                    dropdown,
                    expanded,
                    settings_data.common.window_common.layout_size,
                    config,
                )
                .into_any()
            } else if item.header {
                Label::new(move || item.kind.clone())
                    .style(move |s| {
                        let config = config.get();
                        s.line_height(2.0)
                            .font_bold()
                            .width_full()
                            .padding_horiz(10.0)
                            .font_size(config.ui.font_size() as f32 + 2.0)
                            .background(config.color(LapceColor::PANEL_BACKGROUND))
                    })
                    .into_any()
            } else {
                Empty::new().into_any()
            }
        }
    };

    // A click on it sets the box: it is no wider than the box and its words.
    let box_and_words = Stack::new().style(move |s| {
        s.apply_if(is_ticked.is_some(), |s| {
            s.align_self(AlignItems::START).max_width_full()
        })
    });

    Stack::new()
        .children((
            Label::new(move || item.name.clone()).style(move |s| {
                s.font_bold()
                    .text_ellipsis()
                    .min_width(0.0)
                    .max_width_full()
                    .line_height(1.8)
                    .font_size(config.get().ui.font_size() as f32 + 1.0)
            }),
            box_and_words.children((
                Label::new(move || item.description.clone()).style(move |s| {
                    s.min_width(0.0)
                        .max_width_full()
                        .line_height(1.8)
                        .apply_if(is_ticked.is_some(), |s| {
                            s.margin_left(config.get().ui.font_size() as f32 + 8.0)
                        })
                        .apply_if(item.header, |s| s.hide())
                }),
                if let Some(is_ticked) = is_ticked {
                    let checked = RwSignal::new(is_ticked);

                    let kind = item.kind.clone();
                    let field = item.field.clone();
                    Effect::new(move |last| {
                        let checked = checked.get();
                        if last.is_none() {
                            return;
                        }
                        if let Ok(value) = serde::Serialize::serialize(
                            &checked,
                            toml_edit::ser::ValueSerializer::new(),
                        ) {
                            LapceConfig::update_file(&kind, &field, value);
                        }
                    });

                    Stack::new()
                        .children(
                            Stack::new()
                                .children((
                                    checkbox(move || checked.get(), config),
                                    Label::new(|| " ".to_string())
                                        .style(|s| s.line_height(1.8)),
                                ))
                                .style(|s| s.items_center()),
                        )
                        .on_event_stop(listener::Click, move |_, _| {
                            checked.update(|checked| {
                                *checked = !*checked;
                            });
                        })
                        .style(move |s| navigable(s, &config.get()))
                        .style(|s| {
                            s.absolute()
                                .cursor(CursorStyle::Pointer)
                                .size_full()
                                .items_start()
                        })
                } else {
                    Stack::new().children(Empty::new()).style(|s| s.hide())
                },
            )),
            view().style(move |s| s.apply_if(!item.header, |s| s.margin_top(6.0))),
        ))
        .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
            let rect = e.new_box;
            if item.header {
                item.pos.set(rect.origin());
            }
            let old_size = item.size.get_untracked();
            let new_size = rect.size();
            if old_size != new_size {
                item.size.set(new_size);
            }
        })
        .style(|s| {
            s.flex_col()
                .padding_vert(10.0)
                .min_width_full()
                .max_width(300.0)
        })
}

pub fn checkbox(
    checked: impl Fn() -> bool + 'static,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let toggled = move || match checked() {
        true => Toggled::True,
        false => Toggled::False,
    };
    checkbox_of_a_part(toggled, config)
}

/// One that has a dash where only a part is checked, as [`Toggled::Mixed`].
pub fn checkbox_of_a_part(
    toggled: impl Fn() -> Toggled + 'static,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    const TICK: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="-2 -2 16 16"><polygon points="5.19,11.83 0.18,7.44 1.82,5.56 4.81,8.17 10,1.25 12,2.75" /></svg>"#;
    const DASH: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="-2 -2 16 16"><rect x="1" y="5" width="10" height="2" /></svg>"#;
    let toggled = Rc::new(toggled);
    let shown = toggled.clone();
    let icon = move || match shown() {
        Toggled::True => TICK.to_string(),
        Toggled::Mixed => DASH.to_string(),
        Toggled::False => String::new(),
    };

    Svg::new(icon)
        .semantics(move |node| {
            node.set_role(Role::CheckBox);
            node.set_toggled(toggled());
        })
        .style(move |s| {
            let config = config.get();
            let size = config.ui.font_size() as f32;
            let color = config.color(LapceColor::EDITOR_FOREGROUND);

            s.min_width(size)
                .size(size, size)
                .color(color)
                .border_color(color)
                .border(1.)
                .border_radius(2.)
        })
}

struct BTreeMapVirtualList(BTreeMap<String, String>);

impl VirtualVector<(String, String)> for BTreeMapVirtualList {
    fn total_len(&self) -> usize {
        self.0.len()
    }

    fn slice(
        &self,
        range: std::ops::Range<usize>,
    ) -> impl Iterator<Item = (String, String)> {
        Box::new(
            self.0
                .iter()
                .enumerate()
                .filter_map(|(index, (k, v))| {
                    if range.contains(&index) {
                        Some((k.to_string(), v.to_string()))
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
                .into_iter(),
        )
    }
}

fn color_section_list(
    kind: &str,
    header: &str,
    list: impl Fn() -> BTreeMap<String, String> + 'static,
    max_width: Memo<f64>,
    text_height: Memo<f64>,
    editors: Editors,
    common: Rc<CommonData>,
) -> impl View {
    let config = common.config;

    let kind = kind.to_string();
    Stack::new()
        .children((
            Label::new(header).style(|s| {
                s.margin_top(10)
                    .margin_horiz(20)
                    .font_bold()
                    .line_height(2.0)
            }),
            VirtualStack::full(
                move || BTreeMapVirtualList(list()),
                move |(key, _)| key.to_owned(),
                move |(key, value)| {
                    let cx = Scope::current();
                    let text_input_view = TextInputBuilder::new()
                        .value(value.clone())
                        .build(cx, editors, common.clone());
                    let doc = text_input_view.doc_signal();

                    {
                        let kind = kind.clone();
                        let key = key.clone();
                        let doc = text_input_view.doc_signal();
                        Effect::new(move |_| {
                            let doc = doc.get_untracked();
                            let config = config.get();
                            let current =
                                doc.buffer.with_untracked(|b| b.to_string());

                            let value = match kind.as_str() {
                                "base" => config.color_theme.base.get(&key),
                                "ui" => config.color_theme.ui.get(&key),
                                "syntax" => config.color_theme.syntax.get(&key),
                                _ => None,
                            };

                            if let Some(value) = value {
                                if value != &current {
                                    doc.reload(Rope::from(value.to_string()), true);
                                }
                            }
                        });
                    }

                    {
                        let timer = RwSignal::new(None::<Timer>);
                        let kind = kind.clone();
                        let field = key.clone();
                        Effect::new(move |last| {
                            let doc = doc.get_untracked();

                            let rev = doc.buffer.with(|b| b.rev());
                            if last.is_none() {
                                return rev;
                            }
                            if last == Some(rev) {
                                return rev;
                            }
                            let kind = kind.clone();
                            let field = field.clone();
                            let buffer = doc.buffer;
                            if let Some(earlier) = timer.get_untracked() {
                                earlier.cancel();
                            }
                            let latest = Timer::after(
                                Duration::from_millis(500),
                                move || {
                                    if timer.try_get_untracked().is_some() {
                                        let value =
                                            buffer.with_untracked(|b| b.to_string());

                                        let config = config.get_untracked();
                                        let default = match kind.as_str() {
                                            "base" => config
                                                .default_color_theme()
                                                .base
                                                .get(&field),
                                            "ui" => config
                                                .default_color_theme()
                                                .ui
                                                .get(&field),
                                            "syntax" => config
                                                .default_color_theme()
                                                .syntax
                                                .get(&field),
                                            _ => None,
                                        };

                                        if default != Some(&value) {
                                            let value = serde::Serialize::serialize(
                                                &value,
                                                toml_edit::ser::ValueSerializer::new(
                                                ),
                                            )
                                            .ok();

                                            if let Some(value) = value {
                                                LapceConfig::update_file(
                                                    &format!("color-theme.{kind}"),
                                                    &field,
                                                    value,
                                                );
                                            }
                                        } else {
                                            LapceConfig::reset_setting(
                                                &format!("color-theme.{kind}"),
                                                &field,
                                            );
                                        }
                                    }
                                },
                            );
                            timer.set(Some(latest));

                            rev
                        });
                    }

                    let local_kind = kind.clone();
                    let local_key = key.clone();
                    Stack::new()
                        .children((
                            Label::new(&key).style(move |s| {
                                s.width(max_width.get())
                                    .margin_left(20)
                                    .margin_right(10)
                            }),
                            text_input_view.style(move |s| {
                                s.width(150.0)
                                    .margin_vert(6)
                                    .border(1)
                                    .border_radius(6)
                                    .border_color(
                                        config.get().color(LapceColor::LAPCE_BORDER),
                                    )
                            }),
                            Empty::new().style(move |s| {
                                let size = text_height.get() + 12.0;
                                let config = config.get();
                                let color = match local_kind.as_str() {
                                    "base" => config.color.base.get(&local_key),
                                    "ui" => config.color.ui.get(&local_key).copied(),
                                    "syntax" => {
                                        config.color.syntax.get(&local_key).copied()
                                    }
                                    _ => None,
                                };
                                s.border(1)
                                    .border_radius(6)
                                    .size(size, size)
                                    .margin_left(10)
                                    .border_color(
                                        config.color(LapceColor::LAPCE_BORDER),
                                    )
                                    .background(color.unwrap_or_else(|| {
                                        config.color(LapceColor::EDITOR_FOREGROUND)
                                    }))
                            }),
                            {
                                let kind = kind.clone();
                                let key = key.clone();
                                let local_key = key.clone();
                                let local_kind = kind.clone();
                                Label::new("Reset")
                                    .on_event_stop(listener::Click, move |_, _| {
                                        LapceConfig::reset_setting(
                                            &format!("color-theme.{local_kind}"),
                                            &local_key,
                                        );
                                    })
                                    .style(move |s| {
                                        let doc = doc.get_untracked();
                                        let config = config.get();
                                        let buffer = doc.buffer;
                                        let content = buffer.with(|b| b.to_string());

                                        let same = match kind.as_str() {
                                            "base" => {
                                                config
                                                    .default_color_theme()
                                                    .base
                                                    .get(&key)
                                                    == Some(&content)
                                            }
                                            "ui" => {
                                                config
                                                    .default_color_theme()
                                                    .ui
                                                    .get(&key)
                                                    == Some(&content)
                                            }
                                            "syntax" => {
                                                config
                                                    .default_color_theme()
                                                    .syntax
                                                    .get(&key)
                                                    == Some(&content)
                                            }
                                            _ => false,
                                        };

                                        s.margin_left(10)
                                            .padding(6)
                                            .cursor(CursorStyle::Pointer)
                                            .border(1)
                                            .border_radius(6)
                                            .border_color(
                                                config
                                                    .color(LapceColor::LAPCE_BORDER),
                                            )
                                            .apply_if(same, |s| s.hide())
                                            .active(|s| {
                                                s.background(config.color(
                                                    LapceColor::PANEL_BACKGROUND,
                                                ))
                                            })
                                    })
                            },
                        ))
                        .style(|s| s.items_center())
                },
            )
            .item_size_fixed(move || text_height.get() + 24.0)
            .style(|s| s.flex_col().padding_right(20)),
        ))
        .style(|s| s.flex_col())
}

pub fn theme_color_settings_view(
    editors: Editors,
    common: Rc<CommonData>,
) -> impl View {
    let config = common.config;

    let text_height = Memo::new(move |_| {
        let mut text_layout = TextLayout::new();
        let config = config.get();
        let family: Vec<FamilyOwned> =
            FamilyOwned::parse_list(&config.ui.font_family).collect();
        let attrs = Attrs::new()
            .family(&family)
            .font_size(config.ui.font_size() as f32);
        let attrs_list = AttrsList::new(attrs);
        text_layout.set_text("W", attrs_list, None);
        text_layout.size().height
    });

    let max_width = Memo::new(move |_| {
        let mut text_layout = TextLayout::new();
        let config = config.get();
        let family: Vec<FamilyOwned> =
            FamilyOwned::parse_list(&config.ui.font_family).collect();
        let attrs = Attrs::new()
            .family(&family)
            .font_size(config.ui.font_size() as f32);
        let attrs_list = AttrsList::new(attrs);

        let mut max_width = 0.0;
        for key in config.color_theme.ui.keys() {
            text_layout.set_text(key, attrs_list.clone(), None);
            let width = text_layout.size().width;
            if width > max_width {
                max_width = width;
            }
        }
        for key in config.color_theme.syntax.keys() {
            text_layout.set_text(key, attrs_list.clone(), None);
            let width = text_layout.size().width;
            if width > max_width {
                max_width = width;
            }
        }
        max_width
    });

    let cx = Scope::current();
    let search_editor = editors.make_local(cx, common.clone());
    let search_editor_id = search_editor.id();
    let buffer = search_editor.doc_signal().get_untracked().buffer;

    Scroll::new(
        Stack::new()
            .children((
                Stack::new()
                    .children({
                        TextInputBuilder::new()
                            .build_editor(search_editor)
                            .placeholder(|| "Search Settings".to_string())
                            .style(move |s| {
                                s.width_full()
                                    .border_radius(6.0)
                                    .border(1.0)
                                    .border_color(
                                        config.get().color(LapceColor::LAPCE_BORDER),
                                    )
                            })
                            .request_focus(|| {})
                    })
                    .style(|s| s.padding_vert(20.0).padding_horiz(20.0)),
                color_section_list(
                    "base",
                    "Base Colors",
                    move || {
                        let filter = buffer.get().text().to_string();
                        config.with(|c| {
                            c.color_theme
                                .base
                                .0
                                .iter()
                                .filter_map(|x| {
                                    if x.0.contains(&filter) {
                                        Some((x.0.clone(), x.1.clone()))
                                    } else {
                                        None
                                    }
                                })
                                .collect::<BTreeMap<String, String>>()
                        })
                    },
                    max_width,
                    text_height,
                    editors,
                    common.clone(),
                ),
                color_section_list(
                    "syntax",
                    "Syntax Colors",
                    move || {
                        let filter = buffer.get().text().to_string();
                        config.with(|c| {
                            c.color_theme
                                .syntax
                                .iter()
                                .filter_map(|x| {
                                    if x.0.contains(&filter) {
                                        Some((x.0.clone(), x.1.clone()))
                                    } else {
                                        None
                                    }
                                })
                                .collect::<BTreeMap<String, String>>()
                        })
                    },
                    max_width,
                    text_height,
                    editors,
                    common.clone(),
                ),
                color_section_list(
                    "ui",
                    "UI Colors",
                    move || {
                        let filter = buffer.get().text().to_string();
                        config.with(|c| {
                            c.color_theme
                                .ui
                                .iter()
                                .filter_map(|x| {
                                    if x.0.contains(&filter) {
                                        Some((x.0.clone(), x.1.clone()))
                                    } else {
                                        None
                                    }
                                })
                                .collect::<BTreeMap<String, String>>()
                        })
                    },
                    max_width,
                    text_height,
                    editors,
                    common.clone(),
                ),
            ))
            .style(|s| s.flex_col()),
    )
    .style(|s| s.absolute().size_full())
    .debug_name("Theme Color Settings")
    .on_cleanup(move || {
        editors.remove(search_editor_id);
    })
}

fn dropdown_view(
    item: &SettingsItem,
    current_value: RwSignal<String>,
    dropdown: &DropdownInfo,
    expanded: RwSignal<bool>,
    window_size: Memo<Size>,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View + use<> {
    let window_origin = RwSignal::new(Point::ZERO);
    let size = RwSignal::new(Size::ZERO);
    let overlay_id = RwSignal::new(None);
    let input = Stack::new();
    let input_id = input.view_id();
    let list_id = RwSignal::new(None);

    {
        let item = item.to_owned();
        let dropdown = dropdown.to_owned();
        Effect::new(move |_| {
            if expanded.get() {
                let item = item.clone();
                let dropdown = dropdown.clone();
                let id = Window::current().add_overlay(move || {
                    let list = dropdown_scroll(
                        &item.clone(),
                        current_value,
                        &dropdown.clone(),
                        expanded,
                        input_id,
                        window_origin,
                        size,
                        window_size,
                        config,
                    );
                    // Tab goes by it: the list comes right behind its box.
                    list.id().set_style_parent(input_id);
                    list_id.set(Some(list.id()));
                    list
                });
                overlay_id.set(id);
            } else if let Some(id) = overlay_id.get_untracked() {
                Window::current().remove_overlay(id);
                overlay_id.set(None);
            }
        });
    }

    input
        .children((
            Label::new(move || current_value.get()).style(move |s| {
                s.text_ellipsis()
                    .width_full()
                    .padding_horiz(10.0)
                    .selectable(false)
            }),
            Stack::new()
                .children(
                    Svg::new(move || {
                        if expanded.get() {
                            config.get().ui_svg(LapceIcons::CLOSE)
                        } else {
                            config.get().ui_svg(LapceIcons::DROPDOWN_ARROW)
                        }
                    })
                    .style(move |s| {
                        let config = config.get();
                        let size = config.ui.icon_size() as f32;
                        s.size(size, size)
                            .color(config.color(LapceColor::LAPCE_ICON_ACTIVE))
                    }),
                )
                .style(|s| s.padding_right(4.0)),
        ))
        .semantics({
            let name = item.name.clone();
            move |node| {
                node.set_role(Role::ComboBox);
                node.set_label(name.clone());
                node.set_value(current_value.get());
                node.set_expanded(expanded.get());
            }
        })
        .on_event_stop(listener::Click, move |_, _| {
            expanded.update(|expanded| {
                *expanded = !*expanded;
            });
        })
        .on_event_stop(floem::event::listener::VisualChanged, move |_, e| {
            let point = e.visual_window_origin();
            window_origin.set(point);
            if expanded.get_untracked() {
                input_id.request_focus();
                expanded.set(false);
            }
        })
        .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
            let rect = e.new_box;
            size.set(rect.size());
        })
        .style(move |s| {
            s.items_center()
                .cursor(CursorStyle::Pointer)
                .border_color(config.get().color(LapceColor::LAPCE_BORDER))
                .border(1.0)
                .border_radius(6.0)
                .width_full()
                .max_width(250.0)
                .line_height(1.8)
        })
        .style(move |s| navigable(s, &config.get()))
        .on_event_stop(listener::FocusLost, move |cx, _| {
            let is_in_list = list_id
                .get_untracked()
                .is_some_and(|list: ViewId| cx.window_state.is_focus_within(list));
            if expanded.get_untracked() && !is_in_list {
                expanded.set(false);
            }
        })
        .on_cleanup(move || {
            if let Some(id) = overlay_id.get_untracked() {
                Window::current().remove_overlay(id);
            }
        })
}

#[allow(clippy::too_many_arguments)]
fn dropdown_scroll(
    item: &SettingsItem,
    current_value: RwSignal<String>,
    dropdown: &DropdownInfo,
    expanded: RwSignal<bool>,
    input_id: ViewId,
    window_origin: RwSignal<Point>,
    input_size: RwSignal<Size>,
    window_size: Memo<Size>,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View + use<> {
    let items = dropdown.items.clone();
    let current = items
        .iter()
        .position(|item| *item == current_value.get_untracked());
    let marked = RwSignal::new(current.unwrap_or(0));
    let close = move || {
        input_id.request_focus();
        expanded.set(false);
    };
    let pick: Rc<dyn Fn(usize)> = {
        let items = items.clone();
        let kind = item.kind.clone();
        let field = item.field.clone();
        Rc::new(move |index| {
            let Some(item) = items.get(index) else {
                return;
            };
            current_value.set(item.clone());
            if let Ok(value) = serde::Serialize::serialize(
                item,
                toml_edit::ser::ValueSerializer::new(),
            ) {
                LapceConfig::update_file(&kind, &field, value);
            }
            close();
        })
    };
    let entry = |(index, name): (usize, &String)| {
        let pick = pick.clone();
        let label = Label::new(name.clone()).style(|s| {
            s.text_ellipsis()
                .width_full()
                .padding_left(8.0)
                .padding_right(10.0)
                .selectable(false)
        });
        let name = name.clone();
        Stack::new()
            .children(label)
            .semantics(move |node| {
                node.set_role(Role::ListBoxOption);
                node.set_label(name.clone());
                node.set_selected(marked.get() == index);
            })
            .on_event_stop(listener::Click, move |_, _| pick(index))
            .style(move |s| {
                let config = config.get();
                s.width_full()
                    .cursor(CursorStyle::Pointer)
                    .border_left(2.0)
                    .border_color(Color::TRANSPARENT)
                    .apply_if(marked.get() == index, |s| {
                        s.background(
                            config.color(LapceColor::PANEL_CURRENT_BACKGROUND),
                        )
                        .border_color(
                            config.color(LapceColor::LAPCE_TAB_ACTIVE_UNDERLINE),
                        )
                    })
                    .hover(|s| {
                        s.background(
                            config.color(LapceColor::PANEL_HOVERED_BACKGROUND),
                        )
                    })
            })
    };
    let entries: Vec<_> = items.iter().enumerate().map(entry).collect();
    let entry_ids: Vec<_> = entries.iter().map(|entry| entry.view_id()).collect();
    let last = items.len().saturating_sub(1);

    let scroll_size = RwSignal::new(Size::ZERO);

    Scroll::new(
        Stack::new()
            .children(entries)
            .style(|s| s.flex_col().width_full().cursor(CursorStyle::Pointer)),
    )
    .scroll_to_view(move || entry_ids.get(marked.get()).copied())
    .style(|s| s.overflow_x(floem::taffy::Overflow::Hidden))
    .style(move |s| {
        s.width_full()
            .max_height(200.0)
            .set(PropagatePointerWheel, false)
            .text_center_edge(TextBoxEdge::Cap)
    })
    .semantics({
        let name = item.name.clone();
        move |node| {
            node.set_role(Role::ListBox);
            node.set_label(name.clone());
        }
    })
    .style(|s| s.keyboard_navigable())
    .request_focus(|| {})
    .on_event(listener::KeyDown, move |_, KeyEvent { event, .. }| {
        let Key::Named(key) = event.key else {
            return EventPropagation::Continue;
        };
        let to = match key {
            NamedKey::ArrowDown => marked.get_untracked() + 1,
            NamedKey::ArrowUp => marked.get_untracked().saturating_sub(1),
            NamedKey::Home => 0,
            NamedKey::End => last,
            NamedKey::Escape => {
                close();
                return EventPropagation::Stop;
            }
            _ => return EventPropagation::Continue,
        };
        marked.set(to.min(last));
        EventPropagation::Stop
    })
    .on_event_stop(listener::Click, move |cx, _| {
        // A click on the scroll bar comes here too.
        if matches!(cx.triggered_by, Some(Event::Key(_))) {
            pick(marked.get_untracked());
        }
    })
    .on_event_stop(listener::FocusLost, move |cx, _| {
        // A press on the box gives the focus to its label.
        let is_in_input = cx.window_state.is_focus_within(input_id);
        if expanded.get_untracked() && !is_in_input {
            expanded.set(false);
        }
    })
    .on_event_stop(listener::PointerMove, move |_, _| {})
    // The list closes without the focus, which the press would give to an entry's label.
    .on_event_stop(listener::PointerDown, move |cx, _| cx.prevent_default())
    .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
        let rect = e.new_box;
        scroll_size.set(rect.size());
    })
    .style(move |s| {
        let config = config.get();
        let window_origin = window_origin.get();
        let window_size = window_size.get();
        let input_size = input_size.get();
        let scroll_size = scroll_size.get();

        let x = if window_origin.x + scroll_size.width + 5.0 > window_size.width {
            window_size.width - scroll_size.width - 5.0
        } else {
            window_origin.x
        };

        let y = if window_origin.y + input_size.height + scroll_size.height + 5.0
            > window_size.height
        {
            window_origin.y - scroll_size.height + 1.0
        } else {
            window_origin.y + input_size.height - 1.0
        };

        s.width(input_size.width)
            .line_height(1.8)
            .font_size(config.ui.font_size() as f32)
            .font_family(config.ui.font_family.clone())
            .color(config.color(LapceColor::EDITOR_FOREGROUND))
            .background(config.color(LapceColor::EDITOR_BACKGROUND))
            .class(floem::views::scroll::ScrollHandleClass, |s| {
                scroll_handle_style(s, &config)
            })
            .border(1)
            .border_radius(6.0)
            .border_color(config.color(LapceColor::LAPCE_BORDER))
            .box_shadow_blur(3.0)
            .box_shadow_color(config.color(LapceColor::LAPCE_DROPDOWN_SHADOW))
            .inset_left(x)
            .inset_top(y)
    })
}
