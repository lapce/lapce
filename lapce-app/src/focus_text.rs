use std::{cell::Cell, rc::Rc};

use floem::{
    View, ViewId,
    peniko::{
        Color,
        kurbo::{Point, Rect},
    },
    prop_extractor,
    reactive::Effect,
    style::{
        FontFamily, FontSize, LineHeight, PropExtractorExt, TextCenterEdgeProp,
        TextColor,
    },
    taffy,
    text::{Attrs, AttrsList, FamilyOwned, FontWeight, TextLayout},
};

use crate::measure::set_measure;

prop_extractor! {
    Extractor {
        color: TextColor,
        font_size: FontSize,
        font_family: FontFamily,
        line_height: LineHeight,
        text_center_edge: TextCenterEdgeProp,
    }
}

enum FocusTextState {
    Text(String),
    FocusColor(Color),
    FocusIndices(Vec<usize>),
}

pub fn focus_text(
    text: impl Fn() -> String + 'static,
    focus_indices: impl Fn() -> Vec<usize> + 'static,
    focus_color: impl Fn() -> Color + 'static,
) -> FocusText {
    let id = ViewId::new();

    Effect::new(move |_| {
        let new_text = text();
        id.update_state(FocusTextState::Text(new_text));
    });

    Effect::new(move |_| {
        let focus_color = focus_color();
        id.update_state(FocusTextState::FocusColor(focus_color));
    });

    Effect::new(move |_| {
        let focus_indices = focus_indices();
        id.update_state(FocusTextState::FocusIndices(focus_indices));
    });

    let text_size = Rc::new(Cell::new(taffy::Size::ZERO));
    let content = Rc::new(Cell::new(Rect::ZERO));
    {
        let text_size = text_size.clone();
        let content = content.clone();
        set_measure(
            id,
            move |known, _| {
                let size = text_size.get();
                taffy::Size {
                    width: known.width.unwrap_or(size.width),
                    height: known.height.unwrap_or(size.height),
                }
            },
            move |_, rect| content.set(rect),
        );
    }

    FocusText {
        id,
        text: "".to_string(),
        text_layout: None,
        focus_color: Color::BLACK,
        focus_indices: Vec::new(),
        text_size,
        content,
        available_text: None,
        available_width: None,
        available_text_layout: None,
        style: Default::default(),
    }
}

pub struct FocusText {
    id: ViewId,
    text: String,
    text_layout: Option<TextLayout>,
    focus_color: Color,
    focus_indices: Vec<usize>,
    /// The text's size, read by the measure.
    text_size: Rc<Cell<taffy::Size<f32>>>,
    /// The content box from the last layout.
    content: Rc<Cell<Rect>>,
    available_text: Option<String>,
    available_width: Option<f32>,
    available_text_layout: Option<TextLayout>,
    style: Extractor,
}

impl FocusText {
    fn set_text_layout(&mut self) {
        let mut attrs = Attrs::new()
            .color(self.style.color().unwrap_or(Color::BLACK))
            .font_size(self.style.font_size() as f32)
            .line_height(self.style.line_height());
        let font_family = self.style.font_family().as_ref().map(|font_family| {
            let family: Vec<FamilyOwned> =
                FamilyOwned::parse_list(font_family).collect();
            family
        });
        if let Some(font_family) = font_family.as_ref() {
            attrs = attrs.family(font_family);
        }

        let mut attrs_list = AttrsList::new(attrs.clone());

        for &i_start in &self.focus_indices {
            let i_end = self
                .text
                .char_indices()
                .find(|(i, _)| *i == i_start)
                .map(|(_, c)| c.len_utf8() + i_start);
            let i_end = if let Some(i_end) = i_end {
                i_end
            } else {
                continue;
            };
            attrs_list.add_span(
                i_start..i_end,
                attrs
                    .clone()
                    .color(self.focus_color)
                    .weight(FontWeight::BOLD),
            );
        }
        let mut text_layout = TextLayout::new();
        text_layout.set_text_center_edge(self.style.text_center_edge());
        text_layout.set_text(&self.text, attrs_list, None);
        let size = text_layout.size();
        self.text_size.set(taffy::Size {
            width: size.width.ceil() as f32,
            height: size.height as f32,
        });
        self.text_layout = Some(text_layout);

        if let Some(new_text) = self.available_text.as_ref() {
            let new_text_len = new_text.len();

            let mut attrs = Attrs::new()
                .color(self.style.color().unwrap_or(Color::BLACK))
                .font_size(self.style.font_size() as f32);
            let font_family = self.style.font_family().as_ref().map(|font_family| {
                let family: Vec<FamilyOwned> =
                    FamilyOwned::parse_list(font_family).collect();
                family
            });
            if let Some(font_family) = font_family.as_ref() {
                attrs = attrs.family(font_family);
            }

            let mut attrs_list = AttrsList::new(attrs.clone());

            for &i_start in &self.focus_indices {
                if i_start + 3 > new_text_len {
                    break;
                }
                let i_end = self
                    .text
                    .char_indices()
                    .find(|(i, _)| *i == i_start)
                    .map(|(_, c)| c.len_utf8() + i_start);
                let i_end = if let Some(i_end) = i_end {
                    i_end
                } else {
                    continue;
                };
                attrs_list.add_span(
                    i_start..i_end,
                    attrs
                        .clone()
                        .color(self.focus_color)
                        .weight(FontWeight::BOLD),
                );
            }
            let mut text_layout = TextLayout::new();
            text_layout.set_text_center_edge(self.style.text_center_edge());
            text_layout.set_text(new_text, attrs_list, None);
            self.available_text_layout = Some(text_layout);
        }
    }
    /// Shortens the text with "..." when it is wider than `width`.
    fn fit_text(&mut self, width: f32) {
        let Some(text_layout) = self.text_layout.as_ref() else {
            return;
        };
        if text_layout.size().width as f32 > width {
            if self.available_width != Some(width) {
                let mut dots_text = TextLayout::new();
                let mut attrs = Attrs::new()
                    .color(
                        self.style
                            .color()
                            .unwrap_or_else(|| Color::from_rgb8(0xf0, 0xf0, 0xea)),
                    )
                    .font_size(self.style.font_size() as f32);
                let font_family =
                    self.style.font_family().as_ref().map(|font_family| {
                        let family: Vec<FamilyOwned> =
                            FamilyOwned::parse_list(font_family).collect();
                        family
                    });
                if let Some(font_family) = font_family.as_ref() {
                    attrs = attrs.family(font_family);
                }
                dots_text.set_text("...", AttrsList::new(attrs), None);

                let dots_width = dots_text.size().width;
                let width_left = width as f64 - dots_width;
                let index = text_layout
                    .hit_test(Point::new(width_left, 0.0))
                    .map(|cursor| text_layout.cursor_to_byte_index(&cursor))
                    .unwrap_or(0);

                let new_text = if index > 0 {
                    format!("{}...", &self.text[..index])
                } else {
                    "".to_string()
                };
                self.available_text = Some(new_text);
                self.available_width = Some(width);
                self.set_text_layout();
            }
        } else {
            self.available_text = None;
            self.available_width = None;
            self.available_text_layout = None;
        }
    }
}

impl View for FocusText {
    fn id(&self) -> ViewId {
        self.id
    }

    fn update(
        &mut self,
        _cx: &mut floem::context::UpdateCx,
        state: Box<dyn std::any::Any>,
    ) {
        if let Ok(state) = state.downcast() {
            match *state {
                FocusTextState::Text(text) => {
                    self.text = text;
                }
                FocusTextState::FocusColor(color) => {
                    self.focus_color = color;
                }
                FocusTextState::FocusIndices(indices) => {
                    self.focus_indices = indices;
                }
            }
            self.set_text_layout();
            self.id.request_mark_view_layout_dirty();
            self.id.request_layout();
            self.id.request_paint();
        }
    }

    fn style_pass(&mut self, cx: &mut floem::context::StyleCx<'_>) {
        if self.style.read(cx) {
            self.set_text_layout();
            self.id.request_mark_view_layout_dirty();
            self.id.request_layout();
            self.id.request_paint();
        }
    }

    fn paint(&mut self, cx: &mut floem::context::PaintCx) {
        if self.text_layout.is_none() {
            self.set_text_layout();
        }
        let content = self.content.get();
        self.fit_text(content.width() as f32);
        let point = content.origin();
        if let Some(text_layout) = self.available_text_layout.as_ref() {
            text_layout.draw(cx, point);
        } else if let Some(text_layout) = self.text_layout.as_ref() {
            text_layout.draw(cx, point);
        }
    }
}

#[cfg(test)]
mod tests {
    use floem::{
        headless::{HeadlessHarness, TestRoot},
        kurbo::Point,
        paint::PaintEntry,
        peniko::Color,
        prelude::*,
    };

    use super::focus_text;

    /// The frames painted after `change` to a text in a box that stays the size it is.
    fn paints_after(change: impl FnOnce(Signals)) -> u64 {
        let root = TestRoot::new();
        let signals = Signals {
            text: RwSignal::new("a".to_string()),
            indices: RwSignal::new(Vec::new()),
            focus_color: RwSignal::new(Color::BLACK),
            color: RwSignal::new(Color::BLACK),
        };
        let Signals {
            text,
            indices,
            focus_color,
            color,
        } = signals;
        let view = focus_text(
            move || text.get(),
            move || indices.get(),
            move || focus_color.get(),
        )
        .style(move |s| s.size(100.0, 20.0).color(color.get()));
        let mut harness = HeadlessHarness::new(root, view);
        harness.settle().unwrap();
        harness.counts();
        change(signals);
        harness.settle().unwrap();
        harness.counts().paints
    }

    #[derive(Clone, Copy)]
    struct Signals {
        text: RwSignal<String>,
        indices: RwSignal<Vec<usize>>,
        focus_color: RwSignal<Color>,
        color: RwSignal<Color>,
    }

    #[test]
    fn a_change_that_keeps_the_size_is_painted() {
        let paints = [
            ("nothing", paints_after(|_| {})),
            ("text", paints_after(|s| s.text.set("b".to_string()))),
            ("indices", paints_after(|s| s.indices.set(vec![0]))),
            (
                "focus colour",
                paints_after(|s| s.focus_color.set(Color::WHITE)),
            ),
            ("colour", paints_after(|s| s.color.set(Color::WHITE))),
        ]
        .map(|(what, paints)| (what, paints > 0));
        assert_eq!(
            paints,
            [
                ("nothing", false),
                ("text", true),
                ("indices", true),
                ("focus colour", true),
                ("colour", true),
            ]
        );
    }

    #[test]
    fn a_text_that_changed_is_as_large_as_one_that_was_so_from_the_start() {
        let root = TestRoot::new();
        let text = RwSignal::new("a".to_string());
        let size = RwSignal::new(10.0);
        let changed = focus_text(move || text.get(), Vec::new, || Color::BLACK)
            .style(move |s| s.font_size(size.get()));
        let fresh =
            focus_text(|| "a longer text".to_string(), Vec::new, || Color::BLACK)
                .style(|s| s.font_size(20.0));
        let ids = [changed.id(), fresh.id()];
        let mut harness = HeadlessHarness::new(
            root,
            Stack::vertical()
                .children([changed.into_any(), fresh.into_any()])
                .style(|s| s.items_start()),
        );
        harness.settle().unwrap();
        let sizes = || ids.map(|id| id.layout().unwrap().size);
        text.set("a longer text".to_string());
        size.set(20.0);
        harness.settle().unwrap();
        assert_eq!(sizes()[0], sizes()[1]);
    }

    /// The id and place of each glyph a frame draws of `text`, in a box of `width` with lines
    /// twice as high as the text.
    fn glyphs(harness: &mut HeadlessHarness) -> Vec<(u32, Point)> {
        harness.settle().unwrap();
        let record = harness.paint_record();
        let glyphs = record.entries().iter().flat_map(|entry| match entry {
            PaintEntry::Glyphs { glyphs, .. } => glyphs.clone(),
            _ => Vec::new(),
        });
        glyphs.map(|glyph| (glyph.id, glyph.baseline)).collect()
    }

    fn in_a_box(text: RwSignal<String>, width: f64) -> HeadlessHarness {
        let root = TestRoot::new();
        let view = focus_text(move || text.get(), || vec![1], || Color::BLACK)
            .style(move |s| s.width(width).font_size(10.0).line_height(2.0));
        HeadlessHarness::new(root, Stack::horizontal().children(view))
    }

    #[test]
    fn a_cut_text_stands_where_the_whole_one_does() {
        let text = RwSignal::new("a text too long for its box".to_string());
        let whole = glyphs(&mut in_a_box(text, 500.0));
        let cut = glyphs(&mut in_a_box(text, 80.0));
        assert!(cut.len() < whole.len(), "{} glyphs are cut", cut.len());
        assert_eq!(cut[0], whole[0]);
    }

    #[test]
    fn a_cut_text_that_changes_is_drawn_anew() {
        let text = RwSignal::new("a text too long for its box".to_string());
        let mut harness = in_a_box(text, 80.0);
        glyphs(&mut harness);
        let other = "other words, as long as those before";
        text.set(other.to_string());
        let fresh = RwSignal::new(other.to_string());
        assert_eq!(glyphs(&mut harness), glyphs(&mut in_a_box(fresh, 80.0)));
    }
}
