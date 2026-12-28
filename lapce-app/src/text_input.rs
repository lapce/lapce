use std::{cell::Cell, rc::Rc, sync::Arc};

use floem::{
    Renderer, View, ViewId,
    context::EventCx,
    event::{Event, EventPropagation, ImeEvent, listener},
    kurbo::Stroke,
    peniko::{
        Color,
        kurbo::{Line, Point, Rect, Size, Vec2},
    },
    prop_extractor,
    reactive::{
        Effect, Memo, ReadSignal, RwSignal, Scope, SignalGet, SignalUpdate,
        SignalWith,
    },
    style::{
        CursorStyle, FontFamily, FontSize, FontStyle, FontWeight, LineHeight,
        PropExtractorExt, TextCenterEdgeProp, TextColor,
    },
    taffy,
    text::{Affinity, Attrs, AttrsList, FamilyOwned, TextBoxEdge, TextLayout},
    ui_events::keyboard::{Key, KeyboardEvent, Modifiers, NamedKey},
    ui_events::pointer::{PointerButton, PointerEvent},
    views::Decorators,
    window::Window,
};
use floem_rope::Rope;
use lapce_core::{
    buffer::rope_text::RopeText,
    command::EditCommand,
    cursor::{Cursor, CursorAffinity, CursorMode},
    selection::Selection,
};

use crate::{
    command::{CommandKind, LapceCommand},
    config::{LapceConfig, color::LapceColor},
    doc::Doc,
    editor::{DocSignal, EditorData, view::editor_style},
    focus_target::{FocusTarget, FocusedField, navigable},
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
        text_center_edge: TextCenterEdgeProp,
    }
}

/// Builder for creating a [`TextInput`] easily.
pub struct TextInputBuilder {
    is_focused: Option<Memo<bool>>,
    // TODO: it'd be nice to not need to box this
    key_focus: Option<Rc<dyn KeyPressFocus>>,
    value: Option<Rope>,
    keyboard_focus: RwSignal<bool>,
    routed: Option<Option<FocusTarget>>,
    tab: TabKey,
}

/// What Tab and Shift+Tab do in a single-line input.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TabKey {
    /// floem moves focus to the next or previous navigable control.
    Navigates,
    /// Nothing: no tab is inserted and focus stays.
    Ignored,
    /// Lapce's keymaps decide, as for the find and replace inputs.
    Keymap,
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
            keyboard_focus: RwSignal::new(false),
            routed: None,
            tab: TabKey::Navigates,
        }
    }

    /// Tab and Shift+Tab do nothing here, rather than move focus.
    pub fn tab_does_nothing(mut self) -> Self {
        self.tab = TabKey::Ignored;
        self
    }

    /// Tab and Shift+Tab go to Lapce's keymaps, and move focus where those have nothing for them.
    pub fn tab_by_keymap(mut self) -> Self {
        self.tab = TabKey::Keymap;
        self
    }

    pub fn is_focused(mut self, is_focused: impl Fn() -> bool + 'static) -> Self {
        let keyboard_focus = self.keyboard_focus;
        self.is_focused =
            Some(Memo::new(move |_| is_focused() || keyboard_focus.get()));
        self
    }

    /// Initialize with a specific value.  
    /// If this is set it will apply the value via reloading the editor's doc as pristine.
    pub fn value(mut self, value: impl Into<Rope>) -> Self {
        self.value = Some(value.into());
        self
    }

    /// An input Lapce sends keys and input method text to from the window, by its own focus.
    /// floem's focus follows Lapce's onto it, while its key, input method and focus events are
    /// left to the window.
    pub fn routed(mut self) -> Self {
        self.routed = Some(None);
        self
    }

    /// As [`Self::routed`], with floem's focus following Lapce's onto it as `target` rather than
    /// as its editor.
    pub fn routed_as(mut self, target: FocusTarget) -> Self {
        self.routed = Some(Some(target));
        self
    }

    pub fn key_focus(mut self, key_focus: impl KeyPressFocus + 'static) -> Self {
        self.key_focus = Some(Rc::new(key_focus));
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
            Memo::new(move |_| keyboard_focus.get())
        };

        if let Some(value) = self.value {
            editor.doc().reload(value, true);
        }

        text_input_full(
            editor,
            self.key_focus,
            is_focused,
            keyboard_focus,
            self.routed,
            self.tab,
        )
    }
}

/// Create a basic single line text input  
/// `e_data` is the editor data that this input is associated with.  
/// `supplied_editor`
/// `key_focus` is what receives the keydown events, leave as `None` to default to editor.  
/// `is_focused` is a function that returns if the input is focused, used for certain events.
fn text_input_full(
    e_data: EditorData,
    key_focus: Option<Rc<dyn KeyPressFocus>>,
    is_focused: Memo<bool>,
    keyboard_focus: RwSignal<bool>,
    routed: Option<Option<FocusTarget>>,
    tab: TabKey,
) -> TextInput {
    let id = ViewId::new();

    let doc = e_data.doc_signal();
    let cursor = e_data.cursor();
    let config = e_data.common.config;
    let keypress = e_data.common.keypress;
    let window_origin = RwSignal::new(Point::ZERO);
    let cursor_line = RwSignal::new(Line::new(Point::ZERO, Point::ZERO));
    let local_editor = e_data.clone();
    let editor = local_editor.editor.clone();

    {
        let doc = doc.get();
        Effect::new(move |_| {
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
        Effect::new(move |_| {
            let focus = is_focused.get();
            id.update_state(TextInputState::Focus(focus));
        });

        let editor = editor.clone();
        let ime_allowed = editor.ime_allowed;
        Effect::new(move |_| {
            let focus = is_focused.get();
            if focus {
                if !ime_allowed.get_untracked() {
                    ime_allowed.set(true);
                    Window::current().set_ime_allowed(true);
                }
                let cursor_line = cursor_line.get();

                let window_origin = window_origin.get();
                let viewport = editor.viewport.get();
                let area = Rect::from_points(cursor_line.p0, cursor_line.p1)
                    - viewport.origin().to_vec2()
                    + window_origin.to_vec2();
                Window::current().set_ime_cursor_area(area.origin(), area.size());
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
    let editor_id = e_data.id();
    let focus_targets = e_data.common.focus_targets;
    let input = TextInput {
        id,
        config,
        offset: 0,
        preedit_range: None,
        layout_rect: Rect::ZERO,
        content: "".to_string(),
        focus: false,
        text_height,
        laid_out,
        applied_layout: (Size::ZERO, Rect::ZERO),
        drag: None,
        text_layout: RwSignal::new(None),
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
    .on_event_stop(floem::event::listener::VisualChanged, move |_, e| {
        let pos = e.visual_window_origin();
        window_origin.set(pos);
    });

    if let Some(target) = routed {
        let target = target.unwrap_or(FocusTarget::Editor(editor_id));
        focus_targets.register(target.clone(), id);
        return input
            .on_event(listener::KeyDown, move |cx, key_event| {
                tab_key(tab, cx, key_event).unwrap_or(EventPropagation::Continue)
            })
            .on_cleanup(move || focus_targets.unregister(&target, id))
            .style(move |s| match tab {
                TabKey::Keymap => s.keyboard_navigable(),
                TabKey::Navigates | TabKey::Ignored => s.focusable(),
            });
    }

    focus_targets.register_input(id);
    let key_focus = key_focus.unwrap_or_else(|| Rc::new(e_data));
    let edit: Rc<dyn Fn(EditCommand)> = {
        let key_focus = key_focus.clone();
        Rc::new(move |command| {
            let command = LapceCommand {
                kind: CommandKind::Edit(command),
                data: None,
            };
            key_focus.run_command(&command, None, Modifiers::empty());
        })
    };
    input
        .on_cleanup(move || {
            focus_targets.unregister_input(id);
            FocusedField::leave(common_keyboard_focus, id);
        })
        .style(move |s| navigable(s, &config.get()))
        .on_event_stop(listener::FocusGained, move |_, _| {
            keyboard_focus.set(true);
            common_keyboard_focus.set(Some(FocusedField::new(id, edit.clone())));
        })
        .on_event_stop(listener::FocusLost, move |_, _| {
            keyboard_focus.set(false);
            FocusedField::leave(common_keyboard_focus, id);
        })
        .on_event(listener::KeyDown, move |cx, key_event| {
            if let Some(propagation) = tab_key(tab, cx, key_event) {
                return propagation;
            }
            let keypress = keypress.get_untracked();
            if keypress.key_down(key_event, &*key_focus).handled {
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

/// Handles Tab and Shift+Tab as `tab` says, or gives `None` for any other key and for
/// [`TabKey::Keymap`].
fn tab_key(
    tab: TabKey,
    cx: &mut EventCx,
    key_event: &KeyboardEvent,
) -> Option<EventPropagation> {
    let is_tab = key_event.key == Key::Named(NamedKey::Tab)
        && (key_event.modifiers - Modifiers::SHIFT).is_empty();
    match tab {
        _ if !is_tab => None,
        TabKey::Keymap => None,
        TabKey::Navigates => Some(EventPropagation::Stop),
        TabKey::Ignored => {
            cx.prevent_default();
            Some(EventPropagation::Stop)
        }
    }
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

/// What the press of a drag selected, which a move does not make smaller.
#[derive(Clone, Copy)]
struct Drag {
    start: usize,
    end: usize,
    by_words: bool,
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
    drag: Option<Drag>,
    text_layout: RwSignal<Option<TextLayout>>,
    text_rect: Rect,
    text_viewport: Rect,
    layout_rect: Rect,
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
        Effect::new(move |_| {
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

    /// `text` laid out in `attrs` with its lines centred on `center_edge`.
    fn shaped(text: &str, attrs: Attrs, center_edge: TextBoxEdge) -> TextLayout {
        let mut text_layout = TextLayout::new();
        text_layout.set_text_center_edge(center_edge);
        text_layout.set_text(text, AttrsList::new(attrs), None);
        text_layout
    }

    fn set_text_layout(&mut self) {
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
        let center_edge = self.style.text_center_edge();
        let text_layout = Self::shaped(
            if self.content.is_empty() {
                " "
            } else {
                self.content.as_str()
            },
            attrs.clone(),
            center_edge,
        );
        self.text_height.set(text_layout.size().height as f32);
        self.text_layout.set(Some(text_layout));

        attrs = attrs.color(
            self.style
                .color()
                .unwrap_or(Color::BLACK)
                .multiply_alpha(0.5),
        );
        self.placeholder_text_layout =
            Some(Self::shaped(&self.placeholder, attrs, center_edge));
    }

    fn word_at(&self, offset: usize) -> (usize, usize) {
        self.doc()
            .buffer
            .with_untracked(|buffer| buffer.select_word(offset))
    }

    /// Selects from `from` to `to`, where the caret is.
    fn select(&self, from: usize, to: usize) {
        self.cursor().update(|cursor| {
            let affinity = if from == to {
                cursor.affinity()
            } else {
                CursorAffinity::Backward
            };
            cursor.set_insert(Selection::region(from, to, affinity));
        });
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
            self.layout_rect = size.to_rect().with_origin(content.origin());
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

    fn semantics(&self, node: &mut floem::accesskit::Node) {
        node.set_role(floem::accesskit::Role::TextInput);
        if !self.placeholder.is_empty() {
            node.set_label(self.placeholder.clone());
        }
        node.set_value(self.content.clone());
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
            self.id.request_paint();
        }
    }

    fn style_pass(&mut self, cx: &mut floem::context::StyleCx<'_>) {
        if self.style.read(cx) {
            self.set_text_layout();
            self.id.request_layout();
            self.id.request_paint();
        }
    }

    fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
        self.sync_layout();
        let text_offset = self.text_viewport.origin().to_vec2();
        let event = cx.event.clone();
        match &event {
            Event::Pointer(PointerEvent::Down(pointer)) => {
                let pos = pointer.state.logical_point() + text_offset;
                let offset = self.hit_index(pos);
                let primary = pointer.button == Some(PointerButton::Primary);
                let drag = match pointer.state.count {
                    2 if primary => {
                        let (start, end) = self.word_at(offset);
                        Drag {
                            start,
                            end,
                            by_words: true,
                        }
                    }
                    3 if primary => Drag {
                        start: 0,
                        end: self.content.len(),
                        by_words: false,
                    },
                    _ => Drag {
                        start: offset,
                        end: offset,
                        by_words: false,
                    },
                };
                self.drag = Some(drag);
                self.select(drag.start, drag.end);
                if let Some(pointer_id) = pointer.pointer.pointer_id {
                    cx.request_pointer_capture(pointer_id);
                }
            }
            Event::Pointer(PointerEvent::Move(pointer)) => {
                if let Some(drag) = self.drag {
                    let pos = pointer.current.logical_point() + text_offset;
                    let offset = self.hit_index(pos);
                    if offset < drag.start {
                        let to = if drag.by_words {
                            self.word_at(offset).0
                        } else {
                            offset
                        };
                        self.select(drag.end, to);
                    } else if offset > drag.end {
                        let to = if drag.by_words {
                            let last = self.doc().buffer.with_untracked(|buffer| {
                                buffer.prev_grapheme_offset(offset, 1, drag.end)
                            });
                            self.word_at(last).1
                        } else {
                            offset
                        };
                        self.select(drag.start, to);
                    } else {
                        self.select(drag.start, drag.end);
                    }
                }
            }
            Event::Pointer(PointerEvent::Up(_) | PointerEvent::Cancel(_)) => {
                self.drag = None;
            }
            Event::PointerWheel(event) => {
                let delta = event.scroll_delta(None, None);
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

    use super::TextInput;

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

    #[test]
    fn under_a_cap_centre_edge_the_baseline_and_caret_move_by_the_shift() {
        // At 40 px DejaVu Sans Mono's capitals sit 0.73 px below its line box's centre,
        // which rounds to a 1 px shift.
        FONT_CONTEXT
            .lock()
            .collection
            .register_fonts(DEJAVU_SANS_MONO.to_vec().into(), None);
        let family = [FamilyOwned::Name("DejaVu Sans Mono".to_string())];
        let attrs = Attrs::new()
            .family(&family)
            .font_size(40.0)
            .line_height(LineHeightValue::Pt(60.0));
        let plain = TextInput::shaped("Hello", attrs.clone(), TextBoxEdge::LineBox);
        let centred = TextInput::shaped("Hello", attrs, TextBoxEdge::Cap);
        let baseline =
            |l: &TextLayout| f64::from(l.visual_line_y(0).expect("a line"));
        let shift = baseline(&centred) - baseline(&plain);
        assert_eq!(shift.abs(), 1.0, "the baseline moves by {shift}");
        let (caret, plain_caret) = (
            TextInput::caret_line(&centred, 1),
            TextInput::caret_line(&plain, 1),
        );
        assert_eq!(
            (caret.p0.y - plain_caret.p0.y, caret.p1.y - plain_caret.p1.y),
            (shift, shift),
            "the caret moves with the baseline"
        );
        assert_eq!(
            centred.size().height,
            plain.size().height,
            "the input's natural height"
        );
    }
}
