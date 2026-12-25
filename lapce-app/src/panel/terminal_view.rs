use std::{cell::Cell, rc::Rc};

use floem::{
    ParentView, View, ViewId,
    event::{EventPropagation, listener},
    kurbo::Size,
    menu::Menu,
    reactive::{RwSignal, SignalGet, SignalUpdate, SignalWith},
    style::CursorStyle,
    views::{
        Decorators, Empty, Label, Stack, Svg, Tab,
        scroll::{Scroll, VerticalScrollAsHorizontal},
    },
    window::Window,
};
use lapce_rpc::terminal::TermId;

use super::kind::PanelKind;
use crate::{
    app::clickable_icon,
    command::{InternalCommand, LapceWorkbenchCommand},
    config::{color::LapceColor, icon::LapceIcons},
    debug::RunDebugMode,
    keyed_stack::keyed_stack,
    listener::Listener,
    main_split::dispose_after_update,
    terminal::{
        panel::TerminalPanelData, tab::TerminalTabData, view::terminal_view,
    },
    window_tab::{Focus, WindowTabData},
};

pub fn terminal_panel(window_tab_data: Rc<WindowTabData>) -> impl View {
    let focus = window_tab_data.common.focus;
    Stack::new()
        .children((
            terminal_tab_header(window_tab_data.clone()),
            terminal_tab_content(window_tab_data.clone()),
        ))
        .on_event_cont(listener::PointerDown, move |_, _| {
            if focus.get_untracked() != Focus::Panel(PanelKind::Terminal) {
                focus.set(Focus::Panel(PanelKind::Terminal));
            }
        })
        .style(|s| s.absolute().size_full().flex_col())
        .debug_name("Terminal Panel")
}

fn terminal_tab_header(window_tab_data: Rc<WindowTabData>) -> impl View {
    let terminal = window_tab_data.terminal.clone();
    let config = window_tab_data.common.config;
    let focus = window_tab_data.common.focus;
    let active_index = move || terminal.tab_info.with(|info| info.active);
    let tab_info = terminal.tab_info;
    let header_width = RwSignal::new(0.0);
    let header_height = RwSignal::new(0.0);
    let icon_width = RwSignal::new(0.0);
    let scroll_size = RwSignal::new(Size::ZERO);
    let workbench_command = window_tab_data.common.workbench_command;
    // The buttons move as they add and close tabs, so the second of two quick clicks on one can be
    // beside it. Such a pair is no double click on the header.
    let on_button = Rc::new(Cell::new(false));
    let began_on_button = Rc::new(Cell::new(false));
    let on_close = on_button.clone();
    let on_add = on_button.clone();

    Stack::new()
        .children((
            Scroll::new(keyed_stack(
                move || {
                    let tabs = terminal.tab_info.with(|info| info.tabs.clone());
                    for (i, (index, _)) in tabs.iter().enumerate() {
                        if index.get_untracked() != i {
                            index.set(i);
                        }
                    }
                    tabs
                },
                |(_, tab)| tab.terminal_tab_id,
                move |(index, tab)| {
                    let on_close = on_close.clone();
                    let terminal = terminal.clone();
                    let local_terminal = terminal.clone();
                    let terminal_tab_id = tab.terminal_tab_id;

                    let title = {
                        let tab = tab.clone();
                        move || {
                            let terminal = tab.active_terminal(true);
                            let run_debug = terminal.as_ref().map(|t| t.run_debug);
                            if let Some(run_debug) = run_debug {
                                if let Some(name) = run_debug.with(|run_debug| {
                                    run_debug.as_ref().map(|r| r.config.name.clone())
                                }) {
                                    return name;
                                }
                            }

                            let title = terminal.map(|t| t.title);
                            let title = title.map(|t| t.get());
                            title.unwrap_or_default()
                        }
                    };

                    let svg_string = move || {
                        let terminal = tab.active_terminal(true);
                        let run_debug = terminal.as_ref().map(|t| t.run_debug);
                        if let Some(run_debug) = run_debug {
                            if let Some((mode, stopped)) =
                                run_debug.with(|run_debug| {
                                    run_debug.as_ref().map(|r| (r.mode, r.stopped))
                                })
                            {
                                let svg = match (mode, stopped) {
                                    (RunDebugMode::Run, false) => LapceIcons::START,
                                    (RunDebugMode::Run, true) => {
                                        LapceIcons::RUN_ERRORS
                                    }
                                    (RunDebugMode::Debug, false) => {
                                        LapceIcons::DEBUG
                                    }
                                    (RunDebugMode::Debug, true) => {
                                        LapceIcons::DEBUG_DISCONNECT
                                    }
                                };
                                return svg;
                            }
                        }
                        LapceIcons::TERMINAL
                    };
                    Stack::new()
                        .children((
                            Stack::new()
                                .children({
                                    Stack::new()
                                        .children((
                                            Stack::new()
                                                .children(
                                                    Svg::new(move || {
                                                        config
                                                            .get()
                                                            .ui_svg(svg_string())
                                                    })
                                                    .style(move |s| {
                                                        let config = config.get();
                                                        let size =
                                                            config.ui.icon_size()
                                                                as f32;
                                                        s.size(size, size).color(
                                            config.color(
                                                LapceColor::LAPCE_ICON_ACTIVE,
                                            ),
                                        )
                                                    }),
                                                )
                                                .style(|s| {
                                                    s.padding_horiz(10.0)
                                                        .padding_vert(12.0)
                                                }),
                                            Label::new(title).style(|s| {
                                                s.min_width(0.0)
                                                    .flex_basis(0.0)
                                                    .flex_grow(1.0f32)
                                                    .text_ellipsis()
                                                    .selectable(false)
                                            }),
                                            clickable_icon(
                                                || LapceIcons::CLOSE,
                                                move || {
                                                    terminal.close_tab(Some(
                                                        terminal_tab_id,
                                                    ));
                                                },
                                                || false,
                                                || false,
                                                || "Close",
                                                config,
                                            )
                                            .on_event_cont(
                                                listener::PointerDown,
                                                move |_, _| on_close.set(true),
                                            )
                                            .style(|s| s.margin_horiz(6.0)),
                                            Empty::new().style(move |s| {
                                                s.absolute()
                                                    .width_full()
                                                    .height(
                                                        header_height.get() - 15.0,
                                                    )
                                                    .border_right(1.0)
                                                    .border_color(
                                                        config.get().color(
                                                            LapceColor::LAPCE_BORDER,
                                                        ),
                                                    )
                                                    .pointer_events_none()
                                            }),
                                        ))
                                        .style(move |s| {
                                            s.items_center()
                                                .width(200.0)
                                                .border_color(
                                                    config.get().color(
                                                        LapceColor::LAPCE_BORDER,
                                                    ),
                                                )
                                        })
                                })
                                .style(|s| s.items_center()),
                            Stack::new()
                                .children({
                                    Label::new(|| "".to_string()).style(move |s| {
                                        s.size_full()
                                .border_bottom(if active_index() == index.get() {
                                    2.0
                                } else {
                                    0.0
                                })
                                .border_color(config.get().color(
                                    if focus.get()
                                        == Focus::Panel(PanelKind::Terminal)
                                    {
                                        LapceColor::LAPCE_TAB_ACTIVE_UNDERLINE
                                    } else {
                                        LapceColor::LAPCE_TAB_INACTIVE_UNDERLINE
                                    },
                                ))
                                    })
                                })
                                .style(|s| {
                                    s.absolute()
                                        .padding_horiz(3.0)
                                        .size_full()
                                        .pointer_events_none()
                                }),
                        ))
                        .style(|s| s.cursor(CursorStyle::Pointer))
                        .on_event_cont(listener::PointerDown, move |_, _| {
                            if tab_info.with_untracked(|tab| tab.active)
                                != index.get_untracked()
                            {
                                tab_info.update(|tab| {
                                    tab.active = index.get_untracked();
                                });
                                local_terminal.update_debug_active_term();
                            }
                        })
                },
            ))
            .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
                let rect = e.new_box;
                if rect.size() != scroll_size.get_untracked() {
                    scroll_size.set(rect.size());
                }
            })
            .style(move |s| {
                let header_width = header_width.get();
                let icon_width = icon_width.get();
                s.set(VerticalScrollAsHorizontal, true)
                    .absolute()
                    .max_width(header_width - icon_width)
                    .scrollbar_width(3.0)
            }),
            Empty::new().style(move |s| {
                let size = scroll_size.get();
                s.size(size.width, size.height).pointer_events_none()
            }),
            Stack::new()
                .children(clickable_icon(
                    || LapceIcons::ADD,
                    move || {
                        workbench_command
                            .send(LapceWorkbenchCommand::NewTerminalTab);
                    },
                    || false,
                    || false,
                    || "New Terminal",
                    config,
                ))
                .on_event_cont(listener::PointerDown, move |_, _| on_add.set(true))
                .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
                    let rect = e.new_box;
                    let width = rect.size().width;
                    if icon_width.get_untracked() != width {
                        icon_width.set(width);
                    }
                })
                .style(|s| s.padding_horiz(10)),
        ))
        .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
            let rect = e.new_box;
            let size = rect.size();
            if header_width.get_untracked() != size.width {
                header_width.set(size.width);
            }
            if header_height.get_untracked() != size.height {
                header_height.set(size.height);
            }
        })
        .on_event_cont(listener::PointerDown, {
            let began_on_button = began_on_button.clone();
            move |_, event| {
                let on_button = on_button.take();
                if event.state.count <= 1 || on_button {
                    began_on_button.set(on_button);
                }
            }
        })
        .on_event(listener::DoubleClick, move |_, _| {
            if !began_on_button.get() {
                window_tab_data
                    .panel
                    .toggle_maximize(&crate::panel::kind::PanelKind::Terminal);
            }
            EventPropagation::Stop
        })
        .style(move |s| {
            let config = config.get();
            s.width_full()
                .items_center()
                .border_bottom(1.0)
                .border_color(config.color(LapceColor::LAPCE_BORDER))
        })
}

fn terminal_tab_split(
    terminal_panel_data: TerminalPanelData,
    terminal_tab_data: TerminalTabData,
    tab_index: usize,
) -> impl View {
    let config = terminal_panel_data.common.config;
    let internal_command = terminal_panel_data.common.internal_command;
    let workspace = terminal_panel_data.workspace.clone();
    let active = terminal_tab_data.active;
    let terminal_tab_scope = terminal_tab_data.scope;
    keyed_stack(
        move || {
            let terminals = terminal_tab_data.terminals.get();
            for (i, (index, _)) in terminals.iter().enumerate() {
                if index.get_untracked() != i {
                    index.set(i);
                }
            }
            terminals
        },
        |(_, terminal)| terminal.term_id,
        move |(index, terminal)| {
            let terminal_panel_data = terminal_panel_data.clone();
            let terminal_scope = terminal.scope;
            Stack::new()
                .children({
                    let terminal_view = terminal_view(
                        terminal.term_id,
                        terminal.raw.read_only(),
                        terminal.mode.read_only(),
                        terminal.run_debug.read_only(),
                        terminal_panel_data,
                        terminal.launch_error,
                        internal_command,
                        workspace.clone(),
                    );
                    let view_id = terminal_view.id();
                    let have_task = terminal.run_debug.get_untracked().is_some();
                    terminal_view
                        .on_event_cont(listener::PointerDown, move |_, _| {
                            active.set(index.get_untracked());
                        })
                        .on_event_stop(listener::SecondaryClick, move |_, _| {
                            if have_task {
                                tab_secondary_click(
                                    internal_command,
                                    view_id,
                                    tab_index,
                                    index.get_untracked(),
                                    terminal.term_id,
                                );
                            }
                        })
                        .on_event_stop(listener::PointerWheel, move |_, event| {
                            terminal.wheel_scroll(event);
                        })
                        .on_cleanup(move || {
                            dispose_after_update(terminal_scope);
                        })
                        .style(|s| s.size_full())
                })
                .style(move |s| {
                    s.size_full().padding_horiz(10.0).apply_if(
                        index.get() > 0,
                        |s| {
                            s.border_left(1.0).border_color(
                                config.get().color(LapceColor::LAPCE_BORDER),
                            )
                        },
                    )
                })
        },
    )
    .on_cleanup(move || {
        dispose_after_update(terminal_tab_scope);
    })
    .style(|s| s.size_full())
}

fn terminal_tab_content(window_tab_data: Rc<WindowTabData>) -> impl View {
    let terminal = window_tab_data.terminal.clone();
    Tab::new(
        move || terminal.tab_info.with(|info| Some(info.active)),
        move || terminal.tab_info.with(|info| info.tabs.clone()),
        |(_, tab)| tab.terminal_tab_id,
        move |(tab_index, tab)| {
            terminal_tab_split(terminal.clone(), tab, tab_index.get_untracked())
        },
    )
    .style(|s| s.size_full())
}

fn tab_secondary_click(
    internal_command: Listener<InternalCommand>,
    view_id: ViewId,
    tab_index: usize,
    terminal_index: usize,
    term_id: TermId,
) {
    let mut menu = Menu::new();
    menu = menu
        .item("Stop", |i| {
            i.action(move || {
                internal_command.send(InternalCommand::StopTerminal { term_id });
            })
        })
        .item("Restart", |i| {
            i.action(move || {
                internal_command.send(InternalCommand::RestartTerminal { term_id });
            })
        })
        .item("Clear All", |i| {
            i.action(move || {
                internal_command.send(InternalCommand::ClearTerminalBuffer {
                    view_id,
                    tab_index,
                    terminal_index,
                });
            })
        });
    Window::current().show_context_menu(menu, None);
}
