use std::{ops::Range, path::PathBuf, rc::Rc, sync::Arc};

use floem::{
    ParentView, View,
    event::listener,
    reactive::{Memo, ReadSignal, SignalGet, SignalUpdate},
    style::{CursorStyle, Style},
    views::{Decorators, Label, Scroll, Stack, Svg, VirtualStack},
};
use lapce_rpc::proxy::SearchMatch;
use lapce_xi_rope::find::CaseMatching;

use super::{kind::PanelKind, position::PanelPosition};
use crate::{
    app::clickable_icon,
    command::InternalCommand,
    config::{LapceConfig, color::LapceColor, icon::LapceIcons},
    editor::location::{EditorLocation, EditorPosition},
    focus_text::focus_text,
    global_search::{GlobalSearchData, SearchMatchData},
    listener::Listener,
    text_input::TextInputBuilder,
    window_tab::{Focus, WindowTabData},
    workspace::LapceWorkspace,
};

pub fn global_search_panel(
    window_tab_data: Rc<WindowTabData>,
    _position: PanelPosition,
) -> impl View {
    let global_search = window_tab_data.global_search.clone();
    let editor = global_search.editor.clone();
    let config = global_search.common.config;
    let workspace = global_search.common.workspace.clone();
    let internal_command = global_search.common.internal_command;
    let case_matching = global_search.common.find.case_matching;
    let whole_word = global_search.common.find.whole_words;
    let is_regex = global_search.common.find.is_regex;

    let focus = global_search.common.focus;
    let is_focused = move || focus.get() == Focus::Panel(PanelKind::Search);

    Stack::new()
        .children((
            Stack::new()
                .children(
                    Stack::new()
                        .children((
                            TextInputBuilder::new()
                                .routed()
                                .tab_does_nothing()
                                .is_focused(is_focused)
                                .build_editor(editor.clone())
                                .accessible_label("Search")
                                .style(|s| s.width_full()),
                            clickable_icon(
                                || LapceIcons::SEARCH_CASE_SENSITIVE,
                                move || {
                                    let new = match case_matching.get_untracked() {
                                        CaseMatching::Exact => {
                                            CaseMatching::CaseInsensitive
                                        }
                                        CaseMatching::CaseInsensitive => {
                                            CaseMatching::Exact
                                        }
                                    };
                                    case_matching.set(new);
                                },
                                move || case_matching.get() == CaseMatching::Exact,
                                || false,
                                || "Case Sensitive",
                                config,
                            )
                            .style(|s| s.padding_vert(4.0)),
                            clickable_icon(
                                || LapceIcons::SEARCH_WHOLE_WORD,
                                move || {
                                    whole_word.update(|whole_word| {
                                        *whole_word = !*whole_word;
                                    });
                                },
                                move || whole_word.get(),
                                || false,
                                || "Whole Word",
                                config,
                            )
                            .style(|s| s.padding_left(6.0)),
                            clickable_icon(
                                || LapceIcons::SEARCH_REGEX,
                                move || {
                                    is_regex.update(|is_regex| {
                                        *is_regex = !*is_regex;
                                    });
                                },
                                move || is_regex.get(),
                                || false,
                                || "Use Regex",
                                config,
                            )
                            .style(|s| s.padding_left(6.0)),
                        ))
                        .on_event_cont(listener::PointerDown, move |_, _| {
                            focus.set(Focus::Panel(PanelKind::Search));
                        })
                        .style(move |s| {
                            s.width_full()
                                .padding_right(6.0)
                                .items_center()
                                .border(1.0)
                                .border_radius(6.0)
                                .border_color(
                                    config.get().color(LapceColor::LAPCE_BORDER),
                                )
                        }),
                )
                .style(|s| s.width_full().padding(10.0)),
            search_result(workspace, global_search, internal_command, config),
        ))
        .style(|s| s.absolute().size_full().flex_col())
        .debug_name("Global Search Panel")
}

fn search_result(
    workspace: Arc<LapceWorkspace>,
    global_search_data: GlobalSearchData,
    internal_command: Listener<InternalCommand>,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let ui_line_height = global_search_data.common.ui_line_height;
    Stack::new()
        .children({
            Scroll::new({
                VirtualStack::full(
                    move || global_search_data.clone(),
                    move |(path, _)| path.to_owned(),
                    move |(path, match_data)| {
                        let full_path = path.clone();
                        let path =
                            if let Some(workspace_path) = workspace.path.as_ref() {
                                path.strip_prefix(workspace_path)
                                    .unwrap_or(&full_path)
                                    .to_path_buf()
                            } else {
                                path
                            };
                        let style_path = path.clone();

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

                        let expanded = match_data.expanded;

                        Stack::new()
                            .children((
                                Stack::new()
                                    .children((
                                        Svg::new(move || {
                                            config.get().ui_svg(if expanded.get() {
                                                LapceIcons::ITEM_OPENED
                                            } else {
                                                LapceIcons::ITEM_CLOSED
                                            })
                                        })
                                        .style(move |s| {
                                            let config = config.get();
                                            let size = config.ui.icon_size() as f32;
                                            s.margin_left(10.0)
                                                .margin_right(6.0)
                                                .size(size, size)
                                                .min_size(size, size)
                                                .color(config.color(
                                                    LapceColor::LAPCE_ICON_ACTIVE,
                                                ))
                                        }),
                                        Svg::new(move || {
                                            config.get().file_svg(&path).0
                                        })
                                        .style(move |s| {
                                            let config = config.get();
                                            let size = config.ui.icon_size() as f32;
                                            let color =
                                                config.file_svg(&style_path).1;
                                            s.margin_right(6.0)
                                                .size(size, size)
                                                .min_size(size, size)
                                                .apply_opt(color, Style::color)
                                        }),
                                        Stack::new()
                                            .children((
                                                Label::new(move || {
                                                    file_name.clone()
                                                })
                                                .style(|s| {
                                                    s.margin_right(6.0)
                                                        .max_width_full()
                                                        .text_ellipsis()
                                                }),
                                                Label::new(move || folder.clone())
                                                    .style(move |s| {
                                                        s.color(config.get().color(
                                                            LapceColor::EDITOR_DIM,
                                                        ))
                                                        .min_width(0.0)
                                                        .text_ellipsis()
                                                    }),
                                            ))
                                            .style(move |s| {
                                                s.min_width(0.0).items_center()
                                            }),
                                    ))
                                    .on_event_stop(listener::Click, move |_, _| {
                                        expanded.update(|expanded| {
                                            *expanded = !*expanded
                                        });
                                    })
                                    .style(move |s| {
                                        s.width_full()
                                .min_width_full()
                                .items_center()
                                .hover(|s| {
                                    s.cursor(CursorStyle::Pointer).background(
                                        config.get().color(
                                            LapceColor::PANEL_HOVERED_BACKGROUND,
                                        ),
                                    )
                                })
                                    }),
                                VirtualStack::full(
                                    move || {
                                        if expanded.get() {
                                            match_data
                                                .matches
                                                .get()
                                                .into_iter()
                                                .collect::<floem::imbl::Vector<_>>()
                                        } else {
                                            floem::imbl::Vector::new()
                                        }
                                    },
                                    |m| {
                                        (
                                            m.line,
                                            m.start,
                                            m.end,
                                            m.line_content.clone(),
                                        )
                                    },
                                    move |m| {
                                        let path = full_path.clone();
                                        let line_number = m.line;
                                        let trims = move || {
                                            let config = config.get();
                                            config.ui.trim_search_results_whitespace
                                        };
                                        let shown = Memo::new(move |_| {
                                            line_shown(&m, trims())
                                        });

                                        focus_text(
                                            move || shown.get().0,
                                            move || shown.get().1.collect(),
                                            move || {
                                                config
                                                    .get()
                                                    .color(LapceColor::EDITOR_FOCUS)
                                            },
                                        )
                                        .style(move |s| {
                                            let config = config.get();
                                            let icon_size =
                                                config.ui.icon_size() as f32;
                                            s.margin_left(10.0 + icon_size + 6.0)
                                                .hover(|s| {
                                                    s.cursor(CursorStyle::Pointer)
                                                .background(config.color(
                                                LapceColor::PANEL_HOVERED_BACKGROUND,
                                            ))
                                                })
                                        })
                                        .on_event_stop(
                                            listener::Click,
                                            move |_, _| {
                                                internal_command.send(
                                                InternalCommand::JumpToLocation {
                                                    location: EditorLocation {
                                                        path: path.clone(),
                                                        position: Some(
                                                            EditorPosition::Line(
                                                                line_number
                                                                    .saturating_sub(
                                                                        1,
                                                                    ),
                                                            ),
                                                        ),
                                                        scroll_offset: None,
                                                        ignore_unconfirmed: false,
                                                        same_editor_tab: false,
                                                    },
                                                },
                                            );
                                            },
                                        )
                                    },
                                )
                                .item_size_fixed(move || ui_line_height.get())
                                .style(|s| s.flex_col()),
                            ))
                            .style(|s| s.flex_col())
                    },
                )
                .item_size_fn(|(_, match_data): &(PathBuf, SearchMatchData)| {
                    match_data.height()
                })
                .style(|s| s.flex_col().min_width_full().line_height(1.8))
            })
            .style(|s| s.absolute().size_full())
        })
        .style(|s| s.size_full())
}

/// A line of the results, and the place of the match in it.
fn line_shown(found: &SearchMatch, trims: bool) -> (String, Range<usize>) {
    let line = &found.line_content;
    let (line, cut) = match trims {
        true => (line.trim(), line.len() - line.trim_start().len()),
        false => (line.as_str(), 0),
    };
    let number = format!("{}: ", found.line);
    let place = |at: usize| number.len() + at.saturating_sub(cut).min(line.len());
    let marked = place(found.start)..place(found.end);
    (format!("{number}{line}"), marked)
}

#[cfg(test)]
mod tests {
    use lapce_rpc::proxy::SearchMatch;

    use super::line_shown;

    #[test]
    fn a_match_is_marked_where_it_is_shown() {
        let marked = |line: &str, found: &str, trims| {
            let start = line.find(found).unwrap();
            let found = SearchMatch {
                line: 12,
                start,
                end: start + found.len(),
                line_content: line.to_string(),
            };
            let (shown, marked) = line_shown(&found, trims);
            (shown[marked].to_string(), shown)
        };
        let is = |marked: &str, shown: &str| (marked.to_string(), shown.to_string());
        assert_eq!(
            marked("  \u{f6} b \n", "b", false),
            is("b", "12:   \u{f6} b \n")
        );
        assert_eq!(marked("  \u{f6} b \n", "b", true), is("b", "12: \u{f6} b"));
        // What is cut away is not marked, nor is the number in its place.
        assert_eq!(marked("   a", "   a", true), is("a", "12: a"));
        assert_eq!(marked("   a", " ", true), is("", "12: a"));
        assert_eq!(marked("a  ", "a  ", true), is("a", "12: a"));
    }
}
