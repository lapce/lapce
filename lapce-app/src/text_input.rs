use std::{cell::Cell, rc::Rc, sync::Arc};

use floem::{
    Renderer, View, ViewId,
    action::{set_ime_allowed, set_ime_cursor_area},
    context::{EventCx, VisualChangedListener},
    event::{Event, EventPropagation, ImeEvent, listener},
    kurbo::Stroke,
    peniko::{
        Color,
        kurbo::{Line, Point, Rect, Size, Vec2},
    },
    prop_extractor,
    reactive::{
        Memo, ReadSignal, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith,
        create_effect, create_memo, create_rw_signal,
    },
    style::{
        CursorStyle, FontFamily, FontSize, FontStyle, FontWeight, LineHeight,
        PropExtractorExt, TextBoxEdgeProp, TextColor,
    },
    taffy,
    text::{Affinity, Attrs, AttrsList, FamilyOwned, TextBoxEdge, TextLayout},
    ui_events::pointer::{PointerButton, PointerEvent},
    views::Decorators,
};
use lapce_core::{
    buffer::rope_text::RopeText,
    cursor::{Cursor, CursorAffinity, CursorMode},
    selection::Selection,
};
use lapce_xi_rope::Rope;

use crate::{
    config::{LapceConfig, color::LapceColor},
    doc::Doc,
    editor::{DocSignal, EditorData, view::editor_style},
    keypress::KeyPressFocus,
    main_split::Editors,
    measure::set_measure,
    window_tab::CommonData,
};

prop_extractor! {
    Extractor {
        color: TextColor,
        font_size: FontSize,
        font_family: FontFamily,
        font_weight: FontWeight,
        font_style: FontStyle,
        line_height: LineHeight,
        text_box_edge: TextBoxEdgeProp,
    }
}

/// The top and height of the box `edge` trims `text_layout` to, in its line box's
/// coordinates, or `None` for the untrimmed line box. Leaves the layout untrimmed.
fn trimmed_box(
    text_layout: &mut TextLayout,
    edge: TextBoxEdge,
) -> Option<(f64, f64)> {
    if edge == TextBoxEdge::LineBox {
        return None;
    }
    let baseline = text_layout.cursor_point(0, Affinity::Downstream).y;
    text_layout.set_text_box_edge(edge);
    let top = baseline - text_layout.cursor_point(0, Affinity::Downstream).y;
    let height = text_layout.size().height;
    text_layout.set_text_box_edge(TextBoxEdge::LineBox);
    Some((top, height))
}

/// Where the line box's top goes in a content box `content_height` tall so that the
/// trimmed box `(top, height)` is centred in it.
fn centred_line_box_top((top, height): (f64, f64), content_height: f64) -> f64 {
    (content_height - height) / 2.0 - top
}

/// Builder for creating a [`TextInput`] easily.
pub struct TextInputBuilder {
    is_focused: Option<Memo<bool>>,
    // TODO: it'd be nice to not need to box this
    key_focus: Option<Box<dyn KeyPressFocus>>,
    value: Option<Rope>,
    keyboard_focus: RwSignal<bool>,
}

impl Default for TextInputBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl TextInputBuilder {
    pub fn new() -> Self {
        Self {
            is_focused: None,
            key_focus: None,
            value: None,
            keyboard_focus: create_rw_signal(false),
        }
    }

    pub fn is_focused(mut self, is_focused: impl Fn() -> bool + 'static) -> Self {
        let keyboard_focus = self.keyboard_focus;
        self.is_focused =
            Some(create_memo(move |_| is_focused() || keyboard_focus.get()));
        self
    }

    /// Initialize with a specific value.  
    /// If this is set it will apply the value via reloading the editor's doc as pristine.
    pub fn value(mut self, value: impl Into<Rope>) -> Self {
        self.value = Some(value.into());
        self
    }

    pub fn key_focus(mut self, key_focus: impl KeyPressFocus + 'static) -> Self {
        self.key_focus = Some(Box::new(key_focus));
        self
    }

    pub fn build(
        self,
        cx: Scope,
        editors: Editors,
        common: Rc<CommonData>,
    ) -> TextInput {
        let editor = editors.make_local(cx, common);
        let id = editor.id();

        self.build_editor(editor).on_cleanup(move || {
            editors.remove(id);
        })
    }

    /// Build the text input with a specific editor.  
    /// This function does *not* perform add/cleanup the editor to/from [`Editors`]
    pub fn build_editor(self, editor: EditorData) -> TextInput {
        let keyboard_focus = self.keyboard_focus;
        let is_focused = if let Some(is_focused) = self.is_focused {
            is_focused
        } else {
            create_memo(move |_| keyboard_focus.get())
        };

        if let Some(value) = self.value {
            editor.doc().reload(value, true);
        }

        text_input_full(editor, self.key_focus, is_focused, keyboard_focus)
    }
}

/// Create a basic single line text input  
/// `e_data` is the editor data that this input is associated with.  
/// `supplied_editor`
/// `key_focus` is what receives the keydown events, leave as `None` to default to editor.  
/// `is_focused` is a function that returns if the input is focused, used for certain events.
fn text_input_full<T: KeyPressFocus + 'static>(
    e_data: EditorData,
    key_focus: Option<T>,
    is_focused: Memo<bool>,
    keyboard_focus: RwSignal<bool>,
) -> TextInput {
    let id = ViewId::new();

    let doc = e_data.doc_signal();
    let cursor = e_data.cursor();
    let config = e_data.common.config;
    let keypress = e_data.common.keypress;
    let window_origin = create_rw_signal(Point::ZERO);
    let cursor_line = create_rw_signal(Line::new(Point::ZERO, Point::ZERO));
    let local_editor = e_data.clone();
    let editor = local_editor.editor.clone();

    {
        let doc = doc.get();
        create_effect(move |_| {
            let offset = cursor.with(|c| c.offset());
            let (content, offset, preedit_range) = {
                let content = doc.buffer.with(|b| b.to_string());
                if let Some(preedit) = doc.preedit.preedit.get().as_ref() {
                    let mut new_content = String::new();
                    new_content.push_str(&content[..offset]);
                    new_content.push_str(&preedit.text);
                    new_content.push_str(&content[offset..]);
                    let range = (offset, offset + preedit.text.len());
                    let offset = preedit
                        .cursor
                        .as_ref()
                        .map(|(_, end)| offset + *end)
                        .unwrap_or(offset);
                    (new_content, offset, Some(range))
                } else {
                    (content, offset, None)
                }
            };
            id.update_state(TextInputState::Content {
                text: content,
                offset,
                preedit_range,
            });
        });
    }

    {
        create_effect(move |_| {
            let focus = is_focused.get();
            id.update_state(TextInputState::Focus(focus));
        });

        let editor = editor.clone();
        let ime_allowed = editor.ime_allowed;
        create_effect(move |_| {
            let focus = is_focused.get();
            if focus {
                if !ime_allowed.get_untracked() {
                    ime_allowed.set(true);
                    set_ime_allowed(true);
                }
                let cursor_line = cursor_line.get();

                let window_origin = window_origin.get();
                let viewport = editor.viewport.get();
                let origin = window_origin
                    + Vec2::new(
                        cursor_line.p1.x - viewport.x0,
                        cursor_line.p1.y - viewport.y0,
                    );
                set_ime_cursor_area(origin, Size::new(800.0, 600.0));
            }
        });
    }

    let common_keyboard_focus = e_data.common.keyboard_focus;

    let text_height = Rc::new(Cell::new(0.0f32));
    let laid_out = Rc::new(Cell::new((Size::ZERO, Rect::ZERO)));
    {
        let text_height = text_height.clone();
        let laid_out = laid_out.clone();
        set_measure(
            id,
            move |known, _| taffy::Size {
                width: known.width.unwrap_or(0.0),
                height: known.height.unwrap_or(text_height.get()),
            },
            move |size, content| laid_out.set((size, content)),
        );
    }

    let ed1 = editor.clone();
    let ed2 = editor.clone();
    TextInput {
        id,
        config,
        offset: 0,
        preedit_range: None,
        layout_rect: Rect::ZERO,
        text_box: None,
        content: "".to_string(),
        focus: false,
        text_height,
        laid_out,
        applied_layout: (Size::ZERO, Rect::ZERO),
        dragging: false,
        text_layout: create_rw_signal(None),
        text_rect: Rect::ZERO,
        text_viewport: Rect::ZERO,
        cursor_line,
        placeholder: "".to_string(),
        placeholder_text_layout: None,
        editor: e_data.clone(),
        cursor_pos: Point::ZERO,
        on_cursor_pos: None,
        hide_cursor: editor.cursor_info.hidden,
        style: Default::default(),
    }
    .style(move |s| {
        editor_style(config, doc, s)
            .cursor(CursorStyle::Text)
            .padding_horiz(10.0)
            .padding_vert(6.0)
    })
    .on_event_stop(VisualChangedListener, move |_, e| {
        let pos = e.visual_window_origin();
        window_origin.set(pos);
    })
    .on_event_stop(listener::FocusGained, move |_, _| {
        keyboard_focus.set(true);
        common_keyboard_focus.set(Some(id));
    })
    .on_event_stop(listener::FocusLost, move |_, _| {
        keyboard_focus.set(false);
        if common_keyboard_focus.get_untracked() == Some(id) {
            common_keyboard_focus.set(None);
        }
    })
    .on_event(listener::KeyDown, move |cx, key_event| {
        let keypress = keypress.get_untracked();
        let key_focus = key_focus
            .as_ref()
            .map(|k| k as &dyn KeyPressFocus)
            .unwrap_or(&e_data);
        if keypress.key_down(key_event, key_focus).handled {
            cx.prevent_default();
            EventPropagation::Stop
        } else {
            EventPropagation::Continue
        }
    })
    .on_event(listener::ImePreedit, move |_, event| {
        if !is_focused.get_untracked() {
            return EventPropagation::Continue;
        }

        if let ImeEvent::Preedit {
            text,
            cursor: ime_cursor,
        } = event
        {
            if text.is_empty() {
                ed1.clear_preedit();
            } else {
                let offset = cursor.with_untracked(|c| c.offset());
                ed1.set_preedit(text.clone(), ime_cursor.to_owned(), offset);
            }
        }
        EventPropagation::Stop
    })
    .on_event(listener::ImeCommit, move |_, event| {
        if !is_focused.get_untracked() {
            return EventPropagation::Continue;
        }

        ed2.clear_preedit();
        ed2.receive_char(event.as_str());
        EventPropagation::Stop
    })
}

enum TextInputState {
    Content {
        text: String,
        offset: usize,
        preedit_range: Option<(usize, usize)>,
    },
    Focus(bool),
    Placeholder(String),
}

pub struct TextInput {
    id: ViewId,
    content: String,
    offset: usize,
    preedit_range: Option<(usize, usize)>,
    editor: EditorData,
    focus: bool,
    /// The text's height, read by the measure.
    text_height: Rc<Cell<f32>>,
    /// The view's size and content box from the last layout.
    laid_out: Rc<Cell<(Size, Rect)>>,
    /// The layout `sync_layout` last applied.
    applied_layout: (Size, Rect),
    /// Whether a primary press that started here is still down.
    dragging: bool,
    text_layout: RwSignal<Option<TextLayout>>,
    text_rect: Rect,
    text_viewport: Rect,
    layout_rect: Rect,
    /// The box the inherited text box edge trims the text to; the layout stays untrimmed
    /// so the caret and selection keep the line box.
    text_box: Option<(f64, f64)>,
    cursor_line: RwSignal<Line>,
    placeholder: String,
    placeholder_text_layout: Option<TextLayout>,
    cursor_pos: Point,
    on_cursor_pos: Option<Box<dyn Fn(Point)>>,
    hide_cursor: RwSignal<bool>,
    config: ReadSignal<Arc<LapceConfig>>,
    style: Extractor,
}

impl TextInput {
    pub fn placeholder(self, placeholder: impl Fn() -> String + 'static) -> Self {
        let id = self.id;
        create_effect(move |_| {
            let placeholder = placeholder();
            id.update_state(TextInputState::Placeholder(placeholder));
        });
        self
    }

    pub fn on_cursor_pos(mut self, cursor_pos: impl Fn(Point) + 'static) -> Self {
        self.on_cursor_pos = Some(Box::new(cursor_pos));
        self
    }

    pub fn editor(&self) -> EditorData {
        self.editor.clone()
    }

    pub fn doc_signal(&self) -> DocSignal {
        self.editor.doc_signal()
    }

    pub fn doc(&self) -> Rc<Doc> {
        self.editor.doc()
    }

    pub fn cursor(&self) -> RwSignal<Cursor> {
        self.editor.cursor()
    }

    fn set_text_layout(&mut self) {
        let mut text_layout = TextLayout::new();
        let mut attrs = Attrs::new()
            .color(self.style.color().unwrap_or(Color::BLACK))
            .font_size(self.style.font_size() as f32)
            .line_height(self.style.line_height());
        if let Some(font_style) = self.style.font_style() {
            attrs = attrs.font_style(font_style);
        }
        let font_family = self.style.font_family().as_ref().map(|font_family| {
            let family: Vec<FamilyOwned> =
                FamilyOwned::parse_list(font_family).collect();
            family
        });
        if let Some(font_family) = font_family.as_ref() {
            attrs = attrs.family(font_family);
        }
        if let Some(font_weight) = self.style.font_weight() {
            attrs = attrs.weight(font_weight);
        }
        text_layout.set_text(
            if self.content.is_empty() {
                " "
            } else {
                self.content.as_str()
            },
            AttrsList::new(attrs.clone()),
            None,
        );
        self.text_height.set(text_layout.size().height as f32);
        let text_box = trimmed_box(&mut text_layout, self.style.text_box_edge());
        if text_box != self.text_box {
            self.text_box = text_box;
            self.applied_layout = (Size::ZERO, Rect::ZERO);
        }
        self.text_layout.set(Some(text_layout));

        let mut placeholder_text_layout = TextLayout::new();
        attrs = attrs.color(
            self.style
                .color()
                .unwrap_or(Color::BLACK)
                .multiply_alpha(0.5),
        );
        placeholder_text_layout.set_text(
            &self.placeholder,
            AttrsList::new(attrs),
            None,
        );
        self.placeholder_text_layout = Some(placeholder_text_layout);
    }

    fn hit_index(&self, point: Point) -> usize {
        self.text_layout.with_untracked(|text_layout| {
            if let Some(text_layout) = text_layout.as_ref() {
                let padding_left = self.layout_rect.x0;
                text_layout
                    .hit_test(Point::new(point.x - padding_left, 0.0))
                    .map(|cursor| text_layout.cursor_to_byte_index(&cursor))
                    .unwrap_or(0)
                    .min(self.content.len())
            } else {
                0
            }
        })
    }

    /// The caret's top and bottom at `offset`, in text coordinates.
    fn caret_line(text_layout: &TextLayout, offset: usize) -> Line {
        let point = text_layout.cursor_point(offset, Affinity::Downstream);
        let (ascent, descent) = text_layout
            .line_metrics_at(offset, Affinity::Downstream)
            .map(|m| (m.ascent as f64, m.descent as f64))
            .unwrap_or((0.0, 0.0));
        Line::new(
            Point::new(point.x, point.y - ascent),
            Point::new(point.x, point.y + descent),
        )
    }

    /// Applies the last layout and keeps the caret in view.
    fn sync_layout(&mut self) {
        if self
            .text_layout
            .with_untracked(|text_layout| text_layout.is_none())
            || self.placeholder_text_layout.is_none()
        {
            self.set_text_layout();
        }

        let offset = self.cursor().with_untracked(|c| c.offset());
        let caret = self.text_layout.with_untracked(|text_layout| {
            Self::caret_line(text_layout.as_ref().unwrap(), offset)
        });
        let caret_top = caret.p0;
        let caret_baseline = Point::new(
            caret.p0.x,
            self.text_layout.with_untracked(|text_layout| {
                text_layout
                    .as_ref()
                    .unwrap()
                    .cursor_point(offset, Affinity::Downstream)
                    .y
            }),
        );
        if caret_baseline != self.cursor_pos {
            self.cursor_pos = caret_baseline;
            self.ensure_cursor_visible();
        }

        let laid_out = self.laid_out.get();
        if laid_out != self.applied_layout {
            self.applied_layout = laid_out;
            let (size, content) = laid_out;
            self.text_rect = Rect::new(content.x0, 0.0, content.x1, size.height);
            let top = self.text_box.map_or(0.0, |text_box| {
                centred_line_box_top(text_box, content.height())
            });
            self.layout_rect = size
                .to_rect()
                .with_origin(content.origin() + Vec2::new(0.0, top));
            self.clamp_text_viewport(self.text_viewport);
        }

        let shift = self.layout_rect.origin().to_vec2()
            - self.text_viewport.origin().to_vec2();
        let cursor_line = Line::new(
            caret_top + shift,
            Point::new(caret.p1.x, caret.p1.y) + shift,
        );
        if self.cursor_line.get_untracked() != cursor_line {
            self.cursor_line.set(cursor_line);
        }
    }

    fn clamp_text_viewport(&mut self, text_viewport: Rect) {
        let text_rect = self.text_rect;
        let actual_size = text_rect.size();
        let width = text_rect.width();
        let height = text_rect.height();
        let child_size = self
            .text_layout
            .with_untracked(|text_layout| text_layout.as_ref().unwrap().size());

        let mut text_viewport = text_viewport;
        if width >= child_size.width {
            text_viewport.x0 = 0.0;
        } else if text_viewport.x0 > child_size.width - width {
            text_viewport.x0 = child_size.width - width;
        } else if text_viewport.x0 < 0.0 {
            text_viewport.x0 = 0.0;
        }

        if height >= child_size.height {
            text_viewport.y0 = 0.0;
        } else if text_viewport.y0 > child_size.height - height {
            text_viewport.y0 = child_size.height - height;
        } else if text_viewport.y0 < 0.0 {
            text_viewport.y0 = 0.0;
        }

        let text_viewport = text_viewport.with_size(actual_size);
        if text_viewport != self.text_viewport {
            self.text_viewport = text_viewport;
            self.id.request_paint();
        }
    }

    fn ensure_cursor_visible(&mut self) {
        fn closest_on_axis(val: f64, min: f64, max: f64) -> f64 {
            assert!(min <= max);
            if val > min && val < max {
                0.0
            } else if val <= min {
                val - min
            } else {
                val - max
            }
        }

        let rect = Rect::ZERO.with_origin(self.cursor_pos).inflate(10.0, 0.0);
        // clamp the target region size to our own size.
        // this means we will show the portion of the target region that
        // includes the origin.
        let target_size = Size::new(
            rect.width().min(self.text_viewport.width()),
            rect.height().min(self.text_viewport.height()),
        );
        let rect = rect.with_size(target_size);

        let x0 = closest_on_axis(
            rect.min_x(),
            self.text_viewport.min_x(),
            self.text_viewport.max_x(),
        );
        let x1 = closest_on_axis(
            rect.max_x(),
            self.text_viewport.min_x(),
            self.text_viewport.max_x(),
        );
        let y0 = closest_on_axis(
            rect.min_y(),
            self.text_viewport.min_y(),
            self.text_viewport.max_y(),
        );
        let y1 = closest_on_axis(
            rect.max_y(),
            self.text_viewport.min_y(),
            self.text_viewport.max_y(),
        );

        let delta_x = if x0.abs() > x1.abs() { x0 } else { x1 };
        let delta_y = if y0.abs() > y1.abs() { y0 } else { y1 };
        let new_origin = self.text_viewport.origin() + Vec2::new(delta_x, delta_y);
        self.clamp_text_viewport(self.text_viewport.with_origin(new_origin));
    }
}

impl View for TextInput {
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
                TextInputState::Content {
                    text,
                    offset,
                    preedit_range,
                } => {
                    self.content = text;
                    self.offset = offset;
                    self.preedit_range = preedit_range;
                    self.set_text_layout();
                }
                TextInputState::Focus(focus) => {
                    self.focus = focus;
                }
                TextInputState::Placeholder(placeholder) => {
                    self.placeholder = placeholder;
                    self.set_text_layout();
                }
            }
            self.id.request_layout();
        }
    }

    fn style_pass(&mut self, cx: &mut floem::context::StyleCx<'_>) {
        if self.style.read(cx) {
            self.set_text_layout();
            self.id.request_layout();
        }
    }

    fn event_capture(&mut self, cx: &mut EventCx) -> EventPropagation {
        self.sync_layout();
        let text_offset = self.text_viewport.origin().to_vec2();
        let event = cx.event.clone();
        match &event {
            Event::Pointer(PointerEvent::Down(pointer)) => {
                let pos = pointer.state.logical_point() + text_offset;
                let offset = self.hit_index(pos);
                self.cursor().update(|cursor| {
                    let affinity = cursor.affinity();
                    cursor.set_insert(Selection::caret(offset, affinity));
                });
                let primary = pointer.button == Some(PointerButton::Primary);
                if primary && pointer.state.count == 2 {
                    let (start, end) = self
                        .doc()
                        .buffer
                        .with_untracked(|buffer| buffer.select_word(offset));
                    self.cursor().update(|cursor| {
                        cursor.set_insert(Selection::region(
                            start,
                            end,
                            CursorAffinity::Backward,
                        ));
                    });
                } else if primary && pointer.state.count == 3 {
                    self.cursor().update(|cursor| {
                        cursor.set_insert(Selection::region(
                            0,
                            self.content.len(),
                            CursorAffinity::Backward,
                        ));
                    });
                }
                self.dragging = true;
                if let Some(pointer_id) = pointer.pointer.pointer_id {
                    cx.request_pointer_capture(pointer_id);
                }
            }
            Event::Pointer(PointerEvent::Move(pointer)) => {
                if self.dragging {
                    let pos = pointer.current.logical_point() + text_offset;
                    let offset = self.hit_index(pos);
                    self.cursor().update(|cursor| {
                        let affinity = cursor.affinity();
                        cursor.set_offset(offset, affinity, true, false);
                    });
                }
            }
            Event::Pointer(PointerEvent::Up(_) | PointerEvent::Cancel(_)) => {
                self.dragging = false;
            }
            Event::Pointer(PointerEvent::Scroll(pointer_event)) => {
                let delta = crate::pointer::wheel_delta(pointer_event);
                let delta = if delta.x == 0.0 && delta.y != 0.0 {
                    Vec2::new(delta.y, delta.x)
                } else {
                    delta
                };
                self.clamp_text_viewport(self.text_viewport + delta);
                return EventPropagation::Continue;
            }
            _ => {}
        }
        EventPropagation::Continue
    }

    fn paint(&mut self, cx: &mut floem::context::PaintCx) {
        self.sync_layout();
        let is_focused = cx.window_state.is_focused(self.id);
        cx.clip(&self.text_rect.inflate(1.0, 0.0));
        let point =
            self.layout_rect.origin() - self.text_viewport.origin().to_vec2();

        self.text_layout.with_untracked(|text_layout| {
            let text_layout = text_layout.as_ref().unwrap();
            let height = text_layout.size().height;
            let config = self.config.get_untracked();

            let cursor = self.cursor().get_untracked();

            if let CursorMode::Insert(selection) = &cursor.mode {
                for region in selection.regions() {
                    if !region.is_caret() {
                        let min = text_layout
                            .cursor_point(region.min(), Affinity::Downstream)
                            .x;
                        let max = text_layout
                            .cursor_point(region.max(), Affinity::Downstream)
                            .x;
                        cx.fill(
                            &Rect::ZERO
                                .with_size(Size::new(max - min, height))
                                .with_origin(Point::new(min + point.x, point.y)),
                            config.color(LapceColor::EDITOR_SELECTION),
                            0.0,
                        );
                    }
                }
            }

            if !self.content.is_empty() {
                text_layout.draw(cx, point);
            } else if !self.placeholder.is_empty() {
                self.placeholder_text_layout
                    .as_ref()
                    .unwrap()
                    .draw(cx, point);
            }

            if let Some((start, end)) = self.preedit_range {
                let shift = self.layout_rect.origin().to_vec2()
                    - self.text_viewport.origin().to_vec2();
                let start_line = Self::caret_line(text_layout, start);
                let end_line = Self::caret_line(text_layout, end);
                let line = Line::new(start_line.p1 + shift, end_line.p1 + shift);
                cx.stroke(
                    &line,
                    config.color(LapceColor::EDITOR_FOREGROUND),
                    &Stroke::new(1.0),
                );
            }

            if !self.hide_cursor.get_untracked() && (self.focus || is_focused) {
                cx.clear_clip();
                cx.clip(&self.text_rect.inflate(2.0, 2.0));

                let shift = self.layout_rect.origin().to_vec2()
                    - self.text_viewport.origin().to_vec2();
                let caret = Self::caret_line(text_layout, self.offset);
                let line = Line::new(caret.p0 + shift, caret.p1 + shift);

                cx.stroke(
                    &line,
                    self.config.get_untracked().color(LapceColor::EDITOR_CARET),
                    &Stroke::new(2.0),
                );
            }

            cx.clear_clip();
        });
    }
}

#[cfg(test)]
mod tests {
    use floem::text::{
        Affinity, Attrs, AttrsList, FONT_CONTEXT, FamilyOwned, LineHeightValue,
        TextBoxEdge, TextLayout,
    };

    use super::{TextInput, centred_line_box_top, trimmed_box};

    // DejaVu Sans Mono: 2048 units per em, ascent 1901 and descent 483. At 20 px the
    // glyphs reach 18.56 above the baseline and 4.72 below it; a 30 px line adds 3.36
    // of leading above them.
    const DEJAVU_SANS_MONO: &[u8] =
        include_bytes!("../../extra/fonts/DejaVu/DejaVuSansMono.ttf");
    const ASCENT: f64 = 1901.0 * 20.0 / 2048.0;
    const DESCENT: f64 = 483.0 * 20.0 / 2048.0;

    #[test]
    fn the_caret_spans_the_glyphs_from_ascent_to_descent() {
        FONT_CONTEXT
            .lock()
            .collection
            .register_fonts(DEJAVU_SANS_MONO.to_vec().into(), None);
        let family = [FamilyOwned::Name("DejaVu Sans Mono".to_string())];
        let attrs = Attrs::new()
            .family(&family)
            .font_size(20.0)
            .line_height(LineHeightValue::Pt(30.0));
        let layout =
            TextLayout::new_with_text("let x = 1;", AttrsList::new(attrs), None);
        let point = layout.cursor_point(4, Affinity::Downstream);
        let caret = TextInput::caret_line(&layout, 4);
        assert_eq!(
            (caret.p0.x, caret.p1.x),
            (point.x, point.x),
            "the caret's x"
        );
        assert!(
            (caret.p0.y - (point.y - ASCENT)).abs() <= 0.5
                && (caret.p1.y - (point.y + DESCENT)).abs() <= 0.5,
            "the caret spans {} to {} about the baseline {}",
            caret.p0.y,
            caret.p1.y,
            point.y
        );
    }

    fn dejavu_layout(text: &str) -> TextLayout {
        FONT_CONTEXT
            .lock()
            .collection
            .register_fonts(DEJAVU_SANS_MONO.to_vec().into(), None);
        let family = [FamilyOwned::Name("DejaVu Sans Mono".to_string())];
        let attrs = Attrs::new()
            .family(&family)
            .font_size(20.0)
            .line_height(LineHeightValue::Pt(30.0));
        TextLayout::new_with_text(text, AttrsList::new(attrs), None)
    }

    #[test]
    fn a_cap_trimmed_input_centres_its_capitals_in_its_line_box() {
        let mut layout = dejavu_layout("Hello");
        let baseline = layout.cursor_point(0, Affinity::Downstream).y;
        let cap =
            f64::from(layout.visual_line_metrics(0).expect("a line").cap_height);
        let text_box = trimmed_box(&mut layout, TextBoxEdge::Cap).expect("trimmed");
        assert_eq!(
            layout.text_box_edge(),
            TextBoxEdge::LineBox,
            "the layout is left untrimmed"
        );
        let drawn = centred_line_box_top(text_box, 30.0) + baseline;
        let (above, below) = (drawn - cap, 30.0 - drawn);
        assert!(
            (above - below).abs() <= 1.0,
            "capitals {above} below the top, the baseline {below} above the bottom"
        );
        assert_eq!(
            trimmed_box(&mut layout, TextBoxEdge::LineBox),
            None,
            "the line box is not trimmed"
        );
    }
}
