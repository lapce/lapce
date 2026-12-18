use std::{path::PathBuf, rc::Rc, sync::Arc};

use floem::{
    ParentView, View,
    accesskit::Role,
    event::listener,
    peniko::Color,
    reactive::{
        Effect, Memo, ReadSignal, RwSignal, SignalGet, SignalUpdate, SignalWith,
    },
    style::{CursorStyle, Style},
    views::{Decorators, Label, Scroll, Stack, Svg},
};
use lsp_types::{DiagnosticRelatedInformation, DiagnosticSeverity};

use super::{
    data::PanelSection, kind::PanelKind, position::PanelPosition, view::PanelBuilder,
};
use crate::{
    command::InternalCommand,
    config::{LapceConfig, color::LapceColor, icon::LapceIcons},
    doc::{DiagnosticData, EditorDiagnostic},
    editor::location::{EditorLocation, EditorPosition},
    keyed_stack::keyed_stack,
    listener::Listener,
    lsp::path_from_url,
    window_tab::WindowTabData,
    workspace::LapceWorkspace,
};

pub fn problem_panel(
    window_tab_data: Rc<WindowTabData>,
    position: PanelPosition,
) -> impl View {
    let config = window_tab_data.common.config;
    let is_bottom = position.is_bottom();
    PanelBuilder::new(config, position)
        .add_style(
            "Errors",
            problem_section(window_tab_data.clone(), DiagnosticSeverity::ERROR),
            window_tab_data.panel.section_open(PanelSection::Error),
            move |s| {
                s.border_color(config.get().color(LapceColor::LAPCE_BORDER))
                    .apply_if(is_bottom, |s| s.border_right(1.0))
                    .apply_if(!is_bottom, |s| s.border_bottom(1.0))
            },
        )
        .add(
            "Warnings",
            problem_section(window_tab_data.clone(), DiagnosticSeverity::WARNING),
            window_tab_data.panel.section_open(PanelSection::Warn),
        )
        .build()
        .debug_name("Problem Panel")
}

fn problem_section(
    window_tab_data: Rc<WindowTabData>,
    severity: DiagnosticSeverity,
) -> impl View {
    let config = window_tab_data.common.config;
    let main_split = window_tab_data.main_split.clone();
    let internal_command = window_tab_data.common.internal_command;
    let panel = window_tab_data.panel.clone();
    let problem_collapsed = window_tab_data.panel.problem_collapsed;
    let shown = Memo::new(move |_| panel.is_panel_shown(&PanelKind::Problem, true));
    let section_name = match severity {
        DiagnosticSeverity::ERROR => "Errors",
        _ => "Warnings",
    };
    Stack::new()
        .children({
            Scroll::new(
                keyed_stack(
                    move || {
                        if shown.get() {
                            main_split.diagnostics.get()
                        } else {
                            im::HashMap::new()
                        }
                    },
                    |(p, _)| p.clone(),
                    move |(path, diagnostic_data)| {
                        file_view(
                            main_split.common.workspace.clone(),
                            path,
                            diagnostic_data,
                            severity,
                            problem_collapsed,
                            internal_command,
                            config,
                        )
                    },
                )
                .style(|s| s.flex_col().width_pct(100.0).line_height(1.8)),
            )
            .semantics(move |node| {
                node.set_role(Role::ListBox);
                node.set_label(section_name);
            })
            .style(|s| s.overflow_x(floem::taffy::Overflow::Hidden))
            .style(|s| s.absolute().size_pct(100.0, 100.0))
        })
        .style(|s| s.size_pct(100.0, 100.0))
}

fn file_view(
    workspace: Arc<LapceWorkspace>,
    path: PathBuf,
    diagnostic_data: DiagnosticData,
    severity: DiagnosticSeverity,
    problem_collapsed: RwSignal<im::HashSet<(PanelSection, PathBuf)>>,
    internal_command: Listener<InternalCommand>,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let section = match severity {
        DiagnosticSeverity::ERROR => PanelSection::Error,
        _ => PanelSection::Warn,
    };
    let key = (section, path.clone());
    let collapsed = Memo::new(move |_| problem_collapsed.with(|c| c.contains(&key)));
    let toggle_key = (section, path.clone());

    let diagnostics = RwSignal::new(im::Vector::new());
    Effect::new(move |_| {
        let span = diagnostic_data.diagnostics_span.get();
        let d = if !span.is_empty() {
            span.iter()
                .filter_map(|(iv, diag)| {
                    if diag.severity == Some(severity) {
                        Some(EditorDiagnostic {
                            range: Some((iv.start, iv.end)),
                            diagnostic: diag.to_owned(),
                        })
                    } else {
                        None
                    }
                })
                .collect::<im::Vector<EditorDiagnostic>>()
        } else {
            let diagnostics = diagnostic_data.diagnostics.get();
            let diagnostics: im::Vector<EditorDiagnostic> = diagnostics
                .into_iter()
                .filter_map(|d| {
                    if d.severity == Some(severity) {
                        Some(EditorDiagnostic {
                            range: None,
                            diagnostic: d,
                        })
                    } else {
                        None
                    }
                })
                .collect();
            diagnostics
        };
        diagnostics.set(d);
    });

    let full_path = path.clone();
    let path = if let Some(workspace_path) = workspace.path.as_ref() {
        path.strip_prefix(workspace_path)
            .unwrap_or(&full_path)
            .to_path_buf()
    } else {
        path
    };
    let style_path = path.clone();
    let group_name = path.to_string_lossy().into_owned();

    let icon = match severity {
        DiagnosticSeverity::ERROR => LapceIcons::ERROR,
        _ => LapceIcons::WARNING,
    };
    let icon_color = move || {
        let config = config.get();
        match severity {
            DiagnosticSeverity::ERROR => config.color(LapceColor::LAPCE_ERROR),
            _ => config.color(LapceColor::LAPCE_WARN),
        }
    };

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

    Stack::new()
        .children((
            Stack::new()
                .children((
                    Stack::new()
                        .children(
                            Stack::new()
                                .children((
                                    Label::new(move || file_name.clone()).style(
                                        |s| {
                                            s.margin_right(6.0)
                                                .max_width_pct(100.0)
                                                .text_ellipsis()
                                                .selectable(false)
                                        },
                                    ),
                                    Label::new(move || folder.clone()).style(
                                        move |s| {
                                            s.color(
                                                config
                                                    .get()
                                                    .color(LapceColor::EDITOR_DIM),
                                            )
                                            .min_width(0.0)
                                            .text_ellipsis()
                                            .selectable(false)
                                        },
                                    ),
                                ))
                                .style(move |s| s.width_pct(100.0).min_width(0.0)),
                        )
                        .on_event_stop(listener::Click, move |_, _| {
                            problem_collapsed.update(|c| {
                                if c.remove(&toggle_key).is_none() {
                                    c.insert(toggle_key.clone());
                                }
                            });
                        })
                        .style(move |s| {
                            let config = config.get();
                            s.width_pct(100.0)
                                .min_width(0.0)
                                .padding_left(
                                    10.0 + (config.ui.icon_size() as f32 + 6.0)
                                        * 2.0,
                                )
                                .padding_right(10.0)
                                .hover(|s| {
                                    s.cursor(CursorStyle::Pointer).background(
                                        config.color(
                                            LapceColor::PANEL_HOVERED_BACKGROUND,
                                        ),
                                    )
                                })
                        }),
                    Stack::new()
                        .children((
                            Svg::new(move || {
                                config.get().ui_svg(if collapsed.get() {
                                    LapceIcons::ITEM_CLOSED
                                } else {
                                    LapceIcons::ITEM_OPENED
                                })
                            })
                            .style(move |s| {
                                let config = config.get();
                                let size = config.ui.icon_size() as f32;
                                s.margin_right(6.0).size(size, size).color(
                                    config.color(LapceColor::LAPCE_ICON_ACTIVE),
                                )
                            }),
                            Svg::new(move || config.get().file_svg(&path).0).style(
                                move |s| {
                                    let config = config.get();
                                    let size = config.ui.icon_size() as f32;
                                    let color = config.file_svg(&style_path).1;
                                    s.min_width(size)
                                        .size(size, size)
                                        .apply_opt(color, Style::color)
                                },
                            ),
                            Label::new(|| " ".to_string())
                                .style(move |s| s.selectable(false)),
                        ))
                        .style(|s| s.absolute().items_center().margin_left(10.0)),
                ))
                .style(move |s| s.width_pct(100.0).min_width(0.0)),
            keyed_stack(
                move || {
                    if collapsed.get() {
                        im::Vector::new()
                    } else {
                        diagnostics.get()
                    }
                },
                |d| (d.range, d.diagnostic.range),
                move |d| {
                    item_view(
                        full_path.clone(),
                        d,
                        icon,
                        icon_color,
                        internal_command,
                        config,
                    )
                },
            )
            .style(|s| s.flex_col().width_pct(100.0).min_width_pct(0.0)),
        ))
        .semantics(move |node| {
            node.set_role(Role::Group);
            node.set_label(group_name.clone());
        })
        .style(move |s| {
            s.width_pct(100.0)
                .items_start()
                .flex_col()
                .apply_if(diagnostics.with(|d| d.is_empty()), |s| s.hide())
        })
}

fn item_view(
    path: PathBuf,
    d: EditorDiagnostic,
    icon: &'static str,
    icon_color: impl Fn() -> Color + 'static,
    internal_command: Listener<InternalCommand>,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let related = d.diagnostic.related_information.clone().unwrap_or_default();
    let message = d.diagnostic.message.clone();
    let severity_name = match d.diagnostic.severity {
        Some(DiagnosticSeverity::ERROR) => "error",
        _ => "warning",
    };
    let position = if let Some((start, _)) = d.range {
        EditorPosition::Offset(start)
    } else {
        EditorPosition::Position(d.diagnostic.range.start)
    };
    let location = EditorLocation {
        path,
        position: Some(position),
        scroll_offset: None,
        ignore_unconfirmed: false,
        same_editor_tab: false,
    };
    Stack::new()
        .children((
            Stack::new()
                .children({
                    Stack::new()
                        .children((
                            Label::new(move || d.diagnostic.message.clone()).style(
                                move |s| {
                                    s.width_pct(100.0)
                                        .min_width(0.0)
                                        .padding_left(
                                            10.0 + (config.get().ui.icon_size()
                                                as f32
                                                + 6.0)
                                                * 3.0,
                                        )
                                        .padding_right(10.0)
                                },
                            ),
                            Stack::new()
                                .children((
                                    Svg::new(move || config.get().ui_svg(icon))
                                        .style(move |s| {
                                            let config = config.get();
                                            let size = config.ui.icon_size() as f32;
                                            s.size(size, size).color(icon_color())
                                        }),
                                    Label::new(|| " ".to_string())
                                        .style(move |s| s.selectable(false)),
                                ))
                                .style(move |s| {
                                    s.absolute().items_center().margin_left(
                                        10.0 + (config.get().ui.icon_size() as f32
                                            + 6.0)
                                            * 2.0,
                                    )
                                }),
                        ))
                        .style(move |s| {
                            s.width_pct(100.0).min_width(0.0).hover(|s| {
                                s.cursor(CursorStyle::Pointer).background(
                                    config
                                        .get()
                                        .color(LapceColor::PANEL_HOVERED_BACKGROUND),
                                )
                            })
                        })
                })
                .on_event_stop(listener::Click, move |_, _| {
                    internal_command.send(InternalCommand::JumpToLocation {
                        location: location.clone(),
                    });
                })
                .semantics(move |node| {
                    node.set_role(Role::ListBoxOption);
                    node.set_label(message.clone());
                    node.set_description(severity_name);
                })
                .style(|s| s.width_pct(100.0).min_width_pct(0.0)),
            related_view(related, internal_command, config),
        ))
        .style(|s| s.width_pct(100.0).min_width_pct(0.0).flex_col())
}

fn related_view(
    related: Vec<DiagnosticRelatedInformation>,
    internal_command: Listener<InternalCommand>,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let is_empty = related.is_empty();
    Stack::new()
        .children((
            keyed_stack(
                move || related.clone(),
                |_| 0,
                move |related| {
                    let full_path = path_from_url(&related.location.uri);
                    let path = full_path
                        .file_name()
                        .and_then(|f| f.to_str())
                        .map(|f| {
                            format!(
                                "{f} [{}, {}]: ",
                                related.location.range.start.line,
                                related.location.range.start.character
                            )
                        })
                        .unwrap_or_default();
                    let location = EditorLocation {
                        path: full_path,
                        position: Some(EditorPosition::Position(
                            related.location.range.start,
                        )),
                        scroll_offset: None,
                        ignore_unconfirmed: false,
                        same_editor_tab: false,
                    };
                    let message = format!("{path}{}", related.message);
                    Stack::new()
                        .children(
                            Label::new(move || message.clone())
                                .style(move |s| s.width_pct(100.0).min_width(0.0)),
                        )
                        .on_event_stop(listener::Click, move |_, _| {
                            internal_command.send(InternalCommand::JumpToLocation {
                                location: location.clone(),
                            });
                        })
                        .style(move |s| {
                            let config = config.get();
                            s.padding_left(
                                10.0 + (config.ui.icon_size() as f32 + 6.0) * 4.0,
                            )
                            .padding_right(10.0)
                            .width_pct(100.0)
                            .min_width(0.0)
                            .hover(|s| {
                                s.cursor(CursorStyle::Pointer).background(
                                    config
                                        .color(LapceColor::PANEL_HOVERED_BACKGROUND),
                                )
                            })
                        })
                },
            )
            .style(|s| s.width_pct(100.0).min_width(0.0).flex_col()),
            Stack::new()
                .children((
                    Svg::new(move || config.get().ui_svg(LapceIcons::LINK)).style(
                        move |s| {
                            let config = config.get();
                            let size = config.ui.icon_size() as f32;
                            s.size(size, size)
                                .color(config.color(LapceColor::EDITOR_DIM))
                        },
                    ),
                    Label::new(|| " ".to_string())
                        .style(move |s| s.selectable(false)),
                ))
                .style(move |s| {
                    s.absolute().items_center().margin_left(
                        10.0 + (config.get().ui.icon_size() as f32 + 6.0) * 3.0,
                    )
                }),
        ))
        .style(move |s| {
            s.width_pct(100.0)
                .min_width(0.0)
                .items_start()
                .color(config.get().color(LapceColor::EDITOR_DIM))
                .apply_if(is_empty, |s| s.hide())
        })
}
