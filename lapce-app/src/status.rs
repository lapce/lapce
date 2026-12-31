use std::{
    rc::Rc,
    sync::{Arc, atomic::AtomicU64},
};

use floem::{
    ParentView, View,
    accesskit::{Role, Toggled},
    event::listener,
    reactive::{Memo, ReadSignal, RwSignal, SignalGet, SignalUpdate, SignalWith},
    style::{AlignItems, CursorStyle, Display},
    views::{Decorators, Label, Stack, Svg},
};
use indexmap::IndexMap;
use lapce_core::buffer::rope_text::RopeText;
use lapce_core::mode::{Mode, VisualMode};
use lsp_types::{DiagnosticSeverity, ProgressToken};

use crate::{
    app::clickable_icon_with_state,
    command::LapceWorkbenchCommand,
    config::{LapceConfig, color::LapceColor, icon::LapceIcons},
    editor::{EditorData, diff_rows::Side},
    keyed_stack::keyed_stack,
    listener::Listener,
    palette::kind::PaletteKind,
    panel::{kind::PanelKind, position::PanelContainerPosition},
    source_control::SourceControlData,
    window_tab::{WindowTabData, WorkProgress},
};

pub fn status(
    window_tab_data: Rc<WindowTabData>,
    source_control: SourceControlData,
    workbench_command: Listener<LapceWorkbenchCommand>,
    status_height: RwSignal<f64>,
    _config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let config = window_tab_data.common.config;
    let diagnostics = window_tab_data.main_split.diagnostics;
    let editor = window_tab_data.main_split.active_editor;
    let panel = window_tab_data.panel.clone();
    let palette = window_tab_data.palette.clone();
    let diagnostic_count = Memo::new(move |_| {
        let mut errors = 0;
        let mut warnings = 0;
        for (_, diagnostics) in diagnostics.get().iter() {
            for diagnostic in diagnostics.diagnostics.get().iter() {
                if let Some(severity) = diagnostic.diagnostic.severity {
                    match severity {
                        DiagnosticSeverity::ERROR => errors += 1,
                        DiagnosticSeverity::WARNING => warnings += 1,
                        _ => (),
                    }
                }
            }
        }
        (errors, warnings)
    });
    let branch = source_control.branch;
    let file_diffs = source_control.file_diffs;
    let branch = move || {
        format!(
            "{}{}",
            branch.get(),
            if file_diffs.with(|diffs| diffs.is_empty()) {
                ""
            } else {
                "*"
            }
        )
    };

    let progresses = window_tab_data.progresses;
    let common = window_tab_data.common.clone();
    let mode = Memo::new(move |_| window_tab_data.mode());
    let is_reviewing = move || common.reviewing.with(Option::is_some);

    Stack::new()
        .children((
            Stack::new()
                .children((
                    Label::new(move || match mode.get() {
                        Mode::Normal if !config.with(|c| c.core.modal) => {
                            "Review".to_string()
                        }
                        Mode::Normal => "Normal".to_string(),
                        Mode::Insert => "Insert".to_string(),
                        Mode::Visual(mode) => match mode {
                            VisualMode::Normal => "Visual".to_string(),
                            VisualMode::Linewise => "Visual Line".to_string(),
                            VisualMode::Blockwise => "Visual Block".to_string(),
                        },
                        Mode::Terminal => "Terminal".to_string(),
                    })
                    .style(move |s| {
                        let config = config.get();
                        let display = if config.core.modal || is_reviewing() {
                            Display::Flex
                        } else {
                            Display::None
                        };

                        let (bg, fg) = match mode.get() {
                            Mode::Normal => (
                                LapceColor::STATUS_MODAL_NORMAL_BACKGROUND,
                                LapceColor::STATUS_MODAL_NORMAL_FOREGROUND,
                            ),
                            Mode::Insert => (
                                LapceColor::STATUS_MODAL_INSERT_BACKGROUND,
                                LapceColor::STATUS_MODAL_INSERT_FOREGROUND,
                            ),
                            Mode::Visual(_) => (
                                LapceColor::STATUS_MODAL_VISUAL_BACKGROUND,
                                LapceColor::STATUS_MODAL_VISUAL_FOREGROUND,
                            ),
                            Mode::Terminal => (
                                LapceColor::STATUS_MODAL_TERMINAL_BACKGROUND,
                                LapceColor::STATUS_MODAL_TERMINAL_FOREGROUND,
                            ),
                        };

                        let bg = config.color(bg);
                        let fg = config.color(fg);

                        s.display(display)
                            .padding_horiz(10.0)
                            .color(fg)
                            .background(bg)
                            .height_full()
                            .align_items(AlignItems::CENTER)
                            .selectable(false)
                    }),
                    Stack::new()
                        .children((
                            Svg::new(move || config.get().ui_svg(LapceIcons::SCM))
                                .style(move |s| {
                                    let config = config.get();
                                    let icon_size = config.ui.icon_size() as f32;
                                    s.size(icon_size, icon_size).color(
                                        config.color(LapceColor::LAPCE_ICON_ACTIVE),
                                    )
                                }),
                            Label::new(branch).style(move |s| {
                                s.margin_left(10.0)
                                    .color(
                                        config
                                            .get()
                                            .color(LapceColor::STATUS_FOREGROUND),
                                    )
                                    .selectable(false)
                            }),
                        ))
                        .style(move |s| {
                            s.display(if branch().is_empty() {
                                Display::None
                            } else {
                                Display::Flex
                            })
                            .height_full()
                            .padding_horiz(10.0)
                            .align_items(AlignItems::CENTER)
                            .hover(|s| {
                                s.cursor(CursorStyle::Pointer).background(
                                    config
                                        .get()
                                        .color(LapceColor::PANEL_HOVERED_BACKGROUND),
                                )
                            })
                        })
                        .on_event_stop(listener::Click, move |_, _| {
                            workbench_command
                                .send(LapceWorkbenchCommand::PaletteSCMReferences);
                        })
                        .on_event_stop(listener::SecondaryClick, move |_, _| {
                            workbench_command
                                .send(LapceWorkbenchCommand::PaletteSCMReferences);
                        })
                        .semantics(move |node| {
                            node.set_role(Role::Button);
                            node.set_label("Source Control");
                            node.set_value(branch());
                        }),
                    {
                        let panel = panel.clone();
                        Stack::new()
                            .children((
                                Svg::new(move || {
                                    config.get().ui_svg(LapceIcons::ERROR)
                                })
                                .style(move |s| {
                                    let config = config.get();
                                    let size = config.ui.icon_size() as f32;
                                    s.size(size, size).color(
                                        config.color(LapceColor::LAPCE_ICON_ACTIVE),
                                    )
                                }),
                                Label::new(move || {
                                    diagnostic_count.get().0.to_string()
                                })
                                .semantics(move |node| {
                                    node.set_label("Errors");
                                    node.set_value(
                                        diagnostic_count.get().0.to_string(),
                                    );
                                })
                                .style(move |s| {
                                    s.margin_left(5.0)
                                        .color(
                                            config.get().color(
                                                LapceColor::STATUS_FOREGROUND,
                                            ),
                                        )
                                        .selectable(false)
                                }),
                                Svg::new(move || {
                                    config.get().ui_svg(LapceIcons::WARNING)
                                })
                                .style(move |s| {
                                    let config = config.get();
                                    let size = config.ui.icon_size() as f32;
                                    s.size(size, size).margin_left(5.0).color(
                                        config.color(LapceColor::LAPCE_ICON_ACTIVE),
                                    )
                                }),
                                Label::new(move || {
                                    diagnostic_count.get().1.to_string()
                                })
                                .semantics(move |node| {
                                    node.set_label("Warnings");
                                    node.set_value(
                                        diagnostic_count.get().1.to_string(),
                                    );
                                })
                                .style(move |s| {
                                    s.margin_left(5.0)
                                        .color(
                                            config.get().color(
                                                LapceColor::STATUS_FOREGROUND,
                                            ),
                                        )
                                        .selectable(false)
                                }),
                            ))
                            .on_event_stop(listener::Click, move |_, _| {
                                panel.show_panel(&PanelKind::Problem);
                            })
                            .style(move |s| {
                                s.height_full()
                                    .padding_horiz(10.0)
                                    .items_center()
                                    .hover(|s| {
                                        s.cursor(CursorStyle::Pointer).background(
                                            config.get().color(
                                                LapceColor::PANEL_HOVERED_BACKGROUND,
                                            ),
                                        )
                                    })
                            })
                    },
                    progress_view(config, progresses),
                ))
                .style(|s| {
                    s.height_full()
                        .min_width(0.0)
                        .flex_basis(0.0)
                        .flex_grow(1.0f32)
                        .items_center()
                }),
            Stack::new()
                .children((
                    {
                        let panel = panel.clone();
                        let icon = {
                            let panel = panel.clone();
                            move || {
                                if panel.is_container_shown(
                                    &PanelContainerPosition::Left,
                                    true,
                                ) {
                                    LapceIcons::SIDEBAR_LEFT
                                } else {
                                    LapceIcons::SIDEBAR_LEFT_OFF
                                }
                            }
                        };
                        let shown = panel.clone();
                        clickable_icon_with_state(
                            icon,
                            move || {
                                panel.toggle_container_visual(
                                    &PanelContainerPosition::Left,
                                )
                            },
                            || false,
                            || false,
                            || "Toggle Left Panel",
                            move |node| {
                                node.set_toggled(
                                    if shown.is_container_shown(
                                        &PanelContainerPosition::Left,
                                        true,
                                    ) {
                                        Toggled::True
                                    } else {
                                        Toggled::False
                                    },
                                )
                            },
                            config,
                        )
                    },
                    {
                        let panel = panel.clone();
                        let icon = {
                            let panel = panel.clone();
                            move || {
                                if panel.is_container_shown(
                                    &PanelContainerPosition::Bottom,
                                    true,
                                ) {
                                    LapceIcons::LAYOUT_PANEL
                                } else {
                                    LapceIcons::LAYOUT_PANEL_OFF
                                }
                            }
                        };
                        let shown = panel.clone();
                        clickable_icon_with_state(
                            icon,
                            move || {
                                panel.toggle_container_visual(
                                    &PanelContainerPosition::Bottom,
                                )
                            },
                            || false,
                            || false,
                            || "Toggle Bottom Panel",
                            move |node| {
                                node.set_toggled(
                                    if shown.is_container_shown(
                                        &PanelContainerPosition::Bottom,
                                        true,
                                    ) {
                                        Toggled::True
                                    } else {
                                        Toggled::False
                                    },
                                )
                            },
                            config,
                        )
                    },
                    {
                        let panel = panel.clone();
                        let icon = {
                            let panel = panel.clone();
                            move || {
                                if panel.is_container_shown(
                                    &PanelContainerPosition::Right,
                                    true,
                                ) {
                                    LapceIcons::SIDEBAR_RIGHT
                                } else {
                                    LapceIcons::SIDEBAR_RIGHT_OFF
                                }
                            }
                        };
                        let shown = panel.clone();
                        clickable_icon_with_state(
                            icon,
                            move || {
                                panel.toggle_container_visual(
                                    &PanelContainerPosition::Right,
                                )
                            },
                            || false,
                            || false,
                            || "Toggle Right Panel",
                            move |node| {
                                node.set_toggled(
                                    if shown.is_container_shown(
                                        &PanelContainerPosition::Right,
                                        true,
                                    ) {
                                        Toggled::True
                                    } else {
                                        Toggled::False
                                    },
                                )
                            },
                            config,
                        )
                    },
                ))
                .style(move |s| {
                    s.height_full()
                        .items_center()
                        .color(config.get().color(LapceColor::STATUS_FOREGROUND))
                }),
            Stack::new()
                .children({
                    let palette_clone = palette.clone();
                    let cursor_info = status_text(config, editor, move || {
                        if let Some(editor) = editor.get() {
                            let mut status = String::new();
                            let cursor = editor.cursor().get();
                            if let Some((line, column, character)) = editor
                                .doc_signal()
                                .get()
                                .buffer
                                .with(|buffer| cursor.get_line_col_char(buffer))
                            {
                                let doc = editor.doc_signal().get();
                                let place = doc
                                    .both()
                                    .and_then(|both| both.table.place(line));
                                let character = match (doc.both(), place) {
                                    (Some(both), Some((side, line))) => {
                                        let buffer = both.doc(side).buffer;
                                        buffer.with(|buffer| {
                                            buffer.offset_of_line_col(line, column)
                                        })
                                    }
                                    _ => character,
                                };
                                let (line, removed) = match place {
                                    Some((Side::Left, line)) => (line, " (removed)"),
                                    Some((Side::Right, line)) => (line, ""),
                                    None => (line, ""),
                                };
                                status = format!(
                                    "Ln {}{removed}, Col {}, Char {}",
                                    line + 1,
                                    column + 1,
                                    character,
                                );
                            }
                            if let Some(selection) = cursor.get_selection() {
                                let selection_range =
                                    selection.0.abs_diff(selection.1);

                                if selection.0 != selection.1 {
                                    status = format!(
                                        "{status} ({selection_range} selected)"
                                    );
                                }
                            }
                            let selection_count = cursor.get_selection_count();
                            if selection_count > 1 {
                                status =
                                    format!("{status} {selection_count} selections");
                            }
                            return status;
                        }
                        String::new()
                    })
                    .on_event_stop(
                        listener::Click,
                        move |_, _| {
                            palette_clone.run(PaletteKind::Line);
                        },
                    );
                    let line_ending_info = status_text(config, editor, move || {
                        if let Some(editor) = editor.get() {
                            editor.doc_signal().track();
                            let doc = editor.file_doc();
                            doc.buffer.with(|b| b.line_ending()).as_str()
                        } else {
                            ""
                        }
                    })
                    .on_event_stop(
                        listener::Click,
                        move |_, _| {
                            let command =
                                LapceWorkbenchCommand::ChangeFileLineEnding;
                            workbench_command.send(command);
                        },
                    );
                    let palette_clone = palette.clone();
                    let language_info = status_text(config, editor, move || {
                        if let Some(editor) = editor.get() {
                            editor.doc_signal().track();
                            let doc = editor.file_doc();
                            doc.syntax().with(|s| s.language.name())
                        } else {
                            "unknown"
                        }
                    })
                    .on_event_stop(
                        listener::Click,
                        move |_, _| {
                            palette_clone.run(PaletteKind::Language);
                        },
                    );
                    (cursor_info, line_ending_info, language_info)
                })
                .style(|s| {
                    s.height_full()
                        .flex_basis(0.0)
                        .flex_grow(1.0f32)
                        .justify_end()
                }),
        ))
        .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
            let rect = e.new_box;
            let height = rect.height();
            if height != status_height.get_untracked() {
                status_height.set(height);
            }
        })
        .style(move |s| {
            let config = config.get();
            s.border_top(1.0)
                .border_color(config.color(LapceColor::LAPCE_BORDER))
                .background(config.color(LapceColor::STATUS_BACKGROUND))
                .flex_basis(config.ui.status_height() as f32)
                .flex_grow(0.0f32)
                .flex_shrink(0.0f32)
                .items_center()
        })
        .debug_name("Status/Bottom Bar")
}

fn progress_view(
    config: ReadSignal<Arc<LapceConfig>>,
    progresses: RwSignal<IndexMap<ProgressToken, WorkProgress>>,
) -> impl View {
    let id = AtomicU64::new(0);
    keyed_stack(
        move || progresses.get(),
        move |_| id.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        move |(_, p)| {
            let progress = match p.message {
                Some(message) if !message.is_empty() => {
                    format!("{}: {}", p.title, message)
                }
                _ => p.title,
            };
            Label::new(move || progress.clone()).style(move |s| {
                s.height_full()
                    .min_width(0.0)
                    .margin_left(10.0)
                    .text_ellipsis()
                    .selectable(false)
                    .items_center()
                    .color(config.get().color(LapceColor::STATUS_FOREGROUND))
            })
        },
    )
    .style(move |s| s.flex_row().height_full().min_width(0.0))
}

fn status_text<S: std::fmt::Display + 'static>(
    config: ReadSignal<Arc<LapceConfig>>,
    editor: Memo<Option<EditorData>>,
    text: impl Fn() -> S + 'static,
) -> impl View {
    Label::new(text).style(move |s| {
        let config = config.get();
        let display = if editor
            .get()
            .map(|editor| {
                editor.doc_signal().get().content.with(|c| {
                    use crate::doc::DocContent;
                    matches!(
                        c,
                        DocContent::File { .. }
                            | DocContent::Scratch { .. }
                            | DocContent::Both { .. }
                            | DocContent::History(_)
                    )
                })
            })
            .unwrap_or(false)
        {
            Display::Flex
        } else {
            Display::None
        };

        s.display(display)
            .height_full()
            .padding_horiz(10.0)
            .items_center()
            .color(config.color(LapceColor::STATUS_FOREGROUND))
            .hover(|s| {
                s.cursor(CursorStyle::Pointer)
                    .background(config.color(LapceColor::PANEL_HOVERED_BACKGROUND))
            })
            .selectable(false)
    })
}
