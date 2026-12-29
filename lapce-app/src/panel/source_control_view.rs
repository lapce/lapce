use floem::ui_events::pointer::PointerButton;
use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use floem::{
    IntoView, ParentView, View,
    accesskit::Role,
    event::listener,
    menu::Menu,
    peniko::kurbo::Rect,
    reactive::{Memo, RwSignal, SignalGet, SignalUpdate, SignalWith},
    style::{CursorStyle, Style},
    text::LineHeightValue,
    views::{Decorators, Label, PlaceholderTextClass, Scroll, Stack, Svg},
    window::Window,
};
use lapce_rpc::source_control::{FileDiff, HEAD};

use super::{
    data::PanelSection, kind::PanelKind, position::PanelPosition,
    view::foldable_panel_section,
};
use crate::{
    app::tooltip_label,
    command::{CommandKind, InternalCommand, LapceCommand, LapceWorkbenchCommand},
    config::{color::LapceColor, icon::LapceIcons},
    focus_target::{FocusTarget, navigable},
    keyed_stack::keyed_stack,
    settings::checkbox,
    source_control::SourceControlData,
    text_field::TextField,
    window_tab::{Focus, WindowTabData},
};

pub fn source_control_panel(
    window_tab_data: Rc<WindowTabData>,
    _position: PanelPosition,
) -> impl View {
    let config = window_tab_data.common.config;
    let source_control = window_tab_data.source_control.clone();
    let focus = source_control.common.focus;
    Stack::new()
        .children((
            Stack::new()
                .children((message_field(source_control.clone()), {
                    let source_control = source_control.clone();
                    Label::new(|| "Commit".to_string())
                        .on_event_stop(listener::Click, move |_, _| {
                            source_control.commit();
                        })
                        // A click leaves the keys to the message.
                        .on_event_cont(listener::PointerDown, |cx, _| {
                            cx.prevent_default()
                        })
                        .semantics(|node| {
                            node.set_role(Role::Button);
                            node.set_label("Commit");
                        })
                        .style(move |s| {
                            let config = config.get();
                            navigable(s, &config)
                                .margin_top(10.0)
                                .line_height(1.6)
                                .width_full()
                                .justify_center()
                                .border(1.0)
                                .border_radius(6.0)
                                .border_color(config.color(LapceColor::LAPCE_BORDER))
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
                                .selectable(false)
                        })
                }))
                .style(|s| s.flex_col().width_full().padding(10.0)),
            foldable_panel_section(
                Label::new("Changes"),
                file_diffs_view(source_control),
                window_tab_data.panel.section_open(PanelSection::Changes),
                config,
            )
            .style(|s| s.flex_col().size_full()),
        ))
        .on_event_stop(listener::PointerDown, move |_, _| {
            if focus.get_untracked() != Focus::Panel(PanelKind::SourceControl) {
                focus.set(Focus::Panel(PanelKind::SourceControl));
            }
        })
        .style(|s| s.flex_col().size_full())
        .debug_name("Source Control Panel")
}

fn message_field(source_control: SourceControlData) -> impl View {
    let config = source_control.common.config;
    TextField::new(
        source_control.message,
        "Commit Message",
        FocusTarget::CommitMessage,
        source_control.common.clone(),
    )
    .multiline()
    .composes_in(source_control.composed)
    .style(move |s| {
        let config = config.get();
        let dim = config.color(LapceColor::EDITOR_DIM);
        let ui_font = config.ui.font_family.clone();
        s.width_full()
            .height(120.0)
            .padding_horiz(9.0)
            .padding_vert(5.0)
            .color(config.color(LapceColor::EDITOR_FOREGROUND))
            .font_family(config.editor.font_family.clone())
            .font_size(config.editor.font_size() as f32)
            .line_height(LineHeightValue::Pt(config.editor.line_height() as f32))
            .class(PlaceholderTextClass, move |s| {
                s.color(dim).font_family(ui_font.clone())
            })
    })
}

fn file_diffs_view(source_control: SourceControlData) -> impl View {
    let file_diffs = source_control.file_diffs;
    let config = source_control.common.config;
    let workspace = source_control.common.workspace.clone();
    let panel_rect = RwSignal::new(Rect::ZERO);
    let panel_width = Memo::new(move |_| panel_rect.get().width());
    let lapce_command = source_control.common.lapce_command;
    let reviewing = source_control.common.reviewing;
    let internal_command = source_control.common.internal_command;

    let view_fn = move |(path, (diff, _)): (PathBuf, (FileDiff, bool))| {
        let diff_for_style = diff.clone();
        let full_path = path.clone();
        let ticked_path = path.clone();
        let is_checked = Memo::new(move |_| {
            file_diffs.with(|diffs| {
                diffs.get(&ticked_path).is_some_and(|(_, checked)| *checked)
            })
        });
        let diff_for_menu = diff.clone();
        let path_for_click = full_path.clone();
        let old_for_click = match &diff {
            FileDiff::Renamed { old, .. } => old.clone(),
            _ => full_path.clone(),
        };

        let in_workspace = |path: &Path| {
            let workspace = workspace.path.as_deref();
            workspace
                .and_then(|workspace| path.strip_prefix(workspace).ok())
                .unwrap_or(path)
                .to_path_buf()
        };
        let path = in_workspace(&path);
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let folder = path
            .parent()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let style_path = path.clone();
        let row_name = file_name.clone();
        let status = match &diff {
            FileDiff::Modified(_) => "modified".to_string(),
            FileDiff::Added(_) => "added".to_string(),
            FileDiff::Deleted(_) => "deleted".to_string(),
            FileDiff::Renamed { old, edited, .. } => {
                let edited = if *edited { ", edited" } else { "" };
                format!("renamed from {}{edited}", in_workspace(old).display())
            }
        };
        let tooltip = match &diff {
            FileDiff::Renamed { old, edited, .. } => {
                let edited = if *edited { ", edited" } else { "" };
                Some(format!(
                    "Renamed from {}{edited}",
                    in_workspace(old).display()
                ))
            }
            _ => None,
        };
        let row = Stack::new()
            .children((
                checkbox(move || is_checked.get(), config)
                    .style(move |s| navigable(s, &config.get()))
                    .on_event_stop(listener::Click, move |_, _| {
                        file_diffs.update(|diffs| {
                            if let Some((_, checked)) = diffs.get_mut(&full_path) {
                                *checked = !*checked;
                            }
                        });
                    }),
                Svg::new(move || config.get().file_svg(&path).0).style(move |s| {
                    let config = config.get();
                    let size = config.ui.icon_size() as f32;
                    let color = config.file_svg(&style_path).1;
                    s.min_width(size)
                        .size(size, size)
                        .margin(6.0)
                        .apply_opt(color, Style::color)
                }),
                Label::new(move || file_name.clone()).style(move |s| {
                    let config = config.get();
                    let size = config.ui.icon_size() as f32;
                    let max_width = panel_width.get() as f32
                        - 10.0
                        - size
                        - 6.0
                        - size
                        - 6.0
                        - 10.0
                        - size
                        - 6.0;
                    s.text_ellipsis()
                        .margin_right(6.0)
                        .max_width(max_width)
                        .selectable(false)
                }),
                Label::new(move || folder.clone()).style(move |s| {
                    s.text_ellipsis()
                        .flex_grow(1.0f32)
                        .flex_basis(0.0)
                        .color(config.get().color(LapceColor::EDITOR_DIM))
                        .min_width(0.0)
                        .selectable(false)
                }),
                Stack::new()
                    .children({
                        Svg::new(move || {
                            let svg = match &diff {
                                FileDiff::Modified(_) => {
                                    LapceIcons::SCM_DIFF_MODIFIED
                                }
                                FileDiff::Added(_) => LapceIcons::SCM_DIFF_ADDED,
                                FileDiff::Deleted(_) => LapceIcons::SCM_DIFF_REMOVED,
                                FileDiff::Renamed { .. } => {
                                    LapceIcons::SCM_DIFF_RENAMED
                                }
                            };
                            config.get().ui_svg(svg)
                        })
                        .style(move |s| {
                            let config = config.get();
                            let size = config.ui.icon_size() as f32;
                            let color = match &diff_for_style {
                                FileDiff::Modified(_) => {
                                    LapceColor::SOURCE_CONTROL_MODIFIED
                                }
                                FileDiff::Added(_) => {
                                    LapceColor::SOURCE_CONTROL_ADDED
                                }
                                FileDiff::Deleted(_) => {
                                    LapceColor::SOURCE_CONTROL_REMOVED
                                }
                                FileDiff::Renamed { .. } => {
                                    LapceColor::SOURCE_CONTROL_MODIFIED
                                }
                            };
                            let color = config.color(color);
                            s.min_width(size).size(size, size).color(color)
                        })
                    })
                    .style(|s| {
                        s.absolute()
                            .size_full()
                            .padding_right(20.0)
                            .items_center()
                            .justify_end()
                            // It lies on the whole row, over the tick.
                            .pointer_events_none()
                    }),
            ))
            .on_event_stop(listener::Click, move |_, _| {
                internal_command.send(InternalCommand::OpenFileChanges {
                    old: old_for_click.clone(),
                    version: HEAD.to_string(),
                    path: path_for_click.clone(),
                    is_left_out: false,
                });
            })
            .semantics(move |node| {
                node.set_role(Role::ListBoxOption);
                node.set_label(row_name.clone());
                node.set_description(status.clone());
            })
            .on_event_cont(listener::PointerDown, move |_, event| {
                let diff_for_menu = diff_for_menu.clone();

                let discard = move || {
                    lapce_command.send(LapceCommand {
                    kind: CommandKind::Workbench(
                        LapceWorkbenchCommand::SourceControlDiscardTargetFileChanges,
                    ),
                    data: Some(serde_json::json!(diff_for_menu.clone())),
                });
                };

                {
                    let pointer_event = event;
                    if pointer_event.button == Some(PointerButton::Secondary) {
                        let menu = Menu::new().item("Discard Changes", |i| {
                            let is_reviewing =
                                reviewing.with_untracked(Option::is_some);
                            i.enabled(!is_reviewing).action(discard)
                        });
                        Window::current().show_context_menu(menu, None);
                    }
                }
            })
            .style(move |s| {
                let config = config.get();
                let size = config.ui.icon_size() as f32;
                s.padding_left(10.0)
                    .padding_right(10.0 + size + 6.0)
                    .width_full()
                    .items_center()
                    .cursor(CursorStyle::Pointer)
                    .hover(|s| {
                        s.background(
                            config.color(LapceColor::PANEL_HOVERED_BACKGROUND),
                        )
                    })
            });
        match tooltip {
            Some(tooltip) => tooltip_label(config, row, move || tooltip.clone())
                .style(|s| s.width_full())
                .into_any(),
            None => row.into_any(),
        }
    };

    Stack::new()
        .children({
            Scroll::new({
                keyed_stack(
                    move || file_diffs.get(),
                    // A row that is made anew for its tick would lose the focus.
                    |(path, (diff, _))| (path.to_path_buf(), diff.clone()),
                    view_fn,
                )
                .accessible_role(Role::ListBox)
                .style(|s| s.line_height(1.6).flex_col().width_full())
            })
            .style(|s| s.overflow_x(floem::taffy::Overflow::Hidden))
            .style(|s| s.absolute().size_full())
        })
        .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
            let rect = e.new_box;
            panel_rect.set(rect);
        })
        .style(|s| s.size_full())
}
