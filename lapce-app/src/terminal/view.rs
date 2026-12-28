use std::{cell::Cell, rc::Rc, sync::Arc, time::Duration};

use alacritty_terminal::{
    grid::{Dimensions, Scroll},
    index::{Column, Line, Side},
    selection::{Selection, SelectionType},
    term::{RenderableContent, cell::Flags, test::TermSize},
};
use floem::{
    Renderer, Timer, View, ViewId,
    context::{EventCx, PaintCx},
    event::{Event, EventPropagation, listener::EventListenerTrait},
    kurbo::Stroke,
    peniko::{
        Color,
        kurbo::{Point, Rect, Size},
    },
    prelude::SignalTrack,
    reactive::{Effect, ReadSignal, RwSignal, SignalGet, SignalUpdate, SignalWith},
    text::{Attrs, AttrsList, FamilyOwned, FontWeight, TextLayout},
    ui_events::{
        keyboard::Modifiers,
        pointer::{PointerButton, PointerEvent},
    },
    views::{
        Decorators,
        editor::{core::register::Clipboard, text::SystemClipboard},
    },
    window::Window,
};
use lapce_core::mode::Mode;
use lapce_rpc::{proxy::ProxyRpcHandler, terminal::TermId};
use lsp_types::Position;
use parking_lot::RwLock;
use regex::Regex;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::{data::Composed, panel::TerminalPanelData, raw::RawTerminal};
use crate::{
    command::InternalCommand,
    config::{LapceConfig, color::LapceColor},
    debug::RunDebugProcess,
    editor::location::{EditorLocation, EditorPosition},
    focus_target::FocusTarget,
    listener::Listener,
    panel::kind::PanelKind,
    window_tab::Focus,
    workspace::LapceWorkspace,
};

/// How often a drag past the edge scrolls.
const DRAG_SCROLL_INTERVAL: Duration = Duration::from_millis(50);

enum TerminalViewState {
    Config,
    Focus(bool),
    Raw(Arc<RwLock<RawTerminal>>),
    ScrollByDrag,
}

struct TerminalLineContent<'a> {
    y: f64,
    bg: Vec<(usize, usize, Color)>,
    underline: Vec<(usize, usize, Color, f64)>,
    chars: Vec<(char, Attrs<'a>, f64, f64)>,
    cursor: Option<(char, f64)>,
}

pub struct TerminalView {
    id: ViewId,
    term_id: TermId,
    raw: Arc<RwLock<RawTerminal>>,
    mode: ReadSignal<Mode>,
    size: Size,
    is_focused: bool,
    config: ReadSignal<Arc<LapceConfig>>,
    run_config: ReadSignal<Option<RunDebugProcess>>,
    proxy: ProxyRpcHandler,
    launch_error: RwSignal<Option<String>>,
    composed: RwSignal<Option<Composed>>,
    input_method_area: Rc<Cell<Option<Rect>>>,
    internal_command: Listener<InternalCommand>,
    workspace: Arc<LapceWorkspace>,
    hyper_regs: Vec<Regex>,
    /// Where the pointer is while it selects.
    drag: Option<Point>,
    scrolls_by_drag: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn terminal_view(
    term_id: TermId,
    raw: ReadSignal<Arc<RwLock<RawTerminal>>>,
    mode: ReadSignal<Mode>,
    run_config: ReadSignal<Option<RunDebugProcess>>,
    terminal_panel_data: TerminalPanelData,
    launch_error: RwSignal<Option<String>>,
    composed: RwSignal<Option<Composed>>,
    input_method_area: Rc<Cell<Option<Rect>>>,
    internal_command: Listener<InternalCommand>,
    workspace: Arc<LapceWorkspace>,
) -> TerminalView {
    let id = ViewId::new();
    id.register_listener(floem::event::listener::LayoutChanged::listener_key());

    Effect::new(move |_| {
        let raw = raw.get();
        id.update_state(TerminalViewState::Raw(raw));
    });

    Effect::new(move |_| {
        launch_error.track();
        composed.track();
        id.request_paint();
    });

    let config = terminal_panel_data.common.config;
    let focus_targets = terminal_panel_data.common.focus_targets;
    Effect::new(move |_| {
        config.with(|_c| {});
        id.update_state(TerminalViewState::Config);
    });

    let proxy = terminal_panel_data.common.proxy.clone();
    let ime_allowed = terminal_panel_data.common.window_common.ime_allowed;

    Effect::new(move |last| {
        let focus = terminal_panel_data.common.focus.get();

        let mut is_focused = false;
        if let Focus::Panel(PanelKind::Terminal) = focus {
            let tab = terminal_panel_data.active_tab(true);
            if let Some(tab) = tab {
                let terminal = tab.active_terminal(true);
                is_focused = terminal.map(|t| t.term_id) == Some(term_id);
            }
        }

        if last != Some(is_focused) {
            id.update_state(TerminalViewState::Focus(is_focused));
        }

        let takes_text = mode.get() == Mode::Terminal;
        if is_focused && ime_allowed.get_untracked() != takes_text {
            ime_allowed.set(takes_text);
            Window::current().set_ime_allowed(takes_text);
        }
        if !(is_focused && takes_text) && composed.with_untracked(Option::is_some) {
            composed.set(None);
        }

        is_focused
    });

    // for rust
    let reg = regex::Regex::new("[\\w\\\\/-]+\\.(rs)?(toml)?:\\d+(:\\d+)?").unwrap();

    let target = FocusTarget::Terminal(term_id);
    focus_targets.register(target.clone(), id);
    TerminalView {
        id,
        term_id,
        raw: raw.get_untracked(),
        mode,
        config,
        proxy,
        run_config,
        size: Size::ZERO,
        is_focused: false,
        launch_error,
        composed,
        input_method_area,
        internal_command,
        workspace,
        hyper_regs: vec![reg],
        drag: None,
        scrolls_by_drag: false,
    }
    .on_cleanup(move || focus_targets.unregister(&target, id))
    .style(|s| s.focusable())
}

/// Whether a click with these modifiers opens the file named there, as in the editor.
fn opens_a_file(modifiers: Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        modifiers.meta()
    } else {
        modifiers.ctrl()
    }
}

impl TerminalView {
    fn resize(&mut self, size: Size) {
        if size.is_zero_area() || size == self.size {
            return;
        }
        self.size = size;
        let (width, height) = self.terminal_size();
        let term_size = TermSize::new(width, height);
        self.raw.write().term.resize(term_size);
        self.proxy.terminal_resize(self.term_id, width, height);
    }

    fn char_size(&self) -> Size {
        let config = self.config.get_untracked();
        let font_family = config.terminal_font_family();
        let font_size = config.terminal_font_size();
        let family: Vec<FamilyOwned> =
            FamilyOwned::parse_list(font_family).collect();
        let attrs = Attrs::new().family(&family).font_size(font_size as f32);
        let attrs_list = AttrsList::new(attrs);
        let mut text_layout = TextLayout::new();
        text_layout.set_text("W", attrs_list, None);
        text_layout.size()
    }

    fn terminal_size(&self) -> (usize, usize) {
        let config = self.config.get_untracked();
        let line_height = config.terminal_line_height() as f64;
        let char_width = self.char_size().width;
        let width = (self.size.width / char_width).floor() as usize;
        let height = (self.size.height / line_height).floor() as usize;
        (width.max(1), height.max(1))
    }

    fn click(&self, pos: Point) -> Option<()> {
        // Before the lock: a second read of it waits for a write that waits for the first.
        let (position, _) = self.cell_at(pos);
        let raw = self.raw.read();
        let start_point = raw.term.semantic_search_left(position);
        let end_point = raw.term.semantic_search_right(position);
        let mut selection =
            Selection::new(SelectionType::Simple, start_point, Side::Left);
        selection.update(end_point, Side::Right);
        selection.include_all();
        if let Some(selection) = selection.to_range(&raw.term) {
            let content = raw.term.bounds_to_string(selection.start, selection.end);
            if let Some(match_str) =
                self.hyper_regs.iter().find_map(|x| x.find(&content))
            {
                let hyperlink = match_str.as_str();
                let content: Vec<&str> = hyperlink.split(':').collect();
                let (file, line, col) = (
                    content.first()?,
                    content.get(1).and_then(|x: &&str| x.parse::<u32>().ok())?,
                    content
                        .get(2)
                        .and_then(|x: &&str| x.parse::<u32>().ok())
                        .unwrap_or(0),
                );
                let parent_path = self.workspace.path.as_ref()?;
                self.internal_command.send(InternalCommand::JumpToLocation {
                    location: EditorLocation {
                        path: parent_path.join(file),
                        position: Some(EditorPosition::Position(Position::new(
                            line.saturating_sub(1),
                            col.saturating_sub(1),
                        ))),
                        scroll_offset: None,
                        ignore_unconfirmed: false,
                        same_editor_tab: false,
                    },
                });
                return Some(());
            }
        }
        None
    }

    /// The nearest cell to `pos`, and which half of it.
    fn cell_at(&self, pos: Point) -> (alacritty_terminal::index::Point, Side) {
        let raw = self.raw.read();
        let line_height = self.config.get_untracked().terminal_line_height() as f64;
        let last_row = raw.term.screen_lines().saturating_sub(1) as f64;
        let row = (pos.y / line_height).floor().clamp(0.0, last_row) as i32;
        let line = Line(row - raw.term.grid().display_offset() as i32);

        let column = pos.x / self.char_size().width;
        let last_column = raw.term.last_column();
        let (column, side) = if column < 0.0 {
            (Column(0), Side::Left)
        } else if column >= (last_column.0 + 1) as f64 {
            (last_column, Side::Right)
        } else if column.fract() < 0.5 {
            (Column(column as usize), Side::Left)
        } else {
            (Column(column as usize), Side::Right)
        };
        (alacritty_terminal::index::Point::new(line, column), side)
    }

    fn press(&mut self, pos: Point, clicks: u8) {
        let ty = match clicks {
            2 => SelectionType::Semantic,
            3 => SelectionType::Lines,
            _ => SelectionType::Simple,
        };
        let (point, side) = self.cell_at(pos);
        self.raw.write().term.selection = Some(Selection::new(ty, point, side));
        self.drag = Some(pos);
        self.id.request_paint();
    }

    fn drag_to(&mut self, pos: Point) {
        self.drag = Some(pos);
        let (point, side) = self.cell_at(pos);
        if let Some(selection) = &mut self.raw.write().term.selection {
            selection.update(point, side);
        }
        self.id.request_paint();
        if self.lines_past_the_edge(pos) != 0 && !self.scrolls_by_drag {
            self.scrolls_by_drag = true;
            let id = self.id;
            Timer::after(DRAG_SCROLL_INTERVAL, move || {
                id.update_state(TerminalViewState::ScrollByDrag);
            });
        }
    }

    /// How many lines above the terminal `pos` is, or below it as a negative number.
    fn lines_past_the_edge(&self, pos: Point) -> i32 {
        let line_height = self.config.get_untracked().terminal_line_height() as f64;
        if pos.y < 0.0 {
            (-pos.y / line_height).ceil() as i32
        } else if pos.y > self.size.height {
            -((pos.y - self.size.height) / line_height).ceil() as i32
        } else {
            0
        }
    }

    fn scroll_by_drag(&mut self) {
        self.scrolls_by_drag = false;
        let Some(pos) = self.drag else {
            return;
        };
        let lines = self.lines_past_the_edge(pos);
        self.raw.write().term.scroll_display(Scroll::Delta(lines));
        self.drag_to(pos);
    }

    fn release(&mut self) {
        self.drag = None;
        let selection = &mut self.raw.write().term.selection;
        if selection.as_ref().is_some_and(|s| s.is_empty()) {
            *selection = None;
        }
    }

    /// Copies what is selected if `pos` is on it, and ends the selection.
    fn copy_at(&mut self, pos: Point) {
        let (position, _) = self.cell_at(pos);
        let term = &mut self.raw.write().term;
        let selection = term.selection.as_ref().and_then(|s| s.to_range(term));
        if selection.is_some_and(|selection| selection.contains(position))
            && let Some(content) = term.selection_to_string()
            && !content.is_empty()
        {
            SystemClipboard::new().put_string(content);
        }
        term.selection = None;
        self.id.request_paint();
    }

    fn paint_content(
        &self,
        cx: &mut PaintCx,
        content: RenderableContent,
        line_height: f64,
        char_size: Size,
        config: &LapceConfig,
    ) {
        let term_bg = config.color(LapceColor::TERMINAL_BACKGROUND);

        let font_size = config.terminal_font_size();
        let font_family = config.terminal_font_family();
        let family: Vec<FamilyOwned> =
            FamilyOwned::parse_list(font_family).collect();
        let attrs = Attrs::new().family(&family).font_size(font_size as f32);

        let char_width = char_size.width;

        let cursor_point = &content.cursor.point;
        let selection = content.selection;

        let mut line_content = TerminalLineContent {
            y: 0.0,
            bg: Vec::new(),
            underline: Vec::new(),
            chars: Vec::new(),
            cursor: None,
        };
        for item in content.display_iter {
            let point = item.point;
            let cell = item.cell;
            let is_selected = selection.is_some_and(|s| s.contains(point));
            let inverse = cell.flags.contains(Flags::INVERSE) && !is_selected;

            let x = point.column.0 as f64 * char_width;
            let y =
                (point.line.0 as f64 + content.display_offset as f64) * line_height;
            let char_y = y + (line_height - char_size.height) / 2.0;
            if y != line_content.y {
                self.paint_line_content(
                    cx,
                    &line_content,
                    line_height,
                    char_width,
                    config,
                );
                line_content.y = y;
                line_content.bg.clear();
                line_content.underline.clear();
                line_content.chars.clear();
                line_content.cursor = None;
            }

            let mut bg = config.terminal_get_color(&cell.bg, content.colors);
            let mut fg = config.terminal_get_color(&cell.fg, content.colors);
            if cell.flags.contains(Flags::DIM)
                || cell.flags.contains(Flags::DIM_BOLD)
            {
                fg = fg.multiply_alpha(0.66);
            }

            if inverse {
                std::mem::swap(&mut fg, &mut bg);
            }

            if term_bg != bg && !is_selected {
                let mut extend = false;
                if let Some((_, end, color)) = line_content.bg.last_mut() {
                    if color == &bg && *end == point.column.0 {
                        *end += 1;
                        extend = true;
                    }
                }
                if !extend {
                    line_content
                        .bg
                        .push((point.column.0, point.column.0 + 1, bg));
                }
            }

            if cursor_point == &point {
                line_content.cursor = Some((cell.c, x));
            }

            let bold = cell.flags.contains(Flags::BOLD)
                || cell.flags.contains(Flags::DIM_BOLD);

            if &point == cursor_point && self.is_focused {
                fg = term_bg;
            }

            if cell.c != ' ' && cell.c != '\t' {
                let mut attrs = attrs.clone().color(fg);
                if bold {
                    attrs = attrs.weight(FontWeight::BOLD);
                }
                line_content.chars.push((cell.c, attrs, x, char_y));
            }
        }
        self.paint_line_content(cx, &line_content, line_height, char_width, config);
    }

    /// Paints what is composed over the cells from `caret` on, a column and a row, and tells the
    /// input method where that is. What does not fit there begins further to the left.
    fn paint_composed(
        &self,
        cx: &mut PaintCx,
        caret: Point,
        columns: usize,
        line_height: f64,
        char_size: Size,
        config: &LapceConfig,
    ) {
        let composed = self.composed.get_untracked();
        let (text, cursor) = composed
            .map(|composed| (composed.text, composed.cursor))
            .unwrap_or_default();
        let width = text.width();
        let behind = cursor
            .and_then(|(_, end)| text.get(..end))
            .map(|before| before.width());
        // Of what is wider than the terminal, the part that ends with the cursor shows.
        let hidden = if width > columns {
            behind.unwrap_or(width).saturating_sub(columns)
        } else {
            0
        };
        let shown = (width - hidden).min(columns);
        let start = (caret.x as usize).min(columns - shown);

        let y = caret.y * line_height;
        let x_of = |column: usize| column as f64 * char_size.width;
        let area = Rect::new(x_of(start), y, x_of(start + shown), y + line_height);
        if shown > 0 {
            let family: Vec<FamilyOwned> =
                FamilyOwned::parse_list(config.terminal_font_family()).collect();
            let color = config.color(LapceColor::TERMINAL_FOREGROUND);
            let attrs = Attrs::new()
                .family(&family)
                .font_size(config.terminal_font_size() as f32)
                .color(color);
            cx.fill(&area, config.color(LapceColor::TERMINAL_BACKGROUND), 0.0);
            let char_y = y + (line_height - char_size.height) / 2.0;
            let mut column = 0;
            for c in text.chars() {
                let is_shown = (hidden..hidden + shown).contains(&column);
                if is_shown && !c.is_whitespace() {
                    let mut layout = TextLayout::new();
                    let attrs = AttrsList::new(attrs.clone());
                    layout.set_text(&c.to_string(), attrs, None);
                    let x = x_of(start + column - hidden);
                    layout.draw(cx, Point::new(x, char_y));
                }
                column += c.width().unwrap_or(0);
            }
            let line = Rect::new(area.x0, area.y1 - 1.0, area.x1, area.y1);
            cx.fill(&line, color, 0.0);
            if let Some(behind) = behind {
                let x = x_of(start + behind.saturating_sub(hidden));
                let bar = Rect::new(x, area.y0, x + 1.0, area.y1);
                cx.fill(&bar, config.color(LapceColor::TERMINAL_CURSOR), 0.0);
            }
        }

        let area = area + self.id.visual_origin().to_vec2();
        if self.input_method_area.replace(Some(area)) != Some(area) {
            self.id
                .window()
                .set_ime_cursor_area(area.origin(), area.size());
        }
    }

    fn paint_line_content(
        &self,
        cx: &mut PaintCx,
        line_content: &TerminalLineContent,
        line_height: f64,
        char_width: f64,
        config: &LapceConfig,
    ) {
        for (start, end, bg) in &line_content.bg {
            let rect = Size::new(
                char_width * (end.saturating_sub(*start) as f64),
                line_height,
            )
            .to_rect()
            .with_origin(Point::new(*start as f64 * char_width, line_content.y));
            cx.fill(&rect, bg, 0.0);
        }

        for (start, end, fg, y) in &line_content.underline {
            let rect =
                Size::new(char_width * (end.saturating_sub(*start) as f64), 1.0)
                    .to_rect()
                    .with_origin(Point::new(*start as f64 * char_width, y - 1.0));
            cx.fill(&rect, fg, 0.0);
        }

        if let Some((c, x)) = line_content.cursor {
            let rect =
                Size::new(char_width * c.width().unwrap_or(1) as f64, line_height)
                    .to_rect()
                    .with_origin(Point::new(x, line_content.y));
            let mode = self.mode.get_untracked();
            let cursor_color = if mode == Mode::Terminal {
                if self.run_config.with_untracked(|run_config| {
                    run_config.as_ref().map(|r| r.stopped).unwrap_or(false)
                }) {
                    config.color(LapceColor::LAPCE_ERROR)
                } else {
                    config.color(LapceColor::TERMINAL_CURSOR)
                }
            } else {
                config.color(LapceColor::EDITOR_CARET)
            };
            if self.is_focused {
                cx.fill(&rect, cursor_color, 0.0);
            } else {
                cx.stroke(&rect, cursor_color, &Stroke::new(1.0));
            }
        }

        for (char, attr, x, y) in &line_content.chars {
            let mut text_layout = TextLayout::new();
            text_layout.set_text(
                &char.to_string(),
                AttrsList::new(attr.clone()),
                None,
            );
            text_layout.draw(cx, Point::new(*x, *y));
        }
    }
}

impl View for TerminalView {
    fn id(&self) -> ViewId {
        self.id
    }

    fn semantics(&self, node: &mut floem::accesskit::Node) {
        node.set_role(floem::accesskit::Role::Terminal);
        node.set_label("Terminal");
    }

    fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
        if let Some(layout) =
            floem::event::listener::LayoutChanged::extract(&cx.event)
        {
            self.resize(layout.new_box.size());
        }
        match &cx.event {
            Event::Pointer(PointerEvent::Down(e)) => {
                let pos = e.state.logical_point();
                match e.button {
                    Some(PointerButton::Primary) => {
                        self.press(pos, e.state.count);
                        if let Some(pointer) = e.pointer.pointer_id {
                            cx.request_pointer_capture(pointer);
                        }
                    }
                    Some(PointerButton::Secondary) => self.copy_at(pos),
                    _ => {}
                }
            }
            Event::Pointer(PointerEvent::Move(e)) if self.drag.is_some() => {
                self.drag_to(e.current.logical_point());
            }
            Event::Pointer(PointerEvent::Up(e))
                if e.button == Some(PointerButton::Primary) =>
            {
                let was_pressed_here = self.drag.is_some();
                self.release();
                let pos = e.state.logical_point();
                if was_pressed_here
                    && opens_a_file(e.state.modifiers)
                    && self.raw.read().term.selection.is_none()
                    && self.click(pos).is_some()
                {
                    return EventPropagation::Stop;
                }
            }
            Event::Pointer(PointerEvent::Cancel(_)) => self.release(),
            _ => {}
        }
        EventPropagation::Continue
    }

    fn update(
        &mut self,
        _cx: &mut floem::context::UpdateCx,
        state: Box<dyn std::any::Any>,
    ) {
        if let Ok(state) = state.downcast() {
            match *state {
                TerminalViewState::Config => {}
                TerminalViewState::Focus(is_focused) => {
                    self.is_focused = is_focused;
                    // Another view has told its own since.
                    self.input_method_area.set(None);
                }
                TerminalViewState::Raw(raw) => {
                    self.raw = raw;
                }
                TerminalViewState::ScrollByDrag => self.scroll_by_drag(),
            }
            self.id.request_paint();
        }
    }

    fn paint(&mut self, cx: &mut floem::context::PaintCx) {
        let config = self.config.get_untracked();
        let mode = self.mode.get_untracked();
        let line_height = config.terminal_line_height() as f64;
        let font_family = config.terminal_font_family();
        let font_size = config.terminal_font_size();
        let char_size = self.char_size();
        let char_width = char_size.width;

        let family: Vec<FamilyOwned> =
            FamilyOwned::parse_list(font_family).collect();
        let attrs = Attrs::new().family(&family).font_size(font_size as f32);

        if let Some(error) = self.launch_error.get() {
            let mut text_layout = TextLayout::new();
            text_layout.set_text(
                &format!("Terminal failed to launch. Error: {error}"),
                AttrsList::new(
                    attrs.color(config.color(LapceColor::EDITOR_FOREGROUND)),
                ),
                None,
            );
            text_layout.draw(
                cx,
                Point::new(6.0, 0.0 + (line_height - char_size.height) / 2.0),
            );
            return;
        }

        let raw = self.raw.read();
        let term = &raw.term;
        let content = term.renderable_content();

        // let mut search = RegexSearch::new("[\\w\\\\?]+\\.rs:\\d+:\\d+").unwrap();
        // self.hyper_matches = visible_regex_match_iter(term, &mut search).collect();

        if let Some(selection) = content.selection.as_ref() {
            let offset = content.display_offset as i32;
            let start_line = selection.start.line.0 + offset;
            let end_line = selection.end.line.0 + offset;
            let last_row = term.screen_lines() as i32 - 1;

            for line in start_line.max(0)..=end_line.min(last_row) {
                let left_col = if selection.is_block || line == start_line {
                    selection.start.column.0
                } else {
                    0
                };
                let right_col = if selection.is_block || line == end_line {
                    selection.end.column.0 + 1
                } else {
                    term.columns()
                };
                let x0 = left_col as f64 * char_width;
                let x1 = right_col as f64 * char_width;
                let y0 = line as f64 * line_height;
                let y1 = y0 + line_height;
                cx.fill(
                    &Rect::new(x0, y0, x1, y1),
                    config.color(LapceColor::EDITOR_SELECTION),
                    0.0,
                );
            }
        } else if mode != Mode::Terminal {
            let y = (content.cursor.point.line.0 as f64
                + content.display_offset as f64)
                * line_height;
            cx.fill(
                &Rect::new(0.0, y, self.size.width, y + line_height),
                config.color(LapceColor::EDITOR_CURRENT_LINE),
                0.0,
            );
        }

        let caret = content.cursor.point;
        self.paint_content(cx, content, line_height, char_size, &config);
        if self.is_focused && mode == Mode::Terminal {
            let columns = term.columns();
            // In a terminal that is scrolled up, this is where the first letter scrolls it to. The
            // input method asks for the place before that is painted.
            let caret = Point::new(caret.column.0 as f64, caret.line.0 as f64);
            self.paint_composed(cx, caret, columns, line_height, char_size, &config);
        }
        // if data.find.visual {
        //     if let Some(search_string) = data.find.search_string.as_ref() {
        //         if let Ok(dfas) = RegexSearch::new(&regex::escape(search_string)) {
        //             let mut start = alacritty_terminal::index::Point::new(
        //                 alacritty_terminal::index::Line(
        //                     -(content.display_offset as i32),
        //                 ),
        //                 alacritty_terminal::index::Column(0),
        //             );
        //             let end_line = (start.line + term.screen_lines())
        //                 .min(term.bottommost_line());
        //             let mut max_lines = (end_line.0 - start.line.0) as usize;

        //             while let Some(m) = term.search_next(
        //                 &dfas,
        //                 start,
        //                 Direction::Right,
        //                 Side::Left,
        //                 Some(max_lines),
        //             ) {
        //                 let match_start = m.start();
        //                 if match_start.line.0 < start.line.0
        //                     || (match_start.line.0 == start.line.0
        //                         && match_start.column.0 < start.column.0)
        //                 {
        //                     break;
        //                 }
        //                 let x = match_start.column.0 as f64 * char_width;
        //                 let y = (match_start.line.0 as f64
        //                     + content.display_offset as f64)
        //                     * line_height;
        //                 let rect = Rect::ZERO
        //                     .with_origin(Point::new(x, y))
        //                     .with_size(Size::new(
        //                         (m.end().column.0 - m.start().column.0
        //                             + term.grid()[*m.end()].c.width().unwrap_or(1))
        //                             as f64
        //                             * char_width,
        //                         line_height,
        //                     ));
        //                 cx.stroke(
        //                     &rect,
        //                     config.get_color(LapceColor::TERMINAL_FOREGROUND),
        //                     1.0,
        //                 );
        //                 start = *m.end();
        //                 if start.column.0 < term.last_column() {
        //                     start.column.0 += 1;
        //                 } else if start.line.0 < term.bottommost_line() {
        //                     start.column.0 = 0;
        //                     start.line.0 += 1;
        //                 }
        //                 max_lines = (end_line.0 - start.line.0) as usize;
        //             }
        //         }
        //     }
        // }
    }
}
