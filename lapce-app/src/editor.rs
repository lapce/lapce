use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    str::FromStr,
    sync::Arc,
    time::Duration,
};

use crossbeam_channel::RecvTimeoutError;
use floem::{
    Timer, ViewId,
    kurbo::{Point, Rect, Vec2},
    menu::Menu,
    prelude::SignalTrack,
    reactive::{
        Effect, Memo, ReadSignal, RwSignal, Scope, SignalGet, SignalUpdate,
        SignalWith,
    },
    settle::PendingWork,
    ui_events::keyboard::Modifiers,
    ui_events::pointer::{
        PointerButton, PointerButtonEvent, PointerState, PointerUpdate,
    },
    views::editor::{
        Editor,
        command::CommandExecuted,
        id::EditorId,
        movement,
        text::Document,
        view::{
            DiffSection, DiffSectionKind, LineInfo, ScreenLines, ScreenLinesBase,
        },
        visual_line::{ConfigId, Lines, RVLine, TextLayoutProvider, VLine},
    },
    window::Window,
};
use floem_rope::{Rope, RopeDelta, Transformer};
use itertools::Itertools;
use lapce_core::{
    buffer::{
        InvalLines,
        rope_text::{RopeText, RopeTextVal},
    },
    command::{
        EditCommand, FocusCommand, MotionModeCommand, MultiSelectionCommand,
        ScrollCommand,
    },
    cursor::{ColPosition, Cursor, CursorAffinity, CursorMode},
    editor::EditType,
    mode::{Mode, MotionMode},
    movement::{LinePosition, Movement},
    rope_text_pos::RopeTextPosition,
    selection::{InsertDrift, SelRegion, Selection},
};
use lapce_rpc::{
    RpcError,
    disk::{DiskStamp, Overwrite},
    plugin::PluginId,
    proxy::ProxyResponse,
    source_control::INDEX,
};
use lsp_types::{
    CodeActionResponse, CompletionItem, CompletionTextEdit, GotoDefinitionResponse,
    HoverContents, InlayHint, InlayHintLabel, InlineCompletionTriggerKind, Location,
    MarkedString, MarkupKind, Range, TextEdit,
};
use serde::{Deserialize, Serialize};
use view::{StickyHeaderInfo, TEXT_FROM};

use self::{
    changes::Change,
    diff::DiffInfo,
    diff_rows::{DiffRows, Difference, Place, SectionKind, Side},
    location::{EditorLocation, EditorPosition},
};
use crate::{
    caret_note::{CaretNote, ReadOnly, Why},
    command::{
        CommandKind, InternalCommand, LapceCommand, LapceWorkbenchCommand, OnText,
    },
    completion::CompletionStatus,
    config::{LapceConfig, editor::WrapStyle},
    db::LapceDb,
    doc::{
        AfterSave, Doc, DocContent, DocumentHighlight, Once, SaveBy, hold_within,
        replaces_all,
    },
    editor_tab::EditorTabChild,
    find::Find,
    fuzzy::Letters,
    id::{DiffEditorId, EditorTabId},
    inline_completion::{InlineCompletionItem, InlineCompletionStatus},
    keypress::{KeyPressFocus, condition::Condition},
    lsp::path_from_url,
    main_split::{
        Editors, MainSplitData, SplitDirection, SplitMoveDirection, UnsavedText,
    },
    markdown::{
        MarkdownContent, from_marked_string, from_plaintext, parse_markdown,
    },
    panel::{
        call_hierarchy_view::CallHierarchyItemData,
        implementation_view::{init_implementation_root, map_to_location},
        kind::PanelKind,
    },
    review::{
        Step,
        commented::{CommentsShown, NoComment},
        diff_marks::{DiffMarks, LineMark},
        reviewed::Whole,
    },
    snippet::Snippet,
    tracing::*,
    window_tab::{CommonData, Focus, WindowTabData},
};
use commented_file::CommentedFile;
use first_line::FirstLine;

pub mod changes;
pub mod commented_file;
pub mod diff;
pub mod diff_counts;
pub mod diff_lines;
pub mod diff_rows;
pub mod diff_scroll;
pub mod diff_tab;
pub mod first_line;
pub mod gutter;
pub mod location;
pub mod reading;
pub mod unified;
pub mod view;

#[derive(Clone, Debug)]
pub enum InlineFindDirection {
    Left,
    Right,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct EditorInfo {
    pub content: DocContent,
    pub unsaved: Option<Rope>,
    /// Whether an untitled file has a text, which is kept apart from the layout.
    #[serde(default)]
    pub text_is_apart: bool,
    /// Whether the file had been on disk when the session was stored.
    #[serde(default)]
    pub was_on_disk: bool,
    /// What was on disk when the unsaved text was read from it or last saved.
    #[serde(default)]
    pub text_from: Option<DiskStamp>,
    pub offset: usize,
    pub scroll_offset: (f64, f64),
    /// The start of the first row in view, and how much of the row is above the view. The height in
    /// `scroll_offset` is another line's where lines wrap, before the rows above it are known.
    #[serde(default)]
    pub first_row: Option<(usize, f64)>,
    pub confirmed: Option<bool>,
}

impl EditorInfo {
    pub fn unsaved_text(&self) -> Option<UnsavedText> {
        self.unsaved.clone().map(|text| UnsavedText {
            text,
            was_on_disk: self.was_on_disk,
            text_from: self.text_from.clone(),
        })
    }

    pub fn to_data(
        &self,
        data: MainSplitData,
        editor_tab_id: EditorTabId,
    ) -> EditorId {
        let editors = &data.editors;
        let common = data.common.clone();
        let unsaved = self.unsaved_text();
        // A text that comes back can be newer than the tabs: this was a preview before it was typed.
        let is_confirmed = unsaved.is_some() || self.confirmed == Some(true);
        match &self.content {
            DocContent::File { path, .. } => {
                let (doc, _) = data.get_doc(path.clone(), unsaved);
                let editor = editors.make_from_doc(
                    data.scope,
                    doc,
                    Some(editor_tab_id),
                    None,
                    None,
                    common,
                );
                editor.confirmed.set(is_confirmed);
                editor.go_to_location(
                    EditorLocation {
                        path: path.clone(),
                        position: Some(EditorPosition::Offset(self.offset)),
                        scroll_offset: Some(Vec2::new(
                            self.scroll_offset.0,
                            self.scroll_offset.1,
                        )),
                        ignore_unconfirmed: false,
                        same_editor_tab: false,
                    },
                    None,
                );
                if let Some(row) = self.first_row {
                    let editor = editor.clone();
                    let doc = editor.doc();
                    doc.when_loaded(editor.scope, move || {
                        editor.go_to_saved_row(row)
                    });
                }

                editor.id()
            }
            DocContent::Local | DocContent::Both { .. } => {
                editors.new_local(data.scope, common)
            }
            DocContent::History(_) => editors.new_local(data.scope, common),
            DocContent::Scratch { name, folder, .. } => {
                let editor = editors.make_from_doc(
                    data.scope,
                    data.get_scratch_doc(name, folder.as_deref(), unsaved),
                    Some(editor_tab_id),
                    None,
                    None,
                    common,
                );
                editor.confirmed.set(is_confirmed);
                editor.id()
            }
        }
    }
}

#[derive(Clone)]
pub enum EditorViewKind {
    Normal,
    Diff(DiffInfo),
}

impl EditorViewKind {
    pub fn is_normal(&self) -> bool {
        match self {
            EditorViewKind::Normal => true,
            EditorViewKind::Diff(info) => info.is_file,
        }
    }
}

#[derive(Clone)]
pub struct OnScreenFind {
    pub active: bool,
    pub pattern: String,
    pub regions: Vec<SelRegion>,
}

pub type SnippetIndex = Vec<(usize, (usize, usize))>;

/// Tells the moves that an edit made elsewhere gives an editor's caret, along with the text, from
/// those made in the editor. The view goes to the caret after the latter alone.
#[derive(Debug, Default)]
struct MovedAlong {
    moves: Cell<u64>,
    /// Where the last move put the caret.
    to: RefCell<Option<Cursor>>,
}

/// A place in the text of a file.
struct PlaceToAsk {
    doc: Rc<Doc>,
    path: PathBuf,
    offset: usize,
}

/// The line that the button for a new comment is at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommentAt {
    /// The one that the pointer was moved over last.
    Line(usize),
    /// That of the caret, after a key.
    Caret,
}

/// What a double or a triple click selected. A drag after it goes on by words or lines.
#[derive(Clone, Debug)]
struct Clicked {
    cursor: Cursor,
    by_lines: bool,
    rev: u64,
}

/// Shares data between cloned instances as long as the signals aren't swapped out.
#[derive(Clone, Debug)]
pub struct EditorData {
    pub scope: Scope,
    pub editor_tab_id: RwSignal<Option<EditorTabId>>,
    pub diff_editor_id: RwSignal<Option<(EditorTabId, DiffEditorId)>>,
    pub confirmed: RwSignal<bool>,
    pub snippet: RwSignal<Option<SnippetIndex>>,
    pub inline_find: RwSignal<Option<InlineFindDirection>>,
    pub on_screen_find: RwSignal<OnScreenFind>,
    pub last_inline_find: RwSignal<Option<(InlineFindDirection, String)>>,
    pub find_focus: RwSignal<bool>,
    pub editor: Rc<Editor>,
    pub kind: RwSignal<EditorViewKind>,
    pub sticky_header_height: RwSignal<f64>,
    /// Where in the view the button was pressed, till the pointer moves.
    pressed_at: Rc<Cell<Option<Point>>>,
    /// How far below the top of the view the pressed line is, till the rows are there without the
    /// open comment that the press closed.
    pub press_that_closes: Rc<Cell<Option<f64>>>,
    /// As far below the top of the view is the line that a comment is opening at.
    pub line_that_stays: Rc<Cell<Option<f64>>>,
    /// The press before from the caret's row, if it closed a comment: the text can have moved.
    pressed_from_caret: Rc<Cell<Option<Vec2>>>,
    /// Set to have the view go to the caret, if it is not in view.
    pub show_caret: RwSignal<()>,
    moved_along: Rc<MovedAlong>,
    clicked: Rc<RefCell<Option<Clicked>>>,
    pub first_line: Rc<FirstLine>,
    pub common: Rc<CommonData>,
    pub sticky_header_info: RwSignal<StickyHeaderInfo>,
    /// The old and the new text, if this is a side of a difference.
    pub sides: RwSignal<Option<[DocSignal; 2]>>,
    /// Whether the keys are in the editor beside it, if this is a side of a difference.
    pub is_beside_keys: RwSignal<Option<Memo<bool>>>,
    /// The comments on the lines that it shows, if it can show some.
    pub comments: RwSignal<Option<CommentsShown>>,
    commented_file: CommentedFile,
}

impl EditorData {
    /// Whether its current line is lit, tracked. Of two sides that is the one with the keys.
    pub fn lights_current_line(&self) -> bool {
        self.is_beside_keys.get().is_none_or(|is| !is.get())
    }
}

impl PartialEq for EditorData {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl EditorData {
    /// `cx` is the editor's own scope, which `editor` was built in: disposing it ends the
    /// editor.
    fn new(
        cx: Scope,
        editor: Editor,
        editor_tab_id: Option<EditorTabId>,
        diff_editor_id: Option<(EditorTabId, DiffEditorId)>,
        confirmed: Option<RwSignal<bool>>,
        common: Rc<CommonData>,
    ) -> Self {
        let confirmed = confirmed.unwrap_or_else(|| cx.create_rw_signal(false));
        EditorData {
            scope: cx,
            editor_tab_id: cx.create_rw_signal(editor_tab_id),
            diff_editor_id: cx.create_rw_signal(diff_editor_id),
            confirmed,
            moved_along: Rc::default(),
            clicked: Rc::default(),
            first_line: Rc::default(),
            snippet: cx.create_rw_signal(None),
            inline_find: cx.create_rw_signal(None),
            on_screen_find: cx.create_rw_signal(OnScreenFind {
                active: false,
                pattern: "".to_string(),
                regions: Vec::new(),
            }),
            last_inline_find: cx.create_rw_signal(None),
            find_focus: cx.create_rw_signal(false),
            editor: Rc::new(editor),
            kind: cx.create_rw_signal(EditorViewKind::Normal),
            sticky_header_height: cx.create_rw_signal(0.0),
            pressed_at: Rc::default(),
            press_that_closes: Rc::default(),
            line_that_stays: Rc::default(),
            pressed_from_caret: Rc::default(),
            show_caret: cx.create_rw_signal(()),
            common,
            sticky_header_info: cx.create_rw_signal(StickyHeaderInfo::default()),
            sides: cx.create_rw_signal(None),
            is_beside_keys: cx.create_rw_signal(None),
            comments: cx.create_rw_signal(None),
            commented_file: CommentedFile::default(),
        }
    }

    /// Why the text takes no edit, where the person is told.
    pub fn read_only(&self) -> Option<ReadOnly> {
        if self.is_of_a_deleted_file() {
            return Some(ReadOnly::Deleted);
        }
        let is_reviewing = self.common.is_reviewing_untracked();
        self.doc().content.with_untracked(|content| match content {
            DocContent::History(history) if history.version == INDEX => {
                Some(ReadOnly::NotOnDisk)
            }
            DocContent::Both { .. } if is_reviewing => Some(ReadOnly::InReview),
            DocContent::Both { .. } => {
                let is_file = self.doc().both().is_some_and(|both| {
                    let new = both.doc(Side::Right).content;
                    new.with_untracked(DocContent::is_file)
                });
                Some(match is_file {
                    true => ReadOnly::OneColumn,
                    false => ReadOnly::NotOnDisk,
                })
            }
            _ if !is_reviewing => None,
            DocContent::History(_) => Some(ReadOnly::Old),
            // Nothing can be written in one that is no text.
            DocContent::File {
                read_only: true, ..
            }
            | DocContent::Local => None,
            DocContent::File { .. } | DocContent::Scratch { .. } => {
                Some(ReadOnly::InReview)
            }
        })
    }

    /// Whether typed text goes in. Tracks what that goes by.
    pub fn takes_text(&self) -> bool {
        self.common.reviewing.track();
        self.sides.track();
        let doc = self.doc_signal().get();
        doc.loaded.track();
        doc.buffer.track();
        !doc.content.with(|content| content.read_only())
            && self.read_only().is_none()
    }

    /// Whether this is a side of the difference of a file that is deleted, with no text typed since.
    pub fn is_of_a_deleted_file(&self) -> bool {
        let Some(sides) = self.sides.get_untracked() else {
            return false;
        };
        let [old, new] = sides.map(|doc| doc.get_untracked());
        let is_of_a_commit = old
            .content
            .with_untracked(|content| matches!(content, DocContent::History(_)));
        let is_file = new
            .content
            .with_untracked(|content| matches!(content, DocContent::File { .. }));
        is_of_a_commit
            && is_file
            && new.loaded()
            && !new.was_on_disk.get()
            && new.buffer.with_untracked(|buffer| buffer.is_empty())
    }

    pub fn show_note(&self, why: Why) {
        let editor_id = self.id();
        self.common
            .caret_note
            .set(Some(CaretNote { editor_id, why }));
    }

    /// Create a new local editor.
    ///
    /// You should prefer calling [`Editors::make_local`] / [`Editors::new_local`] instead to
    /// register the editor.
    pub fn new_local(cx: Scope, editors: Editors, common: Rc<CommonData>) -> Self {
        Self::new_local_id(cx, EditorId::next(), editors, common)
    }

    /// Create a new local editor with the given id.
    ///
    /// You should prefer calling [`Editors::make_local`] / [`Editors::new_local`] instead to
    /// register the editor.
    pub fn new_local_id(
        cx: Scope,
        editor_id: EditorId,
        editors: Editors,
        common: Rc<CommonData>,
    ) -> Self {
        let cx = cx.create_child();
        let doc = Rc::new(Doc::new_local(cx, editors, common.clone()));
        let editor = doc.create_editor(cx, editor_id, true);
        Self::new(cx, editor, None, None, None, common)
    }

    /// Create a new editor with a specific doc.
    ///
    /// You should prefer calling [`Editors::new_editor_doc`] / [`Editors::make_from_doc`] instead.
    pub fn new_doc(
        cx: Scope,
        doc: Rc<Doc>,
        editor_tab_id: Option<EditorTabId>,
        diff_editor_id: Option<(EditorTabId, DiffEditorId)>,
        confirmed: Option<RwSignal<bool>>,
        common: Rc<CommonData>,
    ) -> Self {
        let cx = cx.create_child();
        let editor = doc.create_editor(cx, EditorId::next(), false);
        Self::new(cx, editor, editor_tab_id, diff_editor_id, confirmed, common)
    }

    /// Moves the caret along with the text, for an edit that this editor did not make. The view does
    /// not go to it.
    pub fn move_caret_along(&self, cursor: Cursor) {
        let moves = &self.moved_along.moves;
        moves.set(moves.get() + 1);
        self.moved_along.to.replace(Some(cursor.clone()));
        self.cursor().set(cursor);
    }

    /// Makes an edit here that nobody made with this caret, so that the view stays.
    fn edit_without_caret(&self, edit: impl FnOnce()) {
        Effect::batch(|| {
            edit();
            self.move_caret_along(self.cursor().get_untracked());
        });
    }

    /// Puts the caret where an edit made here leaves it.
    fn set_cursor_after_edit(&self, cursor: Cursor) {
        self.moved_along.to.take();
        self.cursor().set(cursor);
    }

    /// Whether `cursor` is where an edit made elsewhere has moved it since `seen` was last given
    /// here.
    fn has_moved_along(&self, seen: &Cell<Option<u64>>, cursor: &Cursor) -> bool {
        let moves = self.moved_along.moves.get();
        seen.replace(Some(moves)).is_some_and(|seen| seen != moves)
            && self.moved_along.to.borrow().as_ref() == Some(cursor)
    }

    /// Swap out the document this editor is for
    pub fn update_doc(&self, doc: Rc<Doc>) {
        let style = doc.styling();
        self.first_line.doc_is_another();
        self.editor.update_doc(doc, Some(style));
    }

    /// Create a new editor using the same underlying [`Doc`]
    pub fn copy(
        &self,
        cx: Scope,
        editor_tab_id: Option<EditorTabId>,
        diff_editor_id: Option<(EditorTabId, DiffEditorId)>,
        confirmed: Option<RwSignal<bool>>,
    ) -> Self {
        let editor = Self::new_doc(
            cx,
            self.doc(),
            editor_tab_id,
            diff_editor_id,
            confirmed,
            self.common.clone(),
        );
        if confirmed.is_none() {
            editor.confirmed.set(true);
        }
        match self.scroll_of_comments() {
            Some(_) => editor.begin_with(self.first_row()),
            None => editor.first_line.copy_from(&self.first_line),
        }
        editor.editor.cursor.set(self.editor.cursor.get_untracked());
        editor
            .editor
            .viewport
            .set(self.editor.viewport.get_untracked());
        editor.editor.scroll_to.set(Some(
            self.editor.viewport.get_untracked().origin().to_vec2(),
        ));
        editor
            .editor
            .last_movement
            .set(self.editor.last_movement.get_untracked());

        editor
    }

    /// Has what is done with the caret go on from another editor of the same text.
    pub fn take_caret_of(&self, other: &EditorData) {
        self.move_caret_along(other.cursor().get_untracked());
        self.take_keys_of(other);
    }

    /// Has the keys go on as in another editor, but for the caret's place.
    pub fn take_keys_of(&self, other: &EditorData) {
        let last_movement = other.editor.last_movement.get_untracked();
        self.editor.last_movement.set(last_movement);
        let last_find = other.last_inline_find.get_untracked();
        self.last_inline_find.set(last_find);
        self.find_focus.set(other.find_focus.get_untracked());
    }

    /// Ends what would go on once this editor is shown again.
    pub fn wait_for_nothing(&self) {
        self.find_focus.set(false);
        self.inline_find.set(None);
        self.quit_on_screen_find();
        self.active().set(false);
        self.clicked.take();
        if self.common.hover.editor_id.get_untracked() == self.id() {
            self.common.hover.active.set(false);
        }
        self.set_mouse_hover_timer(None);
    }

    pub fn id(&self) -> EditorId {
        self.editor.id()
    }

    pub fn editor_info(&self, _data: &WindowTabData) -> EditorInfo {
        let offset = self.cursor().get_untracked().offset();
        let mut scroll_offset = self.viewport().get_untracked().origin();
        if let Some(y) = self.first_line.goes_to() {
            scroll_offset.y = y;
        }
        let doc = self.doc();
        let (unsaved, was_on_disk, text_from) = match doc.unsaved_text() {
            Some(unsaved) => {
                (Some(unsaved.text), unsaved.was_on_disk, unsaved.text_from)
            }
            None => (None, doc.was_on_disk.get(), None),
        };
        EditorInfo {
            content: doc.content.get_untracked(),
            text_from,
            unsaved,
            text_is_apart: false,
            was_on_disk,
            offset,
            scroll_offset: (scroll_offset.x, scroll_offset.y),
            first_row: self.row_to_save(),
            confirmed: Some(self.confirmed.get_untracked()),
        }
    }

    pub fn cursor(&self) -> RwSignal<Cursor> {
        self.editor.cursor
    }

    pub fn viewport(&self) -> RwSignal<Rect> {
        self.editor.viewport
    }

    pub fn window_origin(&self) -> RwSignal<Point> {
        self.editor.window_origin
    }

    pub fn scroll_delta(&self) -> RwSignal<Vec2> {
        self.editor.scroll_delta
    }

    /// Where the view is to go, from the start of the text as [`Self::viewport`] is.
    pub fn scroll_to(&self) -> RwSignal<Option<Vec2>> {
        self.editor.scroll_to
    }

    pub fn active(&self) -> RwSignal<bool> {
        self.editor.active
    }

    /// Get the line information for lines on the screen.
    pub fn screen_lines(&self) -> Memo<ScreenLines> {
        self.editor.screen_lines
    }

    pub fn doc(&self) -> Rc<Doc> {
        let doc = self.editor.doc();
        let Ok(doc) = (doc as Rc<dyn ::std::any::Any>).downcast() else {
            panic!("doc is not Rc<Doc>");
        };

        doc
    }

    /// The editor's document, or `None` once the editor's scope has ended. [`Editors`] can still
    /// hold such an editor.
    pub fn try_doc_untracked(&self) -> Option<Rc<Doc>> {
        let doc: Rc<dyn ::std::any::Any> = self.editor.try_doc_untracked()?;
        doc.downcast().ok()
    }

    /// The signal for the editor's document.
    pub fn doc_signal(&self) -> DocSignal {
        DocSignal {
            inner: self.editor.doc_signal(),
        }
    }

    pub fn text(&self) -> Rope {
        self.editor.text()
    }

    pub fn rope_text(&self) -> RopeTextVal {
        self.editor.rope_text()
    }

    fn run_edit_command(&self, cmd: &EditCommand) -> CommandExecuted {
        let doc = self.doc();
        let text = self.editor.rope_text();
        let is_local = doc.content.with_untracked(|content| content.is_local());
        let is_insert = self.cursor().with_untracked(Cursor::is_insert);
        let is_modal = self.editor.es.with_untracked(|s| s.modal());
        let modal = (is_modal || self.is_read() && !is_insert) && !is_local;
        let smart_tab = self
            .common
            .config
            .with_untracked(|config| config.editor.smart_tab);
        let doc_before_edit = text.text().clone();
        let mut cursor = self.editor.cursor.get_untracked();
        let mut register = self.common.register.get_untracked();

        let yank_data =
            if let lapce_core::cursor::CursorMode::Visual { .. } = &cursor.mode {
                Some(cursor.yank(&text))
            } else {
                None
            };

        let deltas = Effect::batch(|| {
            doc.do_edit(&mut cursor, cmd, modal, &mut register, smart_tab)
        });

        if !modal
            && matches!(cmd, EditCommand::Undo | EditCommand::Redo)
            && !cursor.is_insert()
        {
            cursor.set_insert(Selection::caret(cursor.offset(), cursor.affinity()));
        }

        if !deltas.is_empty() {
            if let Some(data) = yank_data {
                register.add_delete(data);
            }
        }

        if *cmd == EditCommand::NormalMode {
            cursor.motion_mode = None;
        }
        self.set_cursor_after_edit(cursor);
        self.editor.register.set(register);

        if show_completion(cmd, &doc_before_edit, &deltas) {
            self.update_completion(false);
        } else {
            self.cancel_completion();
        }

        if *cmd == EditCommand::InsertNewLine {
            // Cancel so that there's no flickering
            self.cancel_inline_completion();
            self.update_inline_completion(InlineCompletionTriggerKind::Automatic);
            self.quit_on_screen_find();
        } else if show_inline_completion(cmd) {
            self.update_inline_completion(InlineCompletionTriggerKind::Automatic);
        } else {
            self.cancel_inline_completion();
        }

        self.apply_deltas(&deltas);
        if let EditCommand::NormalMode = cmd {
            self.snippet.set(None);
            self.quit_on_screen_find();
        }

        CommandExecuted::Yes
    }

    fn run_motion_mode_command(
        &self,
        cmd: &MotionModeCommand,
        count: Option<usize>,
    ) -> CommandExecuted {
        let count = count.unwrap_or(1);
        let motion_mode = match cmd {
            MotionModeCommand::MotionModeDelete => MotionMode::Delete { count },
            MotionModeCommand::MotionModeIndent => MotionMode::Indent,
            MotionModeCommand::MotionModeOutdent => MotionMode::Outdent,
            MotionModeCommand::MotionModeYank => MotionMode::Yank { count },
        };
        let mut cursor = self.editor.cursor.get_untracked();
        let mut register = self.common.register.get_untracked();

        movement::do_motion_mode(
            &self.editor,
            &*self.doc(),
            &mut cursor,
            motion_mode,
            &mut register,
        );

        self.set_cursor_after_edit(cursor);
        self.common.register.set(register);

        CommandExecuted::Yes
    }

    fn run_multi_selection_command(
        &self,
        cmd: &MultiSelectionCommand,
    ) -> CommandExecuted {
        let mut cursor = self.editor.cursor.get_untracked();
        let rope_text = self.rope_text();
        let doc = self.doc();
        let config = self.common.config.get_untracked();

        // This is currently special-cased in Lapce because floem editor does not have 'find'
        match cmd {
            MultiSelectionCommand::SelectAllCurrent => {
                if let CursorMode::Insert(mut selection) = cursor.mode.clone() {
                    if !selection.is_empty() {
                        let find = doc.find();

                        let first = selection.first().unwrap();
                        let (start, end) = if first.is_caret() {
                            rope_text.select_word(first.start)
                        } else {
                            (first.min(), first.max())
                        };
                        let search_str = rope_text.slice_to_cow(start..end);
                        let case_sensitive = find.case_sensitive(false);
                        let multicursor_case_sensitive =
                            config.editor.multicursor_case_sensitive;
                        let case_sensitive =
                            multicursor_case_sensitive || case_sensitive;
                        // let search_whole_word = config.editor.multicursor_whole_words;
                        find.set_case_sensitive(case_sensitive);
                        find.set_find(&search_str);
                        let mut offset = 0;
                        while let Some((start, end)) =
                            find.next(rope_text.text(), offset, false, false)
                        {
                            offset = end;
                            selection.add_region(SelRegion::new(
                                start,
                                end,
                                CursorAffinity::Backward,
                                None,
                            ));
                        }
                    }
                    cursor.set_insert(selection);
                }
            }
            MultiSelectionCommand::SelectNextCurrent => {
                if let CursorMode::Insert(mut selection) = cursor.mode.clone() {
                    if !selection.is_empty() {
                        let mut had_caret = false;
                        for region in selection.regions_mut() {
                            if region.is_caret() {
                                had_caret = true;
                                let (start, end) =
                                    rope_text.select_word(region.start);
                                region.start = start;
                                region.end = end;
                            }
                        }
                        if !had_caret {
                            let find = doc.find();

                            let r = selection.last_inserted().unwrap();
                            let search_str =
                                rope_text.slice_to_cow(r.min()..r.max());
                            let case_sensitive = find.case_sensitive(false);
                            let case_sensitive =
                                config.editor.multicursor_case_sensitive
                                    || case_sensitive;
                            // let search_whole_word =
                            // config.editor.multicursor_whole_words;
                            find.set_case_sensitive(case_sensitive);
                            find.set_find(&search_str);
                            let mut offset = r.max();
                            let mut seen = HashSet::new();
                            while let Some((start, end)) =
                                find.next(rope_text.text(), offset, false, true)
                            {
                                if !selection
                                    .regions()
                                    .iter()
                                    .any(|r| r.min() == start && r.max() == end)
                                {
                                    selection.add_region(SelRegion::new(
                                        start,
                                        end,
                                        CursorAffinity::Backward,
                                        None,
                                    ));
                                    break;
                                }
                                if seen.contains(&end) {
                                    break;
                                }
                                offset = end;
                                seen.insert(offset);
                            }
                        }
                    }
                    cursor.set_insert(selection);
                }
            }
            MultiSelectionCommand::SelectSkipCurrent => {
                if let CursorMode::Insert(mut selection) = cursor.mode.clone() {
                    if !selection.is_empty() {
                        let r = selection.last_inserted().unwrap();
                        if r.is_caret() {
                            let (start, end) = rope_text.select_word(r.start);
                            selection.replace_last_inserted_region(SelRegion::new(
                                start,
                                end,
                                CursorAffinity::Backward,
                                None,
                            ));
                        } else {
                            let find = doc.find();

                            let search_str =
                                rope_text.slice_to_cow(r.min()..r.max());
                            find.set_find(&search_str);
                            let mut offset = r.max();
                            let mut seen = HashSet::new();
                            while let Some((start, end)) =
                                find.next(rope_text.text(), offset, false, true)
                            {
                                if !selection
                                    .regions()
                                    .iter()
                                    .any(|r| r.min() == start && r.max() == end)
                                {
                                    selection.replace_last_inserted_region(
                                        SelRegion::new(
                                            start,
                                            end,
                                            CursorAffinity::Backward,
                                            None,
                                        ),
                                    );
                                    break;
                                }
                                if seen.contains(&end) {
                                    break;
                                }
                                offset = end;
                                seen.insert(offset);
                            }
                        }
                    }
                    cursor.set_insert(selection);
                }
            }
            _ => {
                movement::do_multi_selection(&self.editor, &mut cursor, cmd);
                // An undone selection can be one from before an edit made the text shorter.
                hold_within(&mut cursor, rope_text.text());
            }
        };

        self.editor.cursor.set(cursor);
        // self.cancel_signature();
        self.cancel_completion();
        self.cancel_inline_completion();
        CommandExecuted::Yes
    }

    fn run_move_command(
        &self,
        movement: &Movement,
        count: Option<usize>,
        mods: Modifiers,
    ) -> CommandExecuted {
        self.common.hover.active.set(false);
        if movement.is_jump()
            && movement != &self.editor.last_movement.get_untracked()
        {
            if let Some((path, offset)) = self.place_in_file() {
                let scroll_offset =
                    self.viewport().get_untracked().origin().to_vec2();
                self.common.internal_command.send(
                    InternalCommand::SaveJumpLocation {
                        path,
                        offset,
                        scroll_offset,
                    },
                );
            }
        }
        self.editor.last_movement.set(movement.clone());

        // A number that is given is one of the file.
        let of_both;
        let movement = match (movement, self.doc().both()) {
            (Movement::Line(LinePosition::Line(line)), Some(both)) => {
                let line = both.line_of_the_file(line.saturating_sub(1));
                of_both = Movement::Line(LinePosition::Line(line + 1));
                &of_both
            }
            _ => movement,
        };
        let mut cursor = self.cursor().get_untracked();
        let move_by = |cursor: &mut Cursor, count: usize| {
            self.common.register.update(|register| {
                movement::move_cursor(
                    &self.editor,
                    &*self.doc(),
                    cursor,
                    movement,
                    count,
                    mods.shift(),
                    register,
                )
            })
        };
        let count = count.unwrap_or(1);
        match self.diff_rows() {
            Some((rows, side))
                if is_step(movement) && cursor.motion_mode.is_none() =>
            {
                let rows = rows.get_untracked();
                for _ in 0..count {
                    self.lay_out_around_carets(&cursor);
                    move_by(&mut cursor, 1);
                    self.go_over_hidden_lines(&mut cursor, movement, &rows, side);
                }
            }
            _ => move_by(&mut cursor, count),
        }

        self.editor.cursor.set(cursor);

        if self.snippet.with_untracked(|s| s.is_some()) {
            self.snippet.update(|snippet| {
                let offset = self.editor.cursor.get_untracked().offset();
                let mut within_region = false;
                for (_, (start, end)) in snippet.as_mut().unwrap() {
                    if offset >= *start && offset <= *end {
                        within_region = true;
                        break;
                    }
                }
                if !within_region {
                    *snippet = None;
                }
            })
        }
        self.cancel_completion();
        CommandExecuted::Yes
    }

    pub fn run_scroll_command(
        &self,
        cmd: &ScrollCommand,
        count: Option<usize>,
        mods: Modifiers,
    ) -> CommandExecuted {
        let prev_completion_index = self
            .common
            .completion
            .with_untracked(|c| c.active.get_untracked());

        match cmd {
            ScrollCommand::PageUp => {
                self.editor.page_move(false, mods);
            }
            ScrollCommand::PageDown => {
                self.editor.page_move(true, mods);
            }
            ScrollCommand::ScrollUp => {
                self.scroll(false, count.unwrap_or(1), mods);
            }
            ScrollCommand::ScrollDown => {
                self.scroll(true, count.unwrap_or(1), mods);
            }
            // TODO:
            ScrollCommand::CenterOfWindow => {}
            ScrollCommand::TopOfWindow => {}
            ScrollCommand::BottomOfWindow => {}
        }

        let current_completion_index = self
            .common
            .completion
            .with_untracked(|c| c.active.get_untracked());

        if prev_completion_index != current_completion_index {
            self.common.completion.with_untracked(|c| {
                let cursor_offset = self.cursor().with_untracked(|c| c.offset());
                c.update_document_completion(self, cursor_offset);
            });
        }

        CommandExecuted::Yes
    }

    pub fn run_focus_command(
        &self,
        cmd: &FocusCommand,
        _count: Option<usize>,
        mods: Modifiers,
    ) -> CommandExecuted {
        // TODO(minor): Evaluate whether we should split this into subenums,
        // such as actions specific to the actual editor pane, movement, and list movement.
        let prev_completion_index = self
            .common
            .completion
            .with_untracked(|c| c.active.get_untracked());

        match cmd {
            FocusCommand::ModalClose => {
                self.cancel_completion();
            }
            FocusCommand::SplitVertical => {
                if let Some(editor_tab_id) =
                    self.editor_tab_id.read_only().get_untracked()
                {
                    self.common.internal_command.send(InternalCommand::Split {
                        direction: SplitDirection::Vertical,
                        editor_tab_id,
                    });
                } else if let Some((editor_tab_id, _)) =
                    self.diff_editor_id.get_untracked()
                {
                    self.common.internal_command.send(InternalCommand::Split {
                        direction: SplitDirection::Vertical,
                        editor_tab_id,
                    });
                } else {
                    return CommandExecuted::No;
                }
            }
            FocusCommand::SplitHorizontal => {
                if let Some(editor_tab_id) = self.editor_tab_id.get_untracked() {
                    self.common.internal_command.send(InternalCommand::Split {
                        direction: SplitDirection::Horizontal,
                        editor_tab_id,
                    });
                } else if let Some((editor_tab_id, _)) =
                    self.diff_editor_id.get_untracked()
                {
                    self.common.internal_command.send(InternalCommand::Split {
                        direction: SplitDirection::Horizontal,
                        editor_tab_id,
                    });
                } else {
                    return CommandExecuted::No;
                }
            }
            FocusCommand::SplitRight => {
                if let Some(editor_tab_id) = self.editor_tab_id.get_untracked() {
                    self.common
                        .internal_command
                        .send(InternalCommand::SplitMove {
                            direction: SplitMoveDirection::Right,
                            editor_tab_id,
                        });
                } else if let Some((editor_tab_id, _)) =
                    self.diff_editor_id.get_untracked()
                {
                    self.common
                        .internal_command
                        .send(InternalCommand::SplitMove {
                            direction: SplitMoveDirection::Right,
                            editor_tab_id,
                        });
                } else {
                    return CommandExecuted::No;
                }
            }
            FocusCommand::SplitLeft => {
                if let Some(editor_tab_id) = self.editor_tab_id.get_untracked() {
                    self.common
                        .internal_command
                        .send(InternalCommand::SplitMove {
                            direction: SplitMoveDirection::Left,
                            editor_tab_id,
                        });
                } else if let Some((editor_tab_id, _)) =
                    self.diff_editor_id.get_untracked()
                {
                    self.common
                        .internal_command
                        .send(InternalCommand::SplitMove {
                            direction: SplitMoveDirection::Left,
                            editor_tab_id,
                        });
                } else {
                    return CommandExecuted::No;
                }
            }
            FocusCommand::SplitUp => {
                if let Some(editor_tab_id) = self.editor_tab_id.get_untracked() {
                    self.common
                        .internal_command
                        .send(InternalCommand::SplitMove {
                            direction: SplitMoveDirection::Up,
                            editor_tab_id,
                        });
                } else if let Some((editor_tab_id, _)) =
                    self.diff_editor_id.get_untracked()
                {
                    self.common
                        .internal_command
                        .send(InternalCommand::SplitMove {
                            direction: SplitMoveDirection::Up,
                            editor_tab_id,
                        });
                } else {
                    return CommandExecuted::No;
                }
            }
            FocusCommand::SplitDown => {
                if let Some(editor_tab_id) = self.editor_tab_id.get_untracked() {
                    self.common
                        .internal_command
                        .send(InternalCommand::SplitMove {
                            direction: SplitMoveDirection::Down,
                            editor_tab_id,
                        });
                } else if let Some((editor_tab_id, _)) =
                    self.diff_editor_id.get_untracked()
                {
                    self.common
                        .internal_command
                        .send(InternalCommand::SplitMove {
                            direction: SplitMoveDirection::Down,
                            editor_tab_id,
                        });
                } else {
                    return CommandExecuted::No;
                }
            }
            FocusCommand::SplitExchange => {
                if let Some(editor_tab_id) = self.editor_tab_id.get_untracked() {
                    self.common
                        .internal_command
                        .send(InternalCommand::SplitExchange { editor_tab_id });
                } else if let Some((editor_tab_id, _)) =
                    self.diff_editor_id.get_untracked()
                {
                    self.common
                        .internal_command
                        .send(InternalCommand::SplitExchange { editor_tab_id });
                } else {
                    return CommandExecuted::No;
                }
            }
            FocusCommand::SplitClose => {
                if let Some(editor_tab_id) = self.editor_tab_id.get_untracked() {
                    self.common.internal_command.send(
                        InternalCommand::EditorTabChildClose {
                            editor_tab_id,
                            child: EditorTabChild::Editor(self.id()),
                        },
                    );
                } else if let Some((editor_tab_id, diff_editor_id)) =
                    self.diff_editor_id.get_untracked()
                {
                    self.common.internal_command.send(
                        InternalCommand::EditorTabChildClose {
                            editor_tab_id,
                            child: EditorTabChild::DiffEditor(diff_editor_id),
                        },
                    );
                } else {
                    return CommandExecuted::No;
                }
            }
            FocusCommand::ListNext => {
                self.common.completion.update(|c| {
                    c.next();
                });
            }
            FocusCommand::ListPrevious => {
                self.common.completion.update(|c| {
                    c.previous();
                });
            }
            FocusCommand::ListNextPage => {
                self.common.completion.update(|c| {
                    c.next_page();
                });
            }
            FocusCommand::ListPreviousPage => {
                self.common.completion.update(|c| {
                    c.previous_page();
                });
            }
            FocusCommand::ListSelect => {
                self.select_completion();
                self.cancel_inline_completion();
            }
            FocusCommand::JumpToNextSnippetPlaceholder => {
                self.snippet.update(|snippet| {
                    if let Some(snippet_mut) = snippet.as_mut() {
                        let mut current = 0;
                        let offset = self.cursor().get_untracked().offset();
                        for (i, (_, (start, end))) in snippet_mut.iter().enumerate()
                        {
                            if *start <= offset && offset <= *end {
                                current = i;
                                break;
                            }
                        }

                        let last_placeholder = current + 1 >= snippet_mut.len() - 1;

                        if let Some((_, (start, end))) = snippet_mut.get(current + 1)
                        {
                            let mut selection =
                                lapce_core::selection::Selection::new();
                            let region = lapce_core::selection::SelRegion::new(
                                *start,
                                *end,
                                CursorAffinity::Backward,
                                None,
                            );
                            selection.add_region(region);
                            self.cursor().update(|cursor| {
                                cursor.set_insert(selection);
                            });
                        }

                        if last_placeholder {
                            *snippet = None;
                        }
                        // self.update_signature();
                        self.cancel_completion();
                        self.cancel_inline_completion();
                    }
                });
            }
            FocusCommand::JumpToPrevSnippetPlaceholder => {
                self.snippet.update(|snippet| {
                    if let Some(snippet_mut) = snippet.as_mut() {
                        let mut current = 0;
                        let offset = self.cursor().get_untracked().offset();
                        for (i, (_, (start, end))) in snippet_mut.iter().enumerate()
                        {
                            if *start <= offset && offset <= *end {
                                current = i;
                                break;
                            }
                        }

                        if current > 0 {
                            if let Some((_, (start, end))) =
                                snippet_mut.get(current - 1)
                            {
                                let mut selection =
                                    lapce_core::selection::Selection::new();
                                let region = lapce_core::selection::SelRegion::new(
                                    *start,
                                    *end,
                                    CursorAffinity::Backward,
                                    None,
                                );
                                selection.add_region(region);
                                self.cursor().update(|cursor| {
                                    cursor.set_insert(selection);
                                });
                            }
                            // self.update_signature();
                            self.cancel_completion();
                            self.cancel_inline_completion();
                        }
                    }
                });
            }
            FocusCommand::GotoDefinition => {
                self.go_to_definition();
            }
            FocusCommand::NextDiff => self.go_to_change(Step::Next),
            FocusCommand::PreviousDiff => self.go_to_change(Step::Previous),
            FocusCommand::ShowCodeActions => {
                self.show_code_actions(false);
            }
            FocusCommand::SearchWholeWordForward => {
                self.search_whole_word_forward(mods);
            }
            FocusCommand::SearchForward => {
                self.search_forward(mods);
            }
            FocusCommand::SearchBackward => {
                self.search_backward(mods);
            }
            FocusCommand::Save => {
                self.save(true, || {});
            }
            FocusCommand::SaveWithoutFormatting => {
                self.save(false, || {});
            }
            FocusCommand::FormatDocument => {
                self.format();
            }
            FocusCommand::InlineFindLeft => {
                self.inline_find.set(Some(InlineFindDirection::Left));
            }
            FocusCommand::InlineFindRight => {
                self.inline_find.set(Some(InlineFindDirection::Right));
            }
            FocusCommand::OnScreenFind => {
                self.on_screen_find.update(|find| {
                    find.active = true;
                    find.pattern.clear();
                    find.regions.clear();
                });
            }
            FocusCommand::RepeatLastInlineFind => {
                if let Some((direction, c)) = self.last_inline_find.get_untracked() {
                    self.inline_find(direction, &c);
                }
            }
            FocusCommand::Rename => {
                self.rename();
            }
            FocusCommand::ClearSearch => {
                self.clear_search();
            }
            FocusCommand::Search => {
                self.search();
            }
            FocusCommand::ToggleBreakpoint => self.toggle_breakpoint(),
            FocusCommand::FocusFindEditor => {
                self.common.find.replace_focus.set(false);
            }
            FocusCommand::FocusReplaceEditor => {
                if self.common.find.replace_active.get_untracked() {
                    self.common.find.replace_focus.set(true);
                }
            }
            FocusCommand::InlineCompletionSelect => {
                self.select_inline_completion();
            }
            FocusCommand::InlineCompletionNext => {
                self.next_inline_completion();
            }
            FocusCommand::InlineCompletionPrevious => {
                self.previous_inline_completion();
            }
            FocusCommand::InlineCompletionCancel => {
                self.cancel_inline_completion();
            }
            FocusCommand::GetCompletion => {
                let completion = self.common.completion;
                // A server that still indexes may have answered with nothing.
                if completion.with_untracked(|c| c.filtered_items.is_empty()) {
                    self.cancel_completion();
                }
                self.update_completion(true);
            }
            FocusCommand::InlineCompletionInvoke => {
                self.update_inline_completion(InlineCompletionTriggerKind::Invoked);
            }
            FocusCommand::ShowHover => {
                let start_offset = self.doc().buffer.with_untracked(|b| {
                    b.prev_code_boundary(self.cursor().get_untracked().offset())
                });
                if self.doc().is_of_both() && self.file_place(start_offset).is_none()
                {
                    self.show_note(Why::RemovedLine);
                }
                self.update_hover(start_offset);
            }
            _ => {}
        }

        let current_completion_index = self
            .common
            .completion
            .with_untracked(|c| c.active.get_untracked());

        if prev_completion_index != current_completion_index {
            self.common.completion.with_untracked(|c| {
                let cursor_offset = self.cursor().with_untracked(|c| c.offset());
                c.update_document_completion(self, cursor_offset);
            });
        }

        CommandExecuted::Yes
    }

    /// Jump to the next/previous column on the line which matches the given text
    fn inline_find(&self, direction: InlineFindDirection, c: &str) {
        let offset = self.cursor().with_untracked(|c| c.offset());
        let doc = self.doc();
        let (line_content, line_start_offset) =
            doc.buffer.with_untracked(|buffer| {
                let line = buffer.line_of_offset(offset);
                let line_content = buffer.line_content(line);
                let line_start_offset = buffer.offset_of_line(line);
                (line_content.to_string(), line_start_offset)
            });
        let index = offset - line_start_offset;
        if let Some(new_index) = match direction {
            InlineFindDirection::Left => line_content[..index].rfind(c),
            InlineFindDirection::Right => {
                if index + 1 >= line_content.len() {
                    None
                } else {
                    let index = index
                        + doc.buffer.with_untracked(|buffer| {
                            buffer.next_grapheme_offset(
                                offset,
                                1,
                                buffer.offset_line_end(offset, false),
                            )
                        })
                        - offset;
                    line_content[index..].find(c).map(|i| i + index)
                }
            }
        } {
            self.run_move_command(
                &lapce_core::movement::Movement::Offset(
                    new_index + line_start_offset,
                ),
                None,
                Modifiers::empty(),
            );
        }
    }

    pub fn quit_on_screen_find(&self) {
        if self.on_screen_find.with_untracked(|s| s.active) {
            self.on_screen_find.update(|f| {
                f.active = false;
                f.pattern.clear();
                f.regions.clear();
            })
        }
    }

    fn on_screen_find(&self, pattern: &str) -> Vec<SelRegion> {
        let screen_lines = self.screen_lines().get_untracked();
        let lines: HashSet<usize> =
            screen_lines.lines.iter().map(|l| l.line).collect();

        let mut matcher = nucleo::Matcher::new(nucleo::Config::DEFAULT);
        let pattern = nucleo::pattern::Pattern::parse(
            pattern,
            nucleo::pattern::CaseMatching::Ignore,
            nucleo::pattern::Normalization::Smart,
        );
        let mut indices = Vec::new();
        let mut letters = Letters::default();
        let mut items = Vec::new();

        let buffer = self.doc().buffer;

        for line in lines {
            indices.clear();

            buffer.with_untracked(|buffer| {
                let start = buffer.offset_of_line(line);
                let end = buffer.offset_of_line(line + 1);
                let text = buffer.text().slice_to_cow(start..end);
                if let Some(score) =
                    pattern.indices(letters.of(&text), &mut matcher, &mut indices)
                {
                    let places = letters.places(&indices);
                    let first = places.iter().min().copied().unwrap_or(0);
                    let last = places.iter().max().copied().unwrap_or(0);
                    let letter = text[last..].chars().next();
                    let end = last + letter.map_or(0, char::len_utf8);
                    items.push((score, start + first, start + end));
                }
            });
        }

        items.sort_by_key(|(score, _, _)| -(*score as i64));
        if let Some((_, offset, _)) = items.first().copied() {
            self.run_move_command(
                &lapce_core::movement::Movement::Offset(offset),
                None,
                Modifiers::empty(),
            );
        }

        items
            .into_iter()
            .map(|(_, start, end)| {
                SelRegion::new(start, end, CursorAffinity::Backward, None)
            })
            .collect()
    }

    /// The text of the file, which for both sides of a difference is that of the new one.
    pub fn file_doc(&self) -> Rc<Doc> {
        let doc = self.doc();
        match doc.both() {
            Some(both) => both.doc(Side::Right).clone(),
            None => doc,
        }
    }

    /// Where a place is in [`Self::file_doc`]. For one in a removed line it is in the line before.
    pub fn offset_in_file(&self, offset: usize) -> usize {
        let Some(both) = self.doc().both() else {
            return offset;
        };
        let (line, col) = self.editor.offset_to_line_col(offset);
        let col = both.table.numbers(line)[1].map_or(0, |_| col);
        let line = both.table.line_on(Side::Right, line);
        self.file_doc()
            .buffer
            .with_untracked(|text| text.offset_of_line_col(line, col))
    }

    /// The path of the file, and where the caret is in it.
    pub fn place_in_file(&self) -> Option<(PathBuf, usize)> {
        let doc = self.file_doc();
        let path = doc.file_path().filter(|_| doc.loaded())?;
        let caret = self.cursor().with_untracked(Cursor::offset);
        Some((path, self.offset_in_file(caret)))
    }

    /// Where a place is in a file. None in a text that is none, as the old one of a difference.
    fn file_place(&self, offset: usize) -> Option<PlaceToAsk> {
        let doc = self.doc();
        let (line, col) = doc
            .buffer
            .with_untracked(|text| text.offset_to_line_col(offset));
        let (doc, offset) = match doc.is_of_both() {
            true => {
                let (doc, line) = doc.file_line(line)?;
                let offset = doc
                    .buffer
                    .with_untracked(|text| text.offset_of_line_col(line, col));
                (doc, offset)
            }
            false => (doc, offset),
        };
        let path = doc.file_path().filter(|_| doc.loaded())?;
        Some(PlaceToAsk { doc, path, offset })
    }

    /// Asks for what a server knows of the caret's place. In the text of both sides of a difference
    /// it waits for that to be of what the file has now.
    fn ask_at_caret(&self, ask: impl FnOnce(&EditorData, PlaceToAsk) + 'static) {
        let editor = self.clone();
        self.doc().when_both_are_current(self.scope, move || {
            let offset = editor.cursor().with_untracked(Cursor::offset);
            match editor.file_place(offset) {
                Some(place) => ask(&editor, place),
                None if editor.doc().is_of_both() => {
                    editor.show_note(Why::RemovedLine);
                }
                None => {}
            }
        });
    }

    fn go_to_definition(&self) {
        self.ask_at_caret(|editor, place| editor.go_to_definition_at(place));
    }

    fn go_to_definition_at(&self, PlaceToAsk { doc, path, offset }: PlaceToAsk) {
        let caret = self.cursor().with_untracked(Cursor::offset);
        let (start_position, position) = doc.buffer.with_untracked(|buffer| {
            let start_offset = buffer.prev_code_boundary(offset);
            let start_position = buffer.offset_to_position(start_offset);
            let position = buffer.offset_to_position(offset);
            (start_position, position)
        });

        enum DefinitionOrReference {
            Location(EditorLocation),
            References(Vec<Location>),
        }

        let internal_command = self.common.internal_command;
        let cursor = self.cursor().read_only();
        let send = self.scope.create_sender(move |d| {
            let current_offset = cursor.with_untracked(|c| c.offset());
            if current_offset != caret {
                return;
            }

            match d {
                DefinitionOrReference::Location(location) => {
                    internal_command
                        .send(InternalCommand::JumpToLocation { location });
                }
                DefinitionOrReference::References(locations) => {
                    internal_command.send(InternalCommand::PaletteReferences {
                        references: locations
                            .into_iter()
                            .map(|l| EditorLocation {
                                path: path_from_url(&l.uri),
                                position: Some(EditorPosition::Position(
                                    l.range.start,
                                )),
                                scroll_offset: None,
                                ignore_unconfirmed: false,
                                same_editor_tab: false,
                            })
                            .collect(),
                    });
                }
            }
        });
        let proxy = self.common.proxy.clone();
        self.common.proxy.get_definition(
            offset,
            path.clone(),
            position,
            move |result| {
                if let Ok(ProxyResponse::GetDefinitionResponse {
                    definition, ..
                }) = result
                {
                    if let Some(location) = match definition {
                        GotoDefinitionResponse::Scalar(location) => Some(location),
                        GotoDefinitionResponse::Array(locations) => {
                            if !locations.is_empty() {
                                Some(locations[0].clone())
                            } else {
                                None
                            }
                        }
                        GotoDefinitionResponse::Link(location_links) => {
                            let location_link = location_links[0].clone();
                            Some(Location {
                                uri: location_link.target_uri,
                                range: location_link.target_selection_range,
                            })
                        }
                    } {
                        if location.range.start == start_position {
                            proxy.get_references(
                                path.clone(),
                                position,
                                move |result| {
                                    if let Ok(
                                        ProxyResponse::GetReferencesResponse {
                                            references,
                                        },
                                    ) = result
                                    {
                                        if references.is_empty() {
                                            return;
                                        }
                                        if references.len() == 1 {
                                            let location = &references[0];
                                            send(DefinitionOrReference::Location(
                                                EditorLocation {
                                                    path: path_from_url(
                                                        &location.uri,
                                                    ),
                                                    position: Some(
                                                        EditorPosition::Position(
                                                            location.range.start,
                                                        ),
                                                    ),
                                                    scroll_offset: None,
                                                    ignore_unconfirmed: false,
                                                    same_editor_tab: false,
                                                },
                                            ));
                                        } else {
                                            send(DefinitionOrReference::References(
                                                references,
                                            ));
                                        }
                                    }
                                },
                            );
                        } else {
                            let path = path_from_url(&location.uri);
                            send(DefinitionOrReference::Location(EditorLocation {
                                path,
                                position: Some(EditorPosition::Position(
                                    location.range.start,
                                )),
                                scroll_offset: None,
                                ignore_unconfirmed: false,
                                same_editor_tab: false,
                            }));
                        }
                    }
                }
            },
        );
    }

    pub fn call_hierarchy(&self, window_tab_data: WindowTabData) {
        self.ask_at_caret(move |editor, at| {
            editor.call_hierarchy_at(at, window_tab_data);
        });
    }

    fn call_hierarchy_at(
        &self,
        PlaceToAsk { doc, path, offset }: PlaceToAsk,
        window_tab_data: WindowTabData,
    ) {
        let (_start_position, position) = doc.buffer.with_untracked(|buffer| {
            let start_offset = buffer.prev_code_boundary(offset);
            let start_position = buffer.offset_to_position(start_offset);
            let position = buffer.offset_to_position(offset);
            (start_position, position)
        });
        let scope = window_tab_data.scope;
        let range = Range {
            start: _start_position,
            end: position,
        };
        self.common.proxy.show_call_hierarchy(
            path,
            position,
            self.scope.create_sender(move |result| {
                if let Ok(ProxyResponse::ShowCallHierarchyResponse {
                    items, ..
                }) = result
                {
                    if let Some(item) = items.and_then(|x| x.into_iter().next()) {
                        let root = scope.create_rw_signal(CallHierarchyItemData {
                            view_id: ViewId::new(),
                            item: Rc::new(item),
                            from_range: range,
                            init: false,
                            open: scope.create_rw_signal(true),
                            children: scope.create_rw_signal(Vec::with_capacity(0)),
                        });
                        let item = root;
                        window_tab_data.call_hierarchy_data.root.update(|x| {
                            *x = Some(root);
                        });
                        window_tab_data.show_panel(PanelKind::CallHierarchy);
                        window_tab_data.common.internal_command.send(
                            InternalCommand::CallHierarchyIncoming {
                                item_id: item.get_untracked().view_id,
                            },
                        );
                    }
                }
            }),
        );
    }

    pub fn find_reference(&self, window_tab_data: WindowTabData) {
        self.ask_at_caret(move |editor, at| {
            editor.find_reference_at(at, window_tab_data);
        });
    }

    fn find_reference_at(
        &self,
        PlaceToAsk { doc, path, offset }: PlaceToAsk,
        window_tab_data: WindowTabData,
    ) {
        let (_start_position, position) = doc.buffer.with_untracked(|buffer| {
            let start_offset = buffer.prev_code_boundary(offset);
            let start_position = buffer.offset_to_position(start_offset);
            let position = buffer.offset_to_position(offset);
            (start_position, position)
        });
        let scope = window_tab_data.scope;
        let update_implementation = self.scope.create_sender({
            let window_tab_data = window_tab_data.clone();
            move |result| {
                if let Ok(ProxyResponse::ReferencesResolveResponse { items }) =
                    result
                {
                    window_tab_data
                        .main_split
                        .references
                        .update(|x| *x = init_implementation_root(items, scope));
                    window_tab_data.show_panel(PanelKind::References);
                }
            }
        });
        let proxy = self.common.proxy.clone();
        self.common.proxy.get_references(
            path,
            position,
            self.scope.create_sender(move |result| {
                if let Ok(ProxyResponse::GetReferencesResponse { references }) =
                    result
                {
                    {
                        if !references.is_empty() {
                            proxy.references_resolve(
                                references,
                                update_implementation,
                            );
                        } else {
                            window_tab_data.show_panel(PanelKind::References);
                        }
                    }
                }
            }),
        );
    }

    pub fn go_to_implementation(&self, window_tab_data: WindowTabData) {
        self.ask_at_caret(move |editor, at| {
            editor.go_to_implementation_at(at, window_tab_data);
        });
    }

    fn go_to_implementation_at(
        &self,
        PlaceToAsk { doc, path, offset }: PlaceToAsk,
        window_tab_data: WindowTabData,
    ) {
        let (_start_position, position) = doc.buffer.with_untracked(|buffer| {
            let start_offset = buffer.prev_code_boundary(offset);
            let start_position = buffer.offset_to_position(start_offset);
            let position = buffer.offset_to_position(offset);
            (start_position, position)
        });
        let scope = window_tab_data.scope;
        let update_implementation = self.scope.create_sender({
            let window_tab_data = window_tab_data.clone();
            move |result| {
                if let Ok(ProxyResponse::ReferencesResolveResponse { items }) =
                    result
                {
                    window_tab_data
                        .main_split
                        .implementations
                        .update(|x| *x = init_implementation_root(items, scope));
                    window_tab_data.show_panel(PanelKind::Implementation);
                }
            }
        });
        let proxy = self.common.proxy.clone();
        self.common.proxy.go_to_implementation(
            path,
            position,
            self.scope.create_sender({
                move |result| {
                    if let Ok(ProxyResponse::GotoImplementationResponse {
                        resp,
                        ..
                    }) = result
                    {
                        let locations = map_to_location(resp);
                        if !locations.is_empty() {
                            proxy.references_resolve(
                                locations,
                                update_implementation,
                            );
                        } else {
                            window_tab_data.show_panel(PanelKind::Implementation);
                        }
                    }
                }
            }),
        );
    }

    fn scroll(&self, down: bool, count: usize, mods: Modifiers) {
        self.editor.scroll(
            self.sticky_header_height.get_untracked(),
            down,
            count,
            mods,
        )
    }

    fn select_inline_completion(&self) {
        if !self.has_inline_completions() {
            return;
        }

        let item = self
            .common
            .inline_completion
            .with_untracked(|c| c.current_item().cloned());
        self.cancel_inline_completion();

        let Some(item) = item else {
            return;
        };

        if let Err(err) = item.apply(self) {
            tracing::error!("{:?}", err);
        }
    }

    fn next_inline_completion(&self) {
        if self
            .common
            .inline_completion
            .with_untracked(|c| c.status == InlineCompletionStatus::Inactive)
        {
            return;
        }

        let config = self.common.config.get_untracked();
        self.common.inline_completion.update(|c| {
            c.next();
            c.show(&config, &self.doc());
        });
    }

    fn previous_inline_completion(&self) {
        if self
            .common
            .inline_completion
            .with_untracked(|c| c.status == InlineCompletionStatus::Inactive)
        {
            return;
        }

        let config = self.common.config.get_untracked();
        self.common.inline_completion.update(|c| {
            c.previous();
            c.show(&config, &self.doc());
        });
    }

    pub fn cancel_inline_completion(&self) {
        if self
            .common
            .inline_completion
            .with_untracked(|c| c.status == InlineCompletionStatus::Inactive)
        {
            return;
        }

        self.common.inline_completion.update(|c| {
            c.cancel();
        });

        self.doc().clear_inline_completion();
    }

    /// Asks the servers that run now for the completions that none has answered yet.
    pub fn ask_again_for_completions(&self) {
        let is_waiting = self.common.completion.with_untracked(|completion| {
            completion.status == CompletionStatus::Started
                && completion.latest_editor_id == Some(self.id())
                && completion
                    .input_items
                    .values()
                    .all(|items| items.is_empty())
        });
        if is_waiting {
            self.cancel_completion();
            self.update_completion(false);
        }
        let offset = self.cursor().with_untracked(|c| c.offset());
        let at = (self.id(), self.doc().rev(), offset);
        let unanswered = self
            .common
            .inline_completion
            .with_untracked(|c| c.unanswered_at(at));
        if let Some(kind) = unanswered {
            self.update_inline_completion(kind);
        }
    }

    /// Update the current inline completion
    fn update_inline_completion(&self, trigger_kind: InlineCompletionTriggerKind) {
        if self.get_mode() != Mode::Insert {
            self.cancel_inline_completion();
            return;
        }

        let doc = self.doc();
        let path = match if doc.loaded() {
            doc.content.with_untracked(|c| c.path().cloned())
        } else {
            None
        } {
            Some(path) => path,
            None => return,
        };

        let offset = self.cursor().with_untracked(|c| c.offset());
        let position = doc
            .buffer
            .with_untracked(|buffer| buffer.offset_to_position(offset));

        let inline_completion = self.common.inline_completion;
        let rev = doc.rev();
        let request_id = inline_completion
            .try_update(|c| c.request((self.id(), rev, offset), trigger_kind))
            .unwrap();
        let config = self.common.config;

        let path2 = path.clone();
        let send = self.scope.create_sender(
            move |items: Option<Vec<lsp_types::InlineCompletionItem>>| {
                let Some(items) = items else {
                    return;
                };
                // Its positions are those of the text it was asked for.
                if doc.rev() != rev
                    || !inline_completion.with_untracked(|c| c.waits_for(request_id))
                {
                    return;
                }
                let items = doc.buffer.with_untracked(|buffer| {
                    items
                        .into_iter()
                        .map(|item| {
                            InlineCompletionItem::from_lsp(buffer, item, offset)
                        })
                        .collect()
                });
                inline_completion.update(|c| {
                    c.receive(items, path2);
                    c.show(&config.get_untracked(), &doc);
                });
            },
        );

        self.common.proxy.get_inline_completions(
            path,
            position,
            trigger_kind,
            move |res| {
                send(match res {
                    Ok(ProxyResponse::GetInlineCompletions { completions }) => {
                        Some(match completions {
                            lsp_types::InlineCompletionResponse::Array(items) => {
                                items
                            }
                            // Currently does not have any relevant extra fields
                            lsp_types::InlineCompletionResponse::List(items) => {
                                items.items
                            }
                        })
                    }
                    _ => None,
                });
            },
        );
    }

    /// Check if there are inline completions that are being rendered
    fn has_inline_completions(&self) -> bool {
        self.common.inline_completion.with_untracked(|completion| {
            completion.status != InlineCompletionStatus::Inactive
                && !completion.items.is_empty()
        }) && self.doc().inline_completion.with_untracked(Option::is_some)
    }

    pub fn select_completion(&self) {
        let item = self
            .common
            .completion
            .with_untracked(|c| c.current_item().cloned());
        self.cancel_completion();
        let doc = self.doc();
        if let Some(item) = item {
            if item.item.data.is_some() {
                let editor = self.clone();
                let rev = doc.buffer.with_untracked(|buffer| buffer.rev());
                let path = doc.content.with_untracked(|c| c.path().cloned());
                let offset = self.cursor().with_untracked(|c| c.offset());
                let buffer = doc.buffer;
                let content = doc.content;
                let send = self.scope.create_sender(move |item| {
                    if editor.cursor().with_untracked(|c| c.offset() != offset) {
                        return;
                    }
                    if buffer.with_untracked(|b| b.rev()) != rev
                        || content.with_untracked(|content| {
                            content.path() != path.as_ref()
                        })
                    {
                        return;
                    }
                    if let Err(err) = editor.apply_completion_item(&item) {
                        tracing::error!("{:?}", err);
                    }
                });
                self.common.proxy.completion_resolve(
                    item.plugin_id,
                    item.item.clone(),
                    move |result| {
                        let item =
                            if let Ok(ProxyResponse::CompletionResolveResponse {
                                item,
                            }) = result
                            {
                                *item
                            } else {
                                item.item.clone()
                            };
                        send(item);
                    },
                );
            } else if let Err(err) = self.apply_completion_item(&item.item) {
                tracing::error!("{:?}", err);
            }
        }
    }

    pub fn cancel_completion(&self) {
        if self.common.completion.with_untracked(|c| c.status)
            == CompletionStatus::Inactive
        {
            return;
        }
        self.common.completion.update(|c| {
            c.cancel();
        });

        self.doc().clear_completion_lens()
    }

    /// Update the displayed autocompletion box
    /// Sends a request to the LSP for completion information
    fn update_completion(&self, display_if_empty_input: bool) {
        if self.get_mode() != Mode::Insert {
            self.cancel_completion();
            return;
        }

        let doc = self.doc();
        let path = match if doc.loaded() {
            doc.content.with_untracked(|c| c.path().cloned())
        } else {
            None
        } {
            Some(path) => path,
            None => return,
        };

        let offset = self.cursor().with_untracked(|c| c.offset());
        let (start_offset, input, char) = doc.buffer.with_untracked(|buffer| {
            let start_offset = buffer.prev_code_boundary(offset);
            let end_offset = buffer.next_code_boundary(offset);
            let input = buffer.slice_to_cow(start_offset..end_offset).to_string();
            let char = if start_offset == 0 {
                "".to_string()
            } else {
                buffer
                    .slice_to_cow(start_offset - 1..start_offset)
                    .to_string()
            };
            (start_offset, input, char)
        });
        if !display_if_empty_input && input.is_empty() && char != "." && char != ":"
        {
            self.cancel_completion();
            return;
        }

        if self.common.completion.with_untracked(|completion| {
            completion.status != CompletionStatus::Inactive
                && completion.offset == start_offset
                && completion.path == path
        }) {
            self.common.completion.update(|completion| {
                completion.update_input(input.clone());

                if !completion.input_items.contains_key("") {
                    let start_pos = doc.buffer.with_untracked(|buffer| {
                        buffer.offset_to_position(start_offset)
                    });
                    completion.request(
                        self.id(),
                        &self.common.proxy,
                        path.clone(),
                        "".to_string(),
                        start_pos,
                    );
                }

                if !completion.input_items.contains_key(&input) {
                    let position = doc
                        .buffer
                        .with_untracked(|buffer| buffer.offset_to_position(offset));
                    completion.request(
                        self.id(),
                        &self.common.proxy,
                        path,
                        input,
                        position,
                    );
                }
            });
            let cursor_offset = self.cursor().with_untracked(|c| c.offset());
            self.common
                .completion
                .get_untracked()
                .update_document_completion(self, cursor_offset);

            return;
        }

        let doc = self.doc();
        self.common.completion.update(|completion| {
            completion.path.clone_from(&path);
            completion.offset = start_offset;
            completion.input.clone_from(&input);
            completion.status = CompletionStatus::Started;
            completion.input_items.clear();
            completion.request_id += 1;
            let start_pos = doc
                .buffer
                .with_untracked(|buffer| buffer.offset_to_position(start_offset));
            completion.request(
                self.id(),
                &self.common.proxy,
                path.clone(),
                "".to_string(),
                start_pos,
            );

            if !input.is_empty() {
                let position = doc
                    .buffer
                    .with_untracked(|buffer| buffer.offset_to_position(offset));
                completion.request(
                    self.id(),
                    &self.common.proxy,
                    path,
                    input,
                    position,
                );
            }
        });
    }

    /// Check if there are completions that are being rendered
    fn has_completions(&self) -> bool {
        self.common.completion.with_untracked(|completion| {
            completion.status != CompletionStatus::Inactive
                && !completion.filtered_items.is_empty()
        })
    }

    fn apply_completion_item(&self, item: &CompletionItem) -> anyhow::Result<()> {
        let doc = self.doc();
        let buffer = doc.buffer.get_untracked();
        let cursor = self.cursor().get_untracked();
        // Get all the edits which would be applied in places other than right where the cursor is
        let additional_edit: Vec<_> = item
            .additional_text_edits
            .as_ref()
            .into_iter()
            .flatten()
            .map(|edit| {
                let selection = lapce_core::selection::Selection::region(
                    buffer.offset_of_position(&edit.range.start),
                    buffer.offset_of_position(&edit.range.end),
                    CursorAffinity::Backward,
                );
                (selection, edit.new_text.as_str())
            })
            .collect::<Vec<(lapce_core::selection::Selection, &str)>>();

        let text_format = item
            .insert_text_format
            .unwrap_or(lsp_types::InsertTextFormat::PLAIN_TEXT);
        if let Some(edit) = &item.text_edit {
            match edit {
                CompletionTextEdit::Edit(edit) => {
                    let offset = cursor.offset();
                    let start_offset = buffer.prev_code_boundary(offset);
                    let end_offset = buffer.next_code_boundary(offset);
                    let edit_start = buffer.offset_of_position(&edit.range.start);
                    let edit_end = buffer.offset_of_position(&edit.range.end);

                    let selection = lapce_core::selection::Selection::region(
                        start_offset.min(edit_start),
                        end_offset.max(edit_end),
                        CursorAffinity::Backward,
                    );
                    match text_format {
                        lsp_types::InsertTextFormat::PLAIN_TEXT => {
                            self.do_edit(
                                &selection,
                                &[
                                    &[(selection.clone(), edit.new_text.as_str())][..],
                                    &additional_edit[..],
                                ]
                                .concat(),
                            );
                            return Ok(());
                        }
                        lsp_types::InsertTextFormat::SNIPPET => {
                            self.completion_apply_snippet(
                                &edit.new_text,
                                &selection,
                                additional_edit,
                                start_offset,
                            )?;
                            return Ok(());
                        }
                        _ => {}
                    }
                }
                CompletionTextEdit::InsertAndReplace(_) => (),
            }
        }

        let offset = cursor.offset();
        let start_offset = buffer.prev_code_boundary(offset);
        let end_offset = buffer.next_code_boundary(offset);
        let selection =
            Selection::region(start_offset, end_offset, CursorAffinity::Backward);

        self.do_edit(
            &selection,
            &[
                &[(
                    selection.clone(),
                    item.insert_text.as_deref().unwrap_or(item.label.as_str()),
                )][..],
                &additional_edit[..],
            ]
            .concat(),
        );
        Ok(())
    }

    pub fn completion_apply_snippet(
        &self,
        snippet: &str,
        selection: &Selection,
        additional_edit: Vec<(Selection, &str)>,
        start_offset: usize,
    ) -> anyhow::Result<()> {
        let snippet = Snippet::from_str(snippet)?;
        let text = snippet.text();
        let mut cursor = self.cursor().get_untracked();
        let old_cursor = cursor.mode.clone();
        let (b_text, delta, inval_lines) = self
            .doc()
            .do_raw_edit(
                &[
                    &[(selection.clone(), text.as_str())][..],
                    &additional_edit[..],
                ]
                .concat(),
                EditType::Completion,
            )
            .ok_or_else(|| anyhow::anyhow!("not edited"))?;

        let selection = selection.apply_delta(&delta, true, InsertDrift::Default);

        let mut transformer = Transformer::new(&delta);
        let offset = transformer.transform(start_offset, false);
        let snippet_tabs = snippet.tabs(offset);

        let doc = self.doc();
        if snippet_tabs.is_empty() {
            doc.buffer.update(|buffer| {
                cursor.update_selection(buffer, selection);
                buffer.set_cursor_before(old_cursor);
                buffer.set_cursor_after(cursor.mode.clone());
            });
            self.set_cursor_after_edit(cursor);
            self.apply_deltas(&[(b_text, delta, inval_lines)]);
            return Ok(());
        }

        let mut selection = lapce_core::selection::Selection::new();
        let (_tab, (start, end)) = &snippet_tabs[0];
        let region = lapce_core::selection::SelRegion::new(
            *start,
            *end,
            CursorAffinity::Backward,
            None,
        );
        selection.add_region(region);
        cursor.set_insert(selection);

        doc.buffer.update(|buffer| {
            buffer.set_cursor_before(old_cursor);
            buffer.set_cursor_after(cursor.mode.clone());
        });
        self.set_cursor_after_edit(cursor);
        self.apply_deltas(&[(b_text, delta, inval_lines)]);
        self.add_snippet_placeholders(snippet_tabs);
        Ok(())
    }

    fn add_snippet_placeholders(
        &self,
        new_placeholders: Vec<(usize, (usize, usize))>,
    ) {
        self.snippet.update(|snippet| {
            if snippet.is_none() {
                if new_placeholders.len() > 1 {
                    *snippet = Some(new_placeholders);
                }
                return;
            }

            let placeholders = snippet.as_mut().unwrap();

            let mut current = 0;
            let offset = self.cursor().get_untracked().offset();
            for (i, (_, (start, end))) in placeholders.iter().enumerate() {
                if *start <= offset && offset <= *end {
                    current = i;
                    break;
                }
            }

            let v = placeholders.split_off(current);
            placeholders.extend_from_slice(&new_placeholders);
            placeholders.extend_from_slice(&v[1..]);
        });
    }

    pub fn do_edit(
        &self,
        selection: &Selection,
        edits: &[(impl AsRef<Selection>, &str)],
    ) {
        self.edit_and_place_caret(selection, edits, false);
    }

    /// `is_along`: a caret in a text that is replaced whole stays on its line, and does not go
    /// behind the new text.
    fn edit_and_place_caret(
        &self,
        selection: &Selection,
        edits: &[(impl AsRef<Selection>, &str)],
        is_along: bool,
    ) {
        let mut cursor = self.cursor().get_untracked();
        let doc = self.doc();
        let (text, delta, inval_lines) =
            match doc.do_raw_edit(edits, EditType::Completion) {
                Some(e) => e,
                None => return,
            };
        let selection = selection.apply_delta(&delta, true, InsertDrift::Default);
        let old_cursor = cursor.mode.clone();
        doc.buffer.update(|buffer| {
            if is_along && replaces_all(&delta) {
                // The document has moved it with every other caret.
                cursor = self.cursor().get_untracked();
            } else {
                cursor.update_selection(buffer, selection);
            }
            buffer.set_cursor_before(old_cursor);
            buffer.set_cursor_after(cursor.mode.clone());
        });
        self.set_cursor_after_edit(cursor);

        self.apply_deltas(&[(text, delta, inval_lines)]);
    }

    /// Makes edits that no person typed. Before the file's text is there they wait for it.
    pub fn do_text_edit(&self, edits: &[TextEdit]) {
        let doc = self.doc();
        if !doc.loaded() {
            if let Some(path) = doc.content.with_untracked(|c| c.path().cloned()) {
                let location = EditorLocation {
                    path,
                    position: None,
                    scroll_offset: None,
                    ignore_unconfirmed: false,
                    same_editor_tab: false,
                };
                self.go_to_location(location, Some(edits.to_vec()));
            }
            return;
        }
        let (selection, edits) = self.doc().buffer.with_untracked(|buffer| {
            let selection = self.cursor().get_untracked().edit_selection(buffer);
            let edits = edits
                .iter()
                .map(|edit| {
                    let selection = lapce_core::selection::Selection::region(
                        buffer.offset_of_position(&edit.range.start),
                        buffer.offset_of_position(&edit.range.end),
                        CursorAffinity::Backward,
                    );
                    (selection, edit.new_text.as_str())
                })
                .collect::<Vec<_>>();
            (selection, edits)
        });

        self.edit_and_place_caret(&selection, &edits, true);
    }

    fn apply_deltas(&self, deltas: &[(Rope, RopeDelta, InvalLines)]) {
        if !deltas.is_empty() && !self.confirmed.get_untracked() {
            self.confirmed.set(true);
        }
        // self.update_signature();
    }

    fn do_go_to_location(
        &self,
        location: EditorLocation,
        edits: Option<Vec<TextEdit>>,
    ) {
        if let Some(position) = location.position {
            let editor = self.clone();
            self.doc().when_both_are_current(self.scope, move || {
                editor.go_to_position(position, location.scroll_offset, edits);
            });
        } else if let Some(edits) = edits.as_ref() {
            self.do_text_edit(edits);
        } else {
            let db = LapceDb::global();
            if let Ok(info) = db.get_doc_info(&self.common.workspace, &location.path)
            {
                self.go_to_position(
                    EditorPosition::Offset(info.cursor_offset),
                    Some(Vec2::new(info.scroll_offset.0, info.scroll_offset.1)),
                    edits,
                );
                if let Some(row) = info.first_row {
                    self.go_to_saved_row(row);
                }
            }
        }
    }

    pub fn go_to_location(
        &self,
        location: EditorLocation,
        edits: Option<Vec<TextEdit>>,
    ) {
        let doc = self.doc();
        let editor = self.clone();
        let buffer_id = doc.buffer_id;
        doc.when_loaded(self.scope, move || {
            if editor.doc().buffer_id == buffer_id {
                editor.do_go_to_location(location, edits);
            }
        });
    }

    pub fn go_to_position(
        &self,
        position: EditorPosition,
        scroll_offset: Option<Vec2>,
        edits: Option<Vec<TextEdit>>,
    ) {
        let offset = self
            .file_doc()
            .buffer
            .with_untracked(|buffer| position.to_offset(buffer));
        let offset = match self.doc().both() {
            Some(both) => {
                let (line, col) = self
                    .file_doc()
                    .buffer
                    .with_untracked(|text| text.offset_to_line_col(offset));
                let line = both.line_of_the_file(line);
                self.editor.offset_of_line_col(line, col)
            }
            None => offset,
        };
        let is_wrapped = self
            .common
            .config
            .with_untracked(|config| config.editor.wrap_style != WrapStyle::None);
        // A place in wrapped text is of when the rows above it were known. They are not in a new
        // view, where it is another line's.
        self.first_line
            .caret_is_to_be_shown(scroll_offset.is_none() || is_wrapped);
        self.put_new_caret(offset);
        if let Some(mut scroll_offset) = scroll_offset {
            // What is saved of a view that was not on screen is 0, a pixel off its left end.
            if scroll_offset.x == 0.0 {
                scroll_offset.x = -TEXT_FROM;
            }
            self.first_line.go_to(scroll_offset.y);
            // One that shows the text goes at once, and would come back here at its next change of
            // rows.
            let had_a_place = self.first_line.takes_place();
            if self.viewport().get_untracked().is_zero_area() || !had_a_place {
                self.first_line.begin_across(scroll_offset.x);
            }
            self.editor.scroll_to.set(Some(scroll_offset));
        }
        if let Some(edits) = edits.as_ref() {
            self.do_text_edit(edits);
        }
    }

    /// Goes to a line of the text as it is here, which can be that of both sides.
    pub fn go_to_shown_line(&self, line: usize) {
        let text = self.editor.rope_text();
        let line = line.min(text.last_line());
        self.first_line.caret_is_to_be_shown(true);
        self.put_new_caret(text.first_non_blank_character_on_line(line));
    }

    fn put_new_caret(&self, offset: usize) {
        self.cursor().set(if self.is_modal() {
            Cursor::new(
                CursorMode::Normal {
                    offset,
                    affinity: CursorAffinity::Backward,
                },
                None,
                None,
            )
        } else {
            Cursor::new(
                CursorMode::Insert(Selection::caret(
                    offset,
                    CursorAffinity::Backward,
                )),
                None,
                None,
            )
        });
    }

    pub fn get_code_actions(&self) {
        let doc = self.doc();
        let path = match if doc.loaded() {
            doc.content.with_untracked(|c| c.path().cloned())
        } else {
            None
        } {
            Some(path) => path,
            None => return,
        };

        let offset = self.cursor().with_untracked(|c| c.offset());
        let exists = doc
            .code_actions()
            .with_untracked(|c| c.contains_key(&offset));

        if exists {
            return;
        }

        // insert some empty data, so that we won't make the request again
        doc.code_actions().update(|c| {
            c.insert(offset, (PluginId(0), im::Vector::new()));
        });

        let (position, rev, diagnostics) = doc.buffer.with_untracked(|buffer| {
            let position = buffer.offset_to_position(offset);
            let rev = doc.rev();

            // Get the diagnostics for the current line, which the LSP might use to inform
            // what code actions are available (such as fixes for the diagnostics).
            let diagnostics = doc
                .diagnostics()
                .diagnostics
                .get_untracked()
                .iter()
                .filter(|d| {
                    d.range
                        .is_some_and(|(start, end)| start <= offset && offset <= end)
                })
                .map(|d| d.diagnostic.clone())
                .collect();

            (position, rev, diagnostics)
        });

        let send = self.scope.create_sender(
            move |answer: Option<(PluginId, CodeActionResponse)>| {
                if let Some((plugin_id, resp)) = answer
                    && doc.rev() == rev
                {
                    doc.code_actions().update(|c| {
                        c.insert(offset, (plugin_id, resp.into()));
                    });
                }
            },
        );

        self.common.proxy.get_code_actions(
            path,
            position,
            diagnostics,
            move |result| {
                send(match result {
                    Ok(ProxyResponse::GetCodeActionsResponse {
                        plugin_id,
                        resp,
                    }) => Some((plugin_id, resp)),
                    _ => None,
                });
            },
        );
    }

    pub fn show_code_actions(&self, mouse_click: bool) {
        let offset = self.cursor().with_untracked(|c| c.offset());
        let doc = self.doc();
        let code_actions = doc
            .code_actions()
            .with_untracked(|c| c.get(&offset).cloned());
        if let Some((plugin_id, code_actions)) = code_actions {
            if !code_actions.is_empty() {
                self.common.internal_command.send(
                    InternalCommand::ShowCodeActions {
                        offset,
                        mouse_click,
                        plugin_id,
                        code_actions,
                    },
                );
            }
        }
    }

    pub fn save(
        &self,
        allow_formatting: bool,
        after_action: impl FnOnce() + 'static,
    ) {
        self.save_over(allow_formatting, Overwrite::Nothing, Box::new(after_action));
    }

    fn save_over(&self, allow_formatting: bool, over: Overwrite, after: AfterSave) {
        let editor = self.clone();
        let again =
            move |over, after| editor.save_over(allow_formatting, over, after);
        self.save_by(
            SaveBy::Person(Rc::new(again)),
            allow_formatting,
            over,
            after,
        );
    }

    /// Has the letters that an input method composes in its document be text as they are. Whether
    /// there were any.
    pub fn end_composition(&self) -> bool {
        let doc = self.doc();
        let Some(preedit) = doc.preedit.preedit.get_untracked() else {
            return false;
        };
        let is_there = |editor: &EditorData| {
            editor.cursor().with_untracked(|c| c.offset()) == preedit.offset
        };
        let others = doc.editors_on_it();
        let editor = match is_there(self) {
            true => Some(self),
            false => others.iter().find(|editor| is_there(editor)),
        };
        editor.unwrap_or(self).ime_commit(&preedit.text);
        true
    }

    pub fn save_by(
        &self,
        by: SaveBy,
        allow_formatting: bool,
        over: Overwrite,
        after: AfterSave,
    ) {
        let doc = self.doc();
        if self.end_composition() {
            self.common.window_common.flush_input_method();
        }
        if doc.kept.borrow().is_some() {
            // The text is there once the file is read, and so is whether that has changed.
            let editor = self.clone();
            doc.when_loaded(self.scope, move || {
                editor.save_by(by, allow_formatting, over, after)
            });
            return;
        }
        if let Some(both) = doc.both() {
            let diff = self.diff_editor_id.get_untracked();
            let on_the_file = both.doc(Side::Right).editors_on_it();
            let is_its_side =
                |editor: &EditorData| editor.diff_editor_id.get_untracked() == diff;
            if let Some(editor) = on_the_file.into_iter().find(is_its_side) {
                editor.save_by(by, allow_formatting, over, after);
            }
            return;
        }
        let is_pristine = doc.is_pristine();
        let content = doc.content.get_untracked();

        // The text is saved as it is while review is on.
        let allow_formatting =
            allow_formatting && !self.common.is_reviewing_untracked();
        if let DocContent::Scratch { .. } = &content {
            let after = Once::new(after);
            let save_as = InternalCommand::SaveAs { doc, after };
            self.common.internal_command.send(save_as);
            return;
        }
        let unreadable = doc.unreadable.borrow().clone();
        if let Some(why) = unreadable {
            if !is_pristine {
                let path = content.path().cloned().unwrap_or_default();
                let message = format!("Can't save {}: {why}", path.display());
                self.common.show_error("Save", message);
                let after = Once::new(after);
                let save_as = InternalCommand::SaveAs { doc, after };
                self.common.internal_command.send(save_as);
            }
            return;
        }

        if content.path().is_some()
            && is_pristine
            && !doc.deleted.get_untracked()
            && !doc.changed_on_disk.get_untracked()
        {
            return;
        }

        let DocContent::File { path, .. } = content else {
            return;
        };

        // If we are disallowing formatting (such as due to a manual save without formatting),
        // then we skip normalizing line endings as a common reason for that is large files.
        // (but if the save is typical, even if config format_on_save is false, we normalize)
        let config = self.common.config.get_untracked();
        let normalize = allow_formatting
            && config.editor.normalize_line_endings
            && doc.buffer.with_untracked(|buffer| {
                buffer
                    .line_ending()
                    .normalize_delta(buffer.text())
                    .is_some()
            });
        let format_on_save = allow_formatting && config.editor.format_on_save;
        if !normalize && !format_on_save {
            doc.write(by, over, after);
            return;
        }

        let editor = self.clone();
        let checked = doc.clone();
        doc.check_before_format(by, over, after, move |by, over, after| {
            // The editor can have been closed since.
            if editor.try_doc_untracked().is_none() {
                checked.write(by, over, after);
                return;
            }
            if normalize {
                editor.edit_without_caret(|| {
                    editor.run_edit_command(&EditCommand::NormalizeLineEndings);
                });
            }
            if format_on_save {
                editor.format_and_write(path, by, over, after);
            } else {
                checked.write(by, over, after);
            }
        });
    }

    fn format_and_write(
        &self,
        path: PathBuf,
        by: SaveBy,
        over: Overwrite,
        after: AfterSave,
    ) {
        let rev = self.doc().rev();
        let editor = self.clone();
        let send = self.scope.create_sender(move |result| {
            if let Ok(Ok(ProxyResponse::GetDocumentFormatting { edits })) = result {
                let current_rev = editor.doc().rev();
                if current_rev == rev {
                    editor.edit_without_caret(|| editor.do_text_edit(&edits));
                }
            }
            editor.doc().write(by, over, after);
        });

        self.request_formatting(path, send);
    }

    /// Gives `send` the edits, or an error after a second without an answer.
    fn request_formatting(
        &self,
        path: PathBuf,
        send: impl FnOnce(Result<Result<ProxyResponse, RpcError>, RecvTimeoutError>)
        + Send
        + 'static,
    ) {
        // The request is over before its answer has passed through the thread.
        let work = PendingWork::current().guard("formatting");
        let (tx, rx) = crossbeam_channel::bounded(1);
        let proxy = self.common.proxy.clone();
        std::thread::spawn(move || {
            proxy.get_document_formatting(path, move |result| {
                if let Err(err) = tx.send(result) {
                    tracing::error!("{:?}", err);
                }
            });
            let result = rx.recv_timeout(Duration::from_secs(1));
            send(result);
            drop(work);
        });
    }

    pub fn format(&self) {
        let doc = self.doc();
        let rev = doc.rev();
        let content = doc.content.get_untracked();

        if let DocContent::File { path, .. } = content {
            let editor = self.clone();
            let send = self.scope.create_sender(move |result| {
                if let Ok(Ok(ProxyResponse::GetDocumentFormatting { edits })) =
                    result
                {
                    let current_rev = editor.doc().rev();
                    if current_rev == rev {
                        editor.do_text_edit(&edits);
                    }
                }
            });

            self.request_formatting(path, send);
        }
    }

    /// Goes to the next or the previous difference, in review on into the next file.
    pub fn go_to_change(&self, step: Step) {
        let goes_on =
            self.common.is_reviewing_untracked() || self.common.has_review_focus();
        if !self.go_to_difference(step) && goes_on {
            self.common
                .internal_command
                .send(InternalCommand::LeaveLastChange { step });
        }
    }

    /// Puts the caret on the next or the previous difference of a diff. False without one further
    /// on, where the caret stays.
    fn go_to_difference(&self, step: Step) -> bool {
        let offset = self.cursor().with_untracked(|cursor| cursor.offset());
        let caret = self.editor.line_of_offset(offset);
        let mut differences = self.differences().into_iter();
        let difference = match step {
            Step::Next => differences.find(|difference| difference.lines.0 > caret),
            Step::Previous => differences
                .take_while(|difference| difference.lines.1 < caret)
                .last(),
        };
        let Some(difference) = difference else {
            return false;
        };
        self.show_difference(&difference);
        true
    }

    /// Puts the caret on the difference that one comes to first with `step`.
    pub fn go_to_first_difference(&self, step: Step) {
        if let Some(difference) = self.first_difference(step) {
            self.show_difference(&difference);
        }
    }

    /// The changes of a diff, by the functions and types that its text has now. Without a syntax
    /// tree of it a run of changed lines is one.
    pub fn differences(&self) -> Vec<Difference> {
        let diff = self.kind.with_untracked(|kind| match kind {
            EditorViewKind::Normal => None,
            EditorViewKind::Diff(diff) => Some(diff.clone()),
        });
        let Some(diff) = diff else {
            return Vec::new();
        };
        let rows = diff.rows.get_untracked();
        rows.differences(diff.side(), &(diff.starts)()).collect()
    }

    /// The one that one comes to first with `step`.
    pub fn first_difference(&self, step: Step) -> Option<Difference> {
        let mut differences = self.differences().into_iter();
        match step {
            Step::Next => differences.next(),
            Step::Previous => differences.next_back(),
        }
    }

    /// Puts the caret on a difference, and brings it into view, the whole of it if it fits.
    pub fn show_difference(&self, difference: &Difference) {
        /// The rows shown above a difference that fits with them.
        const ABOVE: usize = 3;

        let Some((rows, side)) = self.diff_rows() else {
            return;
        };
        let rows = rows.get_untracked();
        let line = difference.lines.0.min(self.editor.last_line());
        let movement = Movement::Offset(self.editor.offset_of_line(line));
        // Shift of the key pressed would select what is on the way.
        self.run_move_command(&movement, None, Modifiers::empty());

        let caret_row = rows
            .row_of_line(side, line)
            .unwrap_or(difference.rows.start);
        let first = difference.rows.start.min(caret_row);
        let line_height = self.line_height();
        let header = self.sticky_header_height.get_untracked();
        let view = self.viewport().get_untracked();
        let top = |row: usize| row as f64 * line_height - header;
        let end = difference.rows.end as f64 * line_height;
        // The view can be off a row's top by what the scroll view rounds.
        if top(first) > view.y0 - 1.0 && end < view.y1 + 1.0 {
            return;
        }
        let above = first.saturating_sub(ABOVE);
        let above = match end - top(above) <= view.height() {
            true => above,
            false => first,
        };
        self.scroll_to()
            .set(Some(Vec2::new(view.x0, top(above).max(0.0))));
    }

    fn search_whole_word_forward(&self, mods: Modifiers) {
        let offset = self.cursor().with_untracked(|c| c.offset());
        let (word, buffer) = self.doc().buffer.with_untracked(|buffer| {
            let (start, end) = buffer.select_word(offset);
            (buffer.slice_to_cow(start..end).to_string(), buffer.clone())
        });
        self.common.internal_command.send(InternalCommand::Search {
            pattern: Some(word),
        });
        let next = self.common.find.next(buffer.text(), offset, false, true);

        if let Some((start, _end)) = next {
            self.run_move_command(
                &lapce_core::movement::Movement::Offset(start),
                None,
                mods,
            );
        }
    }

    fn search_forward(&self, mods: Modifiers) {
        let offset = self.cursor().with_untracked(|c| c.offset());
        let text = self
            .doc()
            .buffer
            .with_untracked(|buffer| buffer.text().clone());
        let find = &self.common.find;
        let mut next = find.next(&text, offset, false, true);
        let mut last = offset;
        // The caret does not stand within letters that are drawn as one, such as an emoji of a
        // family, and would never get past a match in there.
        let caret_at = |start: usize| {
            RopeTextVal::new(text.clone()).prev_grapheme_offset(start + 1, 1, 0)
        };
        while let Some((start, _)) = next
            && start > last
            && caret_at(start) <= offset
        {
            last = start;
            next = find.next(&text, start, false, true);
        }

        if let Some((start, _end)) = next {
            self.run_move_command(
                &lapce_core::movement::Movement::Offset(start),
                None,
                mods,
            );
        }
    }

    fn search_backward(&self, mods: Modifiers) {
        let offset = self.cursor().with_untracked(|c| c.offset());
        let text = self
            .doc()
            .buffer
            .with_untracked(|buffer| buffer.text().clone());
        let next = self.common.find.next(&text, offset, true, true);

        if let Some((start, _end)) = next {
            self.run_move_command(
                &lapce_core::movement::Movement::Offset(start),
                None,
                mods,
            );
        }
    }

    /// Replaces the match that the caret or the selection's start is at, or else the next one, and
    /// goes to the one after it.
    pub fn replace_next(&self, text: &str) {
        let find = &self.common.find;
        let Some(search) = find.search_string.get_untracked() else {
            return;
        };
        let offset = self.cursor().with_untracked(|cursor| match &cursor.mode {
            CursorMode::Insert(selection) => selection.min_offset(),
            _ => cursor.offset(),
        });
        let found = Find::find(
            &self.doc().buffer.with_untracked(|b| b.text().clone()),
            &search,
            find.case_matching.get_untracked(),
            find.whole_words.get_untracked(),
        );
        let found = found.regions();
        let at = found
            .iter()
            .position(|region| region.start >= offset || region.end > offset)
            .unwrap_or(0);
        let Some(region) = found.get(at) else {
            return;
        };
        let (start, end) = (region.start, region.end);
        let selection = Selection::region(start, end, CursorAffinity::Backward);
        let rev = self.doc().rev();
        self.do_edit(&selection, &[(selection.clone(), text)]);
        // Such as the old text of a diff.
        let takes_no_edit = self.doc().rev() == rev;
        if takes_no_edit {
            return;
        }
        let next = match found.get(at + 1) {
            Some(next) => next.start - end + start + text.len(),
            None if at > 0 => found[0].start,
            None => return,
        };
        self.run_move_command(
            &lapce_core::movement::Movement::Offset(next),
            None,
            Modifiers::empty(),
        );
    }

    pub fn replace_all(&self, text: &str) {
        let offset = self.cursor().with_untracked(|c| c.offset());

        let find = &self.common.find;
        let Some(search) = find.search_string.get_untracked() else {
            return;
        };
        // What the document has found can be of the text before an edit.
        let found = Find::find(
            &self.doc().buffer.with_untracked(|b| b.text().clone()),
            &search,
            find.case_matching.get_untracked(),
            find.whole_words.get_untracked(),
        );
        let edits: Vec<(Selection, &str)> = found
            .regions()
            .iter()
            .map(|region| {
                (
                    Selection::region(
                        region.start,
                        region.end,
                        CursorAffinity::Backward,
                    ),
                    text,
                )
            })
            .collect();
        if !edits.is_empty() {
            self.do_edit(
                &Selection::caret(offset, CursorAffinity::Backward),
                &edits,
            );
        }
    }

    pub fn save_doc_position(&self) {
        let scroll_offset = self.viewport().with_untracked(|v| v.origin().to_vec2());
        self.save_doc_position_at(scroll_offset);
    }

    pub fn save_doc_position_at(&self, scroll_offset: Vec2) {
        let doc = self.doc();
        let path = match if doc.loaded() {
            doc.content.with_untracked(|c| c.path().cloned())
        } else {
            None
        } {
            Some(path) => path,
            None => return,
        };

        let cursor_offset = self.cursor().with_untracked(|c| c.offset());

        let db = LapceDb::global();
        db.save_doc_position(
            &self.common.workspace,
            path,
            cursor_offset,
            scroll_offset,
            self.row_to_save(),
        );
    }

    fn rename(&self) {
        let doc = self.doc();
        let path = match if doc.loaded() {
            doc.content.with_untracked(|c| c.path().cloned())
        } else {
            None
        } {
            Some(path) => path,
            None => return,
        };

        let offset = self.cursor().with_untracked(|c| c.offset());
        let (position, rev) = doc
            .buffer
            .with_untracked(|buffer| (buffer.offset_to_position(offset), doc.rev()));

        let cursor = self.cursor();
        let buffer = doc.buffer;
        let internal_command = self.common.internal_command;
        let local_path = path.clone();
        let send = self.scope.create_sender(move |result| {
            if let Ok(ProxyResponse::PrepareRename { resp }) = result {
                if buffer.with_untracked(|buffer| buffer.rev()) != rev {
                    return;
                }

                if cursor.with_untracked(|c| c.offset()) != offset {
                    return;
                }

                let (start, _end, position, placeholder) =
                    buffer.with_untracked(|buffer| match resp {
                        lsp_types::PrepareRenameResponse::Range(range) => (
                            buffer.offset_of_position(&range.start),
                            buffer.offset_of_position(&range.end),
                            range.start,
                            None,
                        ),
                        lsp_types::PrepareRenameResponse::RangeWithPlaceholder {
                            range,
                            placeholder,
                        } => (
                            buffer.offset_of_position(&range.start),
                            buffer.offset_of_position(&range.end),
                            range.start,
                            Some(placeholder),
                        ),
                        lsp_types::PrepareRenameResponse::DefaultBehavior {
                            ..
                        } => {
                            let start = buffer.prev_code_boundary(offset);
                            let position = buffer.offset_to_position(start);
                            (
                                start,
                                buffer.next_code_boundary(offset),
                                position,
                                None,
                            )
                        }
                    });
                let placeholder = placeholder.unwrap_or_else(|| {
                    buffer.with_untracked(|buffer| {
                        let (start, end) = buffer.select_word(offset);
                        buffer.slice_to_cow(start..end).to_string()
                    })
                });
                internal_command.send(InternalCommand::StartRename {
                    path: local_path.clone(),
                    placeholder,
                    start,
                    position,
                });
            }
        });
        self.common
            .proxy
            .prepare_rename(path, position, move |result| {
                send(result);
            });
    }

    #[instrument]
    pub fn word_at_cursor(&self) -> String {
        let doc = self.doc();
        let region = self.cursor().with_untracked(|c| match &c.mode {
            lapce_core::cursor::CursorMode::Normal { offset, affinity } => {
                lapce_core::selection::SelRegion::caret(*offset, *affinity)
            }
            lapce_core::cursor::CursorMode::Visual {
                start,
                end,
                mode: _,
                affinity,
            } => lapce_core::selection::SelRegion::new(
                *start.min(end),
                doc.buffer.with_untracked(|buffer| {
                    buffer.next_grapheme_offset(*start.max(end), 1, buffer.len())
                }),
                *affinity,
                None,
            ),
            lapce_core::cursor::CursorMode::Insert(selection) => {
                *selection.last_inserted().unwrap()
            }
        });

        if region.is_caret() {
            doc.buffer.with_untracked(|buffer| {
                let (start, end) = buffer.select_word(region.start);
                buffer.slice_to_cow(start..end).to_string()
            })
        } else {
            doc.buffer.with_untracked(|buffer| {
                buffer.slice_to_cow(region.min()..region.max()).to_string()
            })
        }
    }

    #[instrument]
    pub fn clear_search(&self) {
        self.common.find.visual.set(false);
        self.find_focus.set(false);
    }

    /// Sets a breakpoint at the caret's line, or takes it away. A text that is not in a file has none.
    fn toggle_breakpoint(&self) {
        let caret = self.cursor().with_untracked(|cursor| cursor.offset());
        let line = self.editor.line_of_offset(caret);
        let Some((doc, line)) = self.doc().file_line(line) else {
            return;
        };
        let Some(path) = doc.content.with_untracked(|c| c.path().cloned()) else {
            return;
        };
        let offset = doc.buffer.with_untracked(|b| b.offset_of_line(line));
        let internal_command = self.common.internal_command;
        internal_command.send(InternalCommand::ToggleBreakpoint {
            path,
            line,
            offset,
        });
    }

    #[instrument]
    fn search(&self) {
        let pattern = self.word_at_cursor();

        let pattern = if pattern.contains('\n') || pattern.is_empty() {
            None
        } else {
            Some(pattern)
        };

        self.common
            .internal_command
            .send(InternalCommand::Search { pattern });
        self.common.find.visual.set(true);
        self.find_focus.set(true);
        self.common.find.replace_focus.set(false);
    }

    pub fn pointer_down(&self, pointer_event: &PointerButtonEvent) {
        self.cancel_completion();
        self.cancel_inline_completion();
        if let Some(editor_tab_id) = self.editor_tab_id.get_untracked() {
            self.common
                .internal_command
                .send(InternalCommand::FocusEditorTab { editor_tab_id });
        }
        if self
            .doc()
            .content
            .with_untracked(|content| !content.is_local())
        {
            self.common.focus.set(Focus::Workbench);
            self.find_focus.set(false);
        }
        let point = pointer_event.state.logical_point();
        // What has come under the pointer by its first press is not what is pressed.
        if !self.is_after_a_press_that_closed(pointer_event) {
            if pointer_event.button == Some(PointerButton::Primary)
                && let Some(line) = self.sticky_line_at(point)
            {
                self.go_to_sticky_line(line);
                return;
            }
            if self.is_on_no_line(point) {
                return;
            }
        }
        match pointer_event.button {
            Some(PointerButton::Primary) => {
                self.active().set(true);
                let view = self.viewport().get_untracked();
                self.pressed_at.set(Some(point - view.origin().to_vec2()));
                self.left_click(pointer_event);

                if (cfg!(target_os = "macos")
                    && pointer_event.state.modifiers.meta())
                    || (cfg!(not(target_os = "macos"))
                        && pointer_event.state.modifiers.ctrl())
                {
                    let rs = self.find_hint(pointer_event.state.logical_point());
                    match rs {
                        FindHintRs::NoMatchBreak
                        | FindHintRs::NoMatchContinue { .. } => {
                            self.common.lapce_command.send(LapceCommand {
                                kind: CommandKind::Focus(
                                    FocusCommand::GotoDefinition,
                                ),
                                data: None,
                            })
                        }
                        FindHintRs::MatchWithoutLocation => {}
                        FindHintRs::Match(location) => {
                            let Ok(path) = location.uri.to_file_path() else {
                                return;
                            };
                            self.common.internal_command.send(
                                InternalCommand::JumpToLocation {
                                    location: EditorLocation {
                                        path,
                                        position: Some(EditorPosition::Position(
                                            location.range.start,
                                        )),
                                        scroll_offset: None,
                                        ignore_unconfirmed: true,
                                        same_editor_tab: false,
                                    },
                                },
                            );
                        }
                    }
                }
            }
            Some(PointerButton::Secondary) => {
                self.right_click(pointer_event);
            }
            _ => {}
        }
    }

    /// The line that sticks at the top where `point` is.
    fn sticky_line_at(&self, point: Point) -> Option<usize> {
        let y = point.y - self.viewport().get_untracked().y0;
        if y >= Effect::untrack(|| self.header_height()) {
            return None;
        }
        let index = (y / self.line_height()).max(0.0) as usize;
        self.sticky_header_info
            .with_untracked(|info| info.sticky_lines.get(index).copied())
    }

    fn go_to_sticky_line(&self, line: usize) {
        let content = self.doc().content;
        let Some(path) = content.with_untracked(|of| of.path().cloned()) else {
            return;
        };
        let internal_command = self.common.internal_command;
        internal_command.send(InternalCommand::JumpToLocation {
            location: EditorLocation {
                path,
                position: Some(EditorPosition::Line(line)),
                scroll_offset: None,
                ignore_unconfirmed: true,
                same_editor_tab: false,
            },
        });
    }

    /// How high the lines are that stick at the top, tracked. A difference has none.
    pub fn header_height(&self) -> f64 {
        let is_drawn = self
            .common
            .config
            .with(|config| config.editor.sticky_header)
            && self.kind.with(EditorViewKind::is_normal);
        match is_drawn {
            true => self.sticky_header_height.get(),
            false => 0.0,
        }
    }

    fn find_hint(&self, pos: Point) -> FindHintRs {
        let rs = self
            .editor
            .line_col_of_point_with_phantom(self.drawn_point(pos));
        let line = rs.0 as u32;
        let index = rs.1 as u32;
        self.doc().inlay_hints.with_untracked(|x| {
            if let Some(hints) = x {
                let mut pre_len = 0;
                for hint in hints
                    .iter()
                    .filter_map(|(_, hint)| {
                        if hint.position.line == line {
                            Some(hint)
                        } else {
                            None
                        }
                    })
                    .sorted_by(|pre, next| {
                        pre.position.character.cmp(&next.position.character)
                    })
                {
                    match find_hint(pre_len, index, hint) {
                        FindHintRs::NoMatchContinue { pre_hint_len } => {
                            pre_len = pre_hint_len;
                        }
                        rs => return rs,
                    }
                }
                FindHintRs::NoMatchBreak
            } else {
                FindHintRs::NoMatchBreak
            }
        })
    }

    #[instrument]
    fn left_click(&self, pointer_event: &PointerButtonEvent) {
        let count = pointer_event.state.count;
        match count {
            1 => {
                self.clicked.take();
                self.single_click(pointer_event);
                self.close_comment_by_press(pointer_event.state.logical_point());
            }
            2 => {
                self.double_click(pointer_event);
            }
            3 => {
                self.triple_click(pointer_event);
            }
            _ => {}
        }
        self.end_visual_mode();
        if count == 2 || count == 3 {
            self.clicked.replace(Some(Clicked {
                cursor: self.cursor().get_untracked(),
                by_lines: count == 3,
                rev: self.doc().rev(),
            }));
        }
    }

    /// The cursor with what the click selected and the word or line at `offset`, for a drag from
    /// the second or third press of a click.
    fn dragged_from_click(&self, offset: usize, new_cursor: bool) -> Option<Cursor> {
        let clicked = self.clicked.borrow().clone()?;
        if clicked.rev != self.doc().rev() {
            return None;
        }
        let mut cursor = clicked.cursor;
        // The end of a selection in visual mode is on its last letter, and not behind it.
        let (start, end, is_insert) = match &cursor.mode {
            CursorMode::Insert(selection) => {
                let region = selection.last_inserted()?;
                (region.min(), region.max(), true)
            }
            CursorMode::Visual { start, end, .. } => {
                (*start.min(end), *start.max(end), false)
            }
            CursorMode::Normal { .. } => return None,
        };
        let rope = self.editor.rope_text();
        let (from, to) = if clicked.by_lines {
            let line = rope.line_of_offset(offset);
            (rope.offset_of_line(line), rope.offset_of_line(line + 1))
        } else if is_insert && offset > start {
            rope.select_word(rope.prev_grapheme_offset(offset, 1, start))
        } else {
            rope.select_word(offset)
        };
        let to = match is_insert {
            true => to,
            false => rope.prev_grapheme_offset(to, 1, from),
        };
        // The word at a sign ends before it.
        let to = to.max(offset);
        let (from, to) = if from < start {
            (end, from)
        } else if to > end {
            (start, to)
        } else {
            return Some(cursor);
        };
        match &mut cursor.mode {
            CursorMode::Insert(selection) => {
                selection.last_inserted_mut()?.start = from;
            }
            CursorMode::Visual { start, .. } => *start = from,
            CursorMode::Normal { .. } => {}
        }
        cursor.set_offset(to, CursorAffinity::Backward, true, new_cursor);
        Some(cursor)
    }

    #[instrument]
    fn single_click(&self, pointer_event: &PointerButtonEvent) {
        let state = &pointer_event.state;
        if let Some((rvline, _)) = self.row_of_point(state.logical_point())
            && !self.is_in_view(rvline)
        {
            let mode = self.cursor().with_untracked(|c| c.get_mode());
            let (offset, _, affinity) =
                self.offset_of_point(mode, state.logical_point());
            let (modify, new_cursor) =
                (state.modifiers.shift(), state.modifiers.alt());
            self.cursor()
                .update(|c| c.set_offset(offset, affinity, modify, new_cursor));
            return;
        }
        self.editor.single_click(&self.drawn_state(state));
    }

    #[instrument]
    fn double_click(&self, pointer_event: &PointerButtonEvent) {
        self.editor
            .double_click(&self.state_of_click(&pointer_event.state));
    }

    #[instrument]
    fn triple_click(&self, pointer_event: &PointerButtonEvent) {
        self.editor
            .triple_click(&self.state_of_click(&pointer_event.state));
    }

    /// The top of the row that the caret is drawn in.
    pub fn top_of_caret(&self) -> Option<f64> {
        let (offset, affinity) = self
            .cursor()
            .with_untracked(|cursor| (cursor.offset(), cursor.affinity()));
        let row = self.drawn_row(self.editor.rvline_of_offset(offset, affinity))?;
        Some(row as f64 * self.line_height())
    }

    /// A press beside an open comment closes it, which the line that is pressed does not move by.
    /// Where the text begins in view there is nothing above it to scroll to.
    fn close_comment_by_press(&self, point: Point) {
        self.pressed_from_caret.set(None);
        let comments = self.comments.get_untracked();
        if comments.is_none_or(|comments| !comments.has_one_open()) {
            return;
        }
        let from_caret = self.top_of_caret();
        let from_caret = from_caret.map(|top| Vec2::new(point.x, point.y - top));
        self.pressed_from_caret.set(from_caret);
        let top = self.viewport().get_untracked().y0;
        self.press_that_closes.set(Some(point.y - top));
        self.common.commented.close();
    }

    /// Takes a later press of a click whose first one closed a comment here, where something else
    /// has come under the pointer by it. False for any other press.
    pub fn go_on_with_click(&self, pointer_event: &PointerButtonEvent) -> bool {
        let is_of_it = self.is_after_a_press_that_closed(pointer_event);
        if is_of_it {
            self.left_click(pointer_event);
        }
        is_of_it
    }

    /// Whether it is a later press of a click whose first one closed a comment here.
    fn is_after_a_press_that_closed(
        &self,
        pointer_event: &PointerButtonEvent,
    ) -> bool {
        if pointer_event.state.count <= 1 {
            self.pressed_from_caret.set(None);
        }
        pointer_event.button == Some(PointerButton::Primary)
            && self.pressed_from_caret.get().is_some()
    }

    /// Has the row of a line stay where it is in view, while a comment opens at it and lines above
    /// it come into sight.
    pub fn hold_line(&self, line: usize) {
        let view = self.viewport().get_untracked();
        let height = self.line_height();
        let row = self.drawn_row(RVLine::new(line, 0));
        let top = row.map(|row| row as f64 * height - view.y0);
        self.line_that_stays
            .set(top.filter(|top| (0.0..view.height()).contains(top)));
        let stays = self.line_that_stays.clone();
        if !view::after_layout(self, move || stays.set(None)) {
            self.line_that_stays.set(None);
        }
    }

    /// `state` as [`Self::drawn_state`] has it, for the second or third press of a click, which is
    /// where the first one was.
    fn state_of_click(&self, state: &PointerState) -> PointerState {
        let mut state = state.clone();
        if let Some(from) = self.pressed_from_caret.get()
            && let Some(top) = self.top_of_caret()
        {
            let scale = state.scale_factor;
            (state.position.x, state.position.y) =
                (from.x * scale, (top + from.y) * scale);
        }
        self.drawn_state(&state)
    }

    #[instrument]
    pub fn pointer_move(&self, pointer_event: &PointerUpdate) {
        let mode = self.cursor().with_untracked(|c| c.get_mode());
        let mut point = pointer_event.current.logical_point();
        let is_dragged = self.active().get_untracked() && self.has_moved_to(point);
        if is_dragged {
            point = self.dragged_point(point);
        }
        if self.is_read() {
            let line = self.line_of_point(pointer_event.current.logical_point());
            self.put_comment_button(line.map(CommentAt::Line));
        }
        let (offset, is_inside, _) = self.offset_of_point(mode, point);
        if is_dragged {
            let new_cursor = pointer_event.current.modifiers.alt();
            let mut dragged = self.cursor().get_untracked();
            if let Some(from_click) = self.dragged_from_click(offset, new_cursor) {
                dragged = from_click;
            } else if dragged.offset() != offset {
                dragged.set_offset(offset, dragged.affinity(), true, new_cursor);
            }
            if self.cursor().with_untracked(|c| *c != dragged) {
                self.cursor().set(dragged);
            }
        }
        if self.common.hover.active.get_untracked() {
            let hover_editor_id = self.common.hover.editor_id.get_untracked();
            if hover_editor_id != self.id() {
                self.common.hover.active.set(false);
            } else {
                let current_offset = self.common.hover.offset.get_untracked();
                let start_offset = self
                    .doc()
                    .buffer
                    .with_untracked(|buffer| buffer.prev_code_boundary(offset));
                if current_offset != start_offset {
                    self.common.hover.active.set(false);
                }
            }
        }
        let hover_delay = self.common.config.get_untracked().editor.hover_delay;
        if hover_delay > 0 {
            if is_inside {
                let start_offset = self
                    .doc()
                    .buffer
                    .with_untracked(|buffer| buffer.prev_code_boundary(offset));

                let editor = self.clone();
                let buffer_id = self.doc().buffer_id;
                let timer =
                    Timer::after(Duration::from_millis(hover_delay), move || {
                        if editor.editor_tab_id.try_get_untracked().is_some()
                            && editor.doc().buffer_id == buffer_id
                        {
                            editor.update_hover(start_offset);
                        }
                    });
                self.set_mouse_hover_timer(Some(timer));
            } else {
                self.set_mouse_hover_timer(None);
            }
        }
    }

    /// Whether the pointer has moved since the press. The text can have done so under it, as the box
    /// of a comment closes.
    fn has_moved_to(&self, point: Point) -> bool {
        let Some(from) = self.pressed_at.get() else {
            return true;
        };
        let now = point - self.viewport().get_untracked().origin().to_vec2();
        let has_moved = from.distance(now) >= 1.0;
        if has_moved {
            self.pressed_at.set(None);
        }
        has_moved
    }

    /// Stops the timer that was to show a hover, and has `timer` in its place.
    fn set_mouse_hover_timer(&self, timer: Option<Timer>) {
        let mouse_hover_timer = self.common.mouse_hover_timer;
        if let Some(earlier) = mouse_hover_timer.get_untracked() {
            earlier.cancel();
        }
        mouse_hover_timer.set(timer);
    }

    #[instrument]
    pub fn pointer_up(&self, pointer_event: &PointerButtonEvent) {
        self.editor.pointer_up(&pointer_event.state);
    }

    #[instrument]
    pub fn pointer_leave(&self) {
        self.set_mouse_hover_timer(None);
    }

    #[instrument]
    fn right_click(&self, pointer_event: &PointerButtonEvent) {
        let mode = self.cursor().with_untracked(|c| c.get_mode());
        let (offset, ..) =
            self.offset_of_point(mode, pointer_event.state.logical_point());
        let doc = self.doc();
        let pointer_inside_selection = doc.buffer.with_untracked(|buffer| {
            self.cursor()
                .with_untracked(|c| c.edit_selection(buffer).contains(offset))
        });
        if !pointer_inside_selection {
            // move cursor to pointer position if outside current selection
            self.single_click(pointer_event);
            self.end_visual_mode();
        }

        let content = self.file_doc().content;
        let (path, is_file) = content.with_untracked(|content| match content {
            DocContent::File { path, .. } => {
                (Some(path.to_path_buf()), path.is_file())
            }
            DocContent::Local
            | DocContent::History(_)
            | DocContent::Scratch { .. }
            | DocContent::Both { .. } => (None, false),
        });
        let mut menu = Menu::new();
        let mut cmds = if is_file {
            if path
                .as_ref()
                .and_then(|x| x.file_name().and_then(|x| x.to_str()))
                .map(|x| x == "run.toml")
                .unwrap_or_default()
            {
                vec![
                    Some(CommandKind::Workbench(
                        LapceWorkbenchCommand::RevealInPanel,
                    )),
                    Some(CommandKind::Workbench(
                        LapceWorkbenchCommand::RevealInFileExplorer,
                    )),
                    Some(CommandKind::Workbench(
                        LapceWorkbenchCommand::SourceControlOpenActiveFileRemoteUrl,
                    )),
                    None,
                    Some(CommandKind::Edit(EditCommand::ClipboardCut)),
                    Some(CommandKind::Edit(EditCommand::ClipboardCopy)),
                    Some(CommandKind::Edit(EditCommand::ClipboardPaste)),
                    Some(CommandKind::Workbench(
                        LapceWorkbenchCommand::AddRunDebugConfig,
                    )),
                    None,
                    Some(CommandKind::Workbench(
                        LapceWorkbenchCommand::PaletteCommand,
                    )),
                ]
            } else {
                vec![
                    Some(CommandKind::Focus(FocusCommand::GotoDefinition)),
                    Some(CommandKind::Focus(FocusCommand::GotoTypeDefinition)),
                    Some(CommandKind::Workbench(
                        LapceWorkbenchCommand::ShowCallHierarchy,
                    )),
                    Some(CommandKind::Workbench(
                        LapceWorkbenchCommand::FindReferences,
                    )),
                    Some(CommandKind::Workbench(
                        LapceWorkbenchCommand::GoToImplementation,
                    )),
                    Some(CommandKind::Focus(FocusCommand::Rename)),
                    Some(CommandKind::Workbench(
                        LapceWorkbenchCommand::RunInTerminal,
                    )),
                    None,
                    Some(CommandKind::Workbench(
                        LapceWorkbenchCommand::RevealInPanel,
                    )),
                    Some(CommandKind::Workbench(
                        LapceWorkbenchCommand::RevealInFileExplorer,
                    )),
                    Some(CommandKind::Workbench(
                        LapceWorkbenchCommand::SourceControlOpenActiveFileRemoteUrl,
                    )),
                    None,
                    Some(CommandKind::Edit(EditCommand::ClipboardCut)),
                    Some(CommandKind::Edit(EditCommand::ClipboardCopy)),
                    Some(CommandKind::Edit(EditCommand::ClipboardPaste)),
                    None,
                    Some(CommandKind::Workbench(
                        LapceWorkbenchCommand::PaletteCommand,
                    )),
                ]
            }
        } else {
            vec![
                Some(CommandKind::Edit(EditCommand::ClipboardCut)),
                Some(CommandKind::Edit(EditCommand::ClipboardCopy)),
                Some(CommandKind::Edit(EditCommand::ClipboardPaste)),
                None,
                Some(CommandKind::Workbench(
                    LapceWorkbenchCommand::PaletteCommand,
                )),
            ]
        };
        if self.is_read() && self.comments.with_untracked(Option::is_some) {
            let comment = CommandKind::Workbench(LapceWorkbenchCommand::Comment);
            cmds.splice(0..0, [Some(comment), None]);
        }
        let mut has_marks_to_come = self.is_read();
        if self.diff_editor_id.get_untracked().is_some() && is_file {
            cmds.push(Some(CommandKind::Workbench(
                LapceWorkbenchCommand::GoToLocation,
            )));
        }
        let lapce_command = self.common.lapce_command;
        for cmd in cmds {
            if let Some(cmd) = cmd {
                menu = menu.item(cmd.desc().unwrap_or_else(|| cmd.str()), |i| {
                    i.action(move || {
                        lapce_command.send(LapceCommand {
                            kind: cmd.clone(),
                            data: None,
                        })
                    })
                });
            } else {
                if std::mem::take(&mut has_marks_to_come) {
                    menu = self.with_items_for_marks(menu);
                }
                menu = menu.separator();
            }
        }
        Window::current().show_context_menu(menu, None);
    }

    /// Marks the change, the function and the file of a line, or takes their marks off.
    fn with_items_for_marks(&self, menu: Menu) -> Menu {
        let marking = self.common.marking.files.get_untracked();
        let Some(split) = marking.map(|files| files.main_split().clone()) else {
            return menu;
        };
        let turns = split.marks_of_a_menu().unwrap_or_default();
        let names = ["Change", "Function", "File"].into_iter();
        let acts = [
            MainSplitData::turn_change,
            MainSplitData::turn_function,
            MainSplitData::turn_file,
        ];
        let mut menu = menu;
        for ((name, act), what) in names.zip(acts).zip(turns) {
            let Some(what) = what else {
                continue;
            };
            let state = match what {
                Whole::Mark => "Reviewed",
                Whole::TakeOff => "Not Reviewed",
            };
            let split = split.clone();
            menu = menu.item(format!("Mark {name} as {state}"), |item| {
                item.action(move || act(&split, what))
            });
        }
        menu
    }

    #[instrument]
    fn update_hover(&self, offset: usize) {
        let Some(place) = self.file_place(offset) else {
            return;
        };
        let position = place
            .doc
            .buffer
            .with_untracked(|buffer| buffer.offset_to_position(place.offset));
        let path = place.path;
        let config = self.common.config;
        let hover_data = self.common.hover.clone();
        let editor_id = self.id();
        let buffer_id = self.doc().buffer_id;
        let commented = self.common.commented;
        let send = self.scope.create_sender(move |resp| {
            let has_box = Effect::untrack(|| commented.is_open_in(editor_id));
            if let Ok(ProxyResponse::HoverResponse { hover, .. }) = resp
                && !has_box
            {
                let content = parse_hover_resp(hover, &config.get_untracked());
                hover_data.content.set(content);
                hover_data.offset.set(offset);
                hover_data.editor_id.set(editor_id);
                hover_data.buffer_id.set(Some(buffer_id));
                hover_data.active.set(true);
            }
        });
        self.common.proxy.get_hover(0, path, position, |resp| {
            send(resp);
        });
    }

    // reset the doc inside and move cursor back
    pub fn reset(&self) {
        let doc = self.doc();
        doc.reload(Rope::from(""), true);
        self.cursor().update(|cursor| {
            let affinity = cursor.affinity();
            cursor.set_offset(0, affinity, false, false)
        });
    }

    /// The table of a diff's rows and the side this editor is of it, if it is one.
    pub fn diff_rows(&self) -> Option<(Memo<Rc<DiffRows>>, Side)> {
        self.kind.with_untracked(|kind| match kind {
            EditorViewKind::Normal => None,
            EditorViewKind::Diff(diff) => Some((diff.rows, diff.side())),
        })
    }

    /// The rows of a change in the difference that this is a side of or the one column.
    pub fn rows_of_change(&self, change: &Change) -> Option<std::ops::Range<usize>> {
        let (rows, _) = self.diff_rows()?;
        let rows = rows.get_untracked();
        let both = self.doc().both();
        let of_side = |side: Side| {
            let lines = &change.lines[side as usize];
            match &both {
                Some(both) if !lines.is_empty() => {
                    let start = both.table.line_of(side, lines.start)?;
                    let lines = start..start + lines.len();
                    rows.rows_of_lines(Side::Right, &lines)
                }
                Some(_) => None,
                None => rows.rows_of_lines(side, lines),
            }
        };
        let sides = Side::BOTH.into_iter().filter_map(of_side);
        sides.reduce(|a, b| a.start.min(b.start)..a.end.max(b.end))
    }

    /// Puts the caret at the start of a row of a line.
    pub fn put_caret_on_row(&self, line: usize, row: usize) {
        let offset = match row {
            0 => self.editor.offset_of_line(line),
            row => self.editor.offset_of_rvline(RVLine::new(line, row)),
        };
        self.run_move_command(&Movement::Offset(offset), None, Modifiers::empty());
    }

    /// The marks of the difference that this is a side of or the one column, tracked.
    pub fn diff_marks(&self) -> Option<DiffMarks> {
        let marks = self.kind.with(|kind| match kind {
            EditorViewKind::Normal => None,
            EditorViewKind::Diff(diff) => Some(diff.marks),
        });
        marks?.get()
    }

    /// The side of a line of the text that is shown, and its line there. None for one of one column
    /// that has just changed.
    pub fn line_on_a_side(&self, line: usize) -> Option<(Side, usize)> {
        match self.doc().both() {
            Some(both) => both.table.place(line),
            None => Some((self.diff_rows()?.1, line)),
        }
    }

    /// Tells of a row what its changed line is drawn as. None without marks.
    fn line_marks(&self) -> impl FnMut(usize) -> Option<LineMark> + use<> {
        let marks = Effect::untrack(|| self.diff_marks());
        let rows = self.diff_rows();
        let rows = rows.map(|(rows, side)| (rows.get_untracked(), side));
        let editor = self.clone();
        // A wrapped line has several rows.
        let mut last = None;
        move |row| {
            let (rows, side) = rows.as_ref()?;
            let marks = marks.as_ref()?;
            let Place::Line { line, .. } = rows.at(*side, row) else {
                return None;
            };
            if let Some((_, mark)) = last.filter(|(of, _)| *of == line) {
                return mark;
            }
            let at = editor.line_on_a_side(line);
            let mark = at.map(|(side, line)| marks.of_line(side, line));
            last = Some((line, mark));
            mark
        }
    }

    pub fn comment_on_line(&self, line: usize) {
        self.comment(|comments| comments.comment_on_line(self, line));
    }

    /// Opens a comment, or says why there is none.
    pub fn comment(
        &self,
        open: impl FnOnce(&CommentsShown) -> Result<(), NoComment>,
    ) {
        let answer = match self.comments.get_untracked() {
            Some(comments) => open(&comments),
            None if self.common.is_reviewing_untracked() => {
                Err(NoComment::OtherFile)
            }
            None => Err(NoComment::NotInReview),
        };
        match answer {
            Ok(()) => {
                self.common.focus.set(Focus::Workbench);
                self.common.hover.active.set(false);
                self.set_mouse_hover_timer(None);
            }
            Err(why) => self.show_note(Why::NoComment(why)),
        }
    }

    /// Has the button for a new comment be there, while review is on.
    pub fn put_comment_button(&self, at: Option<CommentAt>) {
        let at = at.filter(|_| {
            self.is_read() && self.comments.with_untracked(Option::is_some)
        });
        self.common.commented.put_button(self.id(), at);
    }

    /// The line of a point that is beside text or in it.
    fn line_of_point(&self, point: Point) -> Option<usize> {
        let row = (point.y / self.line_height()).max(0.0) as usize;
        match self.diff_rows() {
            Some((rows, side)) => {
                rows.with_untracked(|rows| match rows.at(side, row) {
                    Place::Line { line, .. } => Some(line),
                    _ => None,
                })
            }
            None => self.screen_lines().with_untracked(|lines| {
                let mut shown =
                    lines.lines.iter().filter_map(|row| lines.info(*row));
                let is_it = |info: &LineInfo| {
                    let below = info.vline_y + self.line_height();
                    (info.vline_y..below).contains(&point.y)
                };
                Some(shown.find(is_it)?.vline_info.rvline.line)
            }),
        }
    }

    /// As [`Self::diff_rows`], tracked.
    pub fn tracked_diff_rows(&self) -> Option<(Memo<Rc<DiffRows>>, Side)> {
        self.kind.track();
        self.diff_rows()
    }

    /// The row of the editor's content that a row of a line is drawn at. `None` if a diff hides it.
    pub fn drawn_row(&self, rvline: RVLine) -> Option<usize> {
        match self.diff_rows() {
            None => Some(self.editor.vline_of_rvline(rvline).get()),
            Some((rows, side)) => rows
                .with_untracked(|rows| rows.row_of_line(side, rvline.line))
                .map(|row| row + rvline.line_index),
        }
    }

    /// The row of a diff that `point` leads to and the height at which it is drawn: a place without
    /// text leads to the last row of the line nearest to it. `None` in an editor that is no diff,
    /// and in a diff that shows no line of this side.
    fn row_of_point(&self, point: Point) -> Option<(RVLine, usize)> {
        let (rows, side) = self.diff_rows()?;
        let row = (point.y / self.line_height()).max(0.0) as usize;
        let last_row = |line: usize| {
            let layout = self.editor.text_layout_trigger(line, false);
            RVLine::new(line, layout.line_count() - 1)
        };
        rows.with_untracked(|rows| {
            let rvline = match rows.at(side, row) {
                Place::Line { line, index } => {
                    let line = line.min(self.editor.last_line());
                    last_row(line).min(RVLine::new(line, index))
                }
                Place::Hatch { line }
                | Place::Beside { line }
                | Place::Comment { line }
                | Place::Bar { line, .. } => last_row(line?),
                Place::End => last_row(rows.shown(side, usize::MAX, false)?),
            };
            let first = rows.row_of_line(side, rvline.line)?;
            Some((rvline, first + rvline.line_index))
        })
    }

    pub(crate) fn line_height(&self) -> f64 {
        let config = self.common.config.get_untracked();
        config.editor.line_height() as f64
    }

    /// `point`, or in a diff the point beside it on the row it leads to.
    fn drawn_point(&self, point: Point) -> Point {
        match self.row_of_point(point) {
            Some((_, row)) => {
                Point::new(point.x, (row as f64 + 0.5) * self.line_height())
            }
            None => point,
        }
    }

    fn is_in_view(&self, rvline: RVLine) -> bool {
        self.screen_lines()
            .with_untracked(|lines| lines.info.contains_key(&rvline))
    }

    /// `state` with the pointer at [`Self::drawn_point`], which is where floem finds a line.
    fn drawn_state(&self, state: &PointerState) -> PointerState {
        let mut state = state.clone();
        state.position.y =
            self.drawn_point(state.logical_point()).y * state.scale_factor;
        state
    }

    /// The offset `point` leads to, whether it is in the text, and the side of it.
    fn offset_of_point(
        &self,
        mode: Mode,
        point: Point,
    ) -> (usize, bool, CursorAffinity) {
        let Some((rvline, _)) = self.row_of_point(point) else {
            return self.editor.offset_of_point(mode, point);
        };
        let to = self.drawn_point(point);
        if self.is_in_view(rvline) {
            let (offset, is_inside, affinity) =
                self.editor.offset_of_point(mode, to);
            let on_the_row = (to.y - point.y).abs() <= self.line_height() / 2.0;
            return (offset, is_inside && on_the_row, affinity);
        }
        let x = ColPosition::Col(point.x);
        let col = self
            .editor
            .rvline_horiz_col(rvline, &x, mode != Mode::Normal);
        let offset = self.editor.offset_of_line_col(rvline.line, col);
        (offset, false, CursorAffinity::Backward)
    }

    /// Lays out the lines a step can lead to, which can be hidden.
    fn lay_out_around_carets(&self, cursor: &Cursor) {
        self.lay_out_carets(cursor, 1);
    }

    /// Lays out the lines of a diff's carets and selections with `around` more to each side. floem
    /// would do so when it needs them, take each for a line that is drawn, and with one above the
    /// view it would shift the view.
    pub fn lay_out_carets(&self, cursor: &Cursor, around: usize) {
        let last_line = self.editor.last_line();
        let lay_out = |offset: usize| {
            // After an edit the carets can still be those of the text before.
            let offset = offset.min(self.editor.rope_text().len());
            let line = self.editor.line_of_offset(offset);
            for line in line.saturating_sub(around)..=(line + around).min(last_line)
            {
                self.editor.text_layout_trigger(line, false);
            }
        };
        match &cursor.mode {
            CursorMode::Insert(selection) => {
                for region in selection.regions() {
                    lay_out(region.start);
                    lay_out(region.end);
                }
            }
            _ => {
                lay_out(cursor.start_offset());
                lay_out(cursor.offset());
            }
        }
    }

    /// Takes each caret that `movement` has put in a hidden line on to the next shown one, or back
    /// to the last if there is none.
    fn go_over_hidden_lines(
        &self,
        cursor: &mut Cursor,
        movement: &Movement,
        rows: &DiffRows,
        side: Side,
    ) {
        let mode = cursor.get_mode();
        let go = |offset, affinity: &mut CursorAffinity, horiz: Option<&_>| {
            self.shown_offset(offset, affinity, horiz, movement, mode, rows, side)
        };
        match &mut cursor.mode {
            CursorMode::Normal { offset, affinity }
            | CursorMode::Visual {
                end: offset,
                affinity,
                ..
            } => *offset = go(*offset, affinity, cursor.horiz.as_ref()),
            CursorMode::Insert(selection) => {
                let mut shown = Selection::new();
                for region in selection.regions() {
                    let mut region = *region;
                    let end =
                        go(region.end, &mut region.affinity, region.horiz.as_ref());
                    if region.is_caret() {
                        region.start = end;
                    }
                    region.end = end;
                    shown.add_region(region);
                }
                *selection = shown;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn shown_offset(
        &self,
        mut offset: usize,
        affinity: &mut CursorAffinity,
        horiz: Option<&ColPosition>,
        movement: &Movement,
        mode: Mode,
        rows: &DiffRows,
        side: Side,
    ) -> usize {
        let editor = &self.editor;
        let text = editor.rope_text();
        let caret = mode != Mode::Normal;
        let forward = matches!(
            movement,
            Movement::Down
                | Movement::Right
                | Movement::WordForward
                | Movement::WordEndForward
                | Movement::ParagraphForward
                | Movement::DocumentEnd
        );
        // A word's step can end in the next hidden lines.
        loop {
            let line = text.line_of_offset(offset);
            if !rows.hides(side, line) {
                return offset;
            }
            let Some(to) = rows.shown(side, line, forward) else {
                return offset;
            };
            let went_on = (to > line) == forward;
            match movement {
                Movement::Down | Movement::Up if went_on => {
                    let rows = editor.text_layout_trigger(to, false).line_count();
                    let index = if forward { 0 } else { rows - 1 };
                    let rvline = RVLine::new(to, index);
                    let start = ColPosition::Start;
                    let horiz = horiz.unwrap_or(&start);
                    let col = editor.rvline_horiz_col(rvline, horiz, caret);
                    let offset = text.offset_of_line_col(to, col);
                    let start = editor.rvline_info(rvline).interval.start;
                    *affinity = match offset == start {
                        true => CursorAffinity::Forward,
                        false => CursorAffinity::Backward,
                    };
                    return offset;
                }
                Movement::WordForward if went_on => {
                    let before = text.offset_of_line(to) - 1;
                    offset = text.move_n_words_forward(before, 1);
                }
                Movement::WordEndForward if went_on => {
                    let before = text.offset_of_line(to) - 1;
                    offset = text.move_n_wordends_forward(before, 1, caret);
                }
                Movement::WordBackward if went_on => {
                    let after = text.offset_of_line(to + 1);
                    offset = text.move_n_words_backward(after, 1, mode);
                }
                _ if to > line => {
                    *affinity = CursorAffinity::Backward;
                    return text.offset_of_line(to);
                }
                _ => {
                    *affinity = CursorAffinity::Forward;
                    return text.line_end_offset(to, caret);
                }
            }
        }
    }

    /// `point`, or for a selection that comes from below to a bar the line under the bar.
    fn dragged_point(&self, point: Point) -> Point {
        let Some((rows, side)) = self.diff_rows() else {
            return point;
        };
        let line_height = self.line_height();
        let row = (point.y / line_height).max(0.0) as usize;
        rows.with_untracked(|rows| {
            let Place::Bar {
                below: Some(below), ..
            } = rows.at(side, row)
            else {
                return point;
            };
            let from = self.cursor().with_untracked(|c| c.start_offset());
            if self.editor.line_of_offset(from) < below {
                return point;
            }
            let row = rows.row_of_line(side, below).unwrap_or(row);
            Point::new(point.x, (row as f64 + 0.5) * line_height)
        })
    }

    /// Whether `point` is on the bar that stands for a diff's hidden lines, or beside a comment.
    fn is_on_no_line(&self, point: Point) -> bool {
        self.diff_rows().is_some_and(|(rows, side)| {
            let row = (point.y / self.line_height()).max(0.0) as usize;
            let place = rows.with_untracked(|rows| rows.at(side, row));
            matches!(place, Place::Bar { .. } | Place::Comment { .. })
        })
    }

    /// Follows a change of where a diff's lines stand.
    pub fn track_diff_rows(&self) {
        self.kind.with(|kind| {
            if let EditorViewKind::Diff(diff) = kind {
                diff.rows.track();
            }
        });
    }

    /// The rows of the editor's content.
    pub fn drawn_rows(&self) -> usize {
        match self.diff_rows() {
            None => self.editor.last_vline().get() + 1,
            Some((rows, _)) => rows.with_untracked(|rows| rows.height()),
        }
    }

    pub fn jump_highlight(&self, direction: InlineFindDirection) {
        let doc = self.doc();
        let cursor_offset = self.cursor().with_untracked(|c| c.offset());

        let new_offset = doc.highlights.with_untracked(move |highlights| {
            let Some(highlights) = highlights else {
                return None;
            };
            let index =
                DocumentHighlight::find_for_offset(highlights, cursor_offset)?;

            let new_index = match direction {
                InlineFindDirection::Left => match index {
                    0 => highlights.len() - 1,
                    val => val - 1,
                },
                InlineFindDirection::Right => match index + 1 {
                    val if val >= highlights.len() => 0,
                    val => val,
                },
            };

            Some(highlights[new_index].start)
        });

        if let Some(new_offset) = new_offset {
            self.run_move_command(
                &lapce_core::movement::Movement::Offset(new_offset),
                None,
                Modifiers::empty(),
            );
        }
    }
}

impl EditorData {
    /// Where the input method's window goes round, in the window: the rows of what is composed,
    /// or of the caret.
    pub fn input_method_area(&self) -> Rect {
        let offset = self.cursor().with_untracked(|c| c.offset());
        let at = |affinity| self.editor.points_of_offset(offset, affinity);
        let (start, _) = at(CursorAffinity::Backward);
        let (end, end_below) = at(CursorAffinity::Forward);
        let (x0, x1) = match start.y == end.y {
            true => (start.x.min(end.x), start.x.max(end.x)),
            false => (0.0, end.x),
        };
        let viewport = self.viewport().get_untracked();
        Rect::new(x0, start.y, x1, end_below.y) - viewport.origin().to_vec2()
            + self.window_origin().get_untracked().to_vec2()
    }
}

impl KeyPressFocus for EditorData {
    fn get_mode(&self) -> Mode {
        if self.common.find.visual.get_untracked() && self.find_focus.get_untracked()
        {
            Mode::Insert
        } else {
            self.cursor().with_untracked(|c| c.get_mode())
        }
    }

    #[instrument]
    fn check_condition(&self, condition: Condition) -> bool {
        match condition {
            Condition::InputFocus => {
                self.common.find.visual.get_untracked()
                    && self.find_focus.get_untracked()
            }
            Condition::ListFocus => self.has_completions(),
            Condition::CompletionFocus => self.has_completions(),
            Condition::InlineCompletionVisible => self.has_inline_completions(),
            Condition::OnScreenFindActive => {
                self.on_screen_find.with_untracked(|f| f.active)
            }
            Condition::InSnippet => self.snippet.with_untracked(|s| s.is_some()),
            Condition::ReviewOn => self.is_read(),
            Condition::DiffFocus => self.diff_editor_id.get_untracked().is_some(),
            Condition::EditorFocus => self
                .doc()
                .content
                .with_untracked(|content| !content.is_local()),
            Condition::SearchFocus => {
                self.common.find.visual.get_untracked()
                    && self.find_focus.get_untracked()
                    && !self.common.find.replace_focus.get_untracked()
            }
            Condition::ReplaceFocus => {
                self.common.find.visual.get_untracked()
                    && self.find_focus.get_untracked()
                    && self.common.find.replace_focus.get_untracked()
            }
            Condition::SearchActive => {
                if self.common.config.get_untracked().core.modal
                    && self.cursor().with_untracked(|c| !c.is_normal())
                {
                    false
                } else {
                    self.common.find.visual.get_untracked()
                }
            }
            _ => false,
        }
    }

    #[instrument]
    fn run_command(
        &self,
        command: &crate::command::LapceCommand,
        count: Option<usize>,
        mods: Modifiers,
    ) -> CommandExecuted {
        if self.common.find.visual.get_untracked() && self.find_focus.get_untracked()
        {
            match &command.kind {
                CommandKind::Edit(_)
                | CommandKind::Move(_)
                | CommandKind::MultiSelection(_) => {
                    if self.common.find.replace_focus.get_untracked() {
                        self.common.internal_command.send(
                            InternalCommand::ReplaceEditorCommand {
                                command: command.clone(),
                                count,
                                mods,
                            },
                        );
                    } else {
                        self.common.internal_command.send(
                            InternalCommand::FindEditorCommand {
                                command: command.clone(),
                                count,
                                mods,
                            },
                        );
                    }
                    return CommandExecuted::Yes;
                }
                _ => {}
            }
        }

        if command.kind.on_text() != OnText::Keeps
            && let Some(why) = self.read_only()
        {
            self.show_note(Why::ReadOnly(why));
            return CommandExecuted::Yes;
        }

        let executed = match &command.kind {
            CommandKind::Workbench(
                command @ (LapceWorkbenchCommand::OtherSideOfDiff
                | LapceWorkbenchCommand::NextDiffView),
            ) if self.diff_editor_id.get_untracked().is_some() => {
                self.common.workbench_command.send(command.clone());
                CommandExecuted::Yes
            }
            CommandKind::Workbench(
                command @ (LapceWorkbenchCommand::Comment
                | LapceWorkbenchCommand::NextComment
                | LapceWorkbenchCommand::CopyComments
                | LapceWorkbenchCommand::SendComments
                | LapceWorkbenchCommand::MarkChange
                | LapceWorkbenchCommand::MarkFunction
                | LapceWorkbenchCommand::UndoReview),
            ) => {
                self.common.workbench_command.send(command.clone());
                CommandExecuted::Yes
            }
            crate::command::CommandKind::Workbench(_) => CommandExecuted::No,
            crate::command::CommandKind::Edit(cmd) => self.run_edit_command(cmd),
            crate::command::CommandKind::Move(cmd) => {
                let movement = cmd.to_movement(count);
                self.run_move_command(&movement, count, mods)
            }
            crate::command::CommandKind::Scroll(cmd) => {
                if self
                    .doc()
                    .content
                    .with_untracked(|content| content.is_local())
                {
                    return CommandExecuted::No;
                }
                self.run_scroll_command(cmd, count, mods)
            }
            crate::command::CommandKind::Focus(cmd) => {
                if self
                    .doc()
                    .content
                    .with_untracked(|content| content.is_local())
                {
                    return CommandExecuted::No;
                }
                self.run_focus_command(cmd, count, mods)
            }
            crate::command::CommandKind::MotionMode(cmd) => {
                self.run_motion_mode_command(cmd, count)
            }
            crate::command::CommandKind::MultiSelection(cmd) => {
                self.run_multi_selection_command(cmd)
            }
        };
        self.end_visual_mode();
        executed
    }

    fn expect_char(&self) -> bool {
        if self.common.find.visual.get_untracked() && self.find_focus.get_untracked()
        {
            false
        } else {
            self.inline_find.with_untracked(|f| f.is_some())
                || self.on_screen_find.with_untracked(|f| f.active)
        }
    }

    fn receive_char(&self, c: &str) {
        if self.common.find.visual.get_untracked() && self.find_focus.get_untracked()
        {
            // find/relace editor receive char
            if self.common.find.replace_focus.get_untracked() {
                self.common.internal_command.send(
                    InternalCommand::ReplaceEditorReceiveChar { s: c.to_string() },
                );
            } else {
                self.common.internal_command.send(
                    InternalCommand::FindEditorReceiveChar { s: c.to_string() },
                );
            }
        } else {
            // normal editor receive char
            let is_to_find = self.is_read() && self.expect_char();
            if self.get_mode() == Mode::Insert && !is_to_find {
                if let Some(why) = self.read_only() {
                    self.show_note(Why::ReadOnly(why));
                    return;
                }
                let mut cursor = self.cursor().get_untracked();
                let deltas = self.doc().do_insert(
                    &mut cursor,
                    c,
                    &self.common.config.get_untracked(),
                );
                self.set_cursor_after_edit(cursor);

                if !c
                    .chars()
                    .all(|c| c.is_whitespace() || c.is_ascii_whitespace())
                {
                    self.update_completion(false);
                } else {
                    self.cancel_completion();
                }

                self.update_inline_completion(
                    InlineCompletionTriggerKind::Automatic,
                );

                self.apply_deltas(&deltas);
            } else if let Some(direction) = self.inline_find.get_untracked() {
                self.inline_find(direction.clone(), c);
                self.last_inline_find.set(Some((direction, c.to_string())));
                self.inline_find.set(None);
            } else if self.on_screen_find.with_untracked(|f| f.active) {
                self.on_screen_find.update(|find| {
                    let pattern = format!("{}{c}", find.pattern);
                    find.regions = self.on_screen_find(&pattern);
                    find.pattern = pattern;
                });
            }
        }
    }

    fn ime_preedit(&self, text: &str, cursor: Option<(usize, usize)>) {
        if text.is_empty() {
            self.editor.clear_preedit();
        } else if let Some(why) = self.read_only() {
            self.show_note(Why::ReadOnly(why));
        } else {
            let offset = self.cursor().with_untracked(|c| c.offset());
            // The caret stands behind what is composed.
            self.cursor()
                .update(|c| c.set_latest_affinity(CursorAffinity::Forward));
            self.editor.set_preedit(text.to_string(), cursor, offset);
        }
    }

    fn ime_commit(&self, text: &str) {
        self.editor.clear_preedit();
        self.receive_char(text);
    }
}

/// Custom signal wrapper for [`Doc`], because [`Editor`] only knows it as a
/// `Rc<dyn Document>`, and there is currently no way to have an `RwSignal<Rc<Doc>>` and
/// an `RwSignal<Rc<dyn Document>>`.
///
// FIXME: This could possibly be swapped with a generic impl?
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DocSignal {
    // TODO: replace with ReadSignal once that impls `track`
    inner: RwSignal<Rc<dyn Document>>,
}
impl DocSignal {
    pub fn get(&self) -> Rc<Doc> {
        let doc = self.inner.get();
        (doc as Rc<dyn ::std::any::Any>)
            .downcast()
            .expect("doc is not Rc<Doc>")
    }

    pub fn get_untracked(&self) -> Rc<Doc> {
        let doc = self.inner.get_untracked();
        (doc as Rc<dyn ::std::any::Any>)
            .downcast()
            .expect("doc is not Rc<Doc>")
    }

    pub fn with<O>(&self, f: impl FnOnce(&Rc<Doc>) -> O) -> O {
        self.inner.with(|doc| {
            let doc = doc.clone();
            let doc: Rc<Doc> = (doc as Rc<dyn ::std::any::Any>)
                .downcast()
                .expect("doc is not Rc<Doc>");
            f(&doc)
        })
    }

    pub fn with_untracked<O>(&self, f: impl FnOnce(&Rc<Doc>) -> O) -> O {
        self.inner.with_untracked(|doc| {
            let doc = doc.clone();
            let doc: Rc<Doc> = (doc as Rc<dyn ::std::any::Any>)
                .downcast()
                .expect("doc is not Rc<Doc>");
            f(&doc)
        })
    }

    pub fn track(&self) {
        self.inner.track();
    }
}

/// Checks if completion should be triggered if the received command
/// is one that inserts whitespace or deletes whitespace
fn show_completion(
    cmd: &EditCommand,
    doc: &Rope,
    deltas: &[(Rope, RopeDelta, InvalLines)],
) -> bool {
    match cmd {
        EditCommand::DeleteBackward
        | EditCommand::DeleteForward
        | EditCommand::DeleteWordBackward
        | EditCommand::DeleteWordForward
        | EditCommand::DeleteForwardAndInsert => {
            let start = match deltas.first().and_then(|delta| delta.1.els.first()) {
                Some(floem_rope::DeltaElement::Copy(_, start)) => *start,
                _ => 0,
            };

            let end = match deltas.first().and_then(|delta| delta.1.els.get(1)) {
                Some(floem_rope::DeltaElement::Copy(end, _)) => *end,
                _ => 0,
            };

            if start > 0 && end > start {
                !doc.slice_to_cow(start..end)
                    .chars()
                    .all(|c| c.is_whitespace() || c.is_ascii_whitespace())
            } else {
                true
            }
        }
        _ => false,
    }
}

fn show_inline_completion(cmd: &EditCommand) -> bool {
    matches!(
        cmd,
        EditCommand::DeleteBackward
            | EditCommand::DeleteForward
            | EditCommand::DeleteWordBackward
            | EditCommand::DeleteWordForward
            | EditCommand::DeleteForwardAndInsert
            | EditCommand::IndentLine
            | EditCommand::InsertMode
    )
}

/// Whether a movement goes on from where the caret is, and not to a place of its own.
fn is_step(movement: &Movement) -> bool {
    !matches!(
        movement,
        Movement::Line(_)
            | Movement::Offset(_)
            | Movement::MatchPairs
            | Movement::NextUnmatched(_)
            | Movement::PreviousUnmatched(_)
    )
}

// TODO(minor): Should we just put this on view, since it only requires those values?
pub(crate) fn compute_screen_lines(
    config: ReadSignal<Arc<LapceConfig>>,
    base: RwSignal<ScreenLinesBase>,
    view_kind: ReadSignal<EditorViewKind>,
    doc: &Doc,
    lines: &Lines,
    text_prov: impl TextLayoutProvider + Clone,
    config_id: ConfigId,
) -> ScreenLines {
    // TODO: this should probably be a get since we need to depend on line-height
    let config = config.get();
    let line_height = config.editor.line_height();

    let (y0, y1) = base
        .with_untracked(|base| (base.active_viewport.y0, base.active_viewport.y1));
    // Get the start and end (visual) lines that are visible in the viewport
    let min_vline = VLine((y0 / line_height as f64).floor() as usize);
    let max_vline = VLine((y1 / line_height as f64).ceil() as usize);

    let cache_rev = doc.cache_rev.get();
    lines.check_cache_rev(cache_rev);
    // TODO(minor): we don't really need to depend on various subdetails that aren't affecting how
    // the screen lines are set up, like the title of a scratch document.
    doc.content.track();
    doc.loaded.track();

    let min_info = once_cell::sync::Lazy::new(|| {
        lines
            .iter_vlines(text_prov.clone(), false, min_vline)
            .next()
    });

    match view_kind.get() {
        EditorViewKind::Normal => {
            let mut rvlines = Vec::new();
            let mut info = HashMap::new();

            let Some(min_info) = *min_info else {
                return ScreenLines {
                    lines: Rc::new(rvlines),
                    info: Rc::new(info),
                    diff_sections: None,
                    base,
                };
            };

            // TODO: the original was min_line..max_line + 1, are we iterating too little now?
            // the iterator is from min_vline..max_vline
            let count = max_vline.get() - min_vline.get();
            let iter = lines.iter_rvlines_init(
                text_prov,
                cache_rev,
                config_id,
                min_info.rvline,
                false,
            );

            // let range = doc.folding_ranges.get().get_folded_range();
            // let mut init_index = 0;

            for (i, vline_info) in iter.enumerate() {
                if rvlines.len() >= count {
                    break;
                }

                // let (folded, next_index) =
                //     range.contain_line(init_index, vline_info.rvline.line as u32);
                // init_index = next_index;
                // if folded {
                //     continue;
                // }
                rvlines.push(vline_info.rvline);

                let y_idx = min_vline.get() + i;
                let vline_y = y_idx * line_height;
                let line_y = vline_y - vline_info.rvline.line_index * line_height;

                // Add the information to make it cheap to get in the future.
                // This y positions are shifted by the baseline y0
                info.insert(
                    vline_info.rvline,
                    LineInfo {
                        y: line_y as f64 - y0,
                        vline_y: vline_y as f64 - y0,
                        vline_info,
                    },
                );
            }

            ScreenLines {
                lines: Rc::new(rvlines),
                info: Rc::new(info),
                diff_sections: None,
                base,
            }
        }
        EditorViewKind::Diff(diff_info) => {
            let side = diff_info.side();
            let rows = diff_info.rows.get();
            let last_line = text_prov.rope_text().last_line();
            let shown = min_vline.get()..max_vline.get() + 1;

            let mut rvlines = Vec::new();
            let mut info = HashMap::new();
            let mut row = shown.start;
            while row < shown.end {
                let (line, index) = match rows.at(side, row) {
                    Place::Line { line, index } if line <= last_line => {
                        (line, index)
                    }
                    Place::End => break,
                    _ => {
                        row += 1;
                        continue;
                    }
                };
                let first = row - index;
                // Not as the iterator below does, which takes the line for one above the view.
                let layout = lines.get_init_text_layout(
                    cache_rev, config_id, &text_prov, line, false,
                );
                // None are left in the empty space under the line.
                let in_view = layout.line_count().saturating_sub(index);
                let in_view = in_view.min(shown.end - row);
                let line_rows = (in_view > 0).then(|| {
                    lines.iter_rvlines_init(
                        &text_prov,
                        cache_rev,
                        config_id,
                        RVLine::new(line, index),
                        false,
                    )
                });
                for vline_info in line_rows.into_iter().flatten().take(in_view) {
                    let rvline = vline_info.rvline;
                    let vline_y = ((first + rvline.line_index) * line_height) as f64;
                    rvlines.push(rvline);
                    info.insert(
                        rvline,
                        LineInfo {
                            y: (first * line_height) as f64 - y0,
                            vline_y: vline_y - y0,
                            vline_info,
                        },
                    );
                }
                // The next line, past the space there may be under this one.
                row += 1;
                while row < shown.end
                    && matches!(rows.at(side, row), Place::Line { line: l, .. } if l == line)
                {
                    row += 1;
                }
            }

            let both = doc.both();
            let of_both = both.iter().flat_map(|both| {
                let on = |line: usize| match rows.at(side, line) {
                    Place::Line { line, .. } => Some(line),
                    Place::Bar { line, below } => line.or(below),
                    Place::Comment { line } => line,
                    _ => None,
                };
                let first = on(shown.start).unwrap_or(0);
                let last = on(shown.end).unwrap_or(last_line);
                let rows = &rows;
                let runs = both.table.changed(first..last + 1);
                runs.flat_map(move |run| {
                    let last = run.lines().end - 1;
                    let top = rows.row_of_line(side, run.top);
                    let end = rows.rows_or_bar(side, last).map(|rows| rows.end);
                    let of_the_run = top.zip(end).map(|(top, end)| top..end);
                    let parts = of_the_run.into_iter();
                    let parts = parts.flat_map(|run| rows.without_boxes(run));
                    parts.map(|part| DiffSection {
                        y_idx: part.start,
                        height: part.len(),
                        kind: match run.kind {
                            unified::Kind::Removed => DiffSectionKind::Removed,
                            _ => DiffSectionKind::Added,
                        },
                    })
                })
            });
            let of_a_side = rows
                .sections(side, shown.clone())
                .filter(|_| both.is_none())
                .map(|section| DiffSection {
                    y_idx: section.top,
                    height: section.height,
                    kind: match (section.kind, side) {
                        (SectionKind::Hatch, _) => DiffSectionKind::NoCode,
                        (SectionKind::Changed, Side::Left) => {
                            DiffSectionKind::Removed
                        }
                        (SectionKind::Changed, Side::Right) => {
                            DiffSectionKind::Added
                        }
                    },
                });
            let diff_sections = of_both.chain(of_a_side).collect();
            ScreenLines {
                lines: Rc::new(rvlines),
                info: Rc::new(info),
                diff_sections: Some(Rc::new(diff_sections)),
                base,
            }
        }
    }
}

fn parse_hover_resp(
    hover: lsp_types::Hover,
    config: &LapceConfig,
) -> Vec<MarkdownContent> {
    match hover.contents {
        HoverContents::Scalar(text) => match text {
            MarkedString::String(text) => parse_markdown(&text, 1.8, config),
            MarkedString::LanguageString(code) => parse_markdown(
                &format!("```{}\n{}\n```", code.language, code.value),
                1.8,
                config,
            ),
        },
        HoverContents::Array(array) => array
            .into_iter()
            .map(|t| from_marked_string(t, config))
            .rev()
            .reduce(|mut contents, more| {
                contents.push(MarkdownContent::Separator);
                contents.extend(more);
                contents
            })
            .unwrap_or_default(),
        HoverContents::Markup(content) => match content.kind {
            MarkupKind::PlainText => from_plaintext(&content.value, 1.8, config),
            MarkupKind::Markdown => parse_markdown(&content.value, 1.8, config),
        },
    }
}

#[derive(Debug)]
enum FindHintRs {
    NoMatchBreak,
    NoMatchContinue { pre_hint_len: u32 },
    MatchWithoutLocation,
    Match(Location),
}

fn find_hint(mut pre_hint_len: u32, index: u32, hint: &InlayHint) -> FindHintRs {
    use FindHintRs::*;
    match &hint.label {
        InlayHintLabel::String(text) => {
            let actual_col = pre_hint_len + hint.position.character;
            let actual_col_end = actual_col + (text.len() as u32);
            if actual_col > index {
                NoMatchBreak
            } else if actual_col <= index && index < actual_col_end {
                MatchWithoutLocation
            } else {
                pre_hint_len += text.len() as u32;
                NoMatchContinue { pre_hint_len }
            }
        }
        InlayHintLabel::LabelParts(parts) => {
            for part in parts {
                let actual_col = pre_hint_len + hint.position.character;
                let actual_col_end = actual_col + part.value.len() as u32;
                if index < actual_col {
                    return NoMatchBreak;
                } else if actual_col <= index && index < actual_col_end {
                    if let Some(location) = &part.location {
                        return Match(location.clone());
                    } else {
                        return MatchWithoutLocation;
                    }
                } else {
                    pre_hint_len += part.value.len() as u32;
                }
            }
            NoMatchContinue { pre_hint_len }
        }
    }
}
