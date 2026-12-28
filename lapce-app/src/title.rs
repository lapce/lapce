use std::{rc::Rc, sync::Arc};

use floem::{
    ParentView, View,
    accesskit::Toggled,
    event::listener,
    menu::Menu,
    peniko::Color,
    reactive::{Memo, ReadSignal, RwSignal, SignalGet, SignalUpdate, SignalWith},
    style::{AlignItems, CursorStyle, JustifyContent},
    views::{Decorators, DragWindowArea, Empty, Label, Stack, Svg},
    window::Window,
};
use lapce_core::{command::EditCommand, meta};
use lapce_rpc::proxy::ProxyStatus;

use crate::{
    app::{
        clickable_icon, clickable_icon_with_state, not_clickable_icon,
        tooltip_label, window_menu,
    },
    command::{InternalCommand, LapceWorkbenchCommand, WindowCommand},
    config::{LapceConfig, color::LapceColor, icon::LapceIcons},
    listener::Listener,
    update::ReleaseInfo,
    window_tab::{CommonData, WindowTabData},
    workspace::LapceWorkspace,
};

/// Edits by a menu what has the focus as the menu opens, and gives it the focus back. On Linux
/// the menu is a view that has the focus while it is open.
pub fn edit_what_has_the_focus(
    common: &CommonData,
) -> impl Fn(EditCommand) + Clone + 'static {
    let keyboard_focus = common.keyboard_focus;
    let internal_command = common.internal_command;
    let field = keyboard_focus.get_untracked();
    move |command| {
        if let Some(field) = &field
            && field.request_focus()
        {
            keyboard_focus.set(Some(field.clone()));
        }
        internal_command.send(InternalCommand::EditInFocus { command });
    }
}

fn left(workspace: Arc<LapceWorkspace>, common: Rc<CommonData>) -> impl View {
    let lapce_command = common.lapce_command;
    let workbench_command = common.workbench_command;
    let menu_common = common.clone();
    let config = common.config;
    let proxy_status = common.proxy_status;
    let num_window_tabs = common.window_common.num_window_tabs;
    let last_focused = common.window_common.last_focused.clone();
    let is_local = workspace.kind.is_local();
    let is_macos = cfg!(target_os = "macos");
    Stack::new()
        .children((
            Empty::new().style(move |s| {
                let should_hide = if is_macos {
                    num_window_tabs.get() > 1
                } else {
                    true
                };
                s.width(75.0).apply_if(should_hide, |s| s.hide())
            }),
            Stack::new()
                .children(
                    Svg::new(move || config.get().ui_svg(LapceIcons::LOGO)).style(
                        move |s| {
                            let config = config.get();
                            s.size(16.0, 16.0)
                                .color(config.color(LapceColor::LAPCE_ICON_ACTIVE))
                        },
                    ),
                )
                .style(move |s| {
                    s.margin_horiz(10.0).apply_if(is_macos, |s| s.hide())
                }),
            not_clickable_icon(
                || LapceIcons::MENU,
                || false,
                || false,
                || "Menu",
                config,
            )
            .popout_menu(move || {
                let edit = edit_what_has_the_focus(&menu_common);
                window_menu(lapce_command, workbench_command, edit, None)
            })
            // The press takes the focus from what the entries of Edit are meant for.
            .on_event_cont(listener::PointerDown, move |_, _| {
                if let Some(view) = last_focused.get() {
                    view.request_focus();
                }
            })
            .style(move |s| {
                s.margin_left(4.0)
                    .margin_right(6.0)
                    .apply_if(is_macos, |s| s.hide())
            }),
            tooltip_label(
                config,
                Stack::new().children(
                    Svg::new(move || config.get().ui_svg(LapceIcons::REMOTE)).style(
                        move |s| {
                            let config = config.get();
                            let size =
                                (config.ui.icon_size() as f32 + 2.0).min(30.0);
                            s.size(size, size).color(if is_local {
                                config.color(LapceColor::LAPCE_ICON_ACTIVE)
                            } else {
                                match proxy_status.get() {
                                    Some(_) => Color::WHITE,
                                    None => {
                                        config.color(LapceColor::LAPCE_ICON_ACTIVE)
                                    }
                                }
                            })
                        },
                    ),
                ),
                || "Connect to Remote",
            )
            .popout_menu(move || {
                #[allow(unused_mut)]
                let mut menu = Menu::new().item("Connect to SSH Host", |i| {
                    i.action(move || {
                        workbench_command
                            .send(LapceWorkbenchCommand::ConnectSshHost);
                    })
                });
                if !is_local
                    && proxy_status.get().is_some_and(|p| {
                        matches!(p, ProxyStatus::Connecting | ProxyStatus::Connected)
                    })
                {
                    menu = menu.item("Disconnect remote", |i| {
                        i.action(move || {
                            workbench_command
                                .send(LapceWorkbenchCommand::DisconnectRemote);
                        })
                    });
                }
                #[cfg(windows)]
                {
                    menu = menu.item("Connect to WSL Host", |i| {
                        i.action(move || {
                            workbench_command
                                .send(LapceWorkbenchCommand::ConnectWslHost);
                        })
                    });
                }
                menu
            })
            .style(move |s| {
                let config = config.get();
                let color = if is_local {
                    Color::TRANSPARENT
                } else {
                    match proxy_status.get() {
                        Some(ProxyStatus::Connected) => {
                            config.color(LapceColor::LAPCE_REMOTE_CONNECTED)
                        }
                        Some(ProxyStatus::Connecting) => {
                            config.color(LapceColor::LAPCE_REMOTE_CONNECTING)
                        }
                        Some(ProxyStatus::Disconnected) => {
                            config.color(LapceColor::LAPCE_REMOTE_DISCONNECTED)
                        }
                        None => Color::TRANSPARENT,
                    }
                };
                s.height_full()
                    .padding_horiz(10.0)
                    .items_center()
                    .background(color)
                    .hover(|s| {
                        s.cursor(CursorStyle::Pointer).background(
                            config.color(LapceColor::PANEL_HOVERED_BACKGROUND),
                        )
                    })
                    .active(|s| {
                        s.cursor(CursorStyle::Pointer).background(
                            config
                                .color(LapceColor::PANEL_HOVERED_ACTIVE_BACKGROUND),
                        )
                    })
            }),
            DragWindowArea::new()
                .children(Empty::new())
                .style(|s| s.height_full().flex_basis(0.0).flex_grow(1.0f32)),
        ))
        .style(move |s| {
            s.height_full()
                .flex_basis(0.0)
                .flex_grow(1.0f32)
                .items_center()
        })
        .debug_name("Left Side of Top Bar")
}

fn middle(
    workspace: Arc<LapceWorkspace>,
    window_tab_data: Rc<WindowTabData>,
    workbench_command: Listener<LapceWorkbenchCommand>,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let main_split = window_tab_data.main_split.clone();
    let local_workspace = workspace.clone();
    let can_jump_backward = {
        let main_split = main_split.clone();
        Memo::new(move |_| main_split.can_jump_location_backward(true))
    };
    let can_jump_forward =
        Memo::new(move |_| main_split.can_jump_location_forward(true));

    // On, it can always be turned off.
    let can_press_review = {
        let tab = window_tab_data.clone();
        Memo::new(move |_| tab.common.is_reviewing() || tab.can_review())
    };
    let reviewing = window_tab_data.common.reviewing;
    let is_reviewing = move || reviewing.with(Option::is_some);

    let jump_backward = move || {
        clickable_icon(
            || LapceIcons::LOCATION_BACKWARD,
            move || {
                workbench_command.send(LapceWorkbenchCommand::JumpLocationBackward);
            },
            || false,
            move || !can_jump_backward.get(),
            || "Jump Backward",
            config,
        )
        .style(move |s| s.margin_horiz(6.0))
    };
    let jump_forward = move || {
        clickable_icon(
            || LapceIcons::LOCATION_FORWARD,
            move || {
                workbench_command.send(LapceWorkbenchCommand::JumpLocationForward);
            },
            || false,
            move || !can_jump_forward.get(),
            || "Jump Forward",
            config,
        )
        .style(move |s| s.margin_right(6.0))
    };

    let open_folder = move || {
        not_clickable_icon(
            || LapceIcons::PALETTE_MENU,
            || false,
            || false,
            || "Open Folder / Recent Workspace",
            config,
        )
        .popout_menu(move || {
            Menu::new()
                .item("Open Folder", |i| {
                    i.action(move || {
                        workbench_command.send(LapceWorkbenchCommand::OpenFolder);
                    })
                })
                .item("Open Recent Workspace", |i| {
                    i.action(move || {
                        workbench_command
                            .send(LapceWorkbenchCommand::PaletteWorkspace);
                    })
                })
        })
    };

    Stack::new()
        .children((
            Stack::new()
                .children((
                    DragWindowArea::new().children(Empty::new()).style(|s| {
                        s.height_full().flex_basis(0.0).flex_grow(1.0f32)
                    }),
                    jump_backward(),
                    jump_forward(),
                ))
                .style(|s| {
                    s.flex_basis(0)
                        .flex_grow(1.0f32)
                        .justify_content(JustifyContent::FLEX_END)
                }),
            Stack::new()
                .children(
                    Stack::new()
                        .children((
                            Svg::new(move || {
                                config.get().ui_svg(LapceIcons::SEARCH)
                            })
                            .style(move |s| {
                                let config = config.get();
                                let icon_size = config.ui.icon_size() as f32;
                                s.size(icon_size, icon_size).color(
                                    config.color(LapceColor::LAPCE_ICON_ACTIVE),
                                )
                            }),
                            Label::new(move || {
                                if let Some(s) = local_workspace.display() {
                                    s
                                } else {
                                    "Open Folder".to_string()
                                }
                            })
                            .style(|s| {
                                s.padding_left(10).padding_right(5).selectable(false)
                            }),
                            open_folder(),
                        ))
                        .style(|s| s.align_items(AlignItems::CENTER)),
                )
                .on_event_stop(listener::PointerDown, |_, _| {})
                .on_event_stop(listener::Click, move |_, _| {
                    if workspace.clone().path.is_some() {
                        workbench_command
                            .send(LapceWorkbenchCommand::PaletteHelpAndFile);
                    } else {
                        workbench_command
                            .send(LapceWorkbenchCommand::PaletteWorkspace);
                    }
                })
                .style(move |s| {
                    let config = config.get();
                    s.flex_basis(0)
                        .flex_grow(10.0f32)
                        .min_width(200.0)
                        .max_width(500.0)
                        .height(26.0)
                        .justify_content(JustifyContent::CENTER)
                        .align_items(AlignItems::CENTER)
                        .border(1.0)
                        .border_color(config.color(LapceColor::LAPCE_BORDER))
                        .border_radius(6.0)
                        .background(config.color(LapceColor::EDITOR_BACKGROUND))
                }),
            Stack::new()
                .children((
                    clickable_icon(
                        || LapceIcons::START,
                        move || {
                            workbench_command
                                .send(LapceWorkbenchCommand::PaletteRunAndDebug)
                        },
                        || false,
                        || false,
                        || "Run and Debug",
                        config,
                    )
                    .style(move |s| s.margin_horiz(6.0)),
                    clickable_icon_with_state(
                        || LapceIcons::REVIEW,
                        move || window_tab_data.press_review(),
                        is_reviewing,
                        move || !can_press_review.get(),
                        move || match is_reviewing() {
                            true => "Review Changes: files are read only",
                            false => "Review Changes",
                        },
                        move |node| {
                            node.set_label("Review Changes");
                            node.set_toggled(if is_reviewing() {
                                Toggled::True
                            } else {
                                Toggled::False
                            });
                        },
                        config,
                    ),
                    DragWindowArea::new().children(Empty::new()).style(|s| {
                        s.height_full().flex_basis(0.0).flex_grow(1.0f32)
                    }),
                ))
                .style(move |s| {
                    s.flex_basis(0)
                        .flex_grow(1.0f32)
                        .justify_content(JustifyContent::FLEX_START)
                }),
        ))
        .style(|s| {
            s.flex_basis(0)
                .flex_grow(2.0f32)
                .align_items(AlignItems::CENTER)
                .justify_content(JustifyContent::CENTER)
        })
        .debug_name("Middle of Top Bar")
}

fn right(
    window_command: Listener<WindowCommand>,
    workbench_command: Listener<LapceWorkbenchCommand>,
    latest_release: ReadSignal<Arc<Option<ReleaseInfo>>>,
    update_in_progress: RwSignal<bool>,
    num_window_tabs: Memo<usize>,
    window_maximized: RwSignal<bool>,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let latest_version = Memo::new(move |_| {
        let latest_release = latest_release.get();
        let latest_version =
            latest_release.as_ref().as_ref().map(|r| r.version.clone());
        if latest_version.is_some()
            && latest_version.as_deref() != Some(meta::VERSION)
        {
            latest_version
        } else {
            None
        }
    });

    let has_update = move || latest_version.with(|v| v.is_some());

    Stack::new()
        .children((
            DragWindowArea::new()
                .children(Empty::new())
                .style(|s| s.height_full().flex_basis(0.0).flex_grow(1.0f32)),
            Stack::new()
                .children((
                    not_clickable_icon(
                        || LapceIcons::SETTINGS,
                        || false,
                        || false,
                        || "Settings",
                        config,
                    )
                    .popout_menu(move || {
                        Menu::new()
                            .item("Command Palette", |i| {
                                i.action(move || {
                                    workbench_command
                                        .send(LapceWorkbenchCommand::PaletteCommand)
                                })
                            })
                            .separator()
                            .item("Open Settings", |i| {
                                i.action(move || {
                                    workbench_command
                                        .send(LapceWorkbenchCommand::OpenSettings)
                                })
                            })
                            .item("Open Keyboard Shortcuts", |i| {
                                i.action(move || {
                                    workbench_command.send(
                                        LapceWorkbenchCommand::OpenKeyboardShortcuts,
                                    )
                                })
                            })
                            .item("Open Theme Color Settings", |i| {
                                i.action(move || {
                                    workbench_command
                                .send(LapceWorkbenchCommand::OpenThemeColorSettings)
                                })
                            })
                            .separator()
                            .item(
                                match latest_version.get_untracked() {
                                    Some(v)
                                        if update_in_progress.get_untracked() =>
                                    {
                                        format!("Update in progress ({v})")
                                    }
                                    Some(v) => format!("Restart to update ({v})"),
                                    None => "No update available".to_string(),
                                },
                                |i| {
                                    if latest_version.get_untracked().is_some()
                                        && !update_in_progress.get_untracked()
                                    {
                                        i.action(move || {
                                            workbench_command
                                        .send(LapceWorkbenchCommand::RestartToUpdate)
                                        })
                                    } else {
                                        i.enabled(false)
                                    }
                                },
                            )
                            .separator()
                            .item("About Lapce", |i| {
                                i.action(move || {
                                    workbench_command
                                        .send(LapceWorkbenchCommand::ShowAbout)
                                })
                            })
                    }),
                    Stack::new()
                        .children(Label::new(|| "1".to_string()).style(move |s| {
                            let config = config.get();
                            s.font_size(10.0)
                                .color(config.color(LapceColor::EDITOR_BACKGROUND))
                                .border_radius(100.0)
                                .margin_left(5.0)
                                .margin_top(10.0)
                                .background(config.color(LapceColor::EDITOR_CARET))
                        }))
                        .style(move |s| {
                            let has_update = has_update();
                            s.absolute()
                                .size_full()
                                .justify_end()
                                .items_end()
                                .pointer_events_none()
                                .apply_if(!has_update, |s| s.hide())
                        }),
                ))
                .style(move |s| s.margin_horiz(6.0)),
            window_controls_view(
                window_command,
                true,
                num_window_tabs,
                window_maximized,
                config,
            ),
        ))
        .style(|s| {
            s.flex_basis(0)
                .flex_grow(1.0f32)
                .justify_content(JustifyContent::FLEX_END)
        })
        .debug_name("Right of top bar")
}

pub fn title(window_tab_data: Rc<WindowTabData>) -> impl View {
    let workspace = window_tab_data.workspace.clone();
    let workbench_command = window_tab_data.common.workbench_command;
    let window_command = window_tab_data.common.window_common.window_command;
    let latest_release = window_tab_data.common.window_common.latest_release;
    let num_window_tabs = window_tab_data.common.window_common.num_window_tabs;
    let window_maximized = window_tab_data.common.window_common.window_maximized;
    let title_height = window_tab_data.title_height;
    let update_in_progress = window_tab_data.update_in_progress;
    let config = window_tab_data.common.config;
    Stack::new()
        .children((
            left(workspace.clone(), window_tab_data.common.clone()),
            middle(
                workspace,
                window_tab_data.clone(),
                workbench_command,
                config,
            ),
            right(
                window_command,
                workbench_command,
                latest_release,
                update_in_progress,
                num_window_tabs,
                window_maximized,
                config,
            ),
        ))
        .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
            let rect = e.new_box;
            let height = rect.height();
            if height != title_height.get_untracked() {
                title_height.set(height);
            }
        })
        .style(move |s| {
            let config = config.get();
            s.width_full()
                .height(37.0)
                .items_center()
                .background(config.color(LapceColor::PANEL_BACKGROUND))
                .border_bottom(1.0)
                .border_color(config.color(LapceColor::LAPCE_BORDER))
        })
        .debug_name("Title / Top Bar")
}

pub fn window_controls_view(
    window_command: Listener<WindowCommand>,
    is_title: bool,
    num_window_tabs: Memo<usize>,
    window_maximized: RwSignal<bool>,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    Stack::new()
        .children((
            clickable_icon(
                || LapceIcons::WINDOW_MINIMIZE,
                || {
                    Window::current().set_minimized(true);
                },
                || false,
                || false,
                || "Minimize",
                config,
            )
            .style(|s| s.margin_right(16.0).margin_left(10.0)),
            clickable_icon(
                move || {
                    if window_maximized.get() {
                        LapceIcons::WINDOW_RESTORE
                    } else {
                        LapceIcons::WINDOW_MAXIMIZE
                    }
                },
                move || {
                    Window::current()
                        .set_maximized(!window_maximized.get_untracked());
                },
                || false,
                || false,
                || "Maximize",
                config,
            )
            .style(|s| s.margin_right(16.0)),
            clickable_icon(
                || LapceIcons::WINDOW_CLOSE,
                move || {
                    window_command.send(WindowCommand::CloseWindow);
                },
                || false,
                || false,
                || "Close Window",
                config,
            )
            .style(|s| s.margin_right(6.0)),
        ))
        .style(move |s| {
            s.apply_if(
                cfg!(target_os = "macos")
                    || !config.get_untracked().core.custom_titlebar
                    || (is_title && num_window_tabs.get() > 1),
                |s| s.hide(),
            )
        })
}
