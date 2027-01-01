use std::{
    cell::Cell,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use floem::{
    AnyView, IntoView, ParentView, View, ViewId,
    accesskit::{Live, Role},
    event::{EventCallbackConfig, EventPropagation, Phases, listener},
    menu::Menu,
    reactive::{
        Effect, Memo, ReadSignal, RwSignal, SignalGet, SignalUpdate, SignalWith,
    },
    style::{CursorStyle, FlexWrap, Style},
    text::{Attrs, AttrsList, FontWeight, TextLayout},
    ui_events::keyboard::{Code, Key, Modifiers, NamedKey},
    views::{
        Decorators, Empty, Label, Scroll, Stack, Svg, VirtualStack, VirtualVector,
    },
    window::Window,
};
use lapce_rpc::source_control::{
    ChangedLines, FileDiff, FileDiffKind, Review, ReviewBase, ReviewError,
    ReviewFile,
};

use super::kind::PanelKind;
use crate::{
    alert::wrapped,
    app::{clickable_icon_base, tooltip_label},
    command::LapceWorkbenchCommand,
    config::{LapceConfig, color::LapceColor, icon::LapceIcons},
    focus_target::{focused_by_a_press, navigable},
    listener::Listener,
    panel::review_folder::{DEEPER, FolderRow},
    review::{
        ReviewAnswer, ReviewData, Step, UNCOMMITTED, base_name,
        comment_list::{CommentList, NoteInPanel, bar_of_keys},
        file_rows::FileRows,
        file_tree::{FileRow, RowKey},
        mark::Reviewed,
        mark_boxes::{RowMark, WholeMark, turned, words as words_of},
        reviewed::{OnAll, Whole},
        short_name,
    },
    tree::TreeRow,
    window_tab::{CommonData, Focus, WindowTabData},
};

type Config = ReadSignal<Arc<LapceConfig>>;

/// Between the edge of the panel and what is in it.
pub const PADDING: f64 = 10.0;
/// A label is this much wider than its text, at its end.
pub(super) const LABEL_SLACK: f64 = 1.0;

const CLOSES: &str = "Close for This Repository";
/// After a label, before the folder and before each count of lines: 6 from text to text.
pub(super) const GAP: f64 = 6.0 - LABEL_SLACK;

/// The files that differ from a base, and what the base is.
pub struct ReviewPanel {
    review: ReviewData,
    common: Rc<CommonData>,
    workspace: Option<PathBuf>,
    focus: RwSignal<Focus>,
    command: Listener<LapceWorkbenchCommand>,
    line_height: Memo<f64>,
    config: Config,
}

impl ReviewPanel {
    pub fn new(window_tab_data: &WindowTabData) -> Self {
        let common = &window_tab_data.common;
        Self {
            review: window_tab_data.review.clone(),
            common: common.clone(),
            workspace: common.workspace.path.clone(),
            focus: common.focus,
            command: common.workbench_command,
            line_height: common.ui_line_height,
            config: common.config,
        }
    }
}

impl IntoView for ReviewPanel {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self {
            review,
            common,
            workspace,
            focus,
            command,
            line_height,
            config,
        } = self;
        let width = RwSignal::new(0.0);
        let has_keys = RwSignal::new(false);
        let had_g = Cell::new(false);
        let list_id = RwSignal::new(None::<ViewId>);
        let head = ReviewHead::new(review.clone(), config)
            .panel_width(width)
            .on_down({
                let review = review.clone();
                move || {
                    if let Some(list) = list_id.get_untracked() {
                        review.go_to_the_end(true);
                        list.request_focus();
                    }
                }
            })
            .on_choose(move || {
                command.send(LapceWorkbenchCommand::ReviewChooseBase)
            });
        let note = NoteInPanel::new(&review, true, config).into_view();
        let comments = CommentList::new(review.clone(), common).panel_width(width);
        let in_place_of_list = {
            let review = review.clone();
            let is_folder_open = workspace.is_some();
            Memo::new(move |_| {
                in_place_of_list(is_folder_open, review.review().as_ref())
            })
        };
        let failed = review.failed();
        let over_list = move || Some(no_comparison(&failed.get()?));
        let said = move || over_list().or_else(|| in_place_of_list.get());
        let message = Message::new(said, config)
            .into_view()
            .style(|s| s.padding(PADDING));
        let active = review.active_file();
        let with_keys = {
            let review = review.clone();
            Memo::new(move |_| has_keys.get().then(|| review.rows().with_keys())?)
        };
        let has_the_keys = move |key: RowKey| {
            Memo::new(move |_| with_keys.with(|with| with.as_ref() == Some(&key)))
        };
        let row = {
            let review = review.clone();
            move |row: FileRow| {
                let file = match row {
                    FileRow::File(file) => file,
                    FileRow::Folder(folder) => {
                        let key = RowKey::Folder(folder.path.clone());
                        return FolderRow {
                            review: review.clone(),
                            folder,
                            workspace: workspace.clone(),
                            panel_width: width,
                            has_keys: has_the_keys(key),
                            config,
                        }
                        .into_view()
                        .style(move |s| s.height(line_height.get() as f32))
                        .into_any();
                    }
                };
                let review = review.clone();
                let path = file.diff.path().clone();
                let file_path = path.clone();
                let entered = path.clone();
                let key = RowKey::File(path.clone());
                let has_keys = has_the_keys(key.clone());
                let of_menu = (review.clone(), file.clone());
                ReviewRow::new(file, config)
                    .workspace(workspace.as_deref())
                    .panel_width(width)
                    .place({
                        let (review, key) = (review.clone(), key.clone());
                        move || match review.rows().is_tree() {
                            true => review.rows().place(&key),
                            false => None,
                        }
                    })
                    .selected(move || {
                        active.with(|active| active.as_ref() == Some(&path))
                    })
                    .has_keys(move || has_keys.get())
                    .comments({
                        let (review, path) = (review.clone(), file_path.clone());
                        move || review.comments_in(&path)
                    })
                    .reviewed({
                        let (review, path) = (review.clone(), file_path.clone());
                        move || review.reviewed(&path).unwrap_or_default()
                    })
                    .on_comments({
                        let review = review.clone();
                        move || review.go_to_next_comment_in(&file_path)
                    })
                    .on_menu(move || {
                        let menu = menu_of(&of_menu.0, &of_menu.1);
                        Window::current().show_context_menu(menu, None);
                    })
                    .on_open({
                        let review = review.clone();
                        move || review.go_to_row(&key)
                    })
                    .on_enter(move || review.go_into_text(&entered))
                    .into_view()
                    .style(move |s| s.height(line_height.get() as f32))
                    .into_any()
            }
        };
        let rows = {
            let review = review.clone();
            move || {
                let rows = review.rows();
                Rows {
                    len: rows.len(),
                    is_tree: rows.is_tree(),
                    rows: rows.clone(),
                }
            }
        };
        let list =
            VirtualStack::full(rows, |(is_tree, row)| key_of(*is_tree, row), {
                move |(_, of)| row(of)
            })
            .item_size_fixed(move || line_height.get())
            .scroll_to_item({
                let review = review.clone();
                move || review.rows().brought_to()
            })
            .style(|s| s.flex_col().width_full());
        let of_role = review.clone();
        let list = focused_by_a_press(Scroll::new(list))
            .on_event(listener::KeyDown, move |_, key| {
                if key.code == Code::Space && key.modifiers.is_empty() {
                    had_g.set(false);
                    if !key.repeat {
                        review.mark_row();
                    }
                    return EventPropagation::Stop;
                }
                if let Some(is_right) = to_the_side(&key.key, key.modifiers)
                    && review.rows().is_tree_untracked()
                {
                    had_g.set(false);
                    match is_right {
                        true => review.go_right(),
                        false => review.go_left(),
                    }
                    return EventPropagation::Stop;
                }
                match list_key(&key.key, key.modifiers, &had_g) {
                    ListKey::Step(step) => review.step_in_the_list(step),
                    ListKey::End { is_first } => review.go_to_the_end(is_first),
                    ListKey::Enter if key.repeat => {}
                    ListKey::Enter => review.enter_row(),
                    ListKey::Waits => {}
                    ListKey::Other => return EventPropagation::Continue,
                }
                EventPropagation::Stop
            })
            .on_event_cont(listener::FocusGained, move |_, _| has_keys.set(true))
            .on_event_cont(listener::FocusLost, move |_, _| has_keys.set(false))
            .semantics(move |node| {
                node.set_role(match of_role.rows().is_tree() {
                    true => Role::Tree,
                    false => Role::ListBox,
                });
                node.set_label("Changed files");
            })
            // The bar of the current row says that the list has the keys.
            .style(|s| s.keyboard_navigable().focus_visible(|s| s.outline(0.0)))
            .style(|s| s.overflow_x(floem::taffy::Overflow::Hidden))
            .style(|s| s.absolute().size_full());
        list_id.set(Some(list.id()));
        let is_focused = RwSignal::new(false);
        // The keys that come to the panel are the list's, also once there is one.
        Effect::new(move |_| {
            if in_place_of_list.with(Option::is_none)
                && is_focused.get()
                && let Some(list) = list_id.get_untracked()
            {
                list.request_focus();
            }
        });
        let itself = EventCallbackConfig {
            phases: Phases::TARGET,
        };
        let list = Stack::new().children(list).style(move |s| {
            s.width_full()
                .flex_grow(1.0f32)
                .flex_basis(0.0)
                .apply_if(in_place_of_list.with(Option::is_some), |s| s.hide())
        });
        Stack::new()
            .children((head, comments, note, message, list))
            .on_event_cont(listener::LayoutChanged, move |_, event| {
                let now = event.new_box.width();
                if width.get_untracked() != now {
                    width.set(now);
                }
            })
            .on_event_with_config(listener::FocusGained, itself, move |_, _| {
                is_focused.set(true);
                EventPropagation::Continue
            })
            .on_event_with_config(listener::FocusLost, itself, move |_, _| {
                is_focused.set(false);
                EventPropagation::Continue
            })
            .on_event_stop(listener::PointerDown, move |_, _| {
                let here = Focus::Panel(PanelKind::Review);
                if focus.get_untracked() != here {
                    focus.set(here);
                }
            })
            .style(|s| s.flex_col().size_full())
            .debug_name("Review Panel")
    }
}

fn menu_of(review: &ReviewData, file: &ReviewFile) -> Menu {
    let path = file.diff.path().clone();
    let reviewed = Effect::untrack(|| review.reviewed(&path));
    let mark = match turned(reviewed.unwrap_or_default()) {
        Whole::Mark => "Mark File as Reviewed",
        Whole::TakeOff => "Mark File as Not Reviewed",
    };
    let (to_open, opened) = (review.clone(), file.clone());
    let to_mark = review.clone();
    Menu::new()
        .item("Open", |item| {
            item.enabled(!file.is_repository).action(move || {
                to_open.open(&opened);
            })
        })
        .item(mark, |item| {
            item.enabled(reviewed.is_some())
                .action(move || to_mark.turn_file(&path))
        })
}

/// Whether a key goes to the right in a tree, or to the left.
fn to_the_side(key: &Key, modifiers: Modifiers) -> Option<bool> {
    if !modifiers.is_empty() {
        return None;
    }
    match key {
        Key::Named(NamedKey::ArrowRight) => Some(true),
        Key::Named(NamedKey::ArrowLeft) => Some(false),
        Key::Character(letter) if letter == "l" => Some(true),
        Key::Character(letter) if letter == "h" => Some(false),
        _ => None,
    }
}

/// What a key does in the list of files.
#[derive(Debug, PartialEq)]
pub(super) enum ListKey {
    Step(Step),
    End {
        is_first: bool,
    },
    Enter,
    /// The first of two.
    Waits,
    Other,
}

/// `had_g` is whether the key before was the first "g" of two.
pub(super) fn list_key(
    key: &Key,
    modifiers: Modifiers,
    had_g: &Cell<bool>,
) -> ListKey {
    let is_second_g = had_g.replace(false);
    let letter = match key {
        Key::Character(letter) => letter.as_str(),
        _ => "",
    };
    if letter == "G" && modifiers == Modifiers::SHIFT {
        return ListKey::End { is_first: false };
    }
    if !modifiers.is_empty() {
        return ListKey::Other;
    }
    match (key, letter) {
        (Key::Named(NamedKey::ArrowDown), _) | (_, "j") => ListKey::Step(Step::Next),
        (Key::Named(NamedKey::ArrowUp), _) | (_, "k") => {
            ListKey::Step(Step::Previous)
        }
        (_, "g") if !is_second_g => {
            had_g.set(true);
            ListKey::Waits
        }
        (Key::Named(NamedKey::Home), _) | (_, "g") => {
            ListKey::End { is_first: true }
        }
        (Key::Named(NamedKey::End), _) => ListKey::End { is_first: false },
        (Key::Named(NamedKey::Enter), _) => ListKey::Enter,
        _ => ListKey::Other,
    }
}

/// A row is made again when its key is another.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum KeyOfRow {
    Folder(PathBuf, String),
    File {
        diff: FileDiff,
        lines: Option<(usize, usize)>,
        is_repository: bool,
        is_left_out: bool,
        is_in_tree: bool,
    },
}

fn key_of(is_in_tree: bool, row: &FileRow) -> KeyOfRow {
    match row {
        FileRow::Folder(folder) => {
            KeyOfRow::Folder(folder.path.clone(), folder.name.clone())
        }
        FileRow::File(file) => KeyOfRow::File {
            diff: file.diff.clone(),
            lines: file.lines.map(|lines| (lines.added, lines.removed)),
            is_repository: file.is_repository,
            is_left_out: file.left_out.is_some(),
            is_in_tree,
        },
    }
}

struct Rows {
    len: usize,
    is_tree: bool,
    rows: FileRows,
}

impl VirtualVector<(bool, FileRow)> for Rows {
    fn total_len(&self) -> usize {
        self.len
    }

    fn slice(&self, range: Range<usize>) -> impl Iterator<Item = (bool, FileRow)> {
        let is_tree = self.is_tree;
        let rows = self.rows.range(range);
        rows.into_iter().map(move |row| (is_tree, row))
    }
}

/// Something the panel says, with each of `more` in a paragraph of its own.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Said {
    kind: Kind,
    texts: Vec<Text>,
    /// What a button under it does.
    action: Option<String>,
}

/// A paragraph, and all of it where that is more than it says.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Text {
    said: String,
    whole: Option<String>,
}

impl From<String> for Text {
    fn from(said: String) -> Self {
        Self { said, whole: None }
    }
}

impl From<&str> for Text {
    fn from(said: &str) -> Self {
        said.to_string().into()
    }
}

impl From<&String> for Text {
    fn from(said: &String) -> Self {
        said.clone().into()
    }
}

impl Text {
    /// For who points at it, and for a reader.
    pub(super) fn whole(mut self, whole: String) -> Self {
        self.whole = Some(whole).filter(|whole| *whole != self.said);
        self
    }

    pub(super) fn map(self, of: impl Fn(String) -> String) -> Self {
        Self {
            said: of(self.said),
            whole: self.whole.map(of),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    Plain,
    Warning,
    Error,
}

impl Said {
    pub(super) fn new(kind: Kind, text: impl Into<Text>) -> Self {
        Self {
            kind,
            texts: vec![text.into()],
            action: None,
        }
    }

    pub(super) fn more(mut self, more: impl Into<Text>) -> Self {
        self.texts.push(more.into());
        self
    }

    pub(super) fn action(mut self, action: impl Into<String>) -> Self {
        self.action = Some(action.into());
        self
    }
}

/// What the panel says where there is no list.
fn in_place_of_list(
    is_folder_open: bool,
    answer: Option<&ReviewAnswer>,
) -> Option<Said> {
    let plain = |text: &str| Some(Said::new(Kind::Plain, text));
    if !is_folder_open {
        return plain("No folder is open.");
    }
    let Some(answer) = answer else {
        return plain("Looking at the changes.");
    };
    match answer {
        Ok(review) if !review.files.is_empty() => None,
        Ok(review) if review.base == UNCOMMITTED => {
            plain("There are no uncommitted changes.")
        }
        Ok(review) => {
            plain(&format!("No changes since {}.", short_name(&review.base)))
        }
        Err(ReviewError::NoRepository) => {
            plain("This folder is in no git repository.")
        }
        Err(ReviewError::UnknownBase(name)) => {
            let name = short_name(name);
            let text = format!("There is no branch or tag \"{name}\".");
            Some(Said::new(Kind::Warning, text))
        }
        Err(ReviewError::Git(why)) => Some(no_comparison(why)),
    }
}

fn no_comparison(why: &str) -> Said {
    Said::new(Kind::Error, "git can't compare.").more(why)
}

/// Shows what is said, beside the icon of its kind, and nothing where nothing is.
pub(super) struct Message {
    said: Rc<dyn Fn() -> Option<Said>>,
    on_action: Rc<dyn Fn()>,
    on_close: Rc<dyn Fn()>,
    can_be_closed: Rc<dyn Fn() -> bool>,
    /// What the cross does.
    closes: &'static str,
    /// What the button does, if that is more than its name.
    does: Option<&'static str>,
    /// A second button beside it.
    also: AnyView,
    /// Stands over the button.
    between: AnyView,
    config: Config,
}

impl Message {
    pub(super) fn new(
        said: impl Fn() -> Option<Said> + 'static,
        config: Config,
    ) -> Self {
        Self {
            said: Rc::new(said),
            on_action: Rc::new(|| {}),
            on_close: Rc::new(|| {}),
            can_be_closed: Rc::new(|| false),
            closes: CLOSES,
            does: None,
            also: Empty::new().into_any(),
            between: Empty::new().into_any(),
            config,
        }
    }

    pub(super) fn does(mut self, does: &'static str) -> Self {
        self.does = Some(does);
        self
    }

    pub(super) fn also(mut self, also: impl IntoView + 'static) -> Self {
        self.also = also.into_any();
        self
    }

    pub(super) fn between(mut self, between: impl IntoView + 'static) -> Self {
        self.between = between.into_any();
        self
    }

    pub(super) fn closes(mut self, closes: &'static str) -> Self {
        self.closes = closes;
        self
    }

    pub(super) fn on_action(mut self, on_action: impl Fn() + 'static) -> Self {
        self.on_action = Rc::new(on_action);
        self
    }

    /// By a cross, which is there while it `can_be_closed`.
    pub(super) fn on_close(
        mut self,
        on_close: impl Fn() + 'static,
        can_be_closed: impl Fn() -> bool + 'static,
    ) -> Self {
        self.on_close = Rc::new(on_close);
        self.can_be_closed = Rc::new(can_be_closed);
        self
    }
}

/// The button of a message, under what that says.
pub struct MessageButton {
    name: Rc<dyn Fn() -> String>,
    on_press: Box<dyn Fn()>,
    config: ReadSignal<Arc<LapceConfig>>,
}

impl MessageButton {
    pub fn new(
        name: impl Fn() -> String + 'static,
        on_press: impl Fn() + 'static,
        config: ReadSignal<Arc<LapceConfig>>,
    ) -> Self {
        Self {
            name: Rc::new(name),
            on_press: Box::new(on_press),
            config,
        }
    }
}

impl IntoView for MessageButton {
    type V = Label;
    type Intermediate = Label;

    fn into_intermediate(self) -> Label {
        let Self {
            name,
            on_press,
            config,
        } = self;
        let of_label = name.clone();
        Label::new(move || of_label())
            .on_event_stop(listener::Click, move |_, _| on_press())
            .semantics(move |node| {
                node.set_role(Role::Button);
                node.set_label(name());
            })
            .style(move |s| {
                let config = config.get();
                let hovered = config.color(LapceColor::PANEL_HOVERED_BACKGROUND);
                navigable(wrapped(s), &config)
                    .line_height(1.4)
                    .margin_top(4.0)
                    .max_width_full()
                    .padding_horiz(10.0)
                    .padding_vert(2.0)
                    .border(1.0)
                    .border_radius(6.0)
                    .border_color(config.color(LapceColor::LAPCE_BORDER))
                    .selectable(false)
                    .cursor(CursorStyle::Pointer)
                    .hover(|s| s.background(hovered))
            })
    }
}

/// Shows a [`Text`].
pub(super) struct Paragraph {
    pub(super) text: Text,
    pub(super) config: Config,
}

impl IntoView for Paragraph {
    type V = AnyView;
    type Intermediate = AnyView;

    fn into_intermediate(self) -> AnyView {
        let Self {
            text: Text { said, whole },
            config,
        } = self;
        let label = Label::new(said)
            .style(|s: Style| wrapped(s).line_height(1.4).width_full());
        let Some(whole) = whole else {
            return label.into_any();
        };
        let of_reader = whole.clone();
        let label = label.semantics(move |node| node.set_label(of_reader.clone()));
        tooltip_label(config, label, move || whole.clone())
            .style(|s| s.width_full())
            .into_any()
    }
}

impl IntoView for Message {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self {
            said,
            on_action,
            on_close,
            can_be_closed,
            closes,
            does,
            also,
            between,
            config,
        } = self;
        let said = Memo::new(move |_| said());
        let icon = move || match said.get()?.kind {
            Kind::Plain => None,
            Kind::Warning => Some((LapceIcons::WARNING, LapceColor::LAPCE_WARN)),
            Kind::Error => Some((LapceIcons::ERROR, LapceColor::LAPCE_ERROR)),
        };
        let texts = move || said.get().map(|said| said.texts).unwrap_or_default();
        let texts = Stack::new()
            .keyed_children(
                move || texts().into_iter().enumerate(),
                Clone::clone,
                move |(at, text)| {
                    let above = if at == 0 { 0.0 } else { 4.0 };
                    Paragraph { text, config }
                        .into_view()
                        .style(move |s| s.margin_top(above))
                },
            )
            .style(|s| s.flex_col().width_full());
        let action = move || said.with(|said| said.as_ref()?.action.clone());
        let button = MessageButton::new(
            move || action().unwrap_or_default(),
            move || on_action(),
            config,
        )
        .into_view();
        let button = match does {
            Some(does) => {
                let button = button.semantics(move |node| {
                    let name = action().unwrap_or_default();
                    node.set_label(format!("{name}. {does}."));
                });
                tooltip_label(config, button, move || does).into_any()
            }
            None => button.into_any(),
        }
        .style(move |s| {
            s.max_width_full()
                .apply_if(action().is_none(), |s| s.hide())
        });
        let buttons = Stack::horizontal()
            .children((button, also))
            .style(|s| s.max_width_full().flex_wrap(FlexWrap::Wrap).column_gap(8.0));
        let cross = clickable_icon_base(
            || LapceIcons::CLOSE,
            Some(move || on_close()),
            || false,
            || false,
            config,
        )
        .semantics(move |node| {
            node.set_role(Role::Button);
            node.set_label(closes);
        })
        .style(move |s| navigable(s, &config.get()));
        let cross = tooltip_label(config, cross, move || closes).style(move |s| {
            s.flex_shrink(0.0f32)
                .margin_left(4.0)
                .apply_if(!can_be_closed(), |s| s.hide())
        });
        Stack::new()
            .children((
                Svg::new(move || {
                    let (icon, _) = icon().unwrap_or((LapceIcons::WARNING, ""));
                    config.get().ui_svg(icon)
                })
                .style(move |s| {
                    let config = config.get();
                    let size = config.ui.icon_size() as f32;
                    let Some((_, color)) = icon() else {
                        return s.hide();
                    };
                    s.size(size, size)
                        .flex_shrink(0.0f32)
                        .margin_top(2.5)
                        .margin_right(8.0)
                        .color(config.color(color))
                }),
                Stack::new().children((texts, between, buttons)).style(|s| {
                    s.flex_col()
                        .items_start()
                        .flex_grow(1.0f32)
                        .flex_basis(0.0)
                        .min_width(0.0)
                }),
                cross,
            ))
            .style(move |s| {
                s.width_full()
                    .items_start()
                    .color(config.get().color(LapceColor::PANEL_FOREGROUND))
                    .apply_if(said.with(Option::is_none), |s| s.hide())
            })
    }
}

/// How wide a label of `text` is in the font of the panels.
pub fn text_width(text: &str, config: &LapceConfig) -> f64 {
    width_in(text, config, FontWeight::NORMAL)
}

/// As [`text_width`], of what is lit in it.
pub fn bold_width(text: &str, config: &LapceConfig) -> f64 {
    width_in(text, config, FontWeight::BOLD)
}

fn width_in(text: &str, config: &LapceConfig, weight: FontWeight) -> f64 {
    let family = config.ui.font_family();
    let attrs = Attrs::new()
        .family(&family)
        .weight(weight)
        .font_size(config.ui.font_size() as f32);
    let layout = TextLayout::new_with_text(text, AttrsList::new(attrs), None);
    layout.size().width + LABEL_SLACK
}

/// Between the box for all files and what they come to.
const AFTER_MARK: f64 = 6.0;

/// The base, which is a button to choose another, and what the files come to.
struct ReviewHead {
    review: ReviewData,
    panel_width: RwSignal<f64>,
    config: Config,
    on_choose: Box<dyn Fn()>,
    on_down: Box<dyn Fn()>,
}

impl ReviewHead {
    fn new(review: ReviewData, config: Config) -> Self {
        Self {
            review,
            panel_width: RwSignal::new(f64::INFINITY),
            config,
            on_choose: Box::new(|| {}),
            on_down: Box::new(|| {}),
        }
    }

    /// For the key that goes from here to the list.
    fn on_down(mut self, on_down: impl Fn() + 'static) -> Self {
        self.on_down = Box::new(on_down);
        self
    }

    fn panel_width(mut self, width: RwSignal<f64>) -> Self {
        self.panel_width = width;
        self
    }

    fn on_choose(mut self, on_choose: impl Fn() + 'static) -> Self {
        self.on_choose = Box::new(on_choose);
        self
    }
}

impl IntoView for ReviewHead {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self {
            review,
            panel_width,
            config,
            on_choose,
            on_down,
        } = self;
        let base = {
            let review = review.clone();
            Memo::new(move |_| {
                let answer = review.review();
                base_of(&review.choice(), answer.as_ref())
            })
        };
        let found = {
            let review = review.clone();
            Memo::new(move |_| {
                let review = review.review()?.ok()?;
                let has_files = !review.files.is_empty();
                has_files.then(|| Summary::from(&*review))
            })
        };
        let on_all = {
            let review = review.clone();
            Memo::new(move |_| review.on_all())
        };
        let progress = {
            let review = review.clone();
            Memo::new(move |_| {
                if let Some(on_all) = on_all.get() {
                    return Some(words_from_on_all(on_all));
                }
                let all = review.all_reviewed()?;
                let is_begun = all.reviewed > 0 && all.reviewed < all.files;
                is_begun.then(|| {
                    let short = format!("{} of {}", all.reviewed, all.files);
                    [format!("{short} reviewed"), short]
                })
            })
        };
        let mark = WholeMark::new(review.clone(), config);
        let of_tree = review.clone();
        let is_unrelated = Memo::new(move |_| {
            let answer = review.review().and_then(Result::ok);
            answer.is_some_and(|review| !review.is_related)
        });
        let dim = move || config.get().color(LapceColor::PANEL_FOREGROUND_DIM);
        let button = Stack::new()
            .children((
                Label::new("Base:").style(move |s| {
                    s.color(dim()).margin_right(6.0).flex_shrink(0.0f32)
                }),
                Label::new(move || base.get())
                    .style(|s| s.min_width(0.0).text_ellipsis()),
                Svg::new(move || config.get().ui_svg(LapceIcons::DROPDOWN_ARROW))
                    .style(move |s| {
                        let config = config.get();
                        let size = config.ui.icon_size() as f32;
                        s.size(size, size)
                            .margin_left(4.0)
                            .flex_shrink(0.0f32)
                            .color(config.color(LapceColor::LAPCE_ICON_ACTIVE))
                    }),
            ))
            .on_event_stop(listener::Click, move |_, _| on_choose())
            .semantics(move |node| {
                node.set_role(Role::Button);
                node.set_label("Base");
                node.set_value(base.get());
            })
            .style(move |s| {
                let config = config.get();
                let hovered = config.color(LapceColor::PANEL_HOVERED_BACKGROUND);
                navigable(s, &config)
                    .items_center()
                    .flex_grow(1.0f32)
                    .flex_basis(0.0)
                    .min_width(0.0)
                    .padding_horiz(PADDING)
                    .padding_vert(6.0)
                    .selectable(false)
                    .cursor(CursorStyle::Pointer)
                    .hover(|s| s.background(hovered))
            });
        let button = Stack::new()
            .children((
                button,
                TreeButton {
                    review: of_tree,
                    config,
                }
                .into_view()
                .style(move |s| {
                    s.margin_horiz(6.0)
                        .apply_if(found.with(Option::is_none), |s| s.hide())
                }),
            ))
            .style(|s| s.width_full().items_center());
        let part = move |of: fn(Summary) -> Option<String>| {
            Label::new(move || found.get().and_then(of).unwrap_or_default())
        };
        let shown = Memo::new(move |_| {
            let progress = progress.get();
            let config = config.get();
            let mark = config.ui.font_size() as f64 + AFTER_MARK;
            let room = panel_width.get() - 2.0 * PADDING - mark;
            let width = |text: &str| text_width(text, &config);
            found.with(|found| {
                let found = found.as_ref()?;
                Some(HeadParts::that_fit(found, progress, room, width))
            })
        });
        let words = Stack::new()
            .children((
                Label::new(move || {
                    let files = shown.with(|of| Some(of.as_ref()?.files.clone()));
                    files.unwrap_or_default()
                })
                .semantics(move |node| {
                    if on_all.get().is_some() {
                        node.set_live(Live::Polite);
                    }
                })
                .style(|s| s.flex_shrink(0.0f32)),
                part(|found| found.since).style(move |s| {
                    s.color(dim())
                        .margin_left(4.0)
                        .flex_shrink(0.0f32)
                        .apply_if(
                            shown.with(|of| of.as_ref().is_none_or(|of| !of.since)),
                            |s| s.hide(),
                        )
                }),
            ))
            .style(|s| s.flex_grow(1.0f32));
        let words = tooltip_label(config, words, move || {
            let found = found.get_untracked();
            let lines = shown.with_untracked(|of| of.as_ref()?.lines);
            found
                .map(|found| found.whole(lines.is_none()))
                .unwrap_or_default()
        })
        .style(|s| s.flex_grow(1.0f32).flex_shrink(0.0f32));
        let summary = Stack::new()
            .children((
                mark.into_view()
                    .style(|s| s.margin_right(AFTER_MARK).flex_shrink(0.0f32)),
                words,
                Counts::new(move || shown.with(|of| of.as_ref()?.lines), config),
            ))
            .style(move |s| {
                s.width_full()
                    .items_center()
                    .padding_horiz(PADDING)
                    .padding_top(2.0)
                    .padding_bottom(6.0)
                    .color(config.get().color(LapceColor::PANEL_FOREGROUND))
                    .selectable(false)
                    .apply_if(found.with(Option::is_none), |s| s.hide())
            });
        let unrelated = move || {
            let base = base.get();
            let text = format!(
                "No commit in common with \"{base}\". All differences from it are listed."
            );
            is_unrelated.get().then(|| Said::new(Kind::Warning, text))
        };
        let unrelated = Message::new(unrelated, config).into_view().style(|s| {
            s.padding_horiz(PADDING)
                .padding_top(2.0)
                .padding_bottom(8.0)
        });
        Stack::new()
            .children((button, summary, unrelated))
            .on_event(listener::KeyDown, move |_, key| {
                let is_down = key.key == Key::Named(NamedKey::ArrowDown);
                if !is_down || !key.modifiers.is_empty() {
                    return EventPropagation::Continue;
                }
                on_down();
                EventPropagation::Stop
            })
            .style(move |s| {
                s.flex_col()
                    .width_full()
                    .flex_shrink(0.0f32)
                    .border_bottom(1.0)
                    .border_color(config.get().color(LapceColor::LAPCE_BORDER))
            })
    }
}

/// Has the files under their folders, or each by itself.
struct TreeButton {
    review: ReviewData,
    config: Config,
}

impl IntoView for TreeButton {
    type V = AnyView;
    type Intermediate = AnyView;

    fn into_intermediate(self) -> AnyView {
        const NAME: &str = "Show as Tree";
        let Self { review, config } = self;
        let is_tree = {
            let review = review.clone();
            Memo::new(move |_| review.rows().is_tree())
        };
        let button = clickable_icon_base(
            || LapceIcons::REVIEW_TREE,
            Some(move || review.toggle_tree()),
            move || is_tree.get(),
            || false,
            config,
        )
        .semantics(move |node| {
            node.set_role(Role::Button);
            node.set_label(NAME);
            node.set_toggled(is_tree.get().into());
        })
        // Who clicks it goes on with the keys where they are.
        .on_event_cont(listener::PointerDown, |cx, _| cx.prevent_default())
        .style(move |s| navigable(s, &config.get()).flex_shrink(0.0f32));
        tooltip_label(config, button, || NAME).into_any()
    }
}

fn base_of(choice: &ReviewBase, answer: Option<&ReviewAnswer>) -> String {
    base_name(match (choice, answer) {
        (ReviewBase::Named(name), _) => name,
        (ReviewBase::Automatic, Some(Ok(review))) => &review.base,
        (ReviewBase::Automatic, _) => "Automatic",
    })
}

/// What the files of a review come to.
#[derive(Clone, PartialEq)]
struct Summary {
    files: String,
    since: Option<String>,
    lines: ChangedLines,
}

impl From<&Review> for Summary {
    fn from(review: &Review) -> Self {
        let commit = review.commit.as_deref();
        Self {
            files: files_of(review.files.len()),
            since: commit.map(|commit| {
                format!("since {}", commit.get(..7).unwrap_or(commit))
            }),
            lines: total(&review.files),
        }
    }
}

impl Summary {
    fn whole(&self, with_lines: bool) -> String {
        let mut whole = self.files.clone();
        if let Some(since) = &self.since {
            whole += &format!(" {since}");
        }
        if with_lines {
            let ChangedLines { added, removed } = self.lines;
            whole += &format!(", {added} added, {removed} removed");
        }
        whole
    }
}

pub(super) fn files_of(count: usize) -> String {
    match count {
        1 => "1 file".to_string(),
        count => format!("{count} files"),
    }
}

/// What is told while all files are marked or unmarked, whole and shorter.
fn words_from_on_all(OnAll { what, files }: OnAll) -> [String; 2] {
    let doing = match what {
        Whole::Mark => "Marking",
        Whole::TakeOff => "Unmarking",
    };
    [
        format!("{doing} {}...", files_of(files)),
        format!("{doing}..."),
    ]
}

/// What the line under the base shows. The commit gives way first, then the lines, and then what
/// is told of the marks has its shorter words, which are never cut.
#[derive(Clone, Debug, PartialEq)]
struct HeadParts {
    files: String,
    since: bool,
    lines: Option<ChangedLines>,
}

impl HeadParts {
    /// `progress` is what is told of the marks in the place of the number of files, whole and
    /// shorter.
    fn that_fit(
        found: &Summary,
        progress: Option<[String; 2]>,
        room: f64,
        width: impl Fn(&str) -> f64,
    ) -> Self {
        let files = match &progress {
            Some([whole, _]) => whole.clone(),
            None => found.files.clone(),
        };
        let counts = counts_width(&found.lines, &width);
        let taken = width(&files);
        let since = found.since.as_ref().filter(|_| progress.is_none());
        let since =
            since.is_some_and(|since| taken + width(since) + 4.0 + counts <= room);
        let lines = (taken + counts <= room).then_some(found.lines);
        Self {
            files: match progress {
                Some([_, short]) if taken > room => short,
                _ => files,
            },
            since,
            lines,
        }
    }
}

fn total(files: &[ReviewFile]) -> ChangedLines {
    let lines = files.iter().filter_map(|file| file.lines);
    lines.fold(
        ChangedLines {
            added: 0,
            removed: 0,
        },
        |all, lines| ChangedLines {
            added: all.added + lines.added,
            removed: all.removed + lines.removed,
        },
    )
}

/// The room that [`Counts`] take, with the gap before each.
pub(super) fn counts_width(
    lines: &ChangedLines,
    width: impl Fn(&str) -> f64,
) -> f64 {
    [('+', lines.added), ('-', lines.removed)]
        .iter()
        .filter(|(_, count)| *count > 0)
        .map(|(sign, count)| GAP + width(&format!("{sign}{count}")))
        .sum()
}

/// The lines that were added and removed, which are never cut short. A side without any is left
/// out.
pub(super) struct Counts {
    lines: Rc<dyn Fn() -> Option<ChangedLines>>,
    config: Config,
}

impl Counts {
    pub(super) fn new(
        lines: impl Fn() -> Option<ChangedLines> + 'static,
        config: Config,
    ) -> Self {
        let lines = Rc::new(lines);
        Self { lines, config }
    }
}

impl IntoView for Counts {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self { lines, config } = self;
        let part = move |sign: char, of: fn(ChangedLines) -> usize, color| {
            let count = move || lines().map(of).filter(|count| *count > 0);
            let shown = count.clone();
            Label::new(move || match count() {
                Some(count) => format!("{sign}{count}"),
                None => String::new(),
            })
            .style(move |s| {
                s.margin_left(GAP)
                    .flex_shrink(0.0f32)
                    .color(config.get().color(color))
                    .selectable(false)
                    .apply_if(shown().is_none(), |s| s.hide())
            })
        };
        Stack::new()
            .children((
                part.clone()('+', |l| l.added, LapceColor::SOURCE_CONTROL_ADDED),
                part('-', |l| l.removed, LapceColor::SOURCE_CONTROL_REMOVED),
            ))
            .style(|s| s.flex_shrink(0.0f32))
    }
}

/// Between the icon and the number of the comments.
const BESIDE_COMMENTS: f64 = 3.0;

/// The number of the comments of a file or a folder, while there are any.
pub(super) struct CommentsOfFile {
    pub(super) count: Memo<usize>,
    pub(super) on_press: Rc<dyn Fn()>,
    pub(super) config: Config,
}

impl IntoView for CommentsOfFile {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self {
            count,
            on_press,
            config,
        } = self;
        let icon = Svg::new(move || config.get().ui_svg(LapceIcons::COMMENT));
        Stack::horizontal()
            .children((
                icon.style(move |s| {
                    let config = config.get();
                    let size = config.ui.icon_size() as f32;
                    s.size(size, size)
                        .margin_right(BESIDE_COMMENTS)
                        .color(config.color(LapceColor::LAPCE_ICON_ACTIVE))
                }),
                Label::new(move || count.get().to_string()),
            ))
            .on_event_stop(listener::Click, move |_, _| on_press())
            .semantics(move |node| {
                node.set_role(Role::Button);
                node.set_label(match count.get() {
                    1 => "1 comment, go to the next".to_string(),
                    count => format!("{count} comments, go to the next"),
                });
            })
            .style(move |s| {
                s.items_center()
                    .margin_left(GAP)
                    .flex_shrink(0.0f32)
                    .selectable(false)
                    .cursor(CursorStyle::Pointer)
                    .apply_if(count.get() == 0, |s| s.hide())
            })
    }
}

/// What the number of comments and the mark of a row take.
pub(super) fn beside_width(
    comments: usize,
    reviewed: Reviewed,
    config: &LapceConfig,
) -> f64 {
    let ui = &config.ui;
    let comments = match comments {
        0 => 0.0,
        comments => {
            ui.icon_size() as f64
                + BESIDE_COMMENTS
                + text_width(&comments.to_string(), config)
                + GAP
        }
    };
    comments
        + match reviewed {
            Reviewed::None => 0.0,
            Reviewed::Part => ui.icon_size() as f64 + RowParts::BEFORE_SIGN,
            Reviewed::All => ui.font_size() as f64 + RowParts::BEFORE_SIGN,
        }
}

/// One file: its icon, its name and folder, its lines, and the sign of what became of it.
struct ReviewRow {
    file: ReviewFile,
    workspace: Option<PathBuf>,
    panel_width: RwSignal<f64>,
    place: Rc<dyn Fn() -> Option<TreeRow<RowKey>>>,
    selected: Rc<dyn Fn() -> bool>,
    on_open: Box<dyn Fn()>,
    on_enter: Box<dyn Fn()>,
    has_keys: Box<dyn Fn() -> bool>,
    comments: Rc<dyn Fn() -> usize>,
    on_comments: Rc<dyn Fn()>,
    reviewed: Rc<dyn Fn() -> Reviewed>,
    on_menu: Box<dyn Fn()>,
    config: Config,
}

impl ReviewRow {
    fn new(file: ReviewFile, config: Config) -> Self {
        Self {
            file,
            workspace: None,
            panel_width: RwSignal::new(f64::INFINITY),
            place: Rc::new(|| None),
            selected: Rc::new(|| false),
            on_open: Box::new(|| {}),
            on_enter: Box::new(|| {}),
            has_keys: Box::new(|| false),
            comments: Rc::new(|| 0),
            on_comments: Rc::new(|| {}),
            reviewed: Rc::new(|| Reviewed::None),
            on_menu: Box::new(|| {}),
            config,
        }
    }

    /// The folder that its paths are shown from.
    fn workspace(mut self, workspace: Option<&Path>) -> Self {
        self.workspace = workspace.map(Path::to_path_buf);
        self
    }

    fn panel_width(mut self, width: RwSignal<f64>) -> Self {
        self.panel_width = width;
        self
    }

    /// Where it stands in the tree, while the files are one. Its folder is left out there.
    fn place(
        mut self,
        place: impl Fn() -> Option<TreeRow<RowKey>> + 'static,
    ) -> Self {
        self.place = Rc::new(place);
        self
    }

    fn selected(mut self, selected: impl Fn() -> bool + 'static) -> Self {
        self.selected = Rc::new(selected);
        self
    }

    /// Whether the keys of the list are at this row.
    fn has_keys(mut self, has_keys: impl Fn() -> bool + 'static) -> Self {
        self.has_keys = Box::new(has_keys);
        self
    }

    /// For a double click.
    fn on_enter(mut self, on_enter: impl Fn() + 'static) -> Self {
        self.on_enter = Box::new(on_enter);
        self
    }

    fn on_open(mut self, on_open: impl Fn() + 'static) -> Self {
        self.on_open = Box::new(on_open);
        self
    }

    fn reviewed(mut self, reviewed: impl Fn() -> Reviewed + 'static) -> Self {
        self.reviewed = Rc::new(reviewed);
        self
    }

    fn on_menu(mut self, on_menu: impl Fn() + 'static) -> Self {
        self.on_menu = Box::new(on_menu);
        self
    }

    fn comments(mut self, comments: impl Fn() -> usize + 'static) -> Self {
        self.comments = Rc::new(comments);
        self
    }

    /// For a click on their number.
    fn on_comments(mut self, on_comments: impl Fn() + 'static) -> Self {
        self.on_comments = Rc::new(on_comments);
        self
    }

    fn shown<'a>(&self, path: &'a Path) -> &'a Path {
        let workspace = self.workspace.as_deref();
        workspace
            .and_then(|workspace| path.strip_prefix(workspace).ok())
            .unwrap_or(path)
    }

    /// The name that a renamed file had, after the last part of its folder if that is another.
    fn old_name(&self) -> Option<String> {
        let FileDiff::Renamed { old, new, .. } = &self.file.diff else {
            return None;
        };
        let name: &Path = old.file_name()?.as_ref();
        let folder = old.parent().filter(|folder| Some(*folder) != new.parent());
        let folder = folder.map(|folder| self.shown(folder));
        let old = match folder.and_then(Path::file_name) {
            Some(folder) => Path::new(folder).join(name),
            None => name.to_path_buf(),
        };
        Some(old.display().to_string())
    }
}

/// How wide the parts of a row are where nothing cuts them.
#[derive(Clone, PartialEq)]
pub(super) struct RowWidths {
    icon: f64,
    old: Option<f64>,
    arrow: f64,
    name: f64,
    folder: f64,
    counts: f64,
    /// Its first letters and "\u{2026}", the least that tells of it.
    folder_cut: f64,
}

impl RowWidths {
    /// Of a row that has nothing else but its counts.
    pub(super) fn of_a_name(icon: f64, name: f64, counts: f64) -> Self {
        Self {
            icon,
            old: None,
            arrow: 0.0,
            name,
            folder: 0.0,
            counts,
            folder_cut: 0.0,
        }
    }
}

/// The parts of a row that show beside its name.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct RowParts {
    old: bool,
    folder: bool,
    pub(super) counts: bool,
}

impl RowParts {
    /// Below this no row has counts. The line at the edge of the panel makes it 230.
    pub(super) const LEAST_FOR_COUNTS: f64 = 229.0;
    const LEAST_OF_OLD: f64 = 40.0;
    pub(super) const AFTER_ICON: f64 = 6.0;
    pub(super) const BEFORE_SIGN: f64 = 7.0 - LABEL_SLACK;
    const BESIDE_ARROW: f64 = 5.0 - LABEL_SLACK;

    /// The folder gives way first, then the old name, then the counts, and the name last. `beside`
    /// is what the number of comments, the mark and the depth of the row take.
    pub(super) fn that_fit(of: &RowWidths, beside: f64, panel: f64) -> Self {
        let icons = 2.0 * of.icon + Self::AFTER_ICON + Self::BEFORE_SIGN + beside;
        let all = panel - 2.0 * PADDING - icons;
        // Less than a point is not seen.
        let is_whole = |room: f64| of.name - room < 1.0;
        let counts = panel >= Self::LEAST_FOR_COUNTS && is_whole(all - of.counts);
        let mut room = all - of.name - if counts { of.counts } else { 0.0 };
        // Where the counts have gone for the name, the two others have gone before them.
        let is_wide = panel < Self::LEAST_FOR_COUNTS || counts;
        let arrow = of.arrow + 2.0 * Self::BESIDE_ARROW;
        let old = of
            .old
            .filter(|old| is_wide && room - arrow >= old.min(Self::LEAST_OF_OLD));
        room -= old.map_or(0.0, |old| arrow + old);
        Self {
            old: old.is_some(),
            folder: is_wide
                && of.folder > 0.0
                && room - GAP >= of.folder.min(of.folder_cut),
            counts,
        }
    }
}

impl IntoView for ReviewRow {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let config = self.config;
        let panel_width = self.panel_width;
        let path = self.file.diff.path().clone();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let name = name.into_owned();
        let old_name = self.old_name();
        let folder = self.shown(&path).parent().unwrap_or("".as_ref());
        let folder = folder.display().to_string();
        let place = self.place.clone();
        let place = Memo::new(move |_| place());
        let is_in_tree = place.with_untracked(Option::is_some);
        let folder = if is_in_tree { String::new() } else { folder };
        // Its icon stands under the name of its folder.
        let indent = Memo::new(move |_| {
            let icon = config.get().ui.icon_size() as f64 + RowParts::AFTER_ICON;
            let level = place.with(|place| Some(place.as_ref()?.level));
            level.map_or(0.0, |level| (level as f64 - 1.0) * DEEPER + icon)
        });
        let opens = !self.file.is_repository;
        let (sign, kind, color) = match self.file.diff.kind() {
            FileDiffKind::Modified => (
                LapceIcons::SCM_DIFF_MODIFIED,
                "modified",
                LapceColor::SOURCE_CONTROL_MODIFIED,
            ),
            FileDiffKind::Added => (
                LapceIcons::SCM_DIFF_ADDED,
                "added",
                LapceColor::SOURCE_CONTROL_ADDED,
            ),
            FileDiffKind::Deleted => (
                LapceIcons::SCM_DIFF_REMOVED,
                "deleted",
                LapceColor::SOURCE_CONTROL_REMOVED,
            ),
            FileDiffKind::Renamed => (
                LapceIcons::SCM_DIFF_RENAMED,
                "renamed",
                LapceColor::SOURCE_CONTROL_MODIFIED,
            ),
        };
        let lines = self.file.lines;
        let told_lines = lines
            .map(|lines| {
                format!(", {} added, {} removed", lines.added, lines.removed)
            })
            .unwrap_or_default();
        let description = {
            let what = match &self.file.diff {
                _ if !opens => "a repository of its own".to_string(),
                FileDiff::Renamed { old, .. } => {
                    format!("renamed from {}", self.shown(old).display())
                }
                _ => kind.to_string(),
            };
            let folder = match folder.as_str() {
                "" => String::new(),
                folder => format!(", {folder}"),
            };
            format!("{what}{folder}{told_lines}")
        };
        let comments = Memo::new({
            let comments = self.comments.clone();
            move |_| comments()
        });
        let reviewed = Memo::new({
            let reviewed = self.reviewed.clone();
            move |_| reviewed()
        });
        // What is reviewed has its tick in the place of its lines.
        let lines_left = move || lines.filter(|_| reviewed.get() != Reviewed::All);
        let parts = {
            let (name, old, folder) =
                (name.clone(), old_name.clone(), folder.clone());
            let folder_start: String = folder.chars().take(3).collect();
            let widths = Memo::new(move |_| {
                let config = config.get();
                let width = |text: &str| text_width(text, &config);
                let counts =
                    lines_left().map_or(0.0, |lines| counts_width(&lines, width));
                RowWidths {
                    icon: config.ui.icon_size() as f64,
                    old: old.as_deref().map(width),
                    arrow: if old.is_some() {
                        width("\u{2192}")
                    } else {
                        0.0
                    },
                    name: width(&name),
                    folder: width(&folder),
                    counts,
                    folder_cut: width(&format!("{folder_start}\u{2026}")),
                }
            });
            Memo::new(move |_| {
                let beside =
                    beside_width(comments.get(), reviewed.get(), &config.get())
                        + indent.get();
                widths.with(|widths| {
                    RowParts::that_fit(widths, beside, panel_width.get())
                })
            })
        };
        let dim = move |s: Style| {
            s.color(config.get().color(LapceColor::PANEL_FOREGROUND_DIM))
        };
        let whole_path = self.shown(&path).display().to_string();
        let is_filled = self.selected.clone();
        let name_label =
            Label::new(name.clone()).style(|s| s.width_full().text_ellipsis());
        let name_label = tooltip_label(config, name_label, move || {
            let has_counts = parts.get_untracked().counts
                && reviewed.get_untracked() != Reviewed::All;
            let left_out = if has_counts { "" } else { told_lines.as_str() };
            format!("{whole_path}{left_out}")
        })
        .style(move |s| {
            s.min_width(0.0)
                .apply_if(parts.get().counts, |s| s.flex_shrink(0.0f32))
                // It is not to be read on the filled row.
                .apply_if(reviewed.get() == Reviewed::All && !is_filled(), dim)
        });
        let has_old = old_name.is_some();
        let words = Stack::new()
            .children((
                Label::new(old_name.unwrap_or_default()).style(move |s| {
                    // All that is cut is cut from this, and nothing from the name.
                    dim(s)
                        .min_width(0.0)
                        .flex_shrink(1000.0f32)
                        .text_ellipsis()
                        .apply_if(!parts.get().old, |s| s.hide())
                }),
                Label::new("\u{2192}").style(move |s| {
                    dim(s)
                        .flex_shrink(0.0f32)
                        .margin_horiz(RowParts::BESIDE_ARROW)
                        .apply_if(!has_old || !parts.get().old, |s| s.hide())
                }),
                name_label,
                Label::new(folder).style(move |s| {
                    dim(s)
                        .margin_left(GAP)
                        .min_width(0.0)
                        .flex_grow(1.0f32)
                        .flex_basis(0.0)
                        .text_ellipsis()
                        .apply_if(!parts.get().folder, |s| s.hide())
                }),
            ))
            .style(|s| {
                s.items_center()
                    .flex_grow(1.0f32)
                    .flex_basis(0.0)
                    .min_width(0.0)
            });
        let icon_path = path.clone();
        let Self {
            selected,
            on_open,
            on_enter,
            has_keys,
            on_menu,
            on_comments,
            ..
        } = self;
        let is_selected = selected.clone();
        Stack::new()
            .children((
                bar_of_keys(has_keys, config),
                Svg::new(move || config.get().file_svg(&path).0).style(move |s| {
                    let config = config.get();
                    let size = config.ui.icon_size() as f32;
                    s.size(size, size)
                        .flex_shrink(0.0f32)
                        .margin_right(RowParts::AFTER_ICON)
                        .apply_opt(config.file_svg(&icon_path).1, Style::color)
                }),
                words,
                CommentsOfFile {
                    count: comments,
                    on_press: on_comments,
                    config,
                },
                Counts::new(
                    move || lines_left().filter(|_| parts.get().counts),
                    config,
                ),
                RowMark::new(reviewed, config)
                    .into_view()
                    .style(|s| s.margin_left(RowParts::BEFORE_SIGN)),
                Svg::new(move || config.get().ui_svg(sign)).style(move |s| {
                    let config = config.get();
                    let size = config.ui.icon_size() as f32;
                    s.size(size, size)
                        .flex_shrink(0.0f32)
                        .margin_left(RowParts::BEFORE_SIGN)
                        .color(config.color(color))
                }),
            ))
            .on_event_stop(listener::Click, move |_, _| on_open())
            .on_event_stop(listener::DoubleClick, move |_, _| on_enter())
            .on_event_stop(listener::SecondaryClick, move |_, _| on_menu())
            .semantics(move |node| {
                match place.get() {
                    Some(place) => {
                        node.set_role(Role::TreeItem);
                        node.set_level(place.level);
                        node.set_position_in_set(place.place);
                        node.set_size_of_set(place.siblings);
                    }
                    None => node.set_role(Role::ListBoxOption),
                }
                node.set_label(name.clone());
                node.set_description(match reviewed.get() {
                    Reviewed::None => description.clone(),
                    reviewed => format!("{description}, {}", words_of(reviewed)),
                });
                node.set_selected(selected());
            })
            .style(move |s| {
                let config = config.get();
                s.width_full()
                    .items_center()
                    .padding_right(PADDING)
                    .padding_left(PADDING + indent.get())
                    .selectable(false)
                    .apply_if(is_selected(), |s| {
                        s.background(
                            config.color(LapceColor::PANEL_CURRENT_BACKGROUND),
                        )
                    })
                    .apply_if(opens, |s| {
                        s.cursor(CursorStyle::Pointer).hover(|s| {
                            s.background(
                                config.color(LapceColor::PANEL_HOVERED_BACKGROUND),
                            )
                        })
                    })
            })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use lapce_rpc::source_control::{Review, ReviewError};

    use super::{
        Kind, OnAll, RowParts, RowWidths, Said, Whole, in_place_of_list,
        words_from_on_all,
    };

    #[test]
    fn what_goes_on_ends_in_three_dots_at_each_width() {
        let of = |what| words_from_on_all(OnAll { what, files: 3000 });
        assert_eq!(of(Whole::Mark), ["Marking 3000 files...", "Marking..."]);
        let taking = ["Unmarking 3000 files...", "Unmarking..."];
        assert_eq!(of(Whole::TakeOff), taking);
    }

    #[test]
    fn it_says_no_changes_only_once_there_is_an_answer() {
        let says = |answer| in_place_of_list(true, answer).unwrap();
        let plain = |text: &str| Said::new(Kind::Plain, text);
        assert_eq!(says(None), plain("Looking at the changes."));
        let review = Review {
            base: "refs/heads/main".to_string(),
            commit: None,
            is_related: true,
            files: Vec::new(),
            content: None,
        };
        let answer = Ok(Arc::new(review));
        assert_eq!(says(Some(&answer)), plain("No changes since main."));
        let failed = Err(ReviewError::Git("it is locked".to_string()));
        let told = Said::new(Kind::Error, "git can't compare.").more("it is locked");
        assert_eq!(says(Some(&failed)), told);
        let gone = Err(ReviewError::UnknownBase("refs/tags/v1".to_string()));
        let told = Said::new(Kind::Warning, "There is no branch or tag \"v1\".");
        assert_eq!(says(Some(&gone)), told);
        for answer in [None, Some(&answer)] {
            let says = in_place_of_list(false, answer).unwrap();
            assert_eq!(says, plain("No folder is open."));
        }
    }

    /// By the width of the panel, "o" for the old name, "f" for the folder and "c" for the counts.
    #[test]
    fn a_row_gives_way_by_its_folder_its_old_name_and_its_counts() {
        let parts =
            |panel: f64, old: Option<f64>, name: f64, counts: f64, comments| {
                let widths = RowWidths {
                    icon: 13.0,
                    old,
                    arrow: 10.0,
                    name,
                    folder: 90.0,
                    counts,
                    folder_cut: 8.0,
                };
                let parts = RowParts::that_fit(&widths, comments, panel);
                let shown =
                    [('o', parts.old), ('f', parts.folder), ('c', parts.counts)];
                let shown = shown.iter().filter(|(_, is_shown)| *is_shown);
                shown.map(|(part, _)| *part).collect::<String>()
            };
        // 58 go to the edges, the icon and the sign, 8 to the sides of the arrow.
        for (panel, old, name, counts, expected) in [
            (250.0, None, 100.0, 50.0, "fc"),
            (250.0, None, 129.0, 50.0, "fc"),
            (250.0, None, 130.0, 50.0, "c"),
            (250.0, None, 142.9, 50.0, "c"),
            (250.0, None, 143.0, 50.0, ""),
            (229.0, None, 121.9, 50.0, "c"),
            (228.0, None, 20.0, 50.0, "f"),
            (420.0, Some(60.0), 100.0, 50.0, "ofc"),
            (250.0, Some(60.0), 61.0, 50.0, "oc"),
            (250.0, Some(60.0), 84.0, 50.0, "oc"),
            (250.0, Some(60.0), 85.0, 50.0, "fc"),
            (250.0, Some(30.0), 94.0, 50.0, "oc"),
            (250.0, Some(30.0), 95.0, 50.0, "fc"),
            (250.0, Some(60.0), 142.0, 80.0, ""),
            (180.0, Some(60.0), 61.0, 50.0, "o"),
        ] {
            let told = format!("{panel}, {old:?}, {name}, {counts}");
            assert_eq!(parts(panel, old, name, counts, 0.0), expected, "{told}");
            // The number of its comments takes from the room for the name.
            let beside = parts(panel, old, name - 15.0, counts, 15.0);
            assert_eq!(beside, expected, "{told}, with comments");
        }
    }
}
