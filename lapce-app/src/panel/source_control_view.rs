use crate::pointer::{capture_pointer, offset_state};
use crate::viewport::OnViewport;
use floem::kurbo::Vec2;
use floem::ui_events::pointer::PointerButton;
use floem::views::Scroll;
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
    prelude::SignalTrack,
    reactive::{Memo, RwSignal, SignalGet, SignalUpdate, SignalWith},
    style::{CursorStyle, Style},
    views::{
        Decorators, Label, Stack, Svg,
        editor::view::{LineRegion, cursor_caret},
    },
    window::Window,
};
use lapce_core::buffer::rope_text::RopeText;
use lapce_rpc::source_control::FileDiff;

use super::{
    data::PanelSection, kind::PanelKind, position::PanelPosition,
    view::foldable_panel_section,
};
use crate::{
    app::tooltip_label,
    command::{CommandKind, InternalCommand, LapceCommand, LapceWorkbenchCommand},
    config::{color::LapceColor, icon::LapceIcons},
    editor::{
        EditorData,
        first_line::keep_first_line,
        view::{NOWHERE, editor_view},
    },
    keyed_stack::keyed_stack,
    settings::checkbox,
    source_control::SourceControlData,
    window_tab::{Focus, WindowTabData},
};

pub fn source_control_panel(
    window_tab_data: Rc<WindowTabData>,
    _position: PanelPosition,
) -> impl View {
    let config = window_tab_data.common.config;
    let source_control = window_tab_data.source_control.clone();
    let focus = source_control.common.focus;
    let editor = source_control.editor.clone();
    let doc = editor.doc_signal();
    let cursor = editor.cursor();
    let viewport = editor.viewport();
    let window_origin = editor.window_origin();
    let scroll_to = editor.scroll_to();
    let editor = RwSignal::new(editor);
    let is_active = move |tracked| {
        let focus = if tracked {
            focus.get()
        } else {
            focus.get_untracked()
        };
        focus == Focus::Panel(PanelKind::SourceControl)
    };
    let is_empty = Memo::new(move |_| {
        let doc = doc.get();
        doc.buffer.with(|b| b.len() == 0)
    });
    let debug_breakline = Memo::new(move |_| None);

    Stack::new()
        .children((
            Stack::new()
                .children((
                    Stack::new()
                        .children({
                            Scroll::new({
                                let message = editor_view(
                                    editor.get_untracked(),
                                    debug_breakline,
                                    is_active,
                                )
                                .style(|s| s.flex_grow(1.0));
                                editor
                                    .get_untracked()
                                    .editor
                                    .editor_view_id
                                    .set(Some(message.id()));
                                keep_first_line(editor);
                                let view = Stack::new()
                                    .children((
                                        message,
                                        Label::new(|| "Commit Message".to_string())
                                            .style(move |s| {
                                                let config = config.get();
                                                s.absolute()
                                                    .items_center()
                                                    .height(
                                                        config.editor.line_height()
                                                            as f32,
                                                    )
                                                    .color(config.color(
                                                        LapceColor::EDITOR_DIM,
                                                    ))
                                                    .apply_if(!is_empty.get(), |s| {
                                                        s.hide()
                                                    })
                                                    .selectable(false)
                                            }),
                                    ))
                                    .style(|s| {
                                        s.absolute()
                                            .min_size_full()
                                            .padding_horiz(10.0)
                                            .padding_vert(6.0)
                                            .hover(|s| s.cursor(CursorStyle::Text))
                                    });
                                view.on_event_cont(
                                    listener::PointerDown,
                                    move |cx, event| {
                                        let mut pointer_event = event.clone();
                                        offset_state(
                                            &mut pointer_event.state,
                                            Vec2::new(10.0, 6.0),
                                        );
                                        capture_pointer(cx, event);
                                        editor
                                            .get_untracked()
                                            .pointer_down(&pointer_event);
                                    },
                                )
                                .on_event_stop(
                                    listener::PointerMove,
                                    move |_, event| {
                                        let mut pointer_event = event.clone();
                                        offset_state(
                                            &mut pointer_event.current,
                                            Vec2::new(10.0, 6.0),
                                        );
                                        editor
                                            .get_untracked()
                                            .pointer_move(&pointer_event);
                                    },
                                )
                                .on_event_stop(
                                    listener::PointerUp,
                                    move |_, event| {
                                        let mut pointer_event = event.clone();
                                        offset_state(
                                            &mut pointer_event.state,
                                            Vec2::new(10.0, 6.0),
                                        );
                                        editor
                                            .get_untracked()
                                            .pointer_up(&pointer_event);
                                    },
                                )
                            })
                            .on_event_stop(
                                floem::event::listener::VisualChanged,
                                move |_, e| {
                                    let pos = e.visual_window_origin();
                                    window_origin.set(pos + (10.0, 6.0));
                                },
                            )
                            .on_viewport(move |rect| {
                                // Text is wrapped at its width, and has room on both sides.
                                let x1 = rect.x1 - 20.0;
                                viewport.set(Rect { x1, ..rect });
                                editor.with_untracked(EditorData::note_first_line);
                            })
                            .scroll_to(move || {
                                scroll_to.get().map(|to| to.to_point())
                            })
                            .ensure_visible(move || {
                                let cursor = cursor.get();
                                let offset = cursor.offset();
                                let e_data = editor.get_untracked();
                                e_data.doc_signal().track();
                                e_data.kind.track();
                                e_data.show_caret.track();
                                let height = viewport
                                    .with_untracked(|viewport| viewport.height());
                                e_data.lay_out_from_first_line(height);
                                let LineRegion { x, width, rvline } = cursor_caret(
                                    &e_data.editor,
                                    offset,
                                    !cursor.is_insert(),
                                    cursor.affinity(),
                                );
                                let config = config.get_untracked();
                                let line_height = config.editor.line_height();
                                // TODO: is there a way to avoid the calculation of the vline here?
                                let vline = e_data.editor.vline_of_rvline(rvline);
                                let rect = Rect::from_origin_size(
                                    (x, (vline.get() * line_height) as f64),
                                    (width, line_height as f64),
                                )
                                .inflate(30.0, 10.0);
                                if e_data.is_in_view_at_first_line(rect) {
                                    NOWHERE
                                } else {
                                    rect
                                }
                            })
                            .style(|s| s.absolute().size_full())
                        })
                        .style(move |s| {
                            let config = config.get();
                            s.width_full()
                                .height(120.0)
                                .border(1.0)
                                .padding(-1.0)
                                .border_radius(6.0)
                                .border_color(config.color(LapceColor::LAPCE_BORDER))
                                .background(
                                    config.color(LapceColor::EDITOR_BACKGROUND),
                                )
                        }),
                    {
                        let source_control = source_control.clone();
                        Label::new(|| "Commit".to_string())
                            .on_event_stop(listener::Click, move |_, _| {
                                source_control.commit();
                            })
                            .style(move |s| {
                                let config = config.get();
                                s.margin_top(10.0)
                                    .line_height(1.6)
                                    .width_full()
                                    .justify_center()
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
                                    .selectable(false)
                            })
                    },
                ))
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

fn file_diffs_view(source_control: SourceControlData) -> impl View {
    let file_diffs = source_control.file_diffs;
    let config = source_control.common.config;
    let workspace = source_control.common.workspace.clone();
    let panel_rect = RwSignal::new(Rect::ZERO);
    let panel_width = Memo::new(move |_| panel_rect.get().width());
    let lapce_command = source_control.common.lapce_command;
    let internal_command = source_control.common.internal_command;

    let view_fn = move |(path, (diff, checked)): (PathBuf, (FileDiff, bool))| {
        let diff_for_style = diff.clone();
        let full_path = path.clone();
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
                checkbox(move || checked, config).on_event_stop(
                    listener::Click,
                    move |_, _| {
                        file_diffs.update(|diffs| {
                            if let Some((_, checked)) = diffs.get_mut(&full_path) {
                                *checked = !*checked;
                            }
                        });
                    },
                ),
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
                    }),
            ))
            .on_event_stop(listener::Click, move |_, _| {
                internal_command.send(InternalCommand::OpenFileChanges {
                    old: old_for_click.clone(),
                    path: path_for_click.clone(),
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
                        let menu = Menu::new()
                            .item("Discard Changes", |i| i.action(discard));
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
                    |(path, (diff, checked))| {
                        (path.to_path_buf(), diff.clone(), *checked)
                    },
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
