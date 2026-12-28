use crate::viewport::OnViewport;
use floem::style::CustomStylable;
use std::{
    cell::Cell, cmp, collections::BTreeMap, ops::DerefMut, path::PathBuf, rc::Rc,
    sync::Arc,
};

use floem::{
    IntoView, ParentView, Renderer, View, ViewId,
    context::{PaintCx, StyleCx},
    event::listener,
    kurbo::Stroke,
    peniko::{
        Color,
        kurbo::{Line, Point, Rect, Size},
    },
    prelude::SignalTrack,
    reactive::{
        Effect, Memo, ReadSignal, RwSignal, Scope, SignalGet, SignalUpdate,
        SignalWith,
    },
    style::{
        CursorColor, CursorStyle, FlexWrap, PropExtractorExt, Style, TextColor,
    },
    taffy,
    ui_events::keyboard::Modifiers,
    unit::LengthAuto,
    views::{
        Clip, Decorators, Empty, Label, Stack, Svg,
        editor::{
            CurrentLineColor, CursorSurroundingLines, Editor, EditorStyle,
            IndentGuideColor, IndentStyleProp, Modal, ModalRelativeLine,
            PhantomColor, PlaceholderColor, PreeditUnderlineColor,
            RenderWhitespaceProp, ScrollBeyondLastLine, SelectionColor,
            ShowIndentGuide, SmartTab, VisibleWhitespaceColor, WrapProp,
            text::WrapMethod,
            view::{
                DiffSectionKind, EditorView as FloemEditorView, EditorViewClass,
                LineRegion, ScreenLines, cursor_caret,
            },
            visual_line::{RVLine, VLine},
        },
        scroll::{PropagatePointerWheel, Scroll},
    },
    window::Window,
};
use floem_rope::find::CaseMatching;
use itertools::Itertools;
use lapce_core::{
    buffer::{Buffer, diff::DiffLines, rope_text::RopeText},
    cursor::{CursorAffinity, CursorMode},
    selection::SelRegion,
};
use lapce_rpc::{
    dap_types::{DapId, SourceBreakpoint},
    plugin::PluginId,
};
use lsp_types::CodeLens;

use super::{
    DocSignal, EditorData,
    diff_rows::Side,
    diff_tab::ViewSwitch,
    first_line::keep_first_line,
    gutter::{NUMBERS_APART, editor_gutter_view},
    reading::block_of,
};
use crate::{
    app::clickable_icon,
    command::InternalCommand,
    config::{LapceConfig, color::LapceColor, editor::WrapStyle, icon::LapceIcons},
    debug::{DapData, LapceBreakpoint},
    doc::DocContent,
    editor::gutter::FoldingDisplayItem,
    focus_target::FocusTarget,
    keyed_stack::keyed_stack,
    main_split::dispose_after_update,
    text_input::TextInputBuilder,
    window_tab::{CommonData, Focus, WindowTabData},
    workspace::LapceWorkspace,
};

#[derive(Clone, Debug, Default)]
pub struct StickyHeaderInfo {
    pub sticky_lines: Vec<usize>,
    pub last_sticky_should_scroll: bool,
    pub y_diff: f64,
}

/// The least width that text is wrapped at, by a setting here and by floem in a narrower view.
pub(super) const MIN_WRAPPED_WIDTH: f32 = 100.0;

/// How far right of the view's edge the text begins: a caret at its start needs that much.
pub(super) const TEXT_FROM: f64 = 1.0;

/// How wide the vertical scroll bar is, which is drawn over the text. A local text has none.
const BAR_WIDTH: f64 = 10.0;

/// How much of the view's right edge is not for text.
fn right_of_text(editor: &EditorData) -> f64 {
    let is_local = editor.doc().content.with_untracked(|c| c.is_local());
    if is_local {
        TEXT_FROM
    } else {
        TEXT_FROM + BAR_WIDTH
    }
}

/// The least width of text that is wrapped at the view's: in a narrower one it scrolls sideways,
/// and the caret at a row's end is before the scroll bar then too.
fn least_wrapped_width(editor: &EditorData) -> f64 {
    MIN_WRAPPED_WIDTH as f64 + right_of_text(editor) - TEXT_FROM
}

fn editor_wrap(config: &LapceConfig) -> WrapMethod {
    match config.editor.wrap_style {
        WrapStyle::None => WrapMethod::None,
        WrapStyle::EditorWidth => WrapMethod::EditorWidth,
        WrapStyle::WrapWidth => WrapMethod::WrapWidth {
            width: (config.editor.wrap_width as f32).max(MIN_WRAPPED_WIDTH),
        },
    }
}

pub fn editor_style(
    config: ReadSignal<Arc<LapceConfig>>,
    doc: DocSignal,
    s: Style,
) -> Style {
    let config = config.get();
    let doc = doc.get();

    s.set(
        IndentStyleProp,
        doc.buffer.with_untracked(Buffer::indent_style),
    )
    .set(CursorColor, config.color(LapceColor::EDITOR_CARET))
    .set(SelectionColor, config.color(LapceColor::EDITOR_SELECTION))
    .set(
        CurrentLineColor,
        config.color(LapceColor::EDITOR_CURRENT_LINE),
    )
    .set(
        VisibleWhitespaceColor,
        config.color(LapceColor::EDITOR_VISIBLE_WHITESPACE),
    )
    .set(
        IndentGuideColor,
        config.color(LapceColor::EDITOR_INDENT_GUIDE),
    )
    .set(ScrollBeyondLastLine, config.editor.scroll_beyond_last_line)
    .color(config.color(LapceColor::EDITOR_FOREGROUND))
    .set(TextColor, config.color(LapceColor::EDITOR_FOREGROUND))
    .set(PhantomColor, config.color(LapceColor::EDITOR_DIM))
    .set(PlaceholderColor, config.color(LapceColor::EDITOR_DIM))
    .set(
        PreeditUnderlineColor,
        config.color(LapceColor::EDITOR_FOREGROUND),
    )
    .set(ShowIndentGuide, config.editor.show_indent_guide)
    .set(Modal, config.core.modal)
    .set(
        ModalRelativeLine,
        config.editor.modal_mode_relative_line_numbers,
    )
    .set(SmartTab, config.editor.smart_tab)
    .set(WrapProp, editor_wrap(&config))
    .set(
        CursorSurroundingLines,
        config.editor.cursor_surrounding_lines,
    )
    .set(RenderWhitespaceProp, config.editor.render_whitespace)
}

struct AfterLayout(Box<dyn FnOnce()>);

/// Runs `f` once what is laid out now is, with the scrolls asked for before. Not if the editor has
/// no view, which it tells with `false`.
pub fn after_layout(editor: &EditorData, f: impl FnOnce() + 'static) -> bool {
    let view = editor.editor.editor_view_id.get_untracked();
    let view = view.filter(|view| view.is_valid());
    if let Some(view) = view {
        view.update_state_deferred(AfterLayout(Box::new(f)));
    }
    view.is_some()
}

pub struct EditorView {
    id: ViewId,
    editor: EditorData,
    is_active: Memo<bool>,
    viewport: RwSignal<Rect>,
    debug_breakline: Memo<Option<(usize, PathBuf)>>,
    brackets: Memo<Option<(usize, usize)>>,
}

/// The brackets around the caret, `None` where none are shown. They are looked for once for each
/// text, parse and place of the caret, since the search can go through much of the text.
fn brackets_around_caret(e_data: &EditorData) -> Memo<Option<(usize, usize)>> {
    let config = e_data.common.config;
    let doc = e_data.doc_signal();
    let cursor = e_data.cursor();
    let searched = Memo::new(move |_| {
        let is_shown = config.with(|config| {
            let editor = &config.editor;
            editor.highlight_matching_brackets || editor.highlight_scope_lines
        });
        is_shown.then(|| {
            let offset = cursor.with(|cursor| cursor.mode.offset());
            let doc = doc.get();
            let rev = doc.buffer.with(|buffer| buffer.rev());
            let parse = doc.syntax.with(|syntax| (syntax.language, syntax.rev));
            (doc.buffer_id, rev, parse, offset)
        })
    });
    Memo::new(move |_| {
        let (_, _, _, offset) = searched.get()?;
        doc.with_untracked(|doc| doc.find_enclosing_brackets(offset))
    })
}

pub fn editor_view(
    e_data: EditorData,
    debug_breakline: Memo<Option<(usize, PathBuf)>>,
    is_active: impl Fn(bool) -> bool + 'static + Copy,
) -> EditorView {
    let id = ViewId::new();
    let is_active = Memo::new(move |_| is_active(true));

    let viewport = e_data.viewport();

    let doc = e_data.doc_signal();
    let screen_lines = e_data.screen_lines();
    let sized = e_data.clone();
    // The content is made as high as the view is, and told of the view after its layout.
    let view_size = Memo::new(move |_| viewport.with(|viewport| viewport.size()));
    let config = e_data.common.config;
    let row_height = Memo::new(move |_| {
        config.with(|config| {
            let editor = &config.editor;
            (editor.line_height(), editor.scroll_beyond_last_line)
        })
    });
    Effect::new(move |_| {
        doc.track();
        view_size.track();
        row_height.track();
        sized.track_diff_rows();
        id.request_mark_view_layout_dirty();
        id.request_layout();
    });

    let hide_cursor = e_data.common.window_common.hide_cursor;
    Effect::new(move |_| {
        hide_cursor.track();
        let occurrences = doc.with(|doc| doc.find_result.occurrences);
        occurrences.track();
        id.request_paint();
    });

    Effect::new(move |last_rev| {
        let buffer = doc.with(|doc| doc.buffer);
        let rev = buffer.with(|buffer| buffer.rev());
        if last_rev == Some(rev) {
            return rev;
        }
        id.request_mark_view_layout_dirty();
        id.request_layout();
        rev
    });

    let config = e_data.common.config;
    let sticky_header_height_signal = e_data.sticky_header_height;
    let editor2 = e_data.clone();
    Effect::new(move |last_rev| {
        let config = config.get();
        if !config.editor.sticky_header {
            return (DocContent::Local, 0, 0, Rect::ZERO, 0, None, None);
        }

        let doc = doc.get();
        let rect = viewport.get();
        let (screen_lines_len, screen_lines_first) = screen_lines
            .with(|lines| (lines.lines.len(), lines.lines.first().copied()));
        // A sticky line's height follows the wrap, which building its layout does not track.
        let wrap = editor2.editor.es.with(|es| es.wrap_method());
        let rev = (
            doc.content.get(),
            doc.buffer.with(|b| b.rev()),
            doc.cache_rev.get(),
            rect,
            screen_lines_len,
            screen_lines_first,
            Some(wrap),
        );
        if last_rev.as_ref() == Some(&rev) {
            return rev;
        }

        let sticky_header_info = get_sticky_header_info(
            &editor2,
            viewport,
            sticky_header_height_signal,
            &config,
        );

        id.update_state(sticky_header_info);

        rev
    });

    Effect::new({
        let editor_cursor = e_data.cursor();
        move |_| {
            let offset = editor_cursor.get().offset();
            doc.with(|doc| doc.update_highlights(offset));
        }
    });

    Effect::new(move |_| {
        let highlights = doc.with(|doc| doc.highlights);
        highlights.track();
        id.request_paint();
    });

    let area_of = e_data.clone();
    let editor_window_origin = e_data.window_origin();
    let cursor = e_data.cursor();
    let find_focus = e_data.find_focus;
    let ime_allowed = e_data.common.window_common.ime_allowed;
    let editor_viewport = e_data.viewport();
    Effect::new(move |_| {
        let active = is_active.get();
        if active && !find_focus.get() {
            if !cursor.with(|c| c.is_insert()) || !area_of.takes_text() {
                if ime_allowed.get_untracked() {
                    ime_allowed.set(false);
                    Window::current().set_ime_allowed(false);
                }
            } else {
                if !ime_allowed.get_untracked() {
                    ime_allowed.set(true);
                    Window::current().set_ime_allowed(true);
                }
                cursor.track();
                // The area follows the wrap, which building its layout does not track.
                area_of.editor.es.with(|es| es.wrap_method());
                area_of.doc().preedit.preedit.track();
                editor_window_origin.track();
                editor_viewport.track();
                let area = area_of.input_method_area();
                Window::current().set_ime_cursor_area(area.origin(), area.size());
            }
        }
    });

    {
        let e_data = e_data.clone();
        let view_height = Cell::new(0.0_f32);
        // The height given in the layout being made.
        let given = Rc::new(Cell::new(0.0_f32));
        let made = given.clone();
        // The rows the content is as high as.
        let rows = Rc::new(Cell::new(0));
        let laid_out = rows.clone();
        let of = e_data.clone();
        let look = move || {
            if rows.get() != of.drawn_rows() {
                id.request_mark_view_layout_dirty();
                id.request_layout();
            }
        };
        let look = Rc::new(look);
        // Lines that come into view are laid out with the screen lines, which tells no event.
        let look_too = look.clone();
        Effect::new(move |_| {
            doc.with(|doc| doc.cache_rev).track();
            screen_lines.track();
            look_too();
        });
        let layouts = e_data.editor.lines().layout_event;
        layouts.listen_with(Scope::current(), move |_| look());
        crate::measure::set_measure(
            id,
            move |known, available| {
                // The first time it is the view's height, and then, for the content's place in
                // it, the height given then.
                let height = available
                    .height
                    .into_option()
                    .filter(|height| *height != given.get())
                    .unwrap_or(view_height.get());
                view_height.set(height);
                let (width, height) = editor_content_size(
                    &e_data,
                    Size::new(viewport.get_untracked().width(), height as f64),
                );
                laid_out.set(e_data.drawn_rows());
                given.set(height as f32);
                taffy::Size {
                    width: known.width.unwrap_or(width as f32),
                    height: known.height.unwrap_or(height as f32),
                }
            },
            // The next view can be as high as this content is.
            move |_, _| made.set(0.0),
        );
    }

    let brackets = brackets_around_caret(&e_data);
    Effect::new(move |_| {
        brackets.track();
        id.request_paint();
    });

    let doc = e_data.doc_signal();
    let focus_targets = e_data.common.focus_targets;
    let target = FocusTarget::Editor(e_data.id());
    focus_targets.register(target.clone(), id);
    EditorView {
        id,
        editor: e_data,
        is_active,
        viewport,
        debug_breakline,
        brackets,
    }
    .on_cleanup(move || focus_targets.unregister(&target, id))
    .class(EditorViewClass)
    .style(move |s| editor_style(config, doc, s).focusable())
}

impl EditorView {
    /// The part of the content that the view shows, up to its right edge.
    fn painted(&self) -> Rect {
        let viewport = self.viewport.get_untracked();
        let x1 = viewport.x1 + right_of_text(&self.editor);
        Rect { x1, ..viewport }
    }

    fn paint_diff_sections(
        &self,
        cx: &mut PaintCx,
        viewport: Rect,
        screen_lines: &ScreenLines,
        config: &LapceConfig,
    ) {
        let Some(diff_sections) = &screen_lines.diff_sections else {
            return;
        };
        for section in diff_sections.iter() {
            match section.kind {
                DiffSectionKind::NoCode => self.paint_diff_no_code(
                    cx,
                    viewport,
                    section.y_idx,
                    section.height,
                    config,
                ),
                DiffSectionKind::Added => {
                    cx.fill(
                        &Rect::ZERO
                            .with_size(Size::new(
                                viewport.width(),
                                (config.editor.line_height() * section.height)
                                    as f64,
                            ))
                            .with_origin(Point::new(
                                viewport.x0,
                                (section.y_idx * config.editor.line_height()) as f64,
                            )),
                        config
                            .color(LapceColor::SOURCE_CONTROL_ADDED)
                            .multiply_alpha(0.2),
                        0.0,
                    );
                }
                DiffSectionKind::Removed => {
                    cx.fill(
                        &Rect::ZERO
                            .with_size(Size::new(
                                viewport.width(),
                                (config.editor.line_height() * section.height)
                                    as f64,
                            ))
                            .with_origin(Point::new(
                                viewport.x0,
                                (section.y_idx * config.editor.line_height()) as f64,
                            )),
                        config
                            .color(LapceColor::SOURCE_CONTROL_REMOVED)
                            .multiply_alpha(0.2),
                        0.0,
                    );
                }
            }
        }
    }

    fn paint_diff_no_code(
        &self,
        cx: &mut PaintCx,
        viewport: Rect,
        start_line: usize,
        height: usize,
        config: &LapceConfig,
    ) {
        let line_height = config.editor.line_height();
        let height = (height * line_height) as f64;
        let y = (start_line * line_height) as f64;
        let y_end = y + height;

        if y_end < viewport.y0 || y > viewport.y1 {
            return;
        }

        let y = y.max(viewport.y0 - 10.0);
        let y_end = y_end.min(viewport.y1 + 10.0);
        let height = y_end - y;

        let start_x = viewport.x0.floor() as usize;
        let start_x = start_x - start_x % 8;

        for x in (start_x..viewport.x1.ceil() as usize + 1 + height.ceil() as usize)
            .step_by(8)
        {
            let p0 = if x as f64 > viewport.x1.ceil() {
                Point::new(viewport.x1.ceil(), y + (x as f64 - viewport.x1.ceil()))
            } else {
                Point::new(x as f64, y)
            };

            let height = if x as f64 - height < viewport.x0.floor() {
                x as f64 - viewport.x0.floor()
            } else {
                height
            };
            if height > 0.0 {
                let p1 = Point::new(x as f64 - height, y + height);
                cx.stroke(
                    &Line::new(p0, p1),
                    config.color(LapceColor::EDITOR_DIM),
                    &Stroke::new(1.0),
                );
            }
        }
    }

    fn paint_current_line(
        &self,
        cx: &mut PaintCx,
        is_local: bool,
        screen_lines: &ScreenLines,
    ) {
        let e_data = self.editor.clone();
        let ed = e_data.editor.clone();
        let cursor = self.editor.cursor();
        let config = self.editor.common.config;

        let config = config.get_untracked();
        let line_height = config.editor.line_height() as f64;
        let viewport = self.painted();

        let current_line_color = ed.es.with_untracked(EditorStyle::current_line);

        let breakline = self.debug_breakline.get_untracked().and_then(
            |(breakline, breakline_path)| {
                if e_data
                    .doc()
                    .content
                    .with_untracked(|c| c.path() == Some(&breakline_path))
                {
                    Some(breakline)
                } else {
                    None
                }
            },
        );

        // TODO: check if this is correct
        if let Some(breakline) = breakline {
            if let Some(info) = screen_lines.info_for_line(breakline) {
                let rect = Rect::from_origin_size(
                    (viewport.x0, info.vline_y),
                    (viewport.width(), line_height),
                );

                cx.fill(
                    &rect,
                    config.color(LapceColor::EDITOR_DEBUG_BREAK_LINE),
                    0.0,
                );
            }
        }

        cursor.with_untracked(|cursor| {
            let highlight_current_line = match cursor.mode {
                CursorMode::Normal { .. } | CursorMode::Insert(_) => true,
                CursorMode::Visual { .. } => false,
            };

            if let Some(current_line_color) = current_line_color {
                // Highlight the current line
                if !is_local && highlight_current_line {
                    for (_, end, affinity) in cursor.regions_iter() {
                        // TODO: unsure if this is correct for wrapping lines
                        let rvline = ed.rvline_of_offset(end, affinity);

                        if let Some(info) = screen_lines
                            .info(rvline)
                            .filter(|_| Some(rvline.line) != breakline)
                        {
                            let rect = Rect::from_origin_size(
                                (viewport.x0, info.vline_y),
                                (viewport.width(), line_height),
                            );

                            cx.fill(&rect, current_line_color, 0.0);
                        }
                    }
                }
            }
        });
    }

    /// The carets of insert mode where review is on, as those of vim's normal mode.
    fn paint_block_carets(
        &self,
        cx: &mut PaintCx,
        screen_lines: &ScreenLines,
        config: &LapceConfig,
    ) {
        let e_data = &self.editor;
        let ed = &e_data.editor;
        if !e_data.has_a_block_caret() || ed.cursor_info.hidden.get_untracked() {
            return;
        }
        let cursor = e_data.cursor().get_untracked();
        let CursorMode::Insert(selection) = &cursor.mode else {
            return;
        };
        let text = ed.rope_text();
        let line_height = config.editor.line_height() as f64;
        for region in selection.regions() {
            let offset = block_of(region, &text);
            let LineRegion { x, width, rvline } =
                cursor_caret(ed, offset, true, region.affinity);
            if let Some(info) = screen_lines.info(rvline) {
                let rect =
                    Rect::from_origin_size((x, info.vline_y), (width, line_height));
                cx.fill(&rect, config.color(LapceColor::EDITOR_CARET), 0.0);
            }
        }
    }

    fn paint_find(&self, cx: &mut PaintCx, screen_lines: &ScreenLines) {
        let find_visual = self.editor.common.find.visual.get_untracked();
        if !find_visual && self.editor.on_screen_find.with_untracked(|f| !f.active) {
            return;
        }
        if screen_lines.lines.is_empty() {
            return;
        }

        let min_vline = *screen_lines.lines.first().unwrap();
        let max_vline = *screen_lines.lines.last().unwrap();
        let min_line = screen_lines.info(min_vline).unwrap().vline_info.rvline.line;
        let max_line = screen_lines.info(max_vline).unwrap().vline_info.rvline.line;

        let e_data = &self.editor;
        let ed = &e_data.editor;
        let doc = e_data.doc();

        let config = self.editor.common.config;
        let occurrences = doc.find_result.occurrences;

        let config = config.get_untracked();
        let line_height = config.editor.line_height() as f64;
        let color = config.color(LapceColor::EDITOR_FOREGROUND);

        let start = ed.offset_of_line(min_line);
        let end = ed.offset_of_line(max_line + 1);

        // TODO: The selection rect creation logic for find is quite similar to the version
        // within insert cursor. It would be good to deduplicate it.
        if find_visual {
            doc.update_find();
            for region in occurrences.with_untracked(|selection| {
                selection.regions_in_range(start, end).to_vec()
            }) {
                self.paint_find_region(
                    cx,
                    ed,
                    &region,
                    color,
                    screen_lines,
                    line_height,
                );
            }
        }

        self.editor.on_screen_find.with_untracked(|find| {
            if find.active {
                for region in &find.regions {
                    self.paint_find_region(
                        cx,
                        ed,
                        region,
                        color,
                        screen_lines,
                        line_height,
                    );
                }
            }
        });
    }

    fn paint_document_highlights(
        &self,
        cx: &mut PaintCx,
        screen_lines: &ScreenLines,
    ) {
        let (color, line_height) =
            self.editor.common.config.with_untracked(|config| {
                (
                    // config.color(LapceColor::EDITOR_FOREGROUND);
                    config.color(LapceColor::ERROR_LENS_OTHER_FOREGROUND),
                    config.editor.line_height() as f64,
                )
            });

        let ed = &self.editor.editor;
        let doc = self.editor.doc();

        doc.highlights.with_untracked(move |highlights| {
            let Some(highlights) = highlights else {
                return;
            };
            for highlight in highlights {
                self.paint_find_region(
                    cx,
                    ed,
                    &highlight.into(),
                    color,
                    screen_lines,
                    line_height,
                );
            }
        });
    }

    fn paint_find_region(
        &self,
        cx: &mut PaintCx,
        ed: &Editor,
        region: &SelRegion,
        color: Color,
        screen_lines: &ScreenLines,
        line_height: f64,
    ) {
        let start = region.min();
        let end = region.max();

        // TODO(minor): the proper affinity here should probably be tracked by selregion
        let (start_rvline, start_col) =
            ed.rvline_col_of_offset(start, CursorAffinity::Forward);
        let (end_rvline, end_col) =
            ed.rvline_col_of_offset(end, CursorAffinity::Backward);

        for line_info in screen_lines.iter_line_info() {
            let rvline_info = line_info.vline_info;
            let rvline = rvline_info.rvline;
            let line = rvline.line;

            if rvline < start_rvline {
                continue;
            }

            if rvline > end_rvline {
                break;
            }

            let left_col = if rvline == start_rvline { start_col } else { 0 };
            let (right_col, _vline_end) = if rvline == end_rvline {
                let max_col = ed.last_col(rvline_info, true);
                (end_col.min(max_col), false)
            } else {
                (ed.last_col(rvline_info, true), true)
            };

            // TODO(minor): sel region should have the affinity of the start/end
            let x0 = ed
                .line_point_of_line_col(
                    line,
                    left_col,
                    CursorAffinity::Forward,
                    true,
                )
                .x;
            let x1 = ed
                .line_point_of_line_col(
                    line,
                    right_col,
                    CursorAffinity::Backward,
                    true,
                )
                .x;

            if !rvline_info.is_empty() && start != end && left_col != right_col {
                let rect = Size::new(x1 - x0, line_height)
                    .to_rect()
                    .with_origin(Point::new(x0, line_info.vline_y));
                cx.stroke(&rect, color, &Stroke::new(1.0));
            }
        }
    }

    fn paint_sticky_headers(
        &self,
        cx: &mut PaintCx,
        viewport: Rect,
        screen_lines: &ScreenLines,
    ) {
        let config = self.editor.common.config.get_untracked();
        if !config.editor.sticky_header {
            return;
        }
        if !self.editor.kind.get_untracked().is_normal() {
            return;
        }

        let line_height = config.editor.line_height();
        let Some(start_vline) = screen_lines.lines.first() else {
            return;
        };
        let start_info = screen_lines.vline_info(*start_vline).unwrap();
        let start_line = start_info.rvline.line;

        let sticky_header_info = self.editor.sticky_header_info.get_untracked();
        let total_sticky_lines = sticky_header_info.sticky_lines.len();

        let paint_last_line = total_sticky_lines > 0
            && (sticky_header_info.last_sticky_should_scroll
                || sticky_header_info.y_diff != 0.0
                || start_line + total_sticky_lines - 1
                    != *sticky_header_info.sticky_lines.last().unwrap());

        let total_sticky_lines = if paint_last_line {
            total_sticky_lines
        } else {
            total_sticky_lines.saturating_sub(1)
        };

        if total_sticky_lines == 0 {
            return;
        }

        let scroll_offset = if sticky_header_info.last_sticky_should_scroll {
            sticky_header_info.y_diff
        } else {
            0.0
        };

        // Clear background

        let area_height = sticky_header_info
            .sticky_lines
            .iter()
            .copied()
            .map(|line| {
                let layout = self.editor.editor.text_layout(line);
                layout.line_count() * line_height
            })
            .sum::<usize>() as f64
            - scroll_offset;

        let sticky_area_rect = Size::new(viewport.x1, area_height)
            .to_rect()
            .with_origin(Point::new(0.0, viewport.y0))
            .inflate(10.0, 0.0);

        cx.fill(
            &sticky_area_rect,
            config.color(LapceColor::LAPCE_DROPDOWN_SHADOW),
            3.0,
        );
        cx.fill(
            &sticky_area_rect,
            config.color(LapceColor::EDITOR_STICKY_HEADER_BACKGROUND),
            0.0,
        );
        self.editor.sticky_header_info.get_untracked();
        // Paint lines
        let mut y_accum = 0.0;
        for (i, line) in sticky_header_info.sticky_lines.iter().copied().enumerate()
        {
            let y_diff = if i == total_sticky_lines - 1 {
                scroll_offset
            } else {
                0.0
            };

            let text_layout = self.editor.editor.text_layout(line);

            let text_height = (text_layout.line_count() * line_height) as f64;
            let height = text_height - y_diff;

            let line_area_rect = Size::new(viewport.width(), height)
                .to_rect()
                .with_origin(Point::new(viewport.x0, viewport.y0 + y_accum));

            cx.clip(&line_area_rect);

            let y = viewport.y0 - y_diff + y_accum;
            text_layout.text.draw(cx, Point::new(viewport.x0, y));

            y_accum += text_height;

            cx.clear_clip();
        }
    }

    fn paint_scroll_bar(
        &self,
        cx: &mut PaintCx,
        viewport: Rect,
        is_local: bool,
        config: Arc<LapceConfig>,
    ) {
        if is_local {
            return;
        }

        cx.fill(
            &Rect::ZERO
                .with_size(Size::new(1.0, viewport.height()))
                .with_origin(Point::new(
                    viewport.x0 + viewport.width() - BAR_WIDTH,
                    viewport.y0,
                ))
                .inflate(0.0, 10.0),
            config.color(LapceColor::LAPCE_SCROLL_BAR),
            0.0,
        );

        if !self.editor.kind.get_untracked().is_normal() {
            return;
        }

        let doc = self.editor.doc();
        let total_len = doc.buffer.with_untracked(|buffer| buffer.last_line());
        let changes = doc.head_changes().get_untracked();
        let total_height = viewport.height();
        let total_width = viewport.width();
        let line_height = config.editor.line_height();
        let content_height = if config.editor.scroll_beyond_last_line {
            (total_len * line_height) as f64 + total_height - line_height as f64
        } else {
            (total_len * line_height) as f64
        };

        let colors = changes_colors_all(&config, &self.editor.editor, changes);
        for (y, height, _, color) in colors {
            let y = y / content_height * total_height;
            let height = ((height * line_height) as f64 / content_height
                * total_height)
                .max(3.0);
            let rect = Rect::ZERO.with_size(Size::new(3.0, height)).with_origin(
                Point::new(
                    viewport.x0 + total_width - BAR_WIDTH + 1.0,
                    y + viewport.y0,
                ),
            );
            cx.fill(&rect, color, 0.0);
        }
    }

    /// Paint a highlight around the characters at the given positions.
    fn paint_char_highlights(
        &self,
        cx: &mut PaintCx,
        screen_lines: &ScreenLines,
        highlight_line_cols: impl Iterator<Item = (RVLine, usize)>,
    ) {
        let editor = &self.editor.editor;
        let config = self.editor.common.config.get_untracked();
        let line_height = config.editor.line_height() as f64;

        for (rvline, col) in highlight_line_cols {
            // Is the given line on screen?
            if let Some(line_info) = screen_lines.info(rvline) {
                let x0 = editor
                    .line_point_of_line_col(
                        rvline.line,
                        col,
                        CursorAffinity::Forward,
                        true,
                    )
                    .x;
                let x1 = editor
                    .line_point_of_line_col(
                        rvline.line,
                        col + 1,
                        CursorAffinity::Backward,
                        true,
                    )
                    .x;

                let y0 = line_info.vline_y;
                let y1 = y0 + line_height;

                let rect = Rect::new(x0, y0, x1, y1);

                cx.stroke(
                    &rect,
                    config.color(LapceColor::EDITOR_FOREGROUND),
                    &Stroke::new(1.0),
                );
            }
        }
    }

    /// Paint scope lines between `(start_rvline, start_line, start_col)` and
    /// `(end_rvline, end_line end_col)`.
    fn paint_scope_lines(
        &self,
        cx: &mut PaintCx,
        viewport: Rect,
        screen_lines: &ScreenLines,
        (start, start_col): (RVLine, usize),
        (end, end_col): (RVLine, usize),
    ) {
        let editor = &self.editor.editor;
        let doc = self.editor.doc();
        let config = self.editor.common.config.get_untracked();
        let line_height = config.editor.line_height() as f64;
        let brush = config.color(LapceColor::EDITOR_FOREGROUND);

        if start == end {
            if let Some(line_info) = screen_lines.info(start) {
                // TODO: Due to line wrapping the y positions of these two spots could be different, do we need to change it?
                let x0 = editor
                    .line_point_of_line_col(
                        start.line,
                        start_col + 1,
                        CursorAffinity::Forward,
                        true,
                    )
                    .x;
                let x1 = editor
                    .line_point_of_line_col(
                        end.line,
                        end_col,
                        CursorAffinity::Backward,
                        true,
                    )
                    .x;

                if x0 < x1 {
                    let y = line_info.vline_y + line_height;

                    let p0 = Point::new(x0, y);
                    let p1 = Point::new(x1, y);
                    let line = Line::new(p0, p1);

                    cx.stroke(&line, brush, &Stroke::new(1.0));
                }
            }
        } else {
            // Are start_line and end_line on screen?
            let start_line_y = screen_lines
                .info(start)
                .map(|line_info| line_info.vline_y + line_height);
            let end_line_y = screen_lines
                .info(end)
                .map(|line_info| line_info.vline_y + line_height);

            // We only need to draw anything if start_line is on or before the visible section and
            // end_line is on or after the visible section.
            let y0 = start_line_y.or_else(|| {
                screen_lines
                    .lines
                    .first()
                    .is_some_and(|&first_vline| first_vline > start)
                    .then(|| viewport.min_y())
            });
            let y1 = end_line_y.or_else(|| {
                screen_lines
                    .lines
                    .last()
                    .is_some_and(|&last_line| last_line < end)
                    .then(|| viewport.max_y())
            });

            if let [Some(y0), Some(y1)] = [y0, y1] {
                let start_x = editor
                    .line_point_of_line_col(
                        start.line,
                        start_col + 1,
                        CursorAffinity::Forward,
                        true,
                    )
                    .x;
                let end_x = editor
                    .line_point_of_line_col(
                        end.line,
                        end_col,
                        CursorAffinity::Backward,
                        true,
                    )
                    .x;

                // TODO(minor): is this correct with line wrapping?
                // The vertical line should be drawn to the left of any non-whitespace characters
                // in the enclosed section.
                let min_text_x = doc.buffer.with_untracked(|buffer| {
                    ((start.line + 1)..=end.line)
                        .filter(|&line| !buffer.is_line_whitespace(line))
                        .map(|line| {
                            let non_blank_offset =
                                buffer.first_non_blank_character_on_line(line);
                            let (_, col) =
                                editor.offset_to_line_col(non_blank_offset);

                            editor
                                .line_point_of_line_col(
                                    line,
                                    col,
                                    CursorAffinity::Backward,
                                    true,
                                )
                                .x
                        })
                        .min_by(f64::total_cmp)
                });

                let min_x = min_text_x.map_or(start_x, |min_text_x| {
                    cmp::min_by(min_text_x, start_x, f64::total_cmp)
                });

                // Is start_line on screen, and is the vertical line to the left of the opening
                // bracket?
                if let Some(y) = start_line_y.filter(|_| start_x > min_x) {
                    let p0 = Point::new(min_x, y);
                    let p1 = Point::new(start_x, y);
                    let line = Line::new(p0, p1);

                    cx.stroke(&line, brush, &Stroke::new(1.0));
                }

                // Is end_line on screen, and is the vertical line to the left of the closing
                // bracket?
                if let Some(y) = end_line_y.filter(|_| end_x > min_x) {
                    let p0 = Point::new(min_x, y);
                    let p1 = Point::new(end_x, y);
                    let line = Line::new(p0, p1);

                    cx.stroke(&line, brush, &Stroke::new(1.0));
                }

                let p0 = Point::new(min_x, y0);
                let p1 = Point::new(min_x, y1);
                let line = Line::new(p0, p1);

                cx.stroke(&line, brush, &Stroke::new(1.0));
            }
        }
    }

    /// Paint enclosing bracket highlights and scope lines if the corresponding settings are
    /// enabled.
    fn paint_bracket_highlights_scope_lines(
        &self,
        cx: &mut PaintCx,
        viewport: Rect,
        screen_lines: &ScreenLines,
    ) {
        let config = self.editor.common.config.get_untracked();

        if config.editor.highlight_matching_brackets
            || config.editor.highlight_scope_lines
        {
            let e_data = &self.editor;
            let ed = &e_data.editor;
            let brackets = self.brackets.get_untracked();
            #[cfg(feature = "test-support")]
            crate::test_support::note_painted_brackets(brackets);
            let bracket_offsets = brackets.map(|(start, end)| [start, end]);

            let bracket_line_cols = bracket_offsets.map(|bracket_offsets| {
                bracket_offsets.map(|offset| {
                    let (rvline, col) =
                        ed.rvline_col_of_offset(offset, CursorAffinity::Forward);
                    (rvline, col)
                })
            });

            if config.editor.highlight_matching_brackets {
                self.paint_char_highlights(
                    cx,
                    screen_lines,
                    bracket_line_cols.into_iter().flatten(),
                );
            }

            if config.editor.highlight_scope_lines {
                if let Some([start_line_col, end_line_col]) = bracket_line_cols {
                    self.paint_scope_lines(
                        cx,
                        viewport,
                        screen_lines,
                        start_line_col,
                        end_line_col,
                    );
                }
            }
        }
    }
}

/// The size of the editor's content: its widest line and its visual lines, with
/// room to scroll past the last line when the style asks for it. `viewport_size` is that of the
/// layout being made: with the one before a view that gets higher would be scrolled up.
fn editor_content_size(e_data: &EditorData, viewport_size: Size) -> (f64, f64) {
    let editor = &e_data.editor;

    let wrapped = editor.es.with_untracked(|style| style.wrap_method())
        == WrapMethod::EditorWidth;
    let is_local = e_data.doc().content.with_untracked(|c| c.is_local());
    let screen_lines = e_data.screen_lines().get_untracked();
    for (line, _) in screen_lines.iter_lines_y() {
        // fill in text layout cache so that max width is correct.
        editor.text_layout(line);
    }

    let config = e_data.common.config.get_untracked();
    let line_height = config.editor.line_height() as f64;

    let width = if wrapped {
        // The text is as wide as its place, which the view's parent gives.
        least_wrapped_width(e_data)
    } else if is_local {
        editor.max_line_width() + 10.0
    } else {
        (editor.max_line_width() + 10.0).max(viewport_size.width)
    };
    let last_line_height = line_height * e_data.drawn_rows() as f64;
    let height = last_line_height.max(line_height);
    let height = if !is_local {
        height.max(viewport_size.height)
    } else {
        height
    };

    let margin_bottom = if !is_local
        && editor
            .es
            .with_untracked(EditorStyle::scroll_beyond_last_line)
    {
        viewport_size.height.min(last_line_height) - line_height
    } else {
        0.0
    };

    (width, height + margin_bottom.max(0.0))
}

impl View for EditorView {
    fn id(&self) -> ViewId {
        self.id
    }

    fn semantics(&self, node: &mut floem::accesskit::Node) {
        node.set_role(floem::accesskit::Role::MultilineTextInput);
        let doc = self.editor.doc_signal().get();
        node.set_value(doc.buffer.with(|buffer| buffer.to_string()));
    }

    fn style_pass(&mut self, cx: &mut StyleCx<'_>) {
        let editor = &self.editor.editor;
        if editor.es.try_update(|s| s.read(cx)).unwrap() {
            editor.floem_style_id.update(|val| *val += 1);
            self.id.request_paint();
        }
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "Editor View".into()
    }

    fn update(
        &mut self,
        _cx: &mut floem::context::UpdateCx,
        state: Box<dyn std::any::Any>,
    ) {
        let state = match state.downcast::<AfterLayout>() {
            Ok(run) => return (run.0)(),
            Err(state) => state,
        };
        if let Ok(state) = state.downcast() {
            self.editor.sticky_header_info.set(*state);
            self.id.request_layout();
        }
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        let viewport = self.painted();
        let e_data = &self.editor;
        let ed = &e_data.editor;
        let config = e_data.common.config.get_untracked();
        let doc = e_data.doc();
        let is_local = doc.content.with_untracked(|content| content.is_local());
        let find_focus = self.editor.find_focus;
        let is_active =
            self.is_active.get_untracked() && !find_focus.get_untracked();

        // We repeatedly get the screen lines because we don't currently carefully manage the
        // paint functions to avoid potentially needing to recompute them, which could *maybe*
        // make them invalid.
        // TODO: One way to get around the above issue would be to more careful, since we
        // technically don't need to stop it from *recomputing* just stop any possible changes, but
        // avoiding recomputation seems easiest/clearest.
        // I expect that most/all of the paint functions could restrict themselves to only what is
        // within the active screen lines without issue.
        let screen_lines = ed.screen_lines.get_untracked();
        self.paint_current_line(cx, is_local, &screen_lines);
        FloemEditorView::paint_selection(cx, ed, &screen_lines);
        let screen_lines = ed.screen_lines.get_untracked();
        self.paint_diff_sections(cx, viewport, &screen_lines, &config);
        let screen_lines = ed.screen_lines.get_untracked();
        self.paint_find(cx, &screen_lines);
        let screen_lines = ed.screen_lines.get_untracked();
        self.paint_document_highlights(cx, &screen_lines);
        let screen_lines = ed.screen_lines.get_untracked();
        self.paint_bracket_highlights_scope_lines(cx, viewport, &screen_lines);
        let screen_lines = ed.screen_lines.get_untracked();
        if is_active {
            self.paint_block_carets(cx, &screen_lines, &config);
        }
        FloemEditorView::paint_text(
            cx,
            None,
            ed,
            viewport,
            is_active,
            &screen_lines,
        );
        let screen_lines = ed.screen_lines.get_untracked();
        self.paint_sticky_headers(cx, viewport, &screen_lines);
        self.paint_scroll_bar(cx, viewport, is_local, config);
    }
}

fn get_sticky_header_info(
    editor_data: &EditorData,
    viewport: RwSignal<Rect>,
    sticky_header_height_signal: RwSignal<f64>,
    config: &LapceConfig,
) -> StickyHeaderInfo {
    let editor = &editor_data.editor;
    let doc = editor_data.doc();

    let viewport = viewport.get();
    // TODO(minor): should this be a `get`
    let screen_lines = editor.screen_lines.get();
    let line_height = config.editor.line_height() as f64;
    // let start_line = (viewport.y0 / line_height).floor() as usize;
    let Some(start) = screen_lines.lines.first() else {
        return StickyHeaderInfo {
            sticky_lines: Vec::new(),
            last_sticky_should_scroll: false,
            y_diff: 0.0,
        };
    };
    let start_info = screen_lines.info(*start).unwrap();
    let start_line = start_info.vline_info.rvline.line;

    let y_diff = viewport.y0 - start_info.vline_y;

    let mut last_sticky_should_scroll = false;
    let mut sticky_lines = Vec::new();
    if let Some(lines) = doc.sticky_headers(start_line) {
        let total_lines = lines.len();
        if total_lines > 0 {
            let line = start_line + total_lines;
            if let Some(new_lines) = doc.sticky_headers(line) {
                if new_lines.len() > total_lines {
                    sticky_lines = new_lines;
                } else {
                    sticky_lines = lines;
                    last_sticky_should_scroll = new_lines.len() < total_lines;
                    if new_lines.len() < total_lines {
                        if let Some(new_new_lines) =
                            doc.sticky_headers(start_line + total_lines - 1)
                        {
                            if new_new_lines.len() < total_lines {
                                sticky_lines.pop();
                                last_sticky_should_scroll = false;
                            }
                        } else {
                            sticky_lines.pop();
                            last_sticky_should_scroll = false;
                        }
                    }
                }
            } else {
                sticky_lines = lines;
                last_sticky_should_scroll = true;
            }
        }
    }

    let total_sticky_lines = sticky_lines.len();

    let paint_last_line = total_sticky_lines > 0
        && (last_sticky_should_scroll
            || y_diff != 0.0
            || start_line + total_sticky_lines - 1 != *sticky_lines.last().unwrap());

    // Fix up the line count in case we don't need to paint the last one.
    let total_sticky_lines = if paint_last_line {
        total_sticky_lines
    } else {
        total_sticky_lines.saturating_sub(1)
    };

    if total_sticky_lines == 0 {
        set_sticky_header_height(sticky_header_height_signal, 0.0);
        return StickyHeaderInfo {
            sticky_lines: Vec::new(),
            last_sticky_should_scroll: false,
            y_diff: 0.0,
        };
    }

    let scroll_offset = if last_sticky_should_scroll {
        y_diff
    } else {
        0.0
    };

    let sticky_header_height = sticky_lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            // TODO(question): won't y_diff always be scroll_offset here? so we should just sub on
            // the outside
            let y_diff = if i == total_sticky_lines - 1 {
                scroll_offset
            } else {
                0.0
            };

            let layout = editor.text_layout(*line);
            layout.line_count() as f64 * line_height - y_diff
        })
        .sum();

    set_sticky_header_height(sticky_header_height_signal, sticky_header_height);
    StickyHeaderInfo {
        sticky_lines,
        last_sticky_should_scroll,
        y_diff,
    }
}

fn set_sticky_header_height(signal: RwSignal<f64>, height: f64) {
    if signal.get_untracked() != height {
        signal.set(height);
    }
}

pub fn editor_container_view(
    window_tab_data: Rc<WindowTabData>,
    workspace: Arc<LapceWorkspace>,
    is_active: impl Fn(bool) -> bool + 'static + Copy,
    editor: RwSignal<EditorData>,
) -> impl View {
    let (editor_id, sticky_header_height, editor_view, config, doc, ed) = editor
        .with_untracked(|editor| {
            (
                editor.id(),
                editor.sticky_header_height,
                editor.kind,
                editor.common.config,
                editor.doc_signal(),
                editor.editor.clone(),
            )
        });

    // A diff has them over its rows of hidden lines.
    let find_bar = if editor
        .with_untracked(|e| e.diff_editor_id.with_untracked(|id| id.is_some()))
    {
        Empty::new().style(|s| s.hide()).into_any()
    } else {
        find_view(window_tab_data.clone(), editor, is_active).into_any()
    };
    let main_split = window_tab_data.main_split.clone();
    let view_switch = editor
        .with_untracked(|editor| main_split.diff_that_ends_with(editor))
        .map(|diff| ViewSwitch::new(window_tab_data.clone(), diff));
    let editors = main_split.editors;
    let scratch_docs = main_split.scratch_docs;
    let debug_breakline = window_tab_data.terminal.breakline;

    let viewport = ed.viewport;
    let screen_lines = ed.screen_lines;

    Stack::new()
        .children((
            Stack::horizontal()
                .children((editor_breadcrumbs(
                    workspace,
                    editor.get_untracked(),
                    config,
                )
                .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0)),))
                .children(Vec::from_iter(view_switch))
                .style(move |s| {
                    let is_shown = config.get().editor.show_bread_crumbs;
                    s.width_full()
                        .items_center()
                        .apply_if(!is_shown, |s| s.hide())
                }),
            Stack::new()
                .children((
                    editor_gutter(window_tab_data.clone(), editor),
                    editor_gutter_folding_range(
                        window_tab_data.clone(),
                        doc,
                        screen_lines,
                        viewport,
                    ),
                    editor_content(editor, debug_breakline, is_active),
                    Empty::new().style(move |s| {
                        let config = config.get();
                        s.absolute()
                            .width_full()
                            .height(sticky_header_height.get() as f32)
                            // .box_shadow_blur(5.0)
                            // .border_bottom(1.0)
                            // .border_color(
                            //     config.get_color(LapceColor::LAPCE_BORDER),
                            // )
                            .apply_if(
                                !config.editor.sticky_header
                                    || sticky_header_height.get() == 0.0
                                    || !editor_view.get().is_normal(),
                                |s| s.hide(),
                            )
                    }),
                    find_bar,
                ))
                .style(|s| s.width_full().flex_basis(0).flex_grow(1.0f32)),
        ))
        .on_cleanup(move || {
            let editor = editor.get_untracked();
            editor.cancel_completion();
            editor.cancel_inline_completion();
            if editors.contains_untracked(editor_id) {
                // editor still exist, so it might be moved to a different editor tab
                return;
            }
            let doc = editor.doc();
            // A diff editor's sides are in its scope, and its effects read them: they end with it.
            if editor.diff_editor_id.get_untracked().is_none() {
                dispose_after_update(editor.scope);
            }

            let scratch_doc_name = if let DocContent::Scratch { name, .. } =
                doc.content.get_untracked()
            {
                Some(name.to_string())
            } else {
                None
            };
            if let Some(name) = scratch_doc_name {
                if !scratch_docs
                    .with_untracked(|scratch_docs| scratch_docs.contains_key(&name))
                {
                    dispose_after_update(doc.scope);
                }
            }
        })
        .style(|s| s.flex_col().absolute().size_full())
        .debug_name("Editor Container")
}

fn editor_gutter_breakpoint_view(
    i: usize,
    doc: DocSignal,
    daps: RwSignal<im::HashMap<DapId, DapData>>,
    breakpoints: RwSignal<BTreeMap<PathBuf, BTreeMap<usize, LapceBreakpoint>>>,
    screen_lines: Memo<ScreenLines>,
    common: Rc<CommonData>,
    icon_padding: f32,
) -> impl View {
    let hovered = RwSignal::new(false);
    let config = common.config;
    Stack::new()
        .children(
            Svg::new(move || config.get().ui_svg(LapceIcons::DEBUG_BREAKPOINT))
                .style(move |s| {
                    let config = config.get();
                    let size = config.ui.icon_size() as f32 + 2.0;
                    s.size(size, size)
                        .color(config.color(LapceColor::DEBUG_BREAKPOINT_HOVER))
                        .apply_if(!hovered.get(), |s| s.hide())
                }),
        )
        .on_event_stop(listener::Click, move |_, _| {
            let screen_lines = screen_lines.get_untracked();
            let line = screen_lines.lines.get(i).map(|r| r.line).unwrap_or(0);
            // let line = (viewport.get_untracked().y0
            //     / config.get_untracked().editor.line_height() as f64)
            //     .floor() as usize
            //     + i;
            let Some((doc, line)) = doc.get_untracked().file_line(line) else {
                return;
            };
            let offset = doc.buffer.with_untracked(|b| b.offset_of_line(line));
            if let Some(path) = doc.content.get_untracked().path() {
                let path_breakpoints = breakpoints
                    .try_update(|breakpoints| {
                        let breakpoints =
                            breakpoints.entry(path.clone()).or_default();
                        if let std::collections::btree_map::Entry::Vacant(e) =
                            breakpoints.entry(line)
                        {
                            e.insert(LapceBreakpoint {
                                id: None,
                                verified: false,
                                message: None,
                                line,
                                offset,
                                dap_line: None,
                                active: true,
                            });
                        } else {
                            let mut toggle_active = false;
                            if let Some(breakpoint) = breakpoints.get_mut(&line) {
                                if !breakpoint.active {
                                    breakpoint.active = true;
                                    toggle_active = true;
                                }
                            }
                            if !toggle_active {
                                breakpoints.remove(&line);
                            }
                        }
                        breakpoints.clone()
                    })
                    .unwrap();
                let source_breakpoints: Vec<SourceBreakpoint> = path_breakpoints
                    .iter()
                    .filter_map(|(_, b)| {
                        if b.active {
                            Some(SourceBreakpoint {
                                line: b.line + 1,
                                column: None,
                                condition: None,
                                hit_condition: None,
                                log_message: None,
                            })
                        } else {
                            None
                        }
                    })
                    .collect();
                let daps: Vec<DapId> =
                    daps.with_untracked(|daps| daps.keys().cloned().collect());
                for dap_id in daps {
                    common.proxy.dap_set_breakpoints(
                        dap_id,
                        path.to_path_buf(),
                        source_breakpoints.clone(),
                    );
                }
            }
        })
        .on_event_stop(listener::PointerEnter, move |_, _| {
            hovered.set(true);
        })
        .on_event_stop(listener::PointerLeave, move |_, _| {
            hovered.set(false);
        })
        .style(move |s| {
            let config = config.get();
            s.width(config.ui.icon_size() as f32 + icon_padding * 2.0)
                .height(config.editor.line_height() as f32)
                .justify_center()
                .items_center()
                .cursor(CursorStyle::Pointer)
        })
}

fn editor_gutter_breakpoints(
    window_tab_data: Rc<WindowTabData>,
    e_data: RwSignal<EditorData>,
    icon_padding: f32,
) -> impl View {
    let breakpoints = window_tab_data.terminal.debug.breakpoints;
    let daps = window_tab_data.terminal.debug.daps;
    let common = window_tab_data.common.clone();

    let (ed, doc, config) = e_data
        .with_untracked(|e| (e.editor.clone(), e.doc_signal(), e.common.config));
    let viewport = ed.viewport;
    let screen_lines = ed.screen_lines;

    let num_display_lines = Memo::new(move |_| {
        let screen_lines = screen_lines.get();
        screen_lines.lines.len()
        // let viewport = viewport.get();
        // let line_height = config.get().editor.line_height() as f64;
        // (viewport.height() / line_height).ceil() as usize + 1
    });

    Clip::new()
        .children(
            Stack::new()
                .children((
                    keyed_stack(
                        move || {
                            let num = num_display_lines.get();
                            0..num
                        },
                        move |i| *i,
                        move |i| {
                            editor_gutter_breakpoint_view(
                                i,
                                doc,
                                daps,
                                breakpoints,
                                screen_lines,
                                common.clone(),
                                icon_padding,
                            )
                        },
                    )
                    .style(move |s| {
                        s.absolute().flex_col().margin_top(
                            -(viewport.get().y0
                                % config.get().editor.line_height() as f64)
                                as f32,
                        )
                    })
                    .debug_name("Breakpoint Stack"),
                    keyed_stack(
                        move || {
                            let e_data = e_data.get();
                            let doc = e_data.doc_signal().get();
                            doc.buffer.track();
                            let both = doc.both();
                            let of = both.as_ref().map(|both| both.doc(Side::Right));
                            let content = of.unwrap_or(&doc).content.get();
                            let breakpoints = if let Some(path) = content.path() {
                                breakpoints
                                    .with(|b| b.get(path).cloned())
                                    .unwrap_or_default()
                            } else {
                                Default::default()
                            };
                            let drawn_at = move |line| match &both {
                                Some(both) => both.table.line_of(Side::Right, line),
                                None => Some(line),
                            };
                            breakpoints.into_iter().filter_map(move |(line, b)| {
                                Some((drawn_at(line)?, b))
                            })
                        },
                        move |(line, b)| (*line, b.active),
                        move |(line, breakpoint)| {
                            let active = breakpoint.active;
                            Stack::new()
                                .children(
                                    Svg::new(move || {
                                        config
                                            .get()
                                            .ui_svg(LapceIcons::DEBUG_BREAKPOINT)
                                    })
                                    .style(
                                        move |s| {
                                            let config = config.get();
                                            let size =
                                                config.ui.icon_size() as f32 + 2.0;
                                            let color = if active {
                                                LapceColor::DEBUG_BREAKPOINT
                                            } else {
                                                LapceColor::EDITOR_DIM
                                            };
                                            let color = config.color(color);
                                            s.size(size, size).color(color)
                                        },
                                    ),
                                )
                                .style(move |s| {
                                    let config = config.get();
                                    let line_y = screen_lines
                                        .with(|s| s.info_for_line(line))
                                        .map(|l| l.y)
                                        .unwrap_or_default();
                                    s.absolute()
                                        .width(
                                            config.ui.icon_size() as f32
                                                + icon_padding * 2.0,
                                        )
                                        .height(config.editor.line_height() as f32)
                                        .justify_center()
                                        .items_center()
                                        .margin_top(
                                            line_y as f32 - viewport.get().y0 as f32,
                                        )
                                })
                        },
                    )
                    .style(|s| s.absolute().size_full()),
                ))
                .style(|s| s.size_full()),
        )
        .style(move |s| {
            s.absolute()
                .size_full()
                .background(config.get().color(LapceColor::EDITOR_BACKGROUND))
        })
}

fn editor_gutter_code_lens_view(
    window_tab_data: Rc<WindowTabData>,
    line: usize,
    lens: (PluginId, usize, im::Vector<CodeLens>),
    screen_lines: Memo<ScreenLines>,
    viewport: RwSignal<Rect>,
    icon_padding: f32,
) -> impl View {
    let config = window_tab_data.common.config;
    let view = Stack::new()
        .children(
            Svg::new(move || config.get().ui_svg(LapceIcons::START)).style(
                move |s| {
                    let config = config.get();
                    let size = config.ui.icon_size() as f32;
                    s.size(size, size)
                        .color(config.color(LapceColor::LAPCE_ICON_ACTIVE))
                },
            ),
        )
        .style(move |s| {
            let config = config.get();
            s.padding(4.0)
                .border_radius(6.0)
                .hover(|s| {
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
        .on_event_stop(listener::Click, {
            move |_, _| {
                let (plugin_id, offset, lens) = lens.clone();
                window_tab_data.show_code_lens(true, plugin_id, offset, lens);
            }
        });
    Stack::new().children(view).style(move |s| {
        let line_info = screen_lines.with(|s| s.info_for_line(line));
        let line_y = line_info.clone().map(|l| l.y).unwrap_or(-100.0);
        let rect = viewport.get();
        let config = config.get();
        let icon_size = config.ui.icon_size();
        let width = icon_size as f32 + icon_padding * 2.0;
        s.absolute()
            .width(width)
            .height(config.editor.line_height() as f32)
            .justify_center()
            .items_center()
            .margin_top(line_y as f32 - rect.y0 as f32)
    })
}

fn editor_gutter_folding_view(
    window_tab_data: Rc<WindowTabData>,
    screen_lines: Memo<ScreenLines>,
    viewport: RwSignal<Rect>,
    folding_display_item: FoldingDisplayItem,
) -> impl View {
    let config = window_tab_data.common.config;
    let view = Stack::new()
        .children(
            Svg::new(move || {
                let icon_str = match folding_display_item {
                    FoldingDisplayItem::UnfoldStart(_) => LapceIcons::FOLD_DOWN,
                    FoldingDisplayItem::Folded(_) => LapceIcons::FOLD,
                    FoldingDisplayItem::UnfoldEnd(_) => LapceIcons::FOLD_UP,
                };
                config.get().ui_svg(icon_str)
            })
            .style(move |s| {
                let config = config.get();
                let size = config.ui.icon_size() as f32;
                s.size(size, size)
                    .color(config.color(LapceColor::LAPCE_ICON_ACTIVE))
            }),
        )
        .style(move |s| {
            let config = config.get();
            s.padding(4.0)
                .border_radius(6.0)
                .hover(|s| {
                    s.cursor(CursorStyle::Pointer).background(
                        config.color(LapceColor::PANEL_HOVERED_BACKGROUND),
                    )
                })
                .active(|s| {
                    s.background(
                        config.color(LapceColor::PANEL_HOVERED_ACTIVE_BACKGROUND),
                    )
                })
        });
    Stack::new().children(view).style(move |s| {
        let line = folding_display_item.position().line;
        let line_info = screen_lines.with(|s| s.info_for_line(line as usize));
        let line_y = line_info.clone().map(|l| l.y).unwrap_or(-100.0);
        let rect = viewport.get();
        let config = config.get();
        let icon_size = config.ui.icon_size();
        let width = icon_size as f32 + 4.0;
        s.absolute()
            .width(width / 2.0)
            .height(config.editor.line_height() as f32)
            .justify_center()
            .items_center()
            .margin_top(line_y as f32 - rect.y0 as f32)
    })
}

fn editor_gutter_code_lens(
    window_tab_data: Rc<WindowTabData>,
    doc: DocSignal,
    screen_lines: Memo<ScreenLines>,
    viewport: RwSignal<Rect>,
    icon_padding: f32,
) -> impl View {
    let config = window_tab_data.common.config;

    keyed_stack(
        move || {
            let doc = doc.get();
            doc.code_lens.get()
        },
        move |(line, _)| (*line, doc.with_untracked(|doc| doc.rev())),
        move |(line, lens)| {
            editor_gutter_code_lens_view(
                window_tab_data.clone(),
                line,
                lens,
                screen_lines,
                viewport,
                icon_padding,
            )
        },
    )
    .style(move |s| {
        let config = config.get();
        let width = config.ui.icon_size() as f32 + icon_padding * 2.0;
        s.absolute()
            .width(width)
            .height_full()
            .margin_left(width - 8.0)
    })
    .debug_name("CodeLens Stack")
}

fn editor_gutter_folding_range(
    window_tab_data: Rc<WindowTabData>,
    doc: DocSignal,
    screen_lines: Memo<ScreenLines>,
    viewport: RwSignal<Rect>,
) -> impl View {
    let config = window_tab_data.common.config;
    keyed_stack(
        move || doc.get().folding_ranges.get().to_display_items(),
        move |item| *item,
        move |item| {
            editor_gutter_folding_view(
                window_tab_data.clone(),
                screen_lines,
                viewport,
                item,
            )
            .on_event_stop(listener::Click, {
                move |_, _| {
                    doc.get_untracked().folding_ranges.update(|x| match item {
                        FoldingDisplayItem::UnfoldStart(pos)
                        | FoldingDisplayItem::Folded(pos) => {
                            x.0.iter_mut().find_map(|mut range| {
                                let range = range.deref_mut();
                                if range.start == pos {
                                    range.status.click();
                                    Some(())
                                } else {
                                    None
                                }
                            });
                        }
                        FoldingDisplayItem::UnfoldEnd(pos) => {
                            x.0.iter_mut().find_map(|mut range| {
                                let range = range.deref_mut();
                                if range.end == pos {
                                    range.status.click();
                                    Some(())
                                } else {
                                    None
                                }
                            });
                        }
                    })
                }
            })
        },
    )
    .style(move |s| {
        let config = config.get();
        let width = config.ui.icon_size() as f32;
        // hide for now
        s.width(width)
            .height_full()
            .margin_left(-width / 2.0)
            .hide()
    })
    .debug_name("Folding Range Stack")
}

fn editor_gutter_code_actions(
    e_data: RwSignal<EditorData>,
    gutter_width: Memo<f64>,
    icon_padding: f32,
) -> impl View {
    let (ed, doc, common) = e_data
        .with_untracked(|e| (e.editor.clone(), e.doc_signal(), e.common.clone()));
    let config = common.config;
    let viewport = ed.viewport;
    let cursor = ed.cursor;

    let code_action_vline = Memo::new(move |_| {
        let doc = doc.get();
        let (offset, affinity) =
            cursor.with(|cursor| (cursor.offset(), cursor.affinity()));
        let has_code_actions = !common.is_reviewing()
            && doc
                .code_actions()
                .with(|c| c.get(&offset).map(|c| !c.1.is_empty()).unwrap_or(false));
        if has_code_actions {
            let vline = ed.vline_of_offset(offset, affinity);
            Some(vline)
        } else {
            None
        }
    });

    Stack::new()
        .children(
            Stack::new()
                .children(
                    Svg::new(move || config.get().ui_svg(LapceIcons::LIGHTBULB))
                        .style(move |s| {
                            let config = config.get();
                            let size = config.ui.icon_size() as f32;
                            s.size(size, size)
                                .color(config.color(LapceColor::LAPCE_WARN))
                        }),
                )
                .on_event_stop(listener::Click, move |_, _| {
                    e_data.get_untracked().show_code_actions(true);
                })
                .style(move |s| {
                    let config = config.get();
                    s.padding(4.0)
                        .border_radius(6.0)
                        .hover(|s| {
                            s.cursor(CursorStyle::Pointer).background(
                                config.color(LapceColor::PANEL_HOVERED_BACKGROUND),
                            )
                        })
                        .active(|s| {
                            s.background(
                                config.color(
                                    LapceColor::PANEL_HOVERED_ACTIVE_BACKGROUND,
                                ),
                            )
                        })
                }),
        )
        .style(move |s| {
            let config = config.get();
            let viewport = viewport.get();
            let gutter_width = gutter_width.get();
            let code_action_vline = code_action_vline.get();
            let size = config.ui.icon_size() as f32;
            let line_height = config.editor.line_height();
            let margin_top = if let Some(vline) = code_action_vline {
                (vline.get() * line_height) as f32 - viewport.y0 as f32
            } else {
                0.0
            };
            let width = size + icon_padding * 2.0;
            s.absolute()
                .items_center()
                .justify_center()
                .margin_left(gutter_width as f32 - width + 1.0)
                .margin_top(margin_top)
                .width(width)
                .height(line_height as f32)
                .apply_if(code_action_vline.is_none(), |s| s.hide())
        })
        .debug_name("Code Action LightBulb")
}

fn editor_gutter(
    window_tab_data: Rc<WindowTabData>,
    e_data: RwSignal<EditorData>,
) -> impl View {
    let icon_padding = 6.0;

    let (ed, doc, config) = e_data
        .with_untracked(|e| (e.editor.clone(), e.doc_signal(), e.common.config));
    let viewport = ed.viewport;
    let screen_lines = ed.screen_lines;

    let gutter_rect = RwSignal::new(Rect::ZERO);
    let gutter_width = Memo::new(move |_| gutter_rect.get().width());

    let icon_total_width = move || {
        let icon_size = config.get().ui.icon_size() as f32;
        icon_size + icon_padding * 2.0
    };

    let gutter_padding_right = Memo::new(move |_| icon_total_width() + 6.0);

    Stack::new()
        .children((
            Stack::new()
                .children((
                    Empty::new()
                        .style(move |s| s.width(icon_total_width() * 2.0 - 8.0)),
                    Label::new(move || {
                        let doc = doc.get();
                        let lines = doc.buffer.with(|b| b.last_line() + 1);
                        match doc.both() {
                            Some(both) => both.most_lines().to_string().repeat(2),
                            None => lines.to_string(),
                        }
                    }),
                    Empty::new().style(move |s| {
                        let is_of_both = doc.get().is_of_both();
                        s.width(if is_of_both { NUMBERS_APART } else { 0.0 })
                    }),
                    Empty::new().style(move |s| s.width(gutter_padding_right.get())),
                ))
                .debug_name("Centered Last Line Count")
                .style(|s| s.height_full()),
            editor_gutter_breakpoints(window_tab_data.clone(), e_data, icon_padding),
            Clip::new()
                .children(
                    Stack::new()
                        .children((
                            editor_gutter_code_lens(
                                window_tab_data.clone(),
                                doc,
                                screen_lines,
                                viewport,
                                icon_padding,
                            ),
                            editor_gutter_view(
                                e_data.get_untracked(),
                                gutter_padding_right,
                            )
                            .on_event_stop(
                                floem::event::listener::LayoutChanged,
                                move |_, e| {
                                    let rect = e.new_box;
                                    gutter_rect.set(rect);
                                },
                            )
                            .style(|s| s.size_full()),
                            editor_gutter_code_actions(
                                e_data,
                                gutter_width,
                                icon_padding,
                            ),
                        ))
                        .style(|s| s.size_full()),
                )
                .style(move |s| s.absolute().size_full()),
        ))
        .on_event(listener::PointerWheel, move |cx, _| {
            crate::pointer::wheel_to_text(cx, &ed)
        })
        .style(|s| s.height_full())
        .debug_name("Editor Gutter")
}

fn editor_breadcrumbs(
    workspace: Arc<LapceWorkspace>,
    e_data: EditorData,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let doc = e_data.doc_signal();
    let doc_path = Memo::new(move |_| {
        let doc = doc.get();
        let content = doc.content.get();
        match &content {
            DocContent::History(history) => Some(history.path.clone()),
            DocContent::Both { path } => Some(path.clone()),
            _ => content.path().cloned(),
        }
    });
    Stack::new()
        .children(
            Scroll::new(
                Stack::new()
                    .children((
                        {
                            let workspace = workspace.clone();
                            keyed_stack(
                                move || {
                                    let full_path =
                                        doc_path.get().unwrap_or_default();
                                    let mut path = full_path;
                                    if let Some(workspace_path) =
                                        workspace.clone().path.as_ref()
                                    {
                                        path = path
                                            .strip_prefix(workspace_path)
                                            .unwrap_or(&path)
                                            .to_path_buf();
                                    }
                                    path.ancestors()
                                        .filter_map(|path| {
                                            Some(
                                                path.file_name()?
                                                    .to_string_lossy()
                                                    .into_owned(),
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                        .into_iter()
                                        .rev()
                                        .enumerate()
                                },
                                |(i, section)| (*i, section.to_string()),
                                move |(i, section)| {
                                    Stack::new()
                                        .children((
                                            Svg::new(move || {
                                                config.get().ui_svg(
                                                    LapceIcons::BREADCRUMB_SEPARATOR,
                                                )
                                            })
                                            .style(move |s| {
                                                let config = config.get();
                                                let size =
                                                    config.ui.icon_size() as f32;
                                                s.apply_if(i == 0, |s| s.hide())
                                        .size(size, size)
                                        .color(
                                            config.color(
                                                LapceColor::LAPCE_ICON_ACTIVE,
                                            ),
                                        )
                                            }),
                                            Label::new(move || section.clone())
                                                .style(move |s| s.selectable(false)),
                                        ))
                                        .style(|s| s.items_center())
                                },
                            )
                            .style(|s| s.padding_horiz(10.0))
                        },
                        Label::new(move || {
                            let doc = doc.get();
                            if let DocContent::History(history) = doc.content.get() {
                                format!("({})", history.short_version())
                            } else {
                                "".to_string()
                            }
                        })
                        .style(move |s| {
                            let doc = doc.get();
                            let is_history = doc.content.with_untracked(|content| {
                                matches!(content, DocContent::History(_))
                            });

                            s.padding_right(10.0).apply_if(!is_history, |s| s.hide())
                        }),
                    ))
                    .style(|s| s.items_center()),
            )
            .scroll_to(move || {
                doc.track();
                Some(Point::new(3000.0, 0.0))
            })
            .custom_style(|s| s.hide_bars(true))
            .style(move |s| {
                s.absolute()
                    .size_full()
                    .scrollbar_width(0.0)
                    .border_bottom(1.0)
                    .border_color(config.get().color(LapceColor::LAPCE_BORDER))
                    .items_center()
            }),
        )
        .style(move |s| {
            let config = config.get();
            let line_height = config.editor.line_height();
            s.items_center()
                .width_full()
                .height(line_height as f32)
                .apply_if(doc_path.get().is_none(), |s| s.hide())
                .apply_if(!config.editor.show_bread_crumbs, |s| s.hide())
        })
        .debug_name("Editor BreadCrumbs")
}

/// A part of the content that is in view wherever the view is, so that a scroll view stays, or goes
/// on with its glide.
const NOWHERE: Rect = Rect::new(
    f64::INFINITY,
    f64::INFINITY,
    f64::NEG_INFINITY,
    f64::NEG_INFINITY,
);

fn editor_content(
    e_data: RwSignal<EditorData>,
    debug_breakline: Memo<Option<(usize, PathBuf)>>,
    is_active: impl Fn(bool) -> bool + 'static + Copy,
) -> impl View {
    let (
        cursor,
        scroll_delta,
        scroll_to,
        window_origin,
        viewport,
        sticky_header_height,
        config,
        editor,
    ) = e_data.with_untracked(|editor| {
        (
            editor.cursor().read_only(),
            editor.scroll_delta().read_only(),
            editor.scroll_to(),
            editor.window_origin(),
            editor.viewport(),
            editor.sticky_header_height,
            editor.common.config,
            editor.editor.clone(),
        )
    });

    cancel_when_inactive(
        move || is_active(true),
        move || {
            let e_data = e_data.get_untracked();
            e_data.cancel_completion();
            e_data.cancel_inline_completion();
        },
    );

    let current_scroll = RwSignal::new(Rect::ZERO);
    let moves_seen = Cell::new(None);

    Scroll::new({
        let editor_content_view =
            editor_view(e_data.get_untracked(), debug_breakline, is_active).style(
                move |s| {
                    let wrapped =
                        editor_wrap(&config.get()) == WrapMethod::EditorWidth;
                    let s = s.absolute().cursor(CursorStyle::Text).min_height_full();
                    if wrapped {
                        s.inset_left(TEXT_FROM)
                            .inset_right(0.0)
                            .min_width(e_data.with_untracked(least_wrapped_width))
                    } else {
                        s.margin_left(TEXT_FROM).min_width_full()
                    }
                },
            );

        let id = editor_content_view.id();
        editor.editor_view_id.set(Some(id));
        keep_first_line(e_data);

        editor_content_view
            .on_event_cont(listener::PointerDown, move |cx, event| {
                crate::pointer::capture_pointer(cx, event);
                e_data.get_untracked().pointer_down(event);
            })
            .on_event_stop(listener::PointerMove, move |_, event| {
                e_data.get_untracked().pointer_move(event);
            })
            .on_event_stop(listener::PointerUp, move |_, event| {
                e_data.get_untracked().pointer_up(event);
            })
            .on_event_stop(listener::PointerLeave, move |_, _| {
                e_data.get_untracked().pointer_leave();
            })
    })
    .on_event_stop(floem::event::listener::VisualChanged, move |_, e| {
        let point = e.visual_window_origin();
        window_origin.set(point);
    })
    .on_viewport(move |rect| {
        let editor_viewport = e_data
            .with_untracked(|e| e.editor.editor_view_id.get_untracked())
            .and_then(|id| id.layout())
            .map(|layout| {
                rect - floem::kurbo::Vec2::new(
                    layout.location.x as f64,
                    layout.location.y as f64,
                )
            })
            .unwrap_or(rect);
        // Text is wrapped at its width, and begins a pixel within the view. The caret at the end
        // of a full row is in the view then, and before the scroll bar.
        // One that is not on screen keeps its width, and with it the rows of its text.
        let x1 = match rect.width() > 0.0 {
            true => editor_viewport.x1 - e_data.with_untracked(right_of_text),
            false => editor_viewport.x0 + viewport.get_untracked().width(),
        };
        let editor_viewport = Rect {
            x1,
            ..editor_viewport
        };
        if viewport.get_untracked() != editor_viewport {
            viewport.set(editor_viewport);
        }
        e_data.with_untracked(EditorData::note_first_line);
        if rect.y0 != current_scroll.get_untracked().y0 {
            // only cancel completion if scrolled vertically
            let e_data = e_data.get_untracked();
            e_data.cancel_completion();
            e_data.cancel_inline_completion();
        }
        current_scroll.set(rect);
    })
    .scroll_to(move || scroll_to.get().map(|to| Point::new(to.x + TEXT_FROM, to.y)))
    .scroll_delta(move || scroll_delta.get())
    .ensure_visible(move || {
        let e_data = e_data.get_untracked();
        let cursor = cursor.get();
        let has_moved_along = e_data.has_moved_along(&moves_seen, &cursor);
        let offset = cursor.offset();
        e_data.doc_signal().track();
        e_data.kind.track();
        e_data.show_caret.track();

        let at_first_line = e_data.view_at_first_line();
        let LineRegion { x, width, rvline } = cursor_caret(
            &e_data.editor,
            offset,
            !cursor.is_insert(),
            cursor.affinity(),
        );
        let config = config.get_untracked();
        let line_height = config.editor.line_height();
        // TODO: is there a good way to avoid the calculation of the vline here?
        let Some(vline) = e_data.drawn_row(rvline) else {
            if has_moved_along {
                return NOWHERE;
            }
            // The line is hidden, and about to be shown.
            e_data.track_diff_rows();
            return viewport.get_untracked();
        };
        let rect = Rect::from_origin_size(
            (x, (vline * line_height) as f64),
            (width + TEXT_FROM, line_height as f64),
        )
        .inflate(BAR_WIDTH, 0.0);

        let viewport = at_first_line;
        let smallest_distance = (viewport.y0 - rect.y0)
            .abs()
            .min((viewport.y1 - rect.y0).abs())
            .min((viewport.y0 - rect.y1).abs())
            .min((viewport.y1 - rect.y1).abs());
        let biggest_distance = (viewport.y0 - rect.y0)
            .abs()
            .max((viewport.y1 - rect.y0).abs())
            .max((viewport.y0 - rect.y1).abs())
            .max((viewport.y1 - rect.y1).abs());
        let jump_to_middle = biggest_distance > viewport.height()
            && smallest_distance > viewport.height() / 2.0;

        // A scroll shows the top of what is higher than itself, which would be the lines above the
        // caret alone. Before the first layout the height is not known.
        let room = if viewport.height() > 0.0 {
            (viewport.height() - rect.height()).max(0.0)
        } else {
            f64::INFINITY
        };
        let header = sticky_header_height.get_untracked().min(room);
        let [above, below] = if jump_to_middle {
            // The row begins at the middle.
            let half = viewport.height() / 2.0;
            let above = half.max(header).min(room);
            [above, half.min(room - above)]
        } else {
            let lines = e_data
                .editor
                .es
                .with_untracked(|s| s.cursor_surrounding_lines());
            let around = ((lines * line_height) as f64).min((room - header) / 2.0);
            [header + around, around]
        };
        let rect = Rect {
            y0: rect.y0 - above,
            y1: rect.y1 + below,
            ..rect
        };
        // Worked out all the same, so that the effect tracks the same signals after each run.
        if has_moved_along { NOWHERE } else { rect }
    })
    .style(|s| s.size_full().set(PropagatePointerWheel, false))
    .debug_name("Editor Content")
}

fn search_editor_view(
    owner: floem::views::editor::id::EditorId,
    find_editor: EditorData,
    find_focus: RwSignal<bool>,
    is_active: impl Fn(bool) -> bool + 'static + Copy,
    replace_focus: RwSignal<bool>,
) -> impl View {
    let config = find_editor.common.config;

    let case_matching = find_editor.common.find.case_matching;
    let whole_word = find_editor.common.find.whole_words;
    let is_regex = find_editor.common.find.is_regex;
    let visual = find_editor.common.find.visual;

    Stack::new()
        .children((
            TextInputBuilder::new()
                .routed_as(FocusTarget::Find(owner))
                .tab_by_keymap()
                .is_focused(move || {
                    is_active(true)
                        && visual.get()
                        && find_focus.get()
                        && !replace_focus.get()
                })
                .build_editor(find_editor)
                .accessible_label("Find")
                .on_event_cont(listener::PointerDown, move |_, _| {
                    find_focus.set(true);
                    replace_focus.set(false);
                })
                .style(|s| s.width_full()),
            clickable_icon(
                || LapceIcons::SEARCH_CASE_SENSITIVE,
                move || {
                    let new = match case_matching.get_untracked() {
                        CaseMatching::Exact => CaseMatching::CaseInsensitive,
                        CaseMatching::CaseInsensitive => CaseMatching::Exact,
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
            .style(|s| s.padding_horiz(6.0)),
        ))
        .style(move |s| {
            let config = config.get();
            s.width(200.0)
                .min_width(0.0)
                .items_center()
                .border(1.0)
                .border_radius(6.0)
                .border_color(config.color(LapceColor::LAPCE_BORDER))
                .background(config.color(LapceColor::EDITOR_BACKGROUND))
        })
}

fn replace_editor_view(
    owner: floem::views::editor::id::EditorId,
    replace_editor: EditorData,
    replace_active: RwSignal<bool>,
    replace_focus: RwSignal<bool>,
    is_active: impl Fn(bool) -> bool + 'static + Copy,
    find_focus: RwSignal<bool>,
) -> impl View {
    let config = replace_editor.common.config;
    let visual = replace_editor.common.find.visual;

    Stack::new()
        .children((
            TextInputBuilder::new()
                .routed_as(FocusTarget::Replace(owner))
                .tab_by_keymap()
                .is_focused(move || {
                    is_active(true)
                        && visual.get()
                        && find_focus.get()
                        && replace_active.get()
                        && replace_focus.get()
                })
                .build_editor(replace_editor)
                .accessible_label("Replace")
                .on_event_cont(listener::PointerDown, move |_, _| {
                    find_focus.set(true);
                    replace_focus.set(true);
                })
                .style(|s| s.width_full()),
            Empty::new().style(move |s| {
                let config = config.get();
                let size = config.ui.icon_size() as f32 + 10.0;
                s.size(0.0, size).padding_vert(4.0)
            }),
        ))
        .style(move |s| {
            let config = config.get();
            s.width(200.0)
                .min_width(0.0)
                .items_center()
                .border(1.0)
                .border_radius(6.0)
                .border_color(config.color(LapceColor::LAPCE_BORDER))
                .background(config.color(LapceColor::EDITOR_BACKGROUND))
        })
}

/// The bar to find and replace in `editor`, at the top right of the view it is in.
pub fn find_view(
    window_tab_data: Rc<WindowTabData>,
    editor: RwSignal<EditorData>,
    is_active: impl Fn(bool) -> bool + 'static + Copy,
) -> impl View {
    let main_split = &window_tab_data.main_split;
    let find_editor = main_split.find_editor.clone();
    let replace_editor = main_split.replace_editor.clone();
    let replace_active = main_split.common.find.replace_active;
    let replace_focus = main_split.common.find.replace_focus;
    let (owner, find_focus) =
        editor.with_untracked(|editor| (editor.id(), editor.find_focus));
    let common = find_editor.common.clone();
    let config = common.config;
    let find_visual = common.find.visual;
    let replace_doc = replace_editor.doc_signal();
    let focus = common.focus;
    let reviewing = common.reviewing;

    let find_pos = Memo::new(move |_| {
        let visual = find_visual.get();
        if !visual {
            return (0, 0);
        }
        let editor = editor.get_untracked();
        let cursor = editor.cursor();
        let offset = cursor.with(|cursor| cursor.offset());
        let occurrences = editor.doc_signal().get().find_result.occurrences;
        occurrences.with(|occurrences| {
            for (i, region) in occurrences.regions().iter().enumerate() {
                if offset <= region.max() {
                    return (i + 1, occurrences.regions().len());
                }
            }
            (occurrences.regions().len(), occurrences.regions().len())
        })
    });

    Stack::new()
        .children((
            Stack::new()
                .children((
                    Stack::new()
                        .children((
                            clickable_icon(
                                move || {
                                    if replace_active.get() {
                                        LapceIcons::ITEM_OPENED
                                    } else {
                                        LapceIcons::ITEM_CLOSED
                                    }
                                },
                                move || {
                                    replace_active
                                        .update(|active| *active = !*active);
                                },
                                move || false,
                                || false,
                                || "Toggle Replace",
                                config,
                            )
                            .style(|s| s.padding_horiz(6.0)),
                            search_editor_view(
                                owner,
                                find_editor,
                                find_focus,
                                is_active,
                                replace_focus,
                            ),
                            Label::new(move || {
                                let (current, all) = find_pos.get();
                                if all == 0 {
                                    "No Results".to_string()
                                } else {
                                    format!("{current} of {all}")
                                }
                            })
                            .style(|s| s.margin_left(6.0).min_width(70.0)),
                            clickable_icon(
                                || LapceIcons::SEARCH_BACKWARD,
                                move || {
                                    editor
                                        .get_untracked()
                                        .search_backward(Modifiers::empty());
                                },
                                move || false,
                                || false,
                                || "Previous Match",
                                config,
                            )
                            .style(|s| s.padding_left(6.0)),
                            clickable_icon(
                                || LapceIcons::SEARCH_FORWARD,
                                move || {
                                    editor
                                        .get_untracked()
                                        .search_forward(Modifiers::empty());
                                },
                                move || false,
                                || false,
                                || "Next Match",
                                config,
                            )
                            .style(|s| s.padding_left(6.0)),
                            clickable_icon(
                                || LapceIcons::CLOSE,
                                move || {
                                    editor.get_untracked().clear_search();
                                },
                                move || false,
                                || false,
                                || "Close",
                                config,
                            )
                            .style(|s| s.padding_horiz(6.0)),
                        ))
                        // Where the pane is narrow, what is after the field goes below it.
                        .style(|s| {
                            s.items_center().flex_wrap(FlexWrap::Wrap).row_gap(4.0)
                        }),
                    Stack::new()
                        .children((
                            Empty::new().style(move |s| {
                                let config = config.get();
                                let width =
                                    config.ui.icon_size() as f32 + 10.0 + 6.0 * 2.0;
                                s.width(width)
                            }),
                            replace_editor_view(
                                owner,
                                replace_editor,
                                replace_active,
                                replace_focus,
                                is_active,
                                find_focus,
                            ),
                            clickable_icon(
                                || LapceIcons::SEARCH_REPLACE,
                                move || {
                                    let text = replace_doc
                                        .get_untracked()
                                        .buffer
                                        .with_untracked(|b| b.to_string());
                                    editor.get_untracked().replace_next(&text);
                                },
                                move || false,
                                move || reviewing.with(Option::is_some),
                                || "Replace Next",
                                config,
                            )
                            .style(|s| s.padding_left(6.0)),
                            clickable_icon(
                                || LapceIcons::SEARCH_REPLACE_ALL,
                                move || {
                                    let text = replace_doc
                                        .get_untracked()
                                        .buffer
                                        .with_untracked(|b| b.to_string());
                                    editor.get_untracked().replace_all(&text);
                                },
                                move || false,
                                move || reviewing.with(Option::is_some),
                                || "Replace All",
                                config,
                            )
                            .style(|s| s.padding_left(6.0)),
                        ))
                        .style(move |s| {
                            s.items_center()
                                .margin_top(4.0)
                                .apply_if(!replace_active.get(), |s| s.hide())
                        }),
                ))
                .style(move |s| {
                    let config = config.get();
                    s.margin_left(LengthAuto::Auto)
                        .min_width(0.0)
                        .pointer_events_auto()
                        .background(config.color(LapceColor::PANEL_BACKGROUND))
                        .border_radius(6.0)
                        .border(1.0)
                        .border_color(config.color(LapceColor::LAPCE_BORDER))
                        .padding_vert(4.0)
                        .cursor(CursorStyle::Default)
                        .flex_col()
                })
                .on_event_stop(listener::PointerDown, move |_, _| {
                    // Shift the editor tab focus to the editor the find search is attached to
                    // So that if you have two tabs open side-by-side (and thus two find views),
                    // clicking on one will shift the focus to the editor it's attached to
                    let editor = editor.get_untracked();
                    if let Some(editor_tab_id) = editor.editor_tab_id.get_untracked()
                    {
                        editor
                            .common
                            .internal_command
                            .send(InternalCommand::FocusEditorTab { editor_tab_id });
                    }
                    focus.set(Focus::Workbench);
                    // Request focus on the app view, as our current method of dispatching pointer events
                    // is from the app_view to the actual editor. That's also why this stops the pointer
                    // event is stopped here, as otherwise our default handling would make it go through to
                    // the editor.
                    common
                        .window_common
                        .app_view_id
                        .get_untracked()
                        .request_focus();
                }),
            // Where the pane is narrow, this gives way before the bar does.
            Empty::new()
                .style(|s| s.width(50.0).min_width(0.0).flex_shrink(1000.0f32)),
        ))
        .style(move |s| {
            s.absolute()
                .margin_top(-1.0)
                .width_full()
                .apply_if(!find_visual.get(), |s| s.hide())
        })
}

/// Iterator over (len, color, modified) for each change in the diff
fn changes_color_iter<'a>(
    changes: &'a im::Vector<DiffLines>,
    config: &'a LapceConfig,
) -> impl Iterator<Item = (usize, Option<Color>, bool)> + 'a {
    let mut last_change = None;
    changes.iter().map(move |change| {
        let len = match change {
            DiffLines::Left(_range) => 0,
            DiffLines::Both(info) => info.right.len(),
            DiffLines::Right(range) => range.len(),
        };
        let mut modified = false;
        let color = match change {
            DiffLines::Left(_range) => {
                Some(config.color(LapceColor::SOURCE_CONTROL_REMOVED))
            }
            DiffLines::Right(_range) => {
                if let Some(DiffLines::Left(_)) = last_change.as_ref() {
                    modified = true;
                }
                if modified {
                    Some(config.color(LapceColor::SOURCE_CONTROL_MODIFIED))
                } else {
                    Some(config.color(LapceColor::SOURCE_CONTROL_ADDED))
                }
            }
            _ => None,
        };

        last_change = Some(change.clone());

        (len, color, modified)
    })
}

// TODO: both of the changes color functions could easily return iterators

/// Get the position and coloring information for over the entire current [`ScreenLines`]
/// Returns `(y, height_idx, removed, color)`
pub fn changes_colors_screen(
    config: &LapceConfig,
    editor: &Editor,
    changes: im::Vector<DiffLines>,
) -> Vec<(f64, usize, bool, Color)> {
    let screen_lines = editor.screen_lines.get_untracked();

    let Some((min, max)) = screen_lines.rvline_range() else {
        return Vec::new();
    };

    let line_height = config.editor.line_height();
    let mut line = 0;
    let mut colors = Vec::new();

    for (len, color, modified) in changes_color_iter(&changes, config) {
        let pre_line = line;

        line += len;
        if line < min.line {
            continue;
        }

        if let Some(color) = color {
            if modified {
                colors.pop();
            }

            let rvline = editor.rvline_of_line(pre_line);
            let vline = editor.vline_of_line(pre_line);
            let y = (vline.0 * line_height) as f64;
            let height = {
                // Accumulate the number of line indices each potentially wrapped line spans
                let end_line = rvline.line + len;

                editor.iter_rvlines_over(false, rvline, end_line).count()
            };
            let removed = len == 0;

            colors.push((y, height, removed, color));
        }

        if line > max.line {
            break;
        }
    }

    colors
}

// TODO: limit the visual line that changes are considered past to some reasonable number
// TODO(minor): This could be a `changes_colors_range` with some minor changes, but it isn't needed
/// Get the position and coloring information for over the entire current [`ScreenLines`]
/// Returns `(y, height_idx, removed, color)`
pub fn changes_colors_all(
    config: &LapceConfig,
    ed: &Editor,
    changes: im::Vector<DiffLines>,
) -> Vec<(f64, usize, bool, Color)> {
    let line_height = config.editor.line_height();

    let mut line = 0;
    let mut colors = Vec::new();

    let mut vline_iter = ed.iter_vlines(false, VLine(0)).peekable();

    for (len, color, modified) in changes_color_iter(&changes, config) {
        let pre_line = line;

        line += len;

        // Skip over all vlines that are before the current line
        vline_iter
            .by_ref()
            .peeking_take_while(|info| info.rvline.line < pre_line)
            .count();

        if let Some(color) = color {
            if modified {
                colors.pop();
            }

            // Find the info with a line == pre_line
            let Some(info) = vline_iter.peek() else {
                continue;
            };

            let y = info.vline.get() * line_height;
            let end_line = info.rvline.line + len;
            let height = vline_iter
                .by_ref()
                .peeking_take_while(|info| info.rvline.line < end_line)
                .count();
            let removed = len == 0;

            colors.push((y as f64, height, removed, color));
        }

        if vline_iter.peek().is_none() {
            break;
        }
    }

    colors
}

/// Runs `cancel` when the editor stops being active.
fn cancel_when_inactive(
    is_active: impl Fn() -> bool + 'static,
    cancel: impl Fn() + 'static,
) {
    Effect::new(move |was_active: Option<bool>| {
        let active = is_active();
        if !active && was_active != Some(false) {
            cancel();
        }
        active
    });
}

#[cfg(test)]
mod tests {
    use floem::{
        headless::{HeadlessHarness, TestRoot},
        reactive::{Effect, RwSignal, Scope, SignalGet, SignalUpdate},
        views::{Decorators, Empty},
    };

    use super::{cancel_when_inactive, set_sticky_header_height};
    use crate::listener::Listener;

    /// A window whose one view takes its height from `height`, as the sticky header does, with
    /// its first passes settled and counted.
    fn a_view_sized_by(height: RwSignal<f64>) -> HeadlessHarness {
        let root = TestRoot::new();
        let view =
            Empty::new().style(move |s| s.width(100.0).height(height.get() as f32));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
        harness.settle().unwrap();
        harness.counts();
        harness
    }

    #[test]
    fn writing_the_sticky_header_height_it_already_has_restyles_nothing() {
        let height = RwSignal::new(40.0);
        let mut harness = a_view_sized_by(height);
        set_sticky_header_height(height, 40.0);
        harness.settle().unwrap();
        let counts = harness.counts();
        assert_eq!(counts.restyles, 0, "{counts:?}");
    }

    #[test]
    fn a_new_sticky_header_height_restyles_the_header() {
        let height = RwSignal::new(40.0);
        let mut harness = a_view_sized_by(height);
        set_sticky_header_height(height, 60.0);
        harness.settle().unwrap();
        let counts = harness.counts();
        assert_eq!(counts.restyles, 1, "{counts:?}");
        assert_eq!(height.get_untracked(), 60.0);
    }

    #[test]
    fn no_sticky_lines_after_a_header_write_a_height_of_0() {
        let height = RwSignal::new(40.0);
        let mut harness = a_view_sized_by(height);
        set_sticky_header_height(height, 0.0);
        harness.settle().unwrap();
        let counts = harness.counts();
        assert_eq!(counts.restyles, 1, "{counts:?}");
        assert_eq!(height.get_untracked(), 0.0);
    }

    #[test]
    fn a_completion_a_command_starts_as_its_editor_becomes_active_is_kept() {
        let active = RwSignal::new(false);
        let started = RwSignal::new(false);
        let command = Listener::new(Scope::new(), move |()| started.set(true));
        cancel_when_inactive(move || active.get(), move || started.set(false));
        Effect::batch(|| {
            active.set(true);
            command.send(());
        });
        assert!(
            started.get_untracked(),
            "the started completion was cancelled"
        );
    }

    #[test]
    fn an_editor_already_inactive_keeps_the_completion_another_editor_starts() {
        let focus = RwSignal::new("none");
        let started = RwSignal::new(false);
        // The window's command listener exists before any editor view, so its handler runs
        // first in a flush.
        let command = Listener::new(Scope::new(), move |()| started.set(true));
        for editor in ["a", "b"] {
            cancel_when_inactive(
                move || focus.get() == editor,
                move || started.set(false),
            );
        }
        Effect::batch(|| {
            focus.set("b");
            command.send(());
        });
        assert!(
            started.get_untracked(),
            "the completion b started was cancelled"
        );
    }

    #[test]
    fn a_completion_is_cancelled_when_its_editor_stops_being_active() {
        let active = RwSignal::new(true);
        let started = RwSignal::new(true);
        cancel_when_inactive(move || active.get(), move || started.set(false));
        started.set(true);
        Effect::batch(|| active.set(false));
        assert!(
            !started.get_untracked(),
            "the completion outlived its editor"
        );
    }
}
