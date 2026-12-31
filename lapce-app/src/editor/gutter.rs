use floem::{
    Renderer, View, ViewId,
    context::PaintCx,
    event::{EventCx, EventPropagation, listener::EventListenerTrait},
    peniko::kurbo::{Point, Rect, Size},
    reactive::{Effect, Memo, SignalGet, SignalWith},
    text::{Attrs, AttrsList, FamilyOwned, TextLayout},
    views::editor::view::DiffSectionKind,
};
use im::HashMap;
use lapce_core::{buffer::rope_text::RopeText, mode::Mode};
use serde::{Deserialize, Serialize};

use super::{EditorData, unified::Both, view::changes_colors_screen};
use crate::{
    config::{LapceConfig, color::LapceColor},
    review::diff_marks::LineMark,
};

pub struct EditorGutterView {
    id: ViewId,
    editor: EditorData,
    width: f64,
    gutter_padding_right: Memo<f32>,
}

/// Between the numbers of the two sides.
pub const NUMBERS_APART: f64 = 16.0;

const OPEN_BAR: f64 = 3.0;

/// The style of the numbers.
fn number_attrs(config: &LapceConfig) -> AttrsList {
    let family: Vec<FamilyOwned> =
        FamilyOwned::parse_list(&config.editor.font_family).collect();
    AttrsList::new(
        Attrs::new()
            .family(&family)
            .color(config.color(LapceColor::EDITOR_DIM))
            .font_size(config.editor.font_size() as f32),
    )
}

/// How wide the numbers of one side are beside the text of both.
pub fn numbers_width(both: &Both, config: &LapceConfig) -> f64 {
    let mut widest = TextLayout::new();
    let lines = both.most_lines().to_string();
    widest.set_text(&lines, number_attrs(config), None);
    widest.size().width
}

pub fn editor_gutter_view(
    editor: EditorData,
    gutter_padding_right: Memo<f32>,
) -> EditorGutterView {
    let id = ViewId::new();
    id.register_listener(floem::event::listener::LayoutChanged::listener_key());

    EditorGutterView {
        id,
        editor,
        width: 0.0,
        gutter_padding_right,
    }
}

impl EditorGutterView {
    fn paint_head_changes(
        &self,
        cx: &mut PaintCx,
        e_data: &EditorData,
        viewport: Rect,
        is_normal: bool,
        config: &LapceConfig,
    ) {
        if !is_normal {
            return;
        }

        let changes = e_data.doc().head_changes().get_untracked();
        let line_height = config.editor.line_height() as f64;
        let gutter_padding_right = self.gutter_padding_right.get_untracked() as f64;

        let changes = changes_colors_screen(config, &e_data.editor, changes);
        for (y, height, removed, color) in changes {
            let height = if removed {
                10.0
            } else {
                height as f64 * line_height
            };
            let mut y = y - viewport.y0;
            if removed {
                y -= 5.0;
            }
            cx.fill(
                &Size::new(3.0, height).to_rect().with_origin(Point::new(
                    self.width + 5.0 - gutter_padding_right,
                    y,
                )),
                color,
                0.0,
            )
        }
    }

    /// A bar beside the text of each open line whose change is reviewed in part.
    fn paint_open_in_part(
        &self,
        cx: &mut PaintCx,
        viewport: Rect,
        config: &LapceConfig,
    ) {
        let height = config.editor.line_height() as f64;
        let mut mark_at = self.editor.line_marks();
        let screen_lines = self.editor.screen_lines();
        screen_lines.with_untracked(|screen_lines| {
            for section in screen_lines.diff_sections.iter().flat_map(|of| of.iter())
            {
                let color = match section.kind {
                    DiffSectionKind::NoCode => continue,
                    DiffSectionKind::Added => LapceColor::SOURCE_CONTROL_ADDED,
                    DiffSectionKind::Removed => LapceColor::SOURCE_CONTROL_REMOVED,
                };
                let color = config.color(color);
                let first = (viewport.y0 / height).max(0.0) as usize;
                let end = (viewport.y1 / height).ceil().max(0.0) as usize;
                let rows = section.y_idx..section.y_idx + section.height;
                for row in rows.start.max(first)..rows.end.min(end) {
                    if mark_at(row) == Some(LineMark::OpenInPart) {
                        let y = row as f64 * height - viewport.y0;
                        let bar = Size::new(OPEN_BAR, height).to_rect();
                        let at = Point::new(self.width - OPEN_BAR, y);
                        cx.fill(&bar.with_origin(at), color, 0.0);
                    }
                }
            }
        });
    }

    fn paint_sticky_headers(
        &self,
        cx: &mut PaintCx,
        is_normal: bool,
        config: &LapceConfig,
    ) {
        if !is_normal {
            return;
        }

        if !config.editor.sticky_header {
            return;
        }
        let sticky_header_height = self.editor.sticky_header_height.get_untracked();
        if sticky_header_height == 0.0 {
            return;
        }

        let sticky_area_rect =
            Size::new(self.width + 25.0 + 30.0, sticky_header_height)
                .to_rect()
                .with_origin(Point::new(-25.0, 0.0))
                .inflate(25.0, 0.0);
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
    }
}

impl View for EditorGutterView {
    fn id(&self) -> ViewId {
        self.id
    }

    fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
        if let Some(layout) =
            floem::event::listener::LayoutChanged::extract(&cx.event)
        {
            self.width = layout.new_box.width();
        }
        EventPropagation::Continue
    }

    fn paint(&mut self, cx: &mut floem::context::PaintCx) {
        let viewport = self.editor.viewport().get_untracked();
        let cursor = self.editor.cursor();
        let screen_lines = self.editor.screen_lines();
        let config = self.editor.common.config;

        let kind_is_normal =
            self.editor.kind.with_untracked(|kind| kind.is_normal());
        let (offset, mode) = cursor.with_untracked(|c| (c.offset(), c.get_mode()));
        let config = config.get_untracked();
        let line_height = config.editor.line_height() as f64;
        let last_line = self.editor.editor.last_line();
        let current_line = self
            .editor
            .doc()
            .buffer
            .with_untracked(|buffer| buffer.line_of_offset(offset));

        let family: Vec<FamilyOwned> =
            FamilyOwned::parse_list(&config.editor.font_family).collect();
        let attrs = Attrs::new()
            .family(&family)
            .color(config.color(LapceColor::EDITOR_DIM))
            .font_size(config.editor.font_size() as f32);
        let attrs_list = AttrsList::new(attrs.clone());
        let is_lit = Effect::untrack(|| self.editor.lights_current_line());
        let current_line_color = match is_lit {
            true => LapceColor::EDITOR_FOREGROUND,
            false => LapceColor::EDITOR_DIM,
        };
        let current_line_attrs_list =
            AttrsList::new(attrs.clone().color(config.color(current_line_color)));
        let show_relative = config.core.modal
            && config.editor.modal_mode_relative_line_numbers
            && mode != Mode::Insert
            && kind_is_normal;

        let both = self.editor.doc().both();
        let old_end = both.as_ref().map(|both| {
            let end = self.width - self.gutter_padding_right.get_untracked() as f64;
            end - numbers_width(both, &config) - NUMBERS_APART
        });
        screen_lines.with_untracked(|screen_lines| {
            for (line, y) in screen_lines.iter_lines_y() {
                // If it ends up outside the bounds of the file, stop trying to display line numbers
                if line > last_line {
                    break;
                }

                let end =
                    self.width - self.gutter_padding_right.get_untracked() as f64;
                let mut draw = |number: usize, end: f64| {
                    let attrs = match line == current_line {
                        true => &current_line_attrs_list,
                        false => &attrs_list,
                    };
                    let mut text_layout = TextLayout::new();
                    text_layout.set_text(&number.to_string(), attrs.clone(), None);
                    let size = text_layout.size();
                    let y = y + (line_height - size.height) / 2.0 - viewport.y0;
                    let at = Point::new((end - size.width).max(0.0), y);
                    text_layout.draw(cx, at);
                };
                if let Some(both) = &both {
                    let numbers = both.table.numbers(line);
                    let ends = [old_end.unwrap_or(end), end];
                    for (number, end) in numbers.into_iter().zip(ends) {
                        if let Some(number) = number {
                            draw(number + 1, end);
                        }
                    }
                } else if show_relative && line != current_line {
                    draw(line.abs_diff(current_line), end);
                } else {
                    draw(line + 1, end);
                }
            }
        });

        self.paint_open_in_part(cx, viewport, &config);
        self.paint_head_changes(cx, &self.editor, viewport, kind_is_normal, &config);
        self.paint_sticky_headers(cx, kind_is_normal, &config);
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "Editor Gutter".into()
    }
}

#[derive(Default, Clone)]
pub struct FoldingRanges(pub Vec<FoldingRange>);

#[derive(Default, Clone)]
pub struct FoldedRanges(pub Vec<FoldedRange>);

impl FoldingRanges {
    pub fn get_folded_range(&self) -> FoldedRanges {
        let mut range = Vec::new();
        let mut limit_line = 0;
        for item in &self.0 {
            if item.start.line < limit_line && limit_line > 0 {
                continue;
            }
            if item.status.is_folded() {
                range.push(crate::editor::gutter::FoldedRange {
                    start: item.start,
                    end: item.end,
                });
                limit_line = item.end.line;
            }
        }

        FoldedRanges(range)
    }
    pub fn to_display_items(&self) -> Vec<FoldingDisplayItem> {
        let mut folded = HashMap::new();
        let mut unfold_start: HashMap<u32, FoldingDisplayItem> = HashMap::new();
        let mut unfold_end = HashMap::new();
        let mut limit_line = 0;
        for item in &self.0 {
            if item.start.line < limit_line && limit_line > 0 {
                continue;
            }
            match item.status {
                FoldingRangeStatus::Fold => {
                    folded.insert(
                        item.start.line,
                        FoldingDisplayItem::Folded(item.start),
                    );
                    limit_line = item.end.line;
                }
                FoldingRangeStatus::Unfold => {
                    unfold_start.insert(
                        item.start.line,
                        FoldingDisplayItem::UnfoldStart(item.start),
                    );
                    unfold_end.insert(
                        item.end.line,
                        FoldingDisplayItem::UnfoldEnd(item.end),
                    );
                    limit_line = 0;
                }
            };
        }
        for (key, val) in unfold_end {
            unfold_start.insert(key, val);
        }
        for (key, val) in folded {
            unfold_start.insert(key, val);
        }

        unfold_start.into_iter().map(|x| x.1).collect()
    }
}

impl FoldedRanges {
    pub fn contain_line(&self, start_index: usize, line: u32) -> (bool, usize) {
        if start_index >= self.0.len() {
            return (false, start_index);
        }
        let mut last_index = start_index;
        for range in self.0[start_index..].iter() {
            if range.start.line >= line {
                return (false, last_index);
            } else if range.start.line < line && range.end.line > line {
                return (true, last_index);
            } else if range.end.line < line {
                last_index += 1;
            }
        }
        (false, last_index)
    }
}

#[derive(Debug, Clone)]
pub struct FoldedRange {
    pub start: FoldingPosition,
    pub end: FoldingPosition,
}

#[derive(Debug, Clone)]
pub struct FoldingRange {
    pub start: FoldingPosition,
    pub end: FoldingPosition,
    pub status: FoldingRangeStatus,
    pub collapsed_text: Option<String>,
}

impl FoldingRange {
    pub fn from_lsp(value: lsp_types::FoldingRange) -> Self {
        let lsp_types::FoldingRange {
            start_line,
            start_character,
            end_line,
            end_character,
            collapsed_text,
            ..
        } = value;
        let status = FoldingRangeStatus::Unfold;
        Self {
            start: FoldingPosition {
                line: start_line,
                character: start_character,
                // kind: kind.clone().map(|x| FoldingRangeKind::from(x)),
            },
            end: FoldingPosition {
                line: end_line,
                character: end_character,
                // kind: kind.map(|x| FoldingRangeKind::from(x)),
            },
            status,
            collapsed_text,
        }
    }
}

#[derive(Debug, Clone, Eq, PartialEq, Hash, Copy)]
pub struct FoldingPosition {
    pub line: u32,
    pub character: Option<u32>,
    // pub kind: Option<FoldingRangeKind>,
}

#[derive(Debug, Clone, Default, Eq, PartialEq)]
pub enum FoldingRangeStatus {
    Fold,
    #[default]
    Unfold,
}

impl FoldingRangeStatus {
    pub fn click(&mut self) {
        // match self {
        //     FoldingRangeStatus::Fold => {
        //         *self = FoldingRangeStatus::Unfold;
        //     }
        //     FoldingRangeStatus::Unfold => {
        //         *self = FoldingRangeStatus::Fold;
        //     }
        // }
    }
    pub fn is_folded(&self) -> bool {
        *self == Self::Fold
    }
}
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum FoldingDisplayItem {
    UnfoldStart(FoldingPosition),
    Folded(FoldingPosition),
    UnfoldEnd(FoldingPosition),
}

impl FoldingDisplayItem {
    pub fn position(&self) -> FoldingPosition {
        match self {
            FoldingDisplayItem::UnfoldStart(x) => *x,
            FoldingDisplayItem::Folded(x) => *x,
            FoldingDisplayItem::UnfoldEnd(x) => *x,
        }
    }
}

#[derive(Debug, Eq, PartialEq, Deserialize, Serialize, Clone, Hash, Copy)]
pub enum FoldingRangeKind {
    Comment,
    Imports,
    Region,
}

impl From<lsp_types::FoldingRangeKind> for FoldingRangeKind {
    fn from(value: lsp_types::FoldingRangeKind) -> Self {
        match value {
            lsp_types::FoldingRangeKind::Comment => FoldingRangeKind::Comment,
            lsp_types::FoldingRangeKind::Imports => FoldingRangeKind::Imports,
            lsp_types::FoldingRangeKind::Region => FoldingRangeKind::Region,
        }
    }
}
