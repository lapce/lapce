use std::{rc::Rc, sync::Arc};

use floem::{
    AnyView, IntoView, ParentView, View,
    accesskit::Role,
    event::{EventPropagation, listener},
    kurbo::{Point, Size},
    reactive::{Memo, ReadSignal, RwSignal, SignalGet, SignalUpdate, SignalWith},
    style::{CursorStyle, Style},
    taffy::AlignItems,
    ui_events::pointer::PointerButton,
    unit::LengthAuto,
    views::{Decorators, Empty, Label, Stack, Tab},
};

use super::{
    branches_view::BranchesPanel,
    debug_view::debug_panel,
    global_search_view::global_search_panel,
    kind::PanelKind,
    plugin_view::plugin_panel,
    position::{PanelContainerPosition, PanelPosition},
    problem_view::problem_panel,
    review_view::ReviewPanel,
    source_control_view::source_control_panel,
    terminal_view::terminal_panel,
};
use crate::{
    app::{clickable_icon_base, clickable_icon_with_state},
    config::{LapceConfig, color::LapceColor, icon::LapceIcons},
    file_explorer::view::file_explorer_panel,
    focus_target::{FocusTarget, focus_target_view},
    keyed_stack::keyed_stack,
    panel::{
        call_hierarchy_view::show_hierarchy_panel, document_symbol::symbol_panel,
        implementation_view::implementation_panel,
        references_view::references_panel,
    },
    window_tab::{DragContent, WindowTabData},
};

pub fn foldable_panel_section(
    header: impl View + 'static,
    child: impl View + 'static,
    open: RwSignal<bool>,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    Stack::new().children((
        Stack::horizontal()
            .children((
                clickable_icon_base(
                    move || {
                        if open.get() {
                            LapceIcons::PANEL_FOLD_DOWN
                        } else {
                            LapceIcons::PANEL_FOLD_UP
                        }
                    },
                    None::<Box<dyn Fn()>>,
                    || false,
                    || false,
                    config,
                ),
                header
                    .style(|s| s.align_items(AlignItems::CENTER).padding_left(3.0)),
            ))
            .style(move |s| {
                s.padding_horiz(10.0)
                    .padding_vert(6.0)
                    .width_full()
                    .cursor(CursorStyle::Pointer)
                    .background(config.get().color(LapceColor::EDITOR_BACKGROUND))
            })
            .on_event_stop(listener::Click, move |_, _| {
                open.update(|open| *open = !*open);
            }),
        child.style(move |s| s.apply_if(!open.get(), |s| s.hide())),
    ))
}

/// A builder for creating a foldable panel out of sections
pub struct PanelBuilder {
    views: Vec<AnyView>,
    config: ReadSignal<Arc<LapceConfig>>,
    position: PanelPosition,
}
impl PanelBuilder {
    pub fn new(
        config: ReadSignal<Arc<LapceConfig>>,
        position: PanelPosition,
    ) -> Self {
        Self {
            views: Vec::new(),
            config,
            position,
        }
    }

    fn add_general(
        mut self,
        name: &'static str,
        height: Option<LengthAuto>,
        view: impl View + 'static,
        open: RwSignal<bool>,
        style: impl Fn(Style) -> Style + 'static,
    ) -> Self {
        let position = self.position;
        let view = foldable_panel_section(
            Label::new(name).style(move |s| s.selectable(false)),
            view,
            open,
            self.config,
        )
        .style(move |s| {
            let s = s.width_full().flex_col();
            // Use the manual height if given, otherwise if we're open behave flex,
            // otherwise, do nothing so that there's no height
            let s = if open.get() {
                if let Some(height) = height {
                    s.height(height)
                } else {
                    s.flex_grow(1.0f32).flex_basis(0.0)
                }
            } else if position.is_bottom() {
                s.flex_grow(0.3f32).flex_basis(0.0)
            } else {
                s
            };

            style(s)
        });
        self.views.push(view.into_any());
        self
    }

    /// Add a view to the panel
    pub fn add(
        self,
        name: &'static str,
        view: impl View + 'static,
        open: RwSignal<bool>,
    ) -> Self {
        self.add_general(name, None, view, open, std::convert::identity)
    }

    /// Add a view to the panel with a custom style applied to the overall header+section-content
    pub fn add_style(
        self,
        name: &'static str,
        view: impl View + 'static,
        open: RwSignal<bool>,
        style: impl Fn(Style) -> Style + 'static,
    ) -> Self {
        self.add_general(name, None, view, open, style)
    }

    /// Add a view to the panel with a custom height that is only used when the panel is open
    pub fn add_height(
        self,
        name: &'static str,
        height: impl Into<LengthAuto>,
        view: impl View + 'static,
        open: RwSignal<bool>,
    ) -> Self {
        self.add_general(
            name,
            Some(height.into()),
            view,
            open,
            std::convert::identity,
        )
    }

    /// Add a view to the panel with a custom height that is only used when the panel is open
    /// and a custom style applied to the overall header+section-content
    pub fn add_height_style(
        self,
        name: &'static str,
        height: impl Into<LengthAuto>,
        view: impl View + 'static,
        open: RwSignal<bool>,
        style: impl Fn(Style) -> Style + 'static,
    ) -> Self {
        self.add_general(name, Some(height.into()), view, open, style)
    }

    /// Add a view to the panel with a custom height that is only used when the panel is open
    pub fn add_height_pct(
        self,
        name: &'static str,
        height: f64,
        view: impl View + 'static,
        open: RwSignal<bool>,
    ) -> Self {
        self.add_general(
            name,
            Some(LengthAuto::Pct(height)),
            view,
            open,
            std::convert::identity,
        )
    }

    /// Build the panel into a view
    pub fn build(self) -> impl View {
        Stack::new().children(self.views).style(move |s| {
            s.width_full()
                .apply_if(!self.position.is_bottom(), |s| s.flex_col())
        })
    }
}

pub fn panel_container_view(
    window_tab_data: Rc<WindowTabData>,
    position: PanelContainerPosition,
) -> impl View {
    let panel = window_tab_data.panel.clone();
    let config = window_tab_data.common.config;
    let dragging = window_tab_data.common.dragging;
    let current_size = RwSignal::new(Size::ZERO);
    let available_size = window_tab_data.panel.available_size;
    let is_dragging_panel = move || {
        dragging
            .with(|d| d.as_ref().map(|d| d.is_panel()))
            .unwrap_or(false)
    };
    let drop_view = {
        let panel = panel.clone();
        move |position: PanelPosition| {
            let panel = panel.clone();
            let dragging_over = RwSignal::new(false);
            Empty::new()
                .on_event(listener::DragTargetEnter, move |_, _| {
                    if is_dragging_panel() {
                        dragging_over.set(true);
                        EventPropagation::Stop
                    } else {
                        EventPropagation::Continue
                    }
                })
                .on_event(listener::DragTargetLeave, move |_, _| {
                    if is_dragging_panel() {
                        dragging_over.set(false);
                        EventPropagation::Stop
                    } else {
                        EventPropagation::Continue
                    }
                })
                .on_event(listener::DragTargetDrop, move |_, _| {
                    if let Some(DragContent::Panel(kind)) = dragging.get_untracked()
                    {
                        dragging_over.set(false);
                        panel.move_panel_to_position(kind, &position);
                        EventPropagation::Stop
                    } else {
                        EventPropagation::Continue
                    }
                })
                .style(move |s| {
                    s.size_full().apply_if(dragging_over.get(), |s| {
                        s.background(
                            config
                                .get()
                                .color(LapceColor::EDITOR_DRAG_DROP_BACKGROUND),
                        )
                    })
                })
        }
    };

    let resize_drag_view = {
        let panel = panel.clone();
        let panel_size = panel.size;
        move |position: PanelContainerPosition| {
            panel.panel_info();
            let view = Empty::new();
            let drag_start: RwSignal<Option<Point>> = RwSignal::new(None);
            view.on_event(listener::PointerDown, move |cx, event| {
                if event
                    .button
                    .is_some_and(|button| button != PointerButton::Primary)
                {
                    return EventPropagation::Continue;
                }
                crate::pointer::capture_pointer(cx, event);
                drag_start.set(Some(event.state.logical_point()));
                EventPropagation::Stop
            })
            .on_event_stop(listener::PointerMove, move |_, event| {
                let pointer_event = event;
                if let Some(drag_start_point) = drag_start.get_untracked() {
                    let current_size = current_size.get_untracked();
                    let available_size = available_size.get_untracked();
                    match position {
                        PanelContainerPosition::Left => {
                            let new_size = current_size.width
                                + pointer_event.current.logical_point().x
                                - drag_start_point.x;
                            let current_panel_size = panel_size.get_untracked();
                            let new_size = new_size
                                .max(150.0)
                                .min(available_size.width - 150.0 - 150.0);
                            if new_size != current_panel_size.left {
                                panel_size.update(|size| {
                                    size.left = new_size;
                                    size.right = size
                                        .right
                                        .min(available_size.width - new_size - 150.0)
                                })
                            }
                        }
                        PanelContainerPosition::Bottom => {
                            let new_size = current_size.height
                                - (pointer_event.current.logical_point().y
                                    - drag_start_point.y);
                            let maximized = panel.panel_bottom_maximized(false);
                            if (maximized && new_size < available_size.height - 50.0)
                                || (!maximized
                                    && new_size > available_size.height - 50.0)
                            {
                                panel.toggle_bottom_maximize();
                            }

                            let new_size = new_size
                                .max(100.0)
                                .min(available_size.height - 100.0);
                            let current_size =
                                panel_size.with_untracked(|s| s.bottom);
                            if current_size != new_size {
                                panel_size.update(|size| {
                                    size.bottom = new_size;
                                })
                            }
                        }
                        PanelContainerPosition::Right => {
                            let new_size = current_size.width
                                - (pointer_event.current.logical_point().x
                                    - drag_start_point.x);
                            let current_panel_size = panel_size.get_untracked();
                            let new_size = new_size
                                .max(150.0)
                                .min(available_size.width - 150.0 - 150.0);
                            if new_size != current_panel_size.right {
                                panel_size.update(|size| {
                                    size.right = new_size;
                                    size.left = size
                                        .left
                                        .min(available_size.width - new_size - 150.0)
                                })
                            }
                        }
                    }
                }
            })
            .on_event(listener::PointerUp, move |_, event| {
                if event
                    .button
                    .is_some_and(|button| button != PointerButton::Primary)
                {
                    return EventPropagation::Continue;
                }
                drag_start.set(None);
                EventPropagation::Stop
            })
            .style(move |s| {
                let is_dragging = drag_start.get().is_some();
                let current_size = current_size.get();
                let config = config.get();
                s.absolute()
                    .apply_if(position == PanelContainerPosition::Bottom, |s| {
                        s.width_full().height(4.0).margin_top(-2.0)
                    })
                    .apply_if(position == PanelContainerPosition::Left, |s| {
                        s.width(4.0)
                            .margin_left(current_size.width as f32 - 2.0)
                            .height_full()
                    })
                    .apply_if(position == PanelContainerPosition::Right, |s| {
                        s.width(4.0).margin_left(-2.0).height_full()
                    })
                    .apply_if(is_dragging, |s| {
                        s.background(config.color(LapceColor::EDITOR_CARET))
                            .apply_if(
                                position == PanelContainerPosition::Bottom,
                                |s| s.cursor(CursorStyle::RowResize),
                            )
                            .apply_if(
                                position != PanelContainerPosition::Bottom,
                                |s| s.cursor(CursorStyle::ColResize),
                            )
                            .z_index(2)
                    })
                    .hover(|s| {
                        s.background(config.color(LapceColor::EDITOR_CARET))
                            .apply_if(
                                position == PanelContainerPosition::Bottom,
                                |s| s.cursor(CursorStyle::RowResize),
                            )
                            .apply_if(
                                position != PanelContainerPosition::Bottom,
                                |s| s.cursor(CursorStyle::ColResize),
                            )
                            .z_index(2)
                    })
            })
        }
    };

    let is_bottom = position.is_bottom();
    Stack::new()
        .children((
            panel_picker(window_tab_data.clone(), position.first()),
            panel_view(window_tab_data.clone(), position.first()),
            panel_view(window_tab_data.clone(), position.second()),
            panel_picker(window_tab_data.clone(), position.second()),
            resize_drag_view(position),
            Stack::new()
                .children((
                    drop_view(position.first()),
                    drop_view(position.second()),
                ))
                .style(move |s| {
                    let is_dragging_panel = is_dragging_panel();
                    s.absolute()
                        .size_full()
                        .apply_if(!is_bottom, |s| s.flex_col())
                        .apply_if(!is_dragging_panel, |s| s.pointer_events_none())
                }),
        ))
        .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
            let rect = e.new_box;
            let size = rect.size();
            if size != current_size.get_untracked() {
                current_size.set(size);
            }
        })
        .style(move |s| {
            let size = panel.size.with(|s| match position {
                PanelContainerPosition::Left => s.left,
                PanelContainerPosition::Bottom => s.bottom,
                PanelContainerPosition::Right => s.right,
            });
            let is_maximized = panel.panel_bottom_maximized(true);
            let config = config.get();
            s.apply_if(!panel.is_container_shown(&position, true), |s| s.hide())
                .apply_if(position == PanelContainerPosition::Bottom, |s| {
                    s.width_full()
                        .apply_if(!is_maximized, |s| {
                            s.border_top(1.0).height(size as f32)
                        })
                        .apply_if(is_maximized, |s| s.flex_grow(1.0f32))
                })
                .apply_if(position == PanelContainerPosition::Left, |s| {
                    s.border_right(1.0)
                        .width(size as f32)
                        .height_full()
                        .background(config.color(LapceColor::PANEL_BACKGROUND))
                })
                .apply_if(position == PanelContainerPosition::Right, |s| {
                    s.border_left(1.0)
                        .width(size as f32)
                        .height_full()
                        .background(config.color(LapceColor::PANEL_BACKGROUND))
                })
                .apply_if(!is_bottom, |s| s.flex_col())
                .border_color(config.color(LapceColor::LAPCE_BORDER))
                .color(config.color(LapceColor::PANEL_FOREGROUND))
        })
        .debug_name(format!("{:?} Panel Container View", position))
}

fn panel_view(
    window_tab_data: Rc<WindowTabData>,
    position: PanelPosition,
) -> impl View {
    let panel = window_tab_data.panel.clone();
    let panels = move || {
        panel
            .panels
            .with(|p| p.get(&position).cloned().unwrap_or_default())
    };
    let active_fn = move || {
        panel
            .styles
            .with(|s| s.get(&position).map(|s| s.active).unwrap_or(0))
    };
    Tab::new(
        move || Some(active_fn()),
        panels,
        |p| *p,
        move |kind| {
            let view = match kind {
                PanelKind::Terminal => {
                    terminal_panel(window_tab_data.clone()).into_any()
                }
                PanelKind::FileExplorer => {
                    file_explorer_panel(window_tab_data.clone(), position).into_any()
                }
                PanelKind::SourceControl => {
                    source_control_panel(window_tab_data.clone(), position)
                        .into_any()
                }
                PanelKind::Branches => {
                    BranchesPanel::new(&window_tab_data).into_any()
                }
                PanelKind::Review => ReviewPanel::new(&window_tab_data).into_any(),
                PanelKind::Plugin => {
                    plugin_panel(window_tab_data.clone(), position).into_any()
                }
                PanelKind::Search => {
                    global_search_panel(window_tab_data.clone(), position).into_any()
                }
                PanelKind::Problem => {
                    problem_panel(window_tab_data.clone(), position).into_any()
                }
                PanelKind::Debug => {
                    debug_panel(window_tab_data.clone(), position).into_any()
                }
                PanelKind::CallHierarchy => {
                    show_hierarchy_panel(window_tab_data.clone(), position)
                        .into_any()
                }
                PanelKind::DocumentSymbol => {
                    symbol_panel(window_tab_data.clone(), position).into_any()
                }
                PanelKind::References => {
                    references_panel(window_tab_data.clone(), position).into_any()
                }
                PanelKind::Implementation => {
                    implementation_panel(window_tab_data.clone(), position)
                        .into_any()
                }
            };
            focus_target_view(
                view,
                window_tab_data.common.focus_targets,
                FocusTarget::Panel(kind),
                Role::Group,
                move || kind.title().to_string(),
            )
            .style(|s| s.size_full())
        },
    )
    .style(move |s| {
        s.size_full().apply_if(
            !panel.is_position_shown(&position, true)
                || panel.is_position_empty(&position, true),
            |s| s.hide(),
        )
    })
}

pub fn panel_header(
    header: String,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    Stack::new()
        .children(Label::new(move || header.clone()))
        .style(move |s| {
            s.padding_horiz(10.0)
                .padding_vert(6.0)
                .width_full()
                .background(config.get().color(LapceColor::EDITOR_BACKGROUND))
        })
}

fn panel_picker(
    window_tab_data: Rc<WindowTabData>,
    position: PanelPosition,
) -> impl View {
    let panel = window_tab_data.panel.clone();
    let panels = panel.panels;
    let config = window_tab_data.common.config;
    let dragging = window_tab_data.common.dragging;
    let is_bottom = position.is_bottom();
    let is_first = position.is_first();
    let size = panel.size;
    // The icons stand closer where the panel is too narrow for all.
    let beside = Memo::new(move |_| {
        let icons =
            panels.with(|panels| panels.get(&position).map_or(0, |p| p.len()));
        let width = size.with(|size| match position.is_left() {
            true => size.left,
            false => size.right,
        });
        // With its borders and the room in them.
        let icon = config.get().ui.icon_size() as f64 + 12.0;
        let is_tight = !is_bottom && icons as f64 * (icon + 12.0) > width;
        if is_tight { 2.0 } else { 6.0 }
    });
    keyed_stack(
        move || {
            panel
                .panels
                .with(|panels| panels.get(&position).cloned().unwrap_or_default())
        },
        |p| *p,
        move |p| {
            let window_tab_data = window_tab_data.clone();
            let tooltip = p.title();
            let icon = p.svg_name();
            let is_active = {
                let window_tab_data = window_tab_data.clone();
                move || {
                    if let Some((active_panel, shown)) = window_tab_data
                        .panel
                        .active_panel_at_position(&position, true)
                    {
                        shown && active_panel == p
                    } else {
                        false
                    }
                }
            };
            let selected = is_active.clone();
            Stack::new()
                .children(
                    Stack::new().children((
                        clickable_icon_with_state(
                            || icon,
                            move || {
                                window_tab_data.toggle_panel_visual(p);
                            },
                            || false,
                            || false,
                            move || tooltip,
                            move |node| node.set_selected(selected()),
                            config,
                        )
                        .draggable()
                        .on_event_stop(listener::DragStart, move |_, _| {
                            dragging.set(Some(DragContent::Panel(p)));
                        })
                        .on_event_stop(listener::DragEnd, move |_, _| {
                            dragging.set(None);
                        })
                        .on_event_stop(listener::DragCancel, move |_, _| {
                            dragging.set(None);
                        })
                        .dragging_style(move |s| {
                            let config = config.get();
                            s.border(1.0)
                                .border_radius(6.0)
                                .border_color(config.color(LapceColor::LAPCE_BORDER))
                                .padding(6.0)
                                .background(
                                    config
                                        .color(LapceColor::PANEL_BACKGROUND)
                                        .multiply_alpha(0.7),
                                )
                        })
                        .style(|s| s.padding(1.0)),
                        Empty::new().style(move |s| {
                            s.pointer_events_none()
                                .absolute()
                                .size_full()
                                .apply_if(!is_bottom && is_first, |s| {
                                    s.margin_top(2.0)
                                })
                                .apply_if(!is_bottom && !is_first, |s| {
                                    s.margin_top(-2.0)
                                })
                                .apply_if(is_bottom && is_first, |s| {
                                    s.margin_left(-2.0)
                                })
                                .apply_if(is_bottom && !is_first, |s| {
                                    s.margin_left(2.0)
                                })
                                .apply_if(is_active(), |s| {
                                    s.apply_if(!is_bottom && is_first, |s| {
                                        s.border_bottom(2.0)
                                    })
                                    .apply_if(!is_bottom && !is_first, |s| {
                                        s.border_top(2.0)
                                    })
                                    .apply_if(is_bottom && is_first, |s| {
                                        s.border_left(2.0)
                                    })
                                    .apply_if(is_bottom && !is_first, |s| {
                                        s.border_right(2.0)
                                    })
                                })
                                .border_color(
                                    config.get().color(
                                        LapceColor::LAPCE_TAB_ACTIVE_UNDERLINE,
                                    ),
                                )
                        }),
                    )),
                )
                .style(move |s| s.padding(6.0).padding_horiz(beside.get()))
        },
    )
    .style(move |s| {
        s.border_color(config.get().color(LapceColor::LAPCE_BORDER))
            .apply_if(
                panels.with(|p| {
                    p.get(&position).map(|p| p.is_empty()).unwrap_or(true)
                }),
                |s| s.hide(),
            )
            .apply_if(is_bottom, |s| s.flex_col())
            .apply_if(is_bottom && is_first, |s| s.border_right(1.0))
            .apply_if(is_bottom && !is_first, |s| s.border_left(1.0))
            .apply_if(!is_bottom && is_first, |s| s.border_bottom(1.0))
            .apply_if(!is_bottom && !is_first, |s| s.border_top(1.0))
    })
}
