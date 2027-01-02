mod pair_comment;

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    cmp::Ordering,
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, atomic},
    time::Duration,
};

use floem::{
    Timer,
    file::FileDialog,
    peniko::Color,
    reactive::{
        Effect, ReadSignal, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith,
    },
    settle::PendingWork,
    text::{Attrs, AttrsList, FamilyOwned, TextLayout},
    ui_events::keyboard::Modifiers,
    views::editor::{
        CursorInfo, Editor, EditorStyle,
        actions::CommonAction,
        command::{Command, CommandExecuted},
        id::EditorId,
        layout::{LineExtraStyle, TextLayoutLine},
        phantom_text::{PhantomText, PhantomTextKind, PhantomTextLine},
        text::{Document, DocumentPhantom, PreeditData, Styling, SystemClipboard},
        view::{ScreenLines, ScreenLinesBase},
    },
};
use floem_rope::{
    DeltaElement, Interval, Rope, RopeDelta, Transformer,
    spans::{Spans, SpansBuilder},
};
use itertools::Itertools;
use lapce_core::{
    buffer::{
        Buffer, InvalLines,
        diff::{DiffLines, line_delta, rope_diff},
        rope_text::{RopeText, RopeTextRef},
    },
    char_buffer::CharBuffer,
    command::EditCommand,
    cursor::{Cursor, CursorAffinity, CursorMode},
    editor::{Action, EditConf, EditType},
    indent::IndentStyle,
    language::LapceLanguage,
    line_ending::LineEnding,
    mode::MotionMode,
    register::Register,
    rope_text_pos::RopeTextPosition,
    selection::{InsertDrift, SelRegion, Selection},
    style::line_styles,
    syntax::{
        BracketParser, Syntax,
        edit::SyntaxEdit,
        parses::{Parsed, Parses},
    },
    units::{self, Cut, Function},
    word::{CharClassification, WordCursor, get_char_property},
};
use lapce_rpc::{
    RpcError,
    buffer::BufferId,
    disk::{DiskStamp, Overwrite},
    plugin::PluginId,
    proxy::ProxyResponse,
    source_control::{HEAD, INDEX, OldText},
    style::{LineStyle, LineStyles, Style},
};
use lsp_types::{
    CodeActionOrCommand, CodeLens, DiagnosticSeverity, DocumentSymbolResponse,
    InlayHint, InlayHintLabel, TextEdit,
};
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use crate::{
    alert::AlertButton,
    command::{CommandKind, InternalCommand, LapceCommand},
    completion::{CompletionData, CompletionStatus},
    config::{LapceConfig, color::LapceColor},
    diagnostics::{DiagnosticData, Diagnostics, EditorDiagnostic},
    editor::{
        EditorData, compute_screen_lines,
        diff_rows::Side,
        gutter::FoldingRanges,
        location::{EditorLocation, EditorPosition, JumpsThen},
        unified::Both,
    },
    find::{Find, FindProgress, FindResult},
    focus_target::FocusedField,
    history::DocumentHistory,
    keypress::KeyPressFocus,
    main_split::{Editors, UnsavedText},
    panel::{
        document_symbol::{SymbolData, SymbolInformationItemData},
        kind::PanelKind,
    },
    window_tab::{CommonData, Focus},
    workspace::LapceWorkspace,
};

/// The offsets on `line`, to compare the many places of a file with. The end of the text is on the
/// last one.
fn offsets_of_line(buffer: &Buffer, line: usize) -> Range<usize> {
    let end = if line < buffer.last_line() {
        buffer.offset_of_line(line + 1)
    } else {
        usize::MAX
    };
    buffer.offset_of_line(line)..end
}

/// What is underlined for a place between two characters: the one after it, or the one before it at
/// the end of a line.
fn underlined(
    buffer: &Buffer,
    line: usize,
    start: usize,
    end: usize,
) -> (usize, usize) {
    if start < end {
        return (start, end);
    }
    let line_end = buffer.line_end_offset(line, true);
    if start < line_end {
        (start, buffer.next_grapheme_offset(start, 1, line_end))
    } else {
        let line_start = buffer.offset_of_line(line);
        (buffer.prev_grapheme_offset(start, 1, line_start), start)
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct DocHistory {
    pub path: PathBuf,
    /// [`HEAD`], the id of a commit, or [`INDEX`].
    pub version: String,
}

impl DocHistory {
    pub fn short_version(&self) -> &str {
        self.version.get(..7).unwrap_or(&self.version)
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum DocContent {
    /// A file at some location. This can be a remote path.
    File { path: PathBuf, read_only: bool },
    /// A local document, which doesn't need to be sync to the disk.
    Local,
    /// A document of an old version in the source control
    History(DocHistory),
    /// A new file which doesn't exist in the file system
    Scratch {
        id: BufferId,
        name: String,
        /// Where its file is likely to go, as beside the one that it is another text of.
        #[serde(default)]
        folder: Option<PathBuf>,
    },
    /// Both sides of a difference as one text. `path` is that of the new side.
    Both { path: PathBuf },
}

impl DocContent {
    pub fn is_local(&self) -> bool {
        matches!(self, DocContent::Local)
    }

    pub fn is_file(&self) -> bool {
        matches!(self, DocContent::File { .. })
    }

    pub fn read_only(&self) -> bool {
        match self {
            DocContent::File { read_only, .. } => *read_only,
            DocContent::Local => false,
            DocContent::History(_) => true,
            DocContent::Scratch { .. } => false,
            DocContent::Both { .. } => true,
        }
    }

    pub fn path(&self) -> Option<&PathBuf> {
        match self {
            DocContent::File { path, .. } => Some(path),
            DocContent::Local => None,
            DocContent::History(_) => None,
            DocContent::Scratch { .. } | DocContent::Both { .. } => None,
        }
    }

    /// The path of a file as it is now: one on disk, or one that is only in git's index.
    pub fn path_now(&self) -> Option<&PathBuf> {
        match self {
            DocContent::History(of) if of.version == INDEX => Some(&of.path),
            _ => self.path(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DocInfo {
    pub workspace: LapceWorkspace,
    pub path: PathBuf,
    pub scroll_offset: (f64, f64),
    /// As in [`EditorInfo::first_row`](crate::editor::EditorInfo::first_row).
    #[serde(default)]
    pub first_row: Option<(usize, f64)>,
    pub cursor_offset: usize,
}

/// (Offset -> (Plugin the code actions are from, Code Actions))
pub type CodeActions =
    im::HashMap<usize, (PluginId, im::Vector<CodeActionOrCommand>)>;

pub type AllCodeLens = im::HashMap<usize, (PluginId, usize, im::Vector<CodeLens>)>;

#[derive(Clone, Debug)]
enum DocumentHighlightsStatus {
    Ready,
    Busy(usize),
}

pub struct DocumentHighlight {
    pub start: usize,
    pub end: usize,
    // lsp_type::DocumentHighlight has kind, but it's not used now
}

impl From<&DocumentHighlight> for lapce_core::selection::SelRegion {
    fn from(value: &DocumentHighlight) -> Self {
        Self {
            start: value.start,
            end: value.end,
            affinity: lapce_core::cursor::CursorAffinity::Backward,
            horiz: None,
        }
    }
}

impl DocumentHighlight {
    pub fn find_for_offset(
        list: &[DocumentHighlight],
        offset: usize,
    ) -> Option<usize> {
        list.binary_search_by(|highlight| {
            if highlight.start > offset {
                Ordering::Greater
            } else if highlight.end < offset {
                Ordering::Less
            } else {
                Ordering::Equal
            }
        })
        .ok()
    }

    pub fn sort(list: &mut [DocumentHighlight]) {
        list.sort_by(|lhs, rhs| lhs.start.cmp(&rhs.start));
    }
}

pub type AfterSave = Box<dyn FnOnce()>;

/// What a command is to do at its end, once however often it is sent.
#[derive(Clone)]
pub struct Once(Rc<Cell<Option<AfterSave>>>);

impl Once {
    pub fn new(after: AfterSave) -> Self {
        Self(Rc::new(Cell::new(Some(after))))
    }

    pub fn go(&self) {
        if let Some(after) = self.0.take() {
            after();
        }
    }
}

impl std::fmt::Debug for Once {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Once")
    }
}

/// "a (2).rs" for "a.rs (2)".
fn numbered_file(name: &str) -> String {
    let parts = name.rsplit_once(" (").and_then(|(file, number)| {
        let (stem, extension) = file.rsplit_once('.')?;
        Some(format!("{stem} ({number}.{extension}"))
    });
    parts.unwrap_or_else(|| name.to_string())
}

/// Saves once more, over what the person has agreed to.
pub type SaveAgain = Rc<dyn Fn(Overwrite, AfterSave)>;

/// Who asks for a save, and so who hears that the file has changed on disk.
#[derive(Clone)]
pub enum SaveBy {
    /// Is asked what to do, and the answer can be to save again.
    Person(SaveAgain),
    SaveAll(Rc<LeftOut>),
    /// Hears nothing. The mark on the tab says why the file is not saved.
    Autosave,
}

/// The files that Save All does not save since they have changed on disk. Names them in one message
/// when the last of its saves has ended.
pub struct LeftOut {
    names: RefCell<Vec<String>>,
    common: Rc<CommonData>,
}

impl LeftOut {
    pub fn new(common: Rc<CommonData>) -> Self {
        Self {
            names: Default::default(),
            common,
        }
    }

    fn add(&self, file: &Path) {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        self.names.borrow_mut().push(name.into_owned());
    }
}

impl Drop for LeftOut {
    fn drop(&mut self) {
        let mut names = self.names.take();
        if !names.is_empty() {
            names.sort();
            let message =
                format!("Not saved, changed on disk: {}", names.join(", "));
            self.common.show_error("Save All", message);
        }
    }
}

#[derive(Clone)]
pub struct Doc {
    pub scope: Scope,
    pub buffer_id: BufferId,
    pub content: RwSignal<DocContent>,
    pub cache_rev: RwSignal<u64>,
    /// Whether the buffer's content has been loaded/initialized into the buffer.
    pub loaded: RwSignal<bool>,
    /// Whether the document's file was on disk and is not now. Its text stays, and only a save the
    /// user asks for writes the file again.
    pub deleted: RwSignal<bool>,
    /// Whether the document's file has been on disk.
    pub was_on_disk: Rc<Cell<bool>>,
    /// Whether the text of the commit cannot be read, so that the document says why instead.
    pub is_unreadable: Rc<Cell<bool>>,
    /// Whether the commit has no such file.
    pub is_absent: Rc<Cell<bool>>,
    /// Whether the file has changed on disk to what this text does not come from. No save writes
    /// over that unasked.
    pub changed_on_disk: RwSignal<bool>,
    /// What was on disk when this text was read from it or last saved. `None` with a proxy that
    /// does not tell.
    pub text_from: Rc<RefCell<Option<DiskStamp>>>,
    jumps_then: Rc<RefCell<JumpsThen>>,
    /// Why the file cannot be read, if there is an unsaved text of it all the same.
    pub unreadable: Rc<RefCell<Option<String>>>,
    /// What a session kept of the text, till the file's text is here.
    pub kept: Rc<RefCell<Option<UnsavedText>>>,
    /// Whether the last autosave failed, which the user has been told.
    autosave_failed: Rc<Cell<bool>>,
    pub buffer: RwSignal<Buffer>,
    /// Its tree is of the text at its revision, which an edit leaves behind. Its styles go along with
    /// each edit.
    pub syntax: RwSignal<Syntax>,
    parses: Rc<RefCell<Parses>>,
    semantic_styles: RwSignal<Option<Spans<Style>>>,
    /// Inlay hints for the document
    pub inlay_hints: RwSignal<Option<Spans<InlayHint>>>,
    /// Current completion lens text, if any.
    /// This will be displayed even on views that are not focused.
    pub completion_lens: RwSignal<Option<String>>,
    /// (line, col)
    pub completion_pos: RwSignal<(usize, usize)>,

    /// Current inline completion text, if any.
    /// This will be displayed even on views that are not focused.
    pub inline_completion: RwSignal<Option<String>>,
    /// (line, col)
    pub inline_completion_pos: RwSignal<(usize, usize)>,

    /// (Offset -> (Plugin the code actions are from, Code Actions))
    pub code_actions: RwSignal<CodeActions>,

    pub code_lens: RwSignal<AllCodeLens>,

    pub folding_ranges: RwSignal<FoldingRanges>,

    /// Stores information about different versions of the document from source control.
    histories: RwSignal<im::HashMap<String, DocumentHistory>>,
    pub head_changes: RwSignal<im::Vector<DiffLines>>,

    /// What a text of both sides of a difference is made of.
    both: Rc<RefCell<Option<Rc<Both>>>>,

    line_styles: Rc<RefCell<LineStyles>>,
    pub parser: Rc<RefCell<BracketParser>>,

    /// A cache for the sticky headers which maps a line to the lines it should show in the header.
    pub sticky_headers: Rc<RefCell<HashMap<usize, Option<Vec<usize>>>>>,

    pub preedit: PreeditData,

    pub find_result: FindResult,

    /// The diagnostics for the document
    pub diagnostics: DiagnosticData,

    pub editors: Editors,
    pub common: Rc<CommonData>,

    pub document_symbol_data: RwSignal<Option<SymbolData>>,

    get_highlights_status: RwSignal<DocumentHighlightsStatus>,
    pub highlights: RwSignal<Option<Vec<DocumentHighlight>>>,
}

impl Doc {
    pub fn new(
        cx: Scope,
        path: PathBuf,
        diagnostics: DiagnosticData,
        editors: Editors,
        common: Rc<CommonData>,
    ) -> Self {
        let cx = cx.create_child();
        let syntax = Syntax::init(&path);
        let config = common.config.get_untracked();
        Doc {
            scope: cx,
            buffer_id: BufferId::next(),
            buffer: cx.create_rw_signal(Buffer::new("")),
            syntax: cx.create_rw_signal(syntax),
            both: Rc::default(),
            line_styles: Rc::new(RefCell::new(HashMap::new())),
            parser: Rc::new(RefCell::new(BracketParser::new(
                String::new(),
                config.editor.bracket_pair_colorization,
                config.editor.bracket_colorization_limit,
            ))),
            semantic_styles: cx.create_rw_signal(None),
            inlay_hints: cx.create_rw_signal(None),
            diagnostics,
            completion_lens: cx.create_rw_signal(None),
            completion_pos: cx.create_rw_signal((0, 0)),
            inline_completion: cx.create_rw_signal(None),
            inline_completion_pos: cx.create_rw_signal((0, 0)),
            cache_rev: cx.create_rw_signal(0),
            content: cx.create_rw_signal(DocContent::File {
                path,
                read_only: false,
            }),
            loaded: cx.create_rw_signal(false),
            deleted: cx.create_rw_signal(false),
            was_on_disk: Default::default(),
            is_unreadable: Default::default(),
            is_absent: Default::default(),
            changed_on_disk: cx.create_rw_signal(false),
            text_from: Default::default(),
            jumps_then: Default::default(),
            kept: Default::default(),
            unreadable: Default::default(),
            autosave_failed: Default::default(),
            histories: cx.create_rw_signal(im::HashMap::new()),
            head_changes: cx.create_rw_signal(im::Vector::new()),
            sticky_headers: Rc::new(RefCell::new(HashMap::new())),
            code_actions: cx.create_rw_signal(im::HashMap::new()),
            find_result: FindResult::new(cx),
            preedit: PreeditData::new(cx),
            editors,
            common,
            code_lens: cx.create_rw_signal(im::HashMap::new()),
            document_symbol_data: cx.create_rw_signal(None),
            folding_ranges: cx.create_rw_signal(FoldingRanges::default()),
            get_highlights_status: cx
                .create_rw_signal(DocumentHighlightsStatus::Ready),
            parses: Rc::default(),
            highlights: cx.create_rw_signal(None),
        }
    }

    pub fn new_local(cx: Scope, editors: Editors, common: Rc<CommonData>) -> Doc {
        Self::new_content(cx, DocContent::Local, editors, common)
    }

    pub fn new_content(
        cx: Scope,
        content: DocContent,
        editors: Editors,
        common: Rc<CommonData>,
    ) -> Doc {
        let cx = cx.create_child();
        let config = common.config.get_untracked();
        Self {
            scope: cx,
            buffer_id: BufferId::next(),
            buffer: cx.create_rw_signal(Buffer::new("")),
            syntax: cx.create_rw_signal(Syntax::plaintext()),
            both: Rc::default(),
            line_styles: Rc::new(RefCell::new(HashMap::new())),
            parser: Rc::new(RefCell::new(BracketParser::new(
                String::new(),
                config.editor.bracket_pair_colorization,
                config.editor.bracket_colorization_limit,
            ))),
            semantic_styles: cx.create_rw_signal(None),
            inlay_hints: cx.create_rw_signal(None),
            diagnostics: DiagnosticData {
                expanded: cx.create_rw_signal(true),
                diagnostics: cx.create_rw_signal(Diagnostics::default()),
            },
            completion_lens: cx.create_rw_signal(None),
            completion_pos: cx.create_rw_signal((0, 0)),
            inline_completion: cx.create_rw_signal(None),
            inline_completion_pos: cx.create_rw_signal((0, 0)),
            cache_rev: cx.create_rw_signal(0),
            content: cx.create_rw_signal(content),
            histories: cx.create_rw_signal(im::HashMap::new()),
            head_changes: cx.create_rw_signal(im::Vector::new()),
            sticky_headers: Rc::new(RefCell::new(HashMap::new())),
            loaded: cx.create_rw_signal(true),
            deleted: cx.create_rw_signal(false),
            was_on_disk: Default::default(),
            is_unreadable: Default::default(),
            is_absent: Default::default(),
            changed_on_disk: cx.create_rw_signal(false),
            text_from: Default::default(),
            jumps_then: Default::default(),
            kept: Default::default(),
            unreadable: Default::default(),
            autosave_failed: Default::default(),
            find_result: FindResult::new(cx),
            code_actions: cx.create_rw_signal(im::HashMap::new()),
            preedit: PreeditData::new(cx),
            editors,
            common,
            code_lens: cx.create_rw_signal(im::HashMap::new()),
            document_symbol_data: cx.create_rw_signal(None),
            folding_ranges: cx.create_rw_signal(FoldingRanges::default()),
            get_highlights_status: cx
                .create_rw_signal(DocumentHighlightsStatus::Ready),
            parses: Rc::default(),
            highlights: cx.create_rw_signal(None),
        }
    }

    /// The file as a commit or git's index has it, whose text comes later. For one that it does
    /// not have the text is empty, and for one that cannot be read it says why. The document has a
    /// scope of its own in `cx`, which ends when the last editor on it has gone.
    pub fn of_a_commit(
        cx: Scope,
        history: DocHistory,
        editors: Editors,
        common: Rc<CommonData>,
    ) -> Rc<Doc> {
        let cx = cx.create_child();
        let content = DocContent::History(history.clone());
        let doc = Rc::new(Doc::new_history(cx, content, editors, common));
        doc.read_version(history);
        doc
    }

    /// Goes on with the text of another commit, whose text comes later.
    pub fn show_version(self: &Rc<Self>, history: DocHistory) {
        let language = LapceLanguage::from_path(&history.path);
        let old = self.content.with_untracked(|content| match content {
            DocContent::History(old) => Some(LapceLanguage::from_path(&old.path)),
            _ => None,
        });
        self.content.set(DocContent::History(history.clone()));
        // A language the user chose stays with a name of the same kind.
        if old != Some(language) && !self.is_unreadable.get() {
            self.set_syntax(Syntax::from_language(language));
            self.parse_anew();
        }
        self.read_version(history);
    }

    /// Reads the text anew if it is the one at `version`, [`INDEX`] or [`HEAD`], which can be
    /// another by now.
    pub fn read_anew(self: &Rc<Self>, version: &str) {
        if let Some(DocContent::History(history)) = self.content.try_get_untracked()
            && history.version == version
        {
            self.read_version(history);
        }
    }

    fn read_version(self: &Rc<Self>, history: DocHistory) {
        let DocHistory { path, version } = history.clone();
        let content = DocContent::History(history);
        let send = {
            let doc = self.clone();
            let path = path.clone();
            self.scope
                .create_sender(move |result: Result<_, RpcError>| {
                    // It can be at yet another version by now.
                    if doc.content.with_untracked(|now| *now != content) {
                        return;
                    }
                    let content = match result {
                        Ok(ProxyResponse::BufferHeadResponse {
                            content, ..
                        }) => content,
                        Ok(_) => return,
                        Err(err) => OldText::Unreadable(err.message),
                    };
                    let was_unreadable = doc.is_unreadable.replace(false);
                    doc.is_absent.set(matches!(content, OldText::Absent));
                    let text = match content {
                        OldText::Text(text) => text,
                        OldText::Absent => String::new(),
                        OldText::Unreadable(why) => {
                            doc.is_unreadable.set(true);
                            format!("Can't read this version: {why}")
                        }
                    };
                    let is_unreadable = doc.is_unreadable.get();
                    if is_unreadable {
                        doc.syntax.set(Syntax::plaintext());
                    } else if was_unreadable {
                        doc.syntax.set(Syntax::init(&path));
                    }
                    let text = Rope::from(text);
                    // The buffer has a line ending where the text has a lone "\r".
                    let is_the_text = |buffer: &Buffer| {
                        buffer.to_string() == Buffer::new(text.clone()).to_string()
                    };
                    if doc.loaded() {
                        // A reload is an edit to all that goes by the text.
                        if is_unreadable == was_unreadable
                            && doc.buffer.with_untracked(is_the_text)
                        {
                            return;
                        }
                        doc.reload(text, true);
                        if is_unreadable != was_unreadable {
                            doc.parse_anew();
                        }
                    } else {
                        doc.init_content(text);
                    }
                })
        };
        self.common.proxy.get_buffer_head(path, version, send);
    }

    /// Whether what it shows is why its file cannot be read as text.
    pub fn has_no_text(&self) -> bool {
        let is_no_text = |content: &DocContent| {
            matches!(
                content,
                DocContent::File {
                    read_only: true,
                    ..
                }
            )
        };
        self.is_unreadable.get() || self.content.with_untracked(is_no_text)
    }

    pub fn new_history(
        cx: Scope,
        content: DocContent,
        editors: Editors,
        common: Rc<CommonData>,
    ) -> Doc {
        let config = common.config.get_untracked();
        let syntax = if let DocContent::History(history) = &content {
            Syntax::init(&history.path)
        } else {
            Syntax::plaintext()
        };
        Self {
            scope: cx,
            buffer_id: BufferId::next(),
            buffer: cx.create_rw_signal(Buffer::new("")),
            syntax: cx.create_rw_signal(syntax),
            both: Rc::default(),
            line_styles: Rc::new(RefCell::new(HashMap::new())),
            parser: Rc::new(RefCell::new(BracketParser::new(
                String::new(),
                config.editor.bracket_pair_colorization,
                config.editor.bracket_colorization_limit,
            ))),
            semantic_styles: cx.create_rw_signal(None),
            inlay_hints: cx.create_rw_signal(None),
            diagnostics: DiagnosticData {
                expanded: cx.create_rw_signal(true),
                diagnostics: cx.create_rw_signal(Diagnostics::default()),
            },
            completion_lens: cx.create_rw_signal(None),
            completion_pos: cx.create_rw_signal((0, 0)),
            inline_completion: cx.create_rw_signal(None),
            inline_completion_pos: cx.create_rw_signal((0, 0)),
            cache_rev: cx.create_rw_signal(0),
            content: cx.create_rw_signal(content),
            sticky_headers: Rc::new(RefCell::new(HashMap::new())),
            loaded: cx.create_rw_signal(false),
            deleted: cx.create_rw_signal(false),
            was_on_disk: Default::default(),
            is_unreadable: Default::default(),
            is_absent: Default::default(),
            changed_on_disk: cx.create_rw_signal(false),
            text_from: Default::default(),
            jumps_then: Default::default(),
            kept: Default::default(),
            unreadable: Default::default(),
            autosave_failed: Default::default(),
            histories: cx.create_rw_signal(im::HashMap::new()),
            head_changes: cx.create_rw_signal(im::Vector::new()),
            code_actions: cx.create_rw_signal(im::HashMap::new()),
            find_result: FindResult::new(cx),
            preedit: PreeditData::new(cx),
            editors,
            common,
            code_lens: cx.create_rw_signal(im::HashMap::new()),
            document_symbol_data: cx.create_rw_signal(None),
            folding_ranges: cx.create_rw_signal(FoldingRanges::default()),
            get_highlights_status: cx
                .create_rw_signal(DocumentHighlightsStatus::Ready),
            parses: Rc::default(),
            highlights: cx.create_rw_signal(None),
        }
    }

    /// Create a styling instance for this doc
    pub fn styling(self: &Rc<Doc>) -> Rc<DocStyling> {
        Rc::new(DocStyling {
            config: self.common.config,
            doc: self.clone(),
        })
    }

    /// Create an [`Editor`] instance from this [`Doc`]. Note that this needs to be registered
    /// appropriately to create the [`EditorData`] and such.
    pub fn create_editor(
        self: &Rc<Doc>,
        cx: Scope,
        id: EditorId,
        is_local: bool,
    ) -> Editor {
        let common = &self.common;
        let config = common.config.get_untracked();
        let modal = config.core.modal && !is_local;

        let register = common.register;
        // TODO: we could have these Rcs created once and stored somewhere, maybe on
        // common, to avoid recreating them everytime.
        let cursor_info = CursorInfo {
            blink_interval: Rc::new(move || config.editor.blink_interval()),
            blink_timer: common.window_common.cursor_blink_timer,
            hidden: common.window_common.hide_cursor,
            should_blink: Rc::new(should_blink(common.focus, common.keyboard_focus)),
        };
        let mut editor =
            Editor::new_direct(cx, id, self.clone(), self.styling(), modal);

        editor.register = register;
        editor.cursor_info = cursor_info;
        editor.ime_allowed = common.window_common.ime_allowed;

        editor.recreate_view_effects();

        editor
    }

    fn editor_data(&self, id: EditorId) -> Option<EditorData> {
        self.editors.editor_untracked(id)
    }

    pub fn syntax(&self) -> ReadSignal<Syntax> {
        self.syntax.read_only()
    }

    pub fn set_syntax(&self, syntax: Syntax) {
        Effect::batch(|| {
            self.syntax.set(syntax);
            if self.semantic_styles.with_untracked(|s| s.is_none()) {
                self.clear_style_cache();
            }
            self.clear_sticky_headers_cache();
        });
    }

    /// Set the syntax highlighting this document should use.
    pub fn set_language(&self, language: LapceLanguage) {
        self.syntax.set(Syntax::from_language(language));
    }

    /// Goes on as the file at `path`, whose name can be that of another language.
    pub fn goes_on_as(&self, path: PathBuf) {
        let language = |path: &Path| LapceLanguage::from_path(path);
        let old = self
            .content
            .with_untracked(|c| c.path().map(|p| language(p)));
        let read_only = self.content.with_untracked(|c| c.read_only())
            && self.unreadable.borrow().is_none();
        self.unreadable.take();
        self.content.set(DocContent::File {
            path: path.clone(),
            read_only,
        });
        // A language the user chose stays with a name of the same kind.
        if old != Some(language(&path)) {
            self.semantic_styles.set(None);
            self.inlay_hints.set(None);
            self.code_lens.set(im::HashMap::new());
            self.set_syntax(Syntax::init(&path));
        }
        self.init_diagnostics();
        self.parses.borrow_mut().begin_anew();
        self.on_update();
    }

    pub fn find(&self) -> &Find {
        &self.common.find
    }

    /// Whether or not the underlying buffer is loaded
    pub fn loaded(&self) -> bool {
        self.loaded.get_untracked()
    }

    /// Runs `f` once the text is there, at once if it is. It never runs if `cx` ends before.
    pub fn when_loaded(&self, cx: Scope, f: impl FnOnce() + 'static) {
        if self.loaded() {
            f();
            return;
        }
        let loaded = self.loaded;
        let f = std::cell::Cell::new(Some(f));
        cx.create_effect(move |_| {
            if loaded.get()
                && let Some(f) = f.take()
            {
                Effect::untrack(f);
            }
        });
    }

    //// Initialize the content with some text, this marks the document as loaded.
    pub fn init_content(&self, content: Rope) {
        Effect::batch(|| {
            self.syntax.with_untracked(|syntax| {
                self.buffer.update(|buffer| {
                    buffer.init_content(content);
                    buffer.detect_indent(|| {
                        IndentStyle::from_str(syntax.language.indent_unit())
                    });
                });
            });
            self.loaded.set(true);
            self.parses.borrow_mut().begin_anew();
            self.on_update();
            self.init_parser();
            self.init_diagnostics();
            self.retrieve_head();
        });
    }

    fn init_parser(&self) {
        let code = self.buffer.get_untracked().to_string();
        self.syntax.with_untracked(|syntax| {
            if syntax.styles.is_some() {
                self.parser.borrow_mut().update_code(
                    code,
                    &self.buffer.get_untracked(),
                    Some(syntax),
                );
            } else {
                self.parser.borrow_mut().update_code(
                    code,
                    &self.buffer.get_untracked(),
                    None,
                );
            }
        });
    }

    /// Reload the document's content, and is what you should typically use when you want to *set*
    /// an existing document's content.
    pub fn reload(&self, content: Rope, set_pristine: bool) {
        // self.code_actions.clear();
        // self.inlay_hints = None;
        Effect::batch(|| {
            let reload = |buffer: &mut Buffer| buffer.reload(content, set_pristine);
            if let Some(delta) = self.loaded_buffer(reload) {
                self.apply_changes(&[Change::new(&delta, true)]);
            }
        });
    }

    /// The file has changed on disk to `content`, or to what is no text, or has come back.
    /// `on_disk` stands for what is there, if the proxy tells.
    pub fn handle_file_changed(
        &self,
        content: Option<Rope>,
        on_disk: Option<DiskStamp>,
    ) {
        self.deleted.set(false);
        self.was_on_disk.set(true);
        if on_disk.is_some() && *self.text_from.borrow() == on_disk {
            self.changed_on_disk.set(false);
            return;
        }
        // With the mark there, an undo can have made the text pristine. The disk's text in its
        // place would end the redo.
        let keeps_its_text =
            !self.is_pristine() || self.changed_on_disk.get_untracked();
        match (content, on_disk) {
            (Some(content), on_disk) if !keeps_its_text => {
                self.take_disk_text(content, on_disk)
            }
            (_, Some(_)) => self.changed_on_disk.set(true),
            _ => {}
        }
    }

    /// Goes on with the disk's text, as one step to undo.
    fn take_disk_text(&self, content: Rope, on_disk: Option<DiskStamp>) {
        // One change of a file can be reported more than once. Each reload is a step to undo.
        let changed = self
            .buffer
            .with_untracked(|b| String::from(b.text()) != String::from(&content));
        if changed {
            self.reload(content, true);
            // A server that checks the files on disk does so when it hears of a save.
            if let Some(path) = self.content.with_untracked(|c| c.path().cloned()) {
                self.common.proxy.took_disk_text(path);
            }
        } else {
            self.buffer.update(|buffer| buffer.set_pristine());
            self.kept_is_another();
        }
        self.changed_on_disk.set(false);
        self.deleted.set(false);
        self.was_on_disk.set(true);
        if let Some(on_disk) = on_disk {
            self.comes_from(on_disk);
        }
    }

    /// Notes what the text comes from, here and in the proxy, which checks it at each save.
    pub fn comes_from(&self, on_disk: DiskStamp) {
        if let Some(path) = self.content.with_untracked(|c| c.path().cloned()) {
            self.common.proxy.text_comes_from(path, on_disk.clone());
        }
        *self.text_from.borrow_mut() = Some(on_disk);
    }

    /// What the file's name in a tab is followed by.
    pub fn disk_mark(&self) -> &'static str {
        if self.deleted.get() {
            " (deleted)"
        } else if self.changed_on_disk.get() {
            " (changed on disk)"
        } else {
            ""
        }
    }

    /// Every edit goes through here. A read-only file takes none, and while review is on only the
    /// fields do. It says nothing: what comes can be an answer that nobody waits for any more.
    fn edit_buffer<T>(&self, edit: impl FnOnce(&mut Buffer) -> T) -> Option<T> {
        let is_reviewing = self.common.is_reviewing_untracked();
        let is_read_only =
            |c: &DocContent| c.read_only() || is_reviewing && !c.is_local();
        if self.content.with_untracked(is_read_only) {
            return None;
        }
        self.loaded_buffer(edit)
    }

    /// The buffer, once the file's text is there. The text would otherwise be put into an edited
    /// one, which freezes the app, and the proxy has no such text.
    fn loaded_buffer<T>(&self, change: impl FnOnce(&mut Buffer) -> T) -> Option<T> {
        if !self.loaded() {
            tracing::warn!("An edit before the text is there is dropped");
            return None;
        }
        self.buffer.try_update(change)
    }

    pub fn do_insert(
        &self,
        cursor: &mut Cursor,
        s: &str,
        config: &LapceConfig,
    ) -> Vec<(Rope, RopeDelta, InvalLines)> {
        let old_cursor = cursor.mode.clone();
        let deltas = self.syntax.with_untracked(|syntax| {
            self.edit_buffer(|buffer| {
                Action::insert(
                    cursor,
                    buffer,
                    s,
                    &|buffer, c, offset| {
                        syntax_prev_unmatched(buffer, syntax, c, offset)
                    },
                    config.editor.auto_closing_matching_pairs,
                    config.editor.auto_surround,
                )
            })
        });
        let Some(deltas) = deltas else {
            return Vec::new();
        };
        // Keep track of the change in the cursor mode for undo/redo
        self.buffer.update(|buffer| {
            buffer.set_cursor_before(old_cursor);
            buffer.set_cursor_after(cursor.mode.clone());
        });
        self.apply_deltas(&deltas);
        deltas
    }

    pub fn do_raw_edit(
        &self,
        edits: &[(impl AsRef<Selection>, &str)],
        edit_type: EditType,
    ) -> Option<(Rope, RopeDelta, InvalLines)> {
        let (text, delta, inval_lines) =
            self.edit_buffer(|buffer| buffer.edit(edits, edit_type))?;
        self.apply_deltas(&[(text.clone(), delta.clone(), inval_lines.clone())]);
        Some((text, delta, inval_lines))
    }

    pub fn do_edit(
        &self,
        cursor: &mut Cursor,
        cmd: &EditCommand,
        modal: bool,
        register: &mut Register,
        smart_tab: bool,
    ) -> Vec<(Rope, RopeDelta, InvalLines)> {
        let mut clipboard = SystemClipboard::new();
        let old_cursor = cursor.mode.clone();
        let deltas = self.syntax.with_untracked(|syntax| {
            let edit = |buffer: &mut Buffer| {
                if *cmd == EditCommand::ToggleLineComment
                    && let Some(end) = syntax.language.comment_end()
                {
                    let start = syntax.language.comment_token();
                    return pair_comment::toggle(cursor, buffer, start, end);
                }
                Action::do_edit(
                    cursor,
                    buffer,
                    cmd,
                    &mut clipboard,
                    register,
                    EditConf {
                        comment_token: syntax.language.comment_token(),
                        modal,
                        smart_tab,
                        keep_indent: true,
                        auto_indent: true,
                    },
                )
            };
            if cmd.not_changing_buffer() {
                self.buffer.try_update(edit)
            } else {
                self.edit_buffer(edit)
            }
            .unwrap_or_default()
        });

        if !deltas.is_empty() {
            let changes = Change::from_edits(&deltas);
            // An undo or redo that swaps the whole text leaves the cursor as it was.
            if let [change] = &changes[..]
                && change.compared.is_some()
                && matches!(cmd, EditCommand::Undo | EditCommand::Redo)
                && cursor.mode == old_cursor
            {
                move_cursor(cursor, |offset| change.new_offset(offset, true));
            }
            self.buffer.with_untracked(|buffer| {
                hold_within(cursor, buffer.text());
            });
            self.buffer.update(|buffer| {
                buffer.set_cursor_before(old_cursor);
                buffer.set_cursor_after(cursor.mode.clone());
            });
            self.apply_changes(&changes);
        }

        deltas
    }

    pub fn apply_deltas(&self, deltas: &[(Rope, RopeDelta, InvalLines)]) {
        self.apply_changes(&Change::from_edits(deltas));
    }

    fn apply_changes(&self, changes: &[Change]) {
        let rev = self.rev() - changes.len() as u64;
        Effect::batch(|| {
            for (i, change) in changes.iter().enumerate() {
                let delta = &*change.delta;
                self.move_carets(change);
                self.update_styles(delta);
                self.update_inlay_hints(delta);
                self.update_diagnostics(delta);
                self.update_completion_lens(change.before, delta);
                self.update_find_result(delta);
                if let DocContent::File { path, .. } = self.content.get_untracked() {
                    self.update_breakpoints(delta, &path, change.old_text);
                    self.move_jumps(change, &path);
                    self.common.proxy.update(
                        path,
                        delta.clone(),
                        rev + i as u64 + 1,
                    );
                }
            }
            self.update_completion(changes.iter().map(|change| &*change.delta));
            self.update_inline_completion(
                changes.iter().map(|change| &*change.delta),
            );
        });

        {
            let mut parses = self.parses.borrow_mut();
            for (i, change) in changes.iter().enumerate() {
                let delta = change.delta.clone().into_owned();
                let edit = SyntaxEdit::from_delta(change.before, delta.clone());
                parses.edited(rev + i as u64 + 1, edit, delta);
            }
        }
        self.on_update();
    }

    pub fn editors_on_it(&self) -> Vec<EditorData> {
        let is_on_it = |editor: &&EditorData| {
            let doc = editor.try_doc_untracked();
            doc.is_some_and(|doc| doc.buffer_id == self.buffer_id)
        };
        self.editors.with_editors_untracked(|editors| {
            editors.values().filter(is_on_it).cloned().collect()
        })
    }

    /// Moves the carets, selections and snippet placeholders of every editor on this document
    /// with its text. The editor that made the change sets its own cursor after this.
    fn move_carets(&self, change: &Change) {
        for editor in self.editors_on_it() {
            editor
                .first_line
                .move_along(|offset| change.new_offset(offset, true));
            let old = editor.cursor().get_untracked();
            let mut cursor = old.clone();
            move_cursor(&mut cursor, |offset| change.new_offset(offset, true));
            if cursor != old {
                if cursor.mode != old.mode {
                    cursor.horiz = None;
                }
                editor.move_caret_along(cursor);
            }
            if editor.snippet.with_untracked(|snippet| snippet.is_some()) {
                editor.snippet.update(|snippet| {
                    for (_, (start, end)) in snippet.iter_mut().flatten() {
                        *start = change.new_offset(*start, false);
                        // It takes in what is typed at its end.
                        *end = change.new_offset(*end, change.compared.is_none());
                    }
                });
            }
        }
    }

    /// Has the places in this file that Go Back and Go Forward lead to go along with its text, and
    /// each stay as far below the top of its view. In a text that the file had they are where they
    /// were in it.
    fn move_jumps(&self, change: &Change, path: &Path) {
        let lists = &self.common.jump_lists;
        let is_here = |place: &EditorLocation| place.path == path;
        let mut then = self.jumps_then.borrow_mut();
        if !then.keep(change.before, change.delta.summary(), lists, is_here) {
            return;
        }
        let after = change.delta.apply(change.before);
        let stood = then.stood(&after);
        let line_height = self
            .common
            .config
            .with_untracked(|config| config.editor.line_height());
        lists.change(is_here, |id, place| {
            if let Some(stood) = stood.and_then(|stood| stood.get(&id)) {
                (place.position, place.scroll_offset) = *stood;
                return;
            }
            let Some(EditorPosition::Offset(offset)) = &mut place.position else {
                return;
            };
            let old = offset_within(change.before, *offset);
            *offset = change.new_offset(old, true);
            if let Some(scroll) = &mut place.scroll_offset {
                let line = change.before.line_of_offset(old) as f64;
                let line_now = after.line_of_offset(*offset) as f64;
                scroll.y += (line_now - line) * line_height as f64;
            }
        });
    }

    pub fn file_path(&self) -> Option<PathBuf> {
        self.content
            .with_untracked(|content| content.path().cloned())
    }

    pub fn is_pristine(&self) -> bool {
        self.buffer.with_untracked(|b| b.is_pristine())
    }

    /// Whether it has a text that is not saved, also one that waits for its file to be read.
    pub fn is_unsaved(&self) -> bool {
        self.kept.borrow().is_some() || !self.is_pristine()
    }

    /// Asks for a new file for the text, with the names it is likely to have.
    pub fn save_dialog(&self) -> FileDialog {
        let (folder, name) = match self.content.get_untracked() {
            DocContent::Scratch {
                name,
                folder: Some(folder),
                ..
            } => (Some(folder), Some(numbered_file(&name))),
            DocContent::File { path, .. } => {
                let name = path.file_name().map(|name| name.to_string_lossy());
                let name = name.map(|name| name.into_owned());
                (path.parent().map(Path::to_path_buf), name)
            }
            _ => (None, None),
        };
        let mut dialog = FileDialog::new().title("Save File");
        // One on another machine is no folder here.
        if let Some(folder) = folder.filter(|folder| folder.is_dir()) {
            dialog = dialog.force_starting_directory(folder);
        }
        match name {
            Some(name) => dialog.default_name(name),
            None => dialog,
        }
    }

    /// Has what is kept of the text be as it is now, in a moment.
    pub fn kept_is_another(&self) {
        if !self.content.with_untracked(DocContent::is_local) {
            self.common.kept_soon.has_changed();
        }
    }

    /// What a session keeps of the text, if it is not saved.
    pub fn unsaved_text(&self) -> Option<UnsavedText> {
        // It is as unsaved as it was till the file's text is here.
        if let Some(kept) = &*self.kept.borrow() {
            return Some(kept.clone());
        }
        (!self.is_pristine()).then(|| UnsavedText {
            text: self.buffer.with_untracked(|b| b.text().clone()),
            was_on_disk: self.was_on_disk.get(),
            text_from: self.text_from.borrow().clone(),
        })
    }

    /// Get the buffer's current revision. This is used to track whether the buffer has changed.
    pub fn rev(&self) -> u64 {
        self.buffer.with_untracked(|b| b.rev())
    }

    /// Get the buffer's line-ending.
    /// Note: this may not be the same as what the actual line endings in the file are, rather this
    /// is what the line-ending is set to (and what it will be saved as).
    pub fn line_ending(&self) -> LineEnding {
        self.buffer.with_untracked(|b| b.line_ending())
    }

    fn on_update(&self) {
        self.kept_is_another();
        Effect::batch(|| {
            self.parse();
            self.trigger_head_change();
            self.check_auto_save();
            self.get_inlay_hints();
            self.find_result.reset();
            self.get_semantic_styles();
            self.do_bracket_colorization();
            self.clear_code_actions();
            self.clear_style_cache();
            self.get_code_lens();
            self.get_document_symbol();
            self.get_folding_range();
        });
    }

    fn do_bracket_colorization(&self) {
        if self.parser.borrow().active {
            self.syntax.with_untracked(|syntax| {
                if syntax.rev == self.rev() && syntax.styles.is_some() {
                    self.parser.borrow_mut().update_code(
                        self.buffer.get_untracked().to_string(),
                        &self.buffer.get_untracked(),
                        Some(syntax),
                    );
                } else {
                    self.parser.borrow_mut().update_code(
                        self.buffer.get_untracked().to_string(),
                        &self.buffer.get_untracked(),
                        None,
                    );
                }
            })
        }
    }

    pub fn do_text_edit(&self, edits: &[TextEdit]) {
        let edits = self.buffer.with_untracked(|buffer| {
            edits
                .iter()
                .map(|edit| {
                    let selection = lapce_core::selection::Selection::region(
                        buffer.offset_of_position(&edit.range.start),
                        buffer.offset_of_position(&edit.range.end),
                        lapce_core::cursor::CursorAffinity::Backward,
                    );
                    (selection, edit.new_text.as_str())
                })
                .collect::<Vec<_>>()
        });
        self.do_raw_edit(&edits, EditType::Completion);
    }

    fn check_auto_save(&self) {
        let config = self.common.config.get_untracked();
        if config.editor.autosave_interval > 0 {
            let Some(path) = self.content.with_untracked(|c| c.path().cloned())
            else {
                return;
            };
            let rev = self.rev();
            let doc = self.clone();
            let scope = self.scope;
            let format = config.editor.format_on_save;
            Timer::after(
                Duration::from_millis(config.editor.autosave_interval),
                move || {
                    let current_rev = match doc
                        .buffer
                        .try_with_untracked(|b| b.as_ref().map(|b| b.rev()))
                    {
                        Some(rev) => rev,
                        None => return,
                    };

                    if current_rev != rev
                        || doc.is_pristine()
                        || doc.unreadable.borrow().is_some()
                        || doc.deleted.get_untracked()
                        || doc.changed_on_disk.get_untracked()
                    {
                        return;
                    }

                    if format && !doc.common.is_reviewing_untracked() {
                        let formatted = doc.clone();
                        let format = move |by, over, after| {
                            let proxy = formatted.common.proxy.clone();
                            let send = scope.create_sender(move |result| {
                                let doc = formatted;
                                let current_rev = doc.rev();
                                if current_rev != rev
                                    || doc.deleted.get_untracked()
                                    || doc.changed_on_disk.get_untracked()
                                {
                                    return;
                                }
                                if let Ok(ProxyResponse::GetDocumentFormatting {
                                    edits,
                                }) = result
                                {
                                    doc.do_text_edit(&edits);
                                }
                                doc.write(by, over, after);
                            });
                            proxy.get_document_formatting(path, send);
                        };
                        doc.check_before_format(
                            SaveBy::Autosave,
                            Overwrite::Nothing,
                            Box::new(|| {}),
                            format,
                        );
                    } else {
                        doc.autosave();
                    }
                },
            );
        }
    }

    /// Update the styles after an edit, so the highlights are at the correct positions.
    /// This does not do a reparse of the document itself.
    fn update_styles(&self, delta: &RopeDelta) {
        Effect::batch(|| {
            self.semantic_styles.update(|styles| {
                if let Some(styles) = styles.as_mut() {
                    styles.apply_shape(delta);
                }
            });
            self.syntax.update(|syntax| {
                if let Some(styles) = syntax.styles.as_mut() {
                    styles.apply_shape(delta);
                }
                syntax.lens.apply_delta(delta);
            });
        });
    }

    /// Update the inlay hints so their positions are correct after an edit.
    fn update_inlay_hints(&self, delta: &RopeDelta) {
        self.inlay_hints.update(|inlay_hints| {
            if let Some(hints) = inlay_hints.as_mut() {
                hints.apply_shape(delta);
            }
        });
    }

    /// Parses the text anew, as after a change of its language.
    pub fn parse_anew(&self) {
        self.parses.borrow_mut().begin_anew();
        self.parse();
    }

    /// Parses the text, once the parse that runs has ended.
    fn parse(&self) {
        let (rev, text) =
            self.buffer.with_untracked(|b| (b.rev(), b.text().clone()));
        let mut parses = self.parses.borrow_mut();
        let Some(parse) = self
            .syntax
            .with_untracked(|syntax| parses.next(syntax, rev, text))
        else {
            return;
        };
        let doc = self.clone();
        let send = self.scope.create_sender(move |parsed| doc.parsed(parsed));
        rayon::spawn(move || send(parse.run()));
    }

    fn parsed(&self, parsed: Parsed) {
        let rev = parsed.rev();
        let syntax = self.parses.borrow_mut().ended(parsed);
        let is_of_the_text = rev == self.rev();
        if let Some(syntax) = syntax {
            self.syntax.set(syntax);
            if is_of_the_text {
                self.do_bracket_colorization();
                self.clear_sticky_headers_cache();
            }
            self.clear_style_cache();
        }
        if !is_of_the_text {
            self.parse();
        }
    }

    fn clear_style_cache(&self) {
        self.line_styles.borrow_mut().clear();
        self.clear_text_cache();
    }

    fn clear_code_actions(&self) {
        self.code_actions.update(|c| {
            c.clear();
        });
    }

    /// Inform any dependents on this document that they should clear any cached text.
    pub fn clear_text_cache(&self) {
        self.cache_rev.try_update(|cache_rev| {
            *cache_rev += 1;

            // TODO: ???
            // Update the text layouts within the callback so that those alerted to cache rev
            // will see the now empty layouts.
            // self.text_layouts.borrow_mut().clear(*cache_rev, None);
        });
    }

    fn clear_sticky_headers_cache(&self) {
        self.sticky_headers.borrow_mut().clear();
    }

    /// Get the active style information, either the semantic styles or the
    /// tree-sitter syntax styles.
    fn styles(&self) -> Option<Spans<Style>> {
        if let Some(semantic_styles) = self.semantic_styles.get_untracked() {
            Some(semantic_styles)
        } else {
            self.syntax.with_untracked(|syntax| syntax.styles.clone())
        }
    }

    /// Get the style information for the particular line from semantic/syntax highlighting.
    /// This caches the result if possible.
    pub fn line_style(&self, line: usize) -> Arc<Vec<LineStyle>> {
        if self.line_styles.borrow().get(&line).is_none() {
            if self.is_of_both() {
                let styles = self.origin_of(line);
                let styles = styles.map(|(doc, line)| doc.line_style(line));
                let styles = styles.unwrap_or_default();
                self.line_styles.borrow_mut().insert(line, styles.clone());
                return styles;
            }
            let styles = self.styles();

            let line_styles = styles
                .map(|styles| {
                    let text =
                        self.buffer.with_untracked(|buffer| buffer.text().clone());
                    line_styles(&text, line, &styles)
                })
                .unwrap_or_default();
            self.line_styles
                .borrow_mut()
                .insert(line, Arc::new(line_styles));
        }
        self.line_styles.borrow().get(&line).cloned().unwrap()
    }

    /// Runs `f`, for a text of both sides of a difference once that is of what they have now.
    pub fn when_both_are_current(
        self: Rc<Self>,
        cx: Scope,
        f: impl FnOnce() + 'static,
    ) {
        if self.both().is_none_or(|both| both.is_current()) {
            return f();
        }
        let f = Cell::new(Some(f));
        cx.create_effect(move |_| {
            self.buffer.with(|_| {});
            if self.both().is_none_or(|both| both.is_current())
                && let Some(f) = f.take()
            {
                Effect::untrack(f);
            }
        });
    }

    pub fn is_of_both(&self) -> bool {
        self.both.borrow().is_some()
    }

    /// The two texts that this one is made of, if it is of both sides of a difference.
    pub fn both(&self) -> Option<Rc<Both>> {
        self.both.borrow().clone()
    }

    /// The text of a side that a line of the text of both is drawn as, and its line there. None
    /// while that side has gone on to another text.
    fn origin_of(&self, line: usize) -> Option<(Rc<Doc>, usize)> {
        let both = self.both()?;
        let (side, line) = both.table.place(line).filter(|_| both.is_current())?;
        Some((both.doc(side).clone(), line))
    }

    /// The file's text that has a line of this one, and the line there. None for a removed one.
    pub fn file_line(self: Rc<Self>, line: usize) -> Option<(Rc<Doc>, usize)> {
        if !self.is_of_both() {
            return Some((self, line));
        }
        self.origin_of(line)
            .filter(|(doc, _)| doc.file_path().is_some())
    }

    /// Goes on with the text that `both` is of. `line_now` tells where a line of the text before is
    /// in that.
    pub fn show_both(&self, both: Rc<Both>, line_now: &dyn Fn(usize) -> usize) {
        let text = |buffer: &Buffer| buffer.text().clone();
        let before = self.buffer.with_untracked(text);
        Effect::batch(|| {
            let after = both.text();
            self.both.replace(Some(both.clone()));
            let indent = both
                .doc(Side::Right)
                .buffer
                .with_untracked(Buffer::indent_style);
            self.loaded_buffer(|buffer| {
                buffer.reload(after, true);
                buffer.detect_indent(|| indent);
            });
            let after = self.buffer.with_untracked(text);
            let new_offset = |offset: usize| {
                let offset = offset_within(&before, offset);
                let line = before.line_of_offset(offset);
                let col = offset - before.offset_of_line(line);
                let line = line_now(line).min(after.last_line());
                let end = after.line_end_offset(line, true);
                let offset = (after.offset_of_line(line) + col).min(end);
                offset_within(&after, offset)
            };
            for editor in self.editors_on_it() {
                let mut cursor = editor.cursor().get_untracked();
                move_cursor(&mut cursor, new_offset);
                editor.move_caret_along(cursor);
                editor.quit_on_screen_find();
            }
            self.find_result
                .occurrences
                .update(|found| move_selection(found, new_offset));
            self.find_result.reset();
            self.clear_style_cache();
        });
    }

    /// Lets go of both sides, whose documents can be closed then.
    pub fn show_neither(&self) {
        Effect::batch(|| {
            self.both.replace(None);
            self.loaded_buffer(|buffer| buffer.reload(Rope::from(""), true));
            for editor in self.editors_on_it() {
                let modal = editor.is_modal();
                editor.move_caret_along(Cursor::origin(modal));
                editor.quit_on_screen_find();
            }
            self.find_result.occurrences.set(Selection::new());
            self.find_result.reset();
            self.clear_style_cache();
        });
    }

    /// Draws the lines of both sides again, as they are drawn there now.
    pub fn renew_both(&self) {
        if self.both().is_some_and(|both| both.is_current()) {
            self.clear_style_cache();
        }
    }

    /// Asks the servers that run now for all that a server gives when asked. What none of them
    /// gives goes.
    pub fn renew_what_servers_gave(&self) {
        self.ask_semantic_styles(true);
        self.ask_inlay_hints(true);
        self.ask_document_symbol(true);
        self.get_code_lens();
        self.clear_code_actions();
    }

    /// Request semantic styles for the buffer from the LSP through the proxy.
    pub fn get_semantic_styles(&self) {
        self.ask_semantic_styles(false);
    }

    fn ask_semantic_styles(&self, or_none: bool) {
        if !self.loaded() {
            return;
        }

        let path =
            if let DocContent::File { path, .. } = self.content.get_untracked() {
                path
            } else {
                return;
            };

        let (atomic_rev, rev, len) = self
            .buffer
            .with_untracked(|b| (b.atomic_rev(), b.rev(), b.len()));

        let doc = self.clone();
        let send = self
            .scope
            .create_sender(move |styles: Option<Spans<Style>>| {
                if (styles.is_some() || or_none)
                    && doc.buffer.with_untracked(|b| b.rev()) == rev
                {
                    doc.semantic_styles.set(styles);
                    doc.clear_style_cache();
                }
            });

        self.common.proxy.get_semantic_tokens(path, move |result| {
            if let Ok(ProxyResponse::GetSemanticTokens { styles }) = result {
                if styles.styles.is_empty() {
                    send(None);
                    return;
                }
                if atomic_rev.load(atomic::Ordering::Acquire) != rev {
                    send(None);
                    return;
                }
                std::thread::spawn(move || {
                    let mut styles_span = SpansBuilder::new(len);
                    for style in styles.styles {
                        if atomic_rev.load(atomic::Ordering::Acquire) != rev {
                            send(None);
                            return;
                        }
                        styles_span.add_span(
                            Interval::new(style.start, style.end),
                            style.style,
                        );
                    }

                    let styles = styles_span.build();
                    send(Some(styles));
                });
            } else {
                send(None);
            }
        });
    }

    pub fn get_code_lens(&self) {
        let cx = self.scope;
        let doc = self.clone();
        self.code_lens.update(|code_lens| {
            code_lens.clear();
        });
        let rev = self.rev();
        if let DocContent::File { path, .. } = doc.content.get_untracked() {
            let send = cx.create_sender(move |result| {
                if rev != doc.rev() {
                    return;
                }
                if let Ok(ProxyResponse::GetCodeLensResponse { plugin_id, resp }) =
                    result
                {
                    let Some(codelens) = resp else {
                        return;
                    };
                    doc.code_lens.update(|code_lens| {
                        // It can have been asked for twice.
                        code_lens.clear();
                        for codelens in codelens {
                            if codelens.command.is_none() {
                                continue;
                            }
                            let entry = code_lens
                                .entry(codelens.range.start.line as usize)
                                .or_insert_with(|| {
                                    (
                                        plugin_id,
                                        doc.buffer.with_untracked(|b| {
                                            b.offset_of_line(
                                                codelens.range.start.line as usize,
                                            )
                                        }),
                                        im::Vector::new(),
                                    )
                                });
                            entry.2.push_back(codelens);
                        }
                    });
                }
            });
            self.common.proxy.get_code_lens(path, move |result| {
                send(result);
            });
        }
    }

    pub fn get_document_symbol(&self) {
        self.ask_document_symbol(false);
    }

    fn ask_document_symbol(&self, or_none: bool) {
        let cx = self.scope;
        let doc = self.clone();
        let rev = self.rev();
        if let DocContent::File { path, .. } = doc.content.get_untracked() {
            let send = cx.create_sender({
                let path = path.clone();
                move |result| {
                    if rev != doc.rev() {
                        return;
                    }
                    if let Ok(ProxyResponse::GetDocumentSymbols { resp }) = result {
                        let items: Vec<RwSignal<SymbolInformationItemData>> =
                            match resp {
                                DocumentSymbolResponse::Flat(_symbols) => {
                                    Vec::with_capacity(0)
                                }
                                DocumentSymbolResponse::Nested(symbols) => symbols
                                    .into_iter()
                                    .map(|x| {
                                        cx.create_rw_signal(
                                            SymbolInformationItemData::from((x, cx)),
                                        )
                                    })
                                    .collect(),
                            };
                        let symbol_new = Some(SymbolData::new(items, path, cx));
                        doc.document_symbol_data.update(|symbol| {
                            *symbol = symbol_new;
                        });
                    } else if or_none {
                        doc.document_symbol_data.set(None);
                    }
                }
            });

            self.common.proxy.get_document_symbols(path, move |result| {
                send(result);
            });
        }
    }

    /// Request inlay hints for the buffer from the LSP through the proxy.
    pub fn get_inlay_hints(&self) {
        self.ask_inlay_hints(false);
    }

    fn ask_inlay_hints(&self, or_none: bool) {
        if !self.loaded() {
            return;
        }

        let path =
            if let DocContent::File { path, .. } = self.content.get_untracked() {
                path
            } else {
                return;
            };

        let (buffer, rev, len) = self
            .buffer
            .with_untracked(|b| (b.clone(), b.rev(), b.len()));

        let doc = self.clone();
        let send = self.scope.create_sender(move |hints| {
            let Some(hints) = hints else {
                return;
            };
            if doc.buffer.with_untracked(|b| b.rev()) == rev {
                doc.inlay_hints.set(hints);
                doc.clear_text_cache();
            }
        });

        self.common.proxy.get_inlay_hints(path, move |result| {
            let hints = if let Ok(ProxyResponse::GetInlayHints { mut hints }) =
                result
            {
                // Sort the inlay hints by their position, as the LSP does not guarantee that it will
                // provide them in the order that they are in within the file
                // as well, Spans does not iterate in the order that they appear
                hints.sort_by(|left, right| left.position.cmp(&right.position));

                let mut hints_span = SpansBuilder::new(len);
                for hint in hints {
                    let offset = buffer.offset_of_position(&hint.position).min(len);
                    hints_span.add_span(
                        Interval::new(offset, (offset + 1).min(len)),
                        hint,
                    );
                }
                Some(Some(hints_span.build()))
            } else {
                or_none.then_some(None)
            };
            send(hints);
        });
    }

    pub fn diagnostics(&self) -> &DiagnosticData {
        &self.diagnostics
    }

    /// Update the diagnostics' positions after an edit so that they appear in the correct place.
    fn update_diagnostics(&self, delta: &RopeDelta) {
        let told = self.diagnostics.diagnostics.get_untracked();
        let mut diagnostics = im::Vector::clone(&told);
        let mut transformer = Transformer::new(delta);
        let mut moved = false;
        for n in 0..diagnostics.len() {
            let range = diagnostics[n].range.map(|(start, end)| {
                let start = transformer.transform(start, true);
                (start, transformer.transform(end, false).max(start))
            });
            if diagnostics[n].range != range {
                diagnostics[n].range = range;
                moved = true;
            }
        }
        if moved {
            self.diagnostics.diagnostics.set(diagnostics.into());
        }
    }

    /// init diagnostics offset ranges from lsp positions
    pub fn init_diagnostics(&self) {
        let diagnostics = self.diagnostics.diagnostics.get_untracked();
        let mut diagnostics: Vec<_> = diagnostics.iter().cloned().collect();
        self.buffer.with_untracked(|buffer| {
            for diagnostic in &mut diagnostics {
                let range = diagnostic.diagnostic.range;
                let start = buffer.offset_of_position(&range.start);
                let end = buffer.offset_of_position(&range.end);
                // A server can name them the wrong way round.
                diagnostic.range = Some((start.min(end), start.max(end)));
            }
        });
        diagnostics.sort_by_key(|diagnostic| diagnostic.range);
        let diagnostics = im::Vector::from(diagnostics);
        self.diagnostics.diagnostics.set(diagnostics.into());

        self.clear_text_cache();
        self.clear_code_actions();
    }

    pub fn get_folding_range(&self) {
        // let cx = self.scope;
        // let doc = self.clone();
        // let rev = self.rev();
        // if let DocContent::File { path, .. } = doc.content.get_untracked() {
        //     let send = cx.create_sender({
        //         move |result| {
        //             if rev != doc.rev() {
        //                 return;
        //             }
        //             if let Ok(ProxyResponse::LspFoldingRangeResponse {
        //                 resp, ..
        //             }) = result
        //             {
        //                 let folding = resp
        //                     .unwrap_or_default()
        //                     .into_iter()
        //                     .map(|x| {
        //                         crate::editor::gutter::FoldingRange::from_lsp(x)
        //                     })
        //                     .sorted_by(|x, y| x.start.line.cmp(&y.start.line))
        //                     .collect();
        //                 doc.folding_ranges.update(|symbol| {
        //                     symbol.0 = folding;
        //                 });
        //             }
        //         }
        //     });

        //     self.common
        //         .proxy
        //         .get_lsp_folding_range(path, move |result| {
        //             send(result);
        //         });
        // }
    }

    /// Get the current completion lens text
    pub fn completion_lens(&self) -> Option<String> {
        self.completion_lens.get_untracked()
    }

    pub fn set_completion_lens(
        &self,
        completion_lens: String,
        line: usize,
        col: usize,
    ) {
        // TODO: more granular invalidation
        self.completion_lens.set(Some(completion_lens));
        self.completion_pos.set((line, col));
        self.clear_text_cache();
    }

    pub fn clear_completion_lens(&self) {
        // TODO: more granular invalidation
        if self.completion_lens.get_untracked().is_some() {
            self.completion_lens.set(None);
            self.clear_text_cache();
        }
    }

    fn update_breakpoints(&self, delta: &RopeDelta, path: &Path, old_text: &Rope) {
        if self
            .common
            .breakpoints
            .with_untracked(|breakpoints| breakpoints.contains_key(path))
        {
            self.common.breakpoints.update(|breakpoints| {
                if let Some(path_breakpoints) = breakpoints.get_mut(path) {
                    let mut transformer = Transformer::new(delta);
                    self.buffer.with_untracked(|buffer| {
                        *path_breakpoints = path_breakpoints
                            .clone()
                            .into_values()
                            .map(|mut b| {
                                let start = old_text.offset_of_line(b.line);
                                // Behind what is put in right before the line, but not behind
                                // what the start of the line is replaced with.
                                let behind = transformer.transform(start, true);
                                let is_left =
                                    transformer.transform(start + 1, false) > behind;
                                let offset = match is_left {
                                    true => behind,
                                    false => transformer.transform(start, false),
                                };
                                b.line = buffer.line_of_offset(offset);
                                b.offset = buffer.offset_of_line(b.line);
                                (b.line, b)
                            })
                            .collect();
                    });
                }
            });
        }
    }

    /// Update the completion lens position after an edit so that it appears in the correct place.
    fn update_completion_lens(&self, before: &Rope, delta: &RopeDelta) {
        let Some(completion) = self.completion_lens.get_untracked() else {
            return;
        };

        let (line, col) = self.completion_pos.get_untracked();
        let offset = RopeTextRef::new(before).offset_of_line_col(line, col);

        // If the edit is easily checkable + updateable from, then we alter the lens' text.
        // In normal typing, if we didn't do this, then the text would jitter forward and then
        // backwards as the completion lens is updated.
        // TODO: this could also handle simple deletion, but we don't currently keep track of
        // the past completion lens string content in the field.
        if let Some(inserted) = delta.as_simple_insert() {
            let (iv, _) = delta.summary();
            let typed = String::from(inserted).chars().count();
            let mut rest = completion.chars();
            if iv.start() == offset && rest.by_ref().take(typed).count() == typed {
                // Remove the # of newly inserted characters
                // These aren't necessarily the same as the characters literally in the
                // text, but the completion will be updated when the completion widget
                // receives the update event, and it will fix this if needed.
                // TODO: this could be smarter and use the insert's content
                self.completion_lens.set(Some(rest.as_str().to_string()));
            }
        }

        // Shift the position by the rope delta
        let mut transformer = Transformer::new(delta);

        let new_offset = transformer.transform(offset, true);
        let new_pos = self
            .buffer
            .with_untracked(|b| b.offset_to_line_col(new_offset));

        self.completion_pos.set(new_pos);
    }

    fn update_find_result(&self, delta: &RopeDelta) {
        self.find_result.occurrences.update(|s| {
            *s = s.apply_delta(delta, true, InsertDrift::Default);
        })
    }

    pub fn update_find(&self) {
        let find_rev = self.common.find.rev.get_untracked();
        if self.find_result.find_rev.get_untracked() != find_rev {
            if self
                .common
                .find
                .search_string
                .with_untracked(|search_string| {
                    search_string
                        .as_ref()
                        .map(|s| s.content.is_empty())
                        .unwrap_or(true)
                })
            {
                self.find_result.occurrences.set(Selection::new());
            }
            self.find_result.reset();
            self.find_result.find_rev.set(find_rev);
        }

        if self.find_result.progress.get_untracked() != FindProgress::Started {
            return;
        }

        let search = self.common.find.search_string.get_untracked();
        let search = match search {
            Some(search) => search,
            None => return,
        };
        if search.content.is_empty() {
            return;
        }

        self.find_result
            .progress
            .set(FindProgress::InProgress(Selection::new()));

        let find_result = self.find_result.clone();
        let turn = find_result.turn.get_untracked();
        let send = self.scope.create_sender(move |occurrences: Selection| {
            if find_result.turn.get_untracked() != turn {
                return;
            }
            find_result.occurrences.set(occurrences);
            find_result.progress.set(FindProgress::Ready);
        });

        let text = self.buffer.with_untracked(|b| b.text().clone());
        let case_matching = self.common.find.case_matching.get_untracked();
        let whole_words = self.common.find.whole_words.get_untracked();
        let pending = PendingWork::current().guard("find");
        rayon::spawn(move || {
            send(Find::find(&text, &search, case_matching, whole_words));
            drop(pending);
        });
    }

    /// Where functions and types cut `runs`, lines of the text at `rev`. None without its tree.
    pub fn cuts(&self, rev: u64, runs: &[Range<usize>]) -> Vec<Cut> {
        let cuts = self.with_syntax_of(rev, |syntax| {
            let tree = syntax.layers.as_ref()?.try_tree()?;
            Some(units::cuts(syntax.language.units(), tree, runs))
        });
        cuts.unwrap_or_default()
    }

    /// The functions that a line of the text at `rev` is in, the innermost last.
    pub fn functions_around(&self, rev: u64, line: usize) -> Vec<Function> {
        let functions = self.with_syntax_of(rev, |syntax| {
            let tree = syntax.layers.as_ref()?.try_tree()?;
            Some(units::functions_around(syntax.language.units(), tree, line))
        });
        functions.unwrap_or_default()
    }

    fn with_syntax_of<T>(
        &self,
        rev: u64,
        read: impl FnOnce(&Syntax) -> Option<T>,
    ) -> Option<T> {
        self.syntax.with_untracked(|syntax| {
            has_tree_of(syntax, rev).then(|| read(syntax)).flatten()
        })
    }

    /// Get the sticky headers for a particular line, creating them if necessary.
    pub fn sticky_headers(&self, line: usize) -> Option<Vec<usize>> {
        if let Some(lines) = self.sticky_headers.borrow().get(&line) {
            return lines.clone();
        }
        let parses = self.parses.borrow();
        let lines = self.buffer.with_untracked(|buffer| {
            let offset = buffer.offset_of_line(line + 1);
            self.syntax.with_untracked(|syntax| {
                let offsets = parses.ask_tree(
                    syntax,
                    buffer.rev(),
                    offset,
                    Syntax::sticky_headers,
                );
                offsets.map(|offsets| {
                    offsets
                        .iter()
                        .filter_map(|offset| {
                            let l = buffer.line_of_offset(*offset);
                            if l <= line { Some(l) } else { None }
                        })
                        .dedup()
                        .sorted()
                        .collect()
                })
            })
        });
        self.sticky_headers.borrow_mut().insert(line, lines.clone());
        lines
    }

    pub fn head_changes(&self) -> RwSignal<im::Vector<DiffLines>> {
        self.head_changes
    }

    /// Retrieve the `head` version of the buffer
    pub fn retrieve_head(&self) {
        if let DocContent::File { path, .. } = self.content.get_untracked() {
            let histories = self.histories;

            let send = {
                let path = path.clone();
                let doc = self.clone();
                self.scope.create_sender(move |result| {
                    if let Ok(ProxyResponse::BufferHeadResponse {
                        content: OldText::Text(content),
                        ..
                    }) = result
                    {
                        let history = DocumentHistory::new(
                            path.clone(),
                            HEAD.to_string(),
                            &content,
                        );
                        histories.update(|histories| {
                            histories.insert(HEAD.to_string(), history);
                        });

                        doc.trigger_head_change();
                    }
                })
            };

            let path = path.clone();
            let proxy = self.common.proxy.clone();
            std::thread::spawn(move || {
                proxy.get_buffer_head(path, HEAD.to_string(), move |result| {
                    send(result);
                });
            });
        }
    }

    pub fn trigger_head_change(&self) {
        let history = if let Some(text) =
            self.histories.with_untracked(|histories| {
                histories
                    .get(HEAD)
                    .map(|history| history.buffer.text().clone())
            }) {
            text
        } else {
            return;
        };

        let rev = self.rev();
        let left_rope = history;
        let (atomic_rev, right_rope) = self
            .buffer
            .with_untracked(|b| (b.atomic_rev(), b.text().clone()));

        let send = {
            let atomic_rev = atomic_rev.clone();
            let head_changes = self.head_changes;
            self.scope.create_sender(move |changes| {
                let changes = if let Some(changes) = changes {
                    changes
                } else {
                    return;
                };

                if atomic_rev.load(atomic::Ordering::Acquire) != rev {
                    return;
                }

                head_changes.set(changes);
            })
        };

        rayon::spawn(move || {
            let changes = rope_diff(left_rope, right_rope, rev, atomic_rev, None);
            send(changes.map(im::Vector::from));
        });
    }

    fn autosave(&self) {
        self.write(SaveBy::Autosave, Overwrite::Nothing, Box::new(|| {}));
    }

    /// Writes the text to the file, but not over anything else than what it comes from and `over`.
    pub fn write(&self, by: SaveBy, over: Overwrite, after: AfterSave) {
        let content = self.content.get_untracked();
        if let DocContent::File { path, .. } = content {
            let rev = self.rev();
            let doc = self.clone();
            let file = path.clone();
            let autosave = matches!(by, SaveBy::Autosave);
            let send = self.scope.create_sender(move |result| {
                let failed = |message: String| {
                    if !(autosave && doc.autosave_failed.replace(true)) {
                        let message =
                            format!("Can't save {}: {message}", file.display());
                        doc.common.show_error("Save", message);
                    }
                };
                match result {
                    Ok(ProxyResponse::SaveRefused { on_disk }) => {
                        doc.refused(&file, on_disk, by, after)
                    }
                    Ok(ProxyResponse::SaveBroken { message, on_disk }) => {
                        *doc.text_from.borrow_mut() = on_disk;
                        doc.changed_on_disk.set(false);
                        failed(message);
                    }
                    Ok(response) => {
                        if let ProxyResponse::SaveResponse { on_disk } = response {
                            *doc.text_from.borrow_mut() = on_disk;
                        }
                        doc.deleted.set(false);
                        doc.changed_on_disk.set(false);
                        doc.was_on_disk.set(true);
                        doc.autosave_failed.set(false);
                        let buffer = doc.buffer;
                        let current_rev =
                            buffer.with_untracked(|buffer| buffer.rev());
                        if current_rev == rev {
                            buffer.update(|buffer| {
                                buffer.set_pristine();
                            });
                            doc.common.kept_soon.at_once();
                            after();
                        }
                    }
                    // The proxy tells of the deletion itself.
                    Err(RpcError {
                        code: RpcError::FILE_DELETED,
                        ..
                    }) => {}
                    Err(err) => failed(err.message),
                }
            });

            self.common.has_saved.set(true);
            self.common
                .proxy
                .save(rev, path, true, autosave, over, move |result| {
                    send(result);
                })
        }
    }

    /// Goes on with `format` unless the save would be refused, which then leaves the text as it is.
    pub fn check_before_format(
        &self,
        by: SaveBy,
        over: Overwrite,
        after: AfterSave,
        format: impl FnOnce(SaveBy, Overwrite, AfterSave) + 'static,
    ) {
        let path = self.content.with_untracked(|c| c.path().cloned());
        // An older proxy says nothing of where the text comes from, and does not know the request.
        let (Some(path), true) = (path, self.text_from.borrow().is_some()) else {
            return format(by, over, after);
        };
        let doc = self.clone();
        let file = path.clone();
        let send = {
            let over = over.clone();
            self.scope.create_sender(move |result| match result {
                Ok(ProxyResponse::SaveRefused { on_disk }) => {
                    doc.refused(&file, on_disk, by, after)
                }
                // What else can be wrong, the save itself says.
                _ => format(by, over, after),
            })
        };
        self.common.proxy.check_save(path, over, send);
    }

    fn refused(
        &self,
        file: &Path,
        on_disk: DiskStamp,
        by: SaveBy,
        after: AfterSave,
    ) {
        self.changed_on_disk.set(true);
        match by {
            SaveBy::Person(again) => {
                self.ask_to_overwrite(file, on_disk, again, after)
            }
            SaveBy::SaveAll(left_out) => left_out.add(file),
            SaveBy::Autosave => {}
        }
    }

    /// Asks which text the file is to have: this one, or that on disk, which `on_disk` stands for.
    fn ask_to_overwrite(
        &self,
        file: &Path,
        on_disk: DiskStamp,
        again: SaveAgain,
        after: AfterSave,
    ) {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let internal_command = self.common.internal_command;
        // Either answer goes on with what was to come after the save.
        let after = Rc::new(Cell::new(Some(after)));
        let overwrite = {
            let after = after.clone();
            move || {
                internal_command.send(InternalCommand::HideAlert);
                if let Some(after) = after.take() {
                    again(Overwrite::Only(on_disk.clone()), after);
                }
            }
        };
        let take = {
            let doc = self.clone();
            move || {
                internal_command.send(InternalCommand::HideAlert);
                if let Some(after) = after.take() {
                    doc.use_disk_text(after);
                }
            }
        };
        internal_command.send(InternalCommand::ShowAlert {
            title: format!("{name} has changed on disk. Overwrite it?"),
            msg: "Overwriting it loses what is on disk now. If you use the disk's text, \
                  one undo brings yours back."
                .to_string(),
            is_warning: true,
            buttons: vec![
                AlertButton {
                    text: "Overwrite".to_string(),
                    action: Rc::new(overwrite),
                },
                AlertButton {
                    text: "Use the disk's text".to_string(),
                    action: Rc::new(take),
                },
            ],
        });
    }

    pub fn use_disk_text(&self, after: AfterSave) {
        let Some(path) = self.content.with_untracked(|c| c.path().cloned()) else {
            return;
        };
        let doc = self.clone();
        let file = path.clone();
        let send = self.scope.create_sender(move |result| match result {
            Ok(ProxyResponse::DiskText { content, on_disk }) => {
                doc.take_disk_text(Rope::from(content), Some(on_disk));
                after();
            }
            Ok(response) => {
                tracing::error!("Not the disk's text: {response:?}");
            }
            Err(RpcError { message, .. }) => {
                let message = format!("Can't read {}: {message}", file.display());
                doc.common.show_error("Use the disk's text", message);
            }
        });
        self.common.proxy.read_disk_text(path, send);
    }

    pub fn set_inline_completion(
        &self,
        inline_completion: String,
        line: usize,
        col: usize,
    ) {
        // TODO: more granular invalidation
        Effect::batch(|| {
            self.inline_completion.set(Some(inline_completion));
            self.inline_completion_pos.set((line, col));
            self.clear_text_cache();
        });
    }

    pub fn clear_inline_completion(&self) {
        if self.inline_completion.with_untracked(Option::is_some) {
            self.inline_completion.set(None);
            self.clear_text_cache();
        }
    }

    /// Closes the completion if edits of this file put it out of place.
    fn update_completion<'a>(&self, deltas: impl Iterator<Item = &'a RopeDelta>) {
        let completion = self.common.completion;
        let is_here = |completion: &CompletionData| {
            completion.status != CompletionStatus::Inactive
                && self
                    .content
                    .with_untracked(|c| c.path() == Some(&completion.path))
        };
        if !completion.with_untracked(is_here) {
            return;
        }
        completion.update(|completion| {
            deltas.for_each(|delta| completion.apply_delta(delta));
        });
        if !completion.with_untracked(is_here) {
            self.clear_completion_lens();
        }
    }

    /// Has the inline completion go along with edits of this file, and shows what is left of it.
    fn update_inline_completion<'a>(
        &self,
        deltas: impl Iterator<Item = &'a RopeDelta>,
    ) {
        let completion = self.common.inline_completion;
        let is_here = completion.with_untracked(|completion| {
            !completion.items.is_empty()
                && self
                    .content
                    .with_untracked(|c| c.path() == Some(&completion.path))
        });
        if !is_here {
            self.clear_inline_completion();
            return;
        }
        completion.update(|completion| {
            deltas.for_each(|delta| completion.apply_delta(delta));
        });
        let config = self.common.config.get_untracked();
        completion.with_untracked(|completion| completion.show(&config, self));
    }

    pub fn code_actions(&self) -> RwSignal<CodeActions> {
        self.code_actions
    }

    /// Returns the offsets of the brackets enclosing the given offset.
    /// Uses a language aware algorithm if syntax support is available for the current language,
    /// else falls back to a language unaware algorithm.
    pub fn find_enclosing_brackets(&self, offset: usize) -> Option<(usize, usize)> {
        #[cfg(feature = "test-support")]
        crate::test_support::count_a_bracket_search();
        let rev = self.rev();
        self.syntax
            .with_untracked(|syntax| {
                (!syntax.text.is_empty() && syntax.rev == rev)
                    .then(|| syntax.find_enclosing_pair(offset))
            })
            // If syntax.text is empty, either the buffer is empty or we don't have syntax support
            // for the current language.
            // Try a language unaware search for enclosing brackets in case it is the latter.
            .unwrap_or_else(|| {
                self.buffer.with_untracked(|buffer| {
                    WordCursor::new(buffer.text(), offset)
                        .find_enclosing_pair_within(BRACKETS_WITHIN)
                })
            })
    }

    pub fn update_highlights(&self, offset: usize) {
        if !self.loaded() {
            return;
        }

        let path =
            if let DocContent::File { path, .. } = self.content.get_untracked() {
                path
            } else {
                return;
            };

        let cursor_in_highlight = self.highlights.with_untracked(|highlights| {
            if let Some(highlights) = highlights {
                DocumentHighlight::find_for_offset(highlights, offset).is_some()
            } else {
                false
            }
        });

        if cursor_in_highlight {
            // Cursor is in the region of same highlight, skip querying LSP.
            return;
        }

        let need_start = match self.get_highlights_status.get_untracked() {
            DocumentHighlightsStatus::Ready => true,
            DocumentHighlightsStatus::Busy(_) => false,
        };

        self.get_highlights_status
            .update(|status| *status = DocumentHighlightsStatus::Busy(offset));

        if !need_start {
            return;
        }

        let (position, rev) = self
            .buffer
            .with_untracked(|b| (b.offset_to_position(offset), b.rev()));

        let doc = self.clone();

        let handle_response = self.scope.create_sender(move |response| {
            let mut new_highlights: Option<Vec<DocumentHighlight>> = None;

            if doc.buffer.with_untracked(|b| b.rev()) == rev {
                if let DocumentHighlightsStatus::Busy(offset) =
                    doc.get_highlights_status.get_untracked()
                {
                    if let Ok(ProxyResponse::GetDocumentHighlights {
                        highlights: Some(highlights),
                    }) = response
                    {
                        new_highlights = doc.buffer.with_untracked(move |buffer| {
                            let mut result = highlights
                                .iter()
                                .map(|highlight| DocumentHighlight {
                                    start: buffer
                                        .offset_of_position(&highlight.range.start),
                                    end: buffer
                                        .offset_of_position(&highlight.range.end),
                                })
                                .collect::<Vec<_>>();
                            DocumentHighlight::sort(&mut result);

                            // This is a kind of debouncing - if cursor moves before we got response from LSP,
                            // check if cursor is still in the region.
                            // In case cursor moved too far we may want to issue LSP request again, for new offset
                            // but it is easily recoverable by the user - just move cursor a bit to update highlights.
                            DocumentHighlight::find_for_offset(&result, offset)
                                .map(|_| result)
                        });
                    }
                }
            }

            doc.highlights.update(|value| *value = new_highlights);
            doc.get_highlights_status
                .update(|status| *status = DocumentHighlightsStatus::Ready);
        });

        self.common
            .proxy
            .get_document_highlights(path, position, handle_response);
    }
}

impl Document for Doc {
    fn text(&self) -> Rope {
        self.buffer.with_untracked(|buffer| buffer.text().clone())
    }

    fn cache_rev(&self) -> RwSignal<u64> {
        self.cache_rev
    }

    fn find_unmatched(&self, offset: usize, previous: bool, ch: char) -> usize {
        let rev = self.rev();
        self.syntax().with_untracked(|syntax| {
            if has_tree_of(syntax, rev) {
                syntax
                    .find_tag(offset, previous, &CharBuffer::from(ch))
                    .unwrap_or(offset)
            } else {
                let text = self.text();
                let mut cursor = WordCursor::new(&text, offset);
                let new_offset = if previous {
                    cursor.previous_unmatched(ch)
                } else {
                    // It gives the offset behind the character.
                    cursor.next_unmatched(ch).map(|end| end - ch.len_utf8())
                };

                new_offset.unwrap_or(offset)
            }
        })
    }

    fn find_matching_pair(&self, offset: usize) -> usize {
        let rev = self.rev();
        self.syntax().with_untracked(|syntax| {
            if has_tree_of(syntax, rev) {
                syntax.find_matching_pair(offset).unwrap_or(offset)
            } else {
                let text = self.text();
                WordCursor::new(&text, offset)
                    .match_pairs()
                    .unwrap_or(offset)
            }
        })
    }

    fn preedit(&self) -> PreeditData {
        self.preedit.clone()
    }

    fn compute_screen_lines(
        &self,
        editor: &Editor,
        base: RwSignal<ScreenLinesBase>,
    ) -> ScreenLines {
        let Some(editor_data) = self.editor_data(editor.id()) else {
            return ScreenLines {
                lines: Default::default(),
                info: Default::default(),
                diff_sections: Default::default(),
                base,
            };
        };

        // The rows from the first line on, or the view can be past the end of those that are known.
        let height = base.with_untracked(|base| base.active_viewport.height());
        Effect::untrack(|| editor_data.lay_out_from_first_line(height));

        compute_screen_lines(
            self.common.config,
            base,
            editor_data.kind.read_only(),
            &editor_data.doc_signal().get(),
            editor.lines(),
            editor.text_prov(),
            editor.config_id(),
        )
    }

    fn run_command(
        &self,
        ed: &Editor,
        cmd: &Command,
        count: Option<usize>,
        modifiers: Modifiers,
    ) -> CommandExecuted {
        let Some(editor_data) = self.editor_data(ed.id()) else {
            return CommandExecuted::No;
        };

        let cmd = CommandKind::from(cmd.clone());
        let cmd = LapceCommand {
            kind: cmd,
            data: None,
        };
        editor_data.run_command(&cmd, count, modifiers)
    }

    fn receive_char(&self, ed: &Editor, c: &str) {
        let Some(editor_data) = self.editor_data(ed.id()) else {
            return;
        };

        editor_data.receive_char(c);
    }

    fn edit(
        &self,
        iter: &mut dyn Iterator<Item = (Selection, &str)>,
        edit_type: EditType,
    ) {
        if let Some(delta) = self.edit_buffer(|buffer| buffer.edit(iter, edit_type))
        {
            self.apply_deltas(&[delta]);
        }
    }
}

impl DocumentPhantom for Doc {
    fn phantom_text(
        &self,
        edid: EditorId,
        style: &EditorStyle,
        line: usize,
    ) -> PhantomTextLine {
        if self.is_of_both() {
            let origin = self.origin_of(line);
            let origin =
                origin.map(|(doc, line)| doc.phantom_text(edid, style, line));
            let mut text = origin.map(|line| line.text).unwrap_or_default();
            // What is about to be typed there is not for here.
            text.retain(|text| {
                use PhantomTextKind::{Diagnostic, InlayHint};
                matches!(text.kind, Diagnostic | InlayHint)
            });
            return PhantomTextLine { text };
        }
        let config = &self.common.config.get_untracked();

        let (start_offset, end_offset) = self.buffer.with_untracked(|buffer| {
            (buffer.offset_of_line(line), buffer.offset_of_line(line + 1))
        });

        let inlay_hints = self.inlay_hints.get_untracked();
        // If hints are enabled, and the hints field is filled, then get the hints for this line
        // and convert them into PhantomText instances
        let hints = config
            .editor
            .enable_inlay_hints
            .then_some(())
            .and(inlay_hints.as_ref())
            .map(|hints| hints.iter_chunks(start_offset..end_offset))
            .into_iter()
            .flatten()
            .filter(|(interval, _)| {
                interval.start >= start_offset && interval.start < end_offset
            })
            .map(|(interval, inlay_hint)| {
                let (col, affinity) = self.buffer.with_untracked(|b| {
                    let mut cursor =
                        floem_rope::Cursor::new(b.text(), interval.start);

                    let next_char = cursor.peek_next_codepoint();
                    let prev_char = cursor.prev_codepoint();

                    let mut affinity = None;
                    if let Some(prev_char) = prev_char {
                        let c = get_char_property(prev_char);
                        if c == CharClassification::Other {
                            affinity = Some(CursorAffinity::Backward)
                        } else if matches!(
                            c,
                            CharClassification::Lf
                                | CharClassification::Cr
                                | CharClassification::Space
                        ) {
                            affinity = Some(CursorAffinity::Forward)
                        }
                    };
                    if affinity.is_none() {
                        if let Some(next_char) = next_char {
                            let c = get_char_property(next_char);
                            if c == CharClassification::Other {
                                affinity = Some(CursorAffinity::Forward)
                            } else if matches!(
                                c,
                                CharClassification::Lf
                                    | CharClassification::Cr
                                    | CharClassification::Space
                            ) {
                                affinity = Some(CursorAffinity::Backward)
                            }
                        }
                    }

                    let (_, col) = b.offset_to_line_col(interval.start);
                    (col, affinity)
                });
                let text = match &inlay_hint.label {
                    InlayHintLabel::String(label) => label.to_string(),
                    InlayHintLabel::LabelParts(parts) => {
                        parts.iter().map(|p| &p.value).join("")
                    }
                };
                PhantomText {
                    kind: PhantomTextKind::InlayHint,
                    col,
                    text,
                    affinity,
                    fg: Some(config.color(LapceColor::INLAY_HINT_FOREGROUND)),
                    // font_family: Some(config.editor.inlay_hint_font_family()),
                    font_size: Some(config.editor.inlay_hint_font_size()),
                    bg: Some(config.color(LapceColor::INLAY_HINT_BACKGROUND)),
                    under_line: None,
                }
            });
        // You're quite unlikely to have more than six hints on a single line
        // this later has the diagnostics added onto it, but that's still likely to be below six
        // overall.
        let mut text: SmallVec<[PhantomText; 6]> = hints.collect();

        // If error lens is enabled, and the diagnostics field is filled, then get the diagnostics
        // that end on this line which have a severity worse than HINT and convert them into
        // PhantomText instances

        let mut diag_text: SmallVec<[PhantomText; 6]> =
            self.buffer.with_untracked(|buffer| {
                config
                    .editor
                    .enable_error_lens
                    .then_some(())
                    .map(|_| self.diagnostics.diagnostics.get_untracked())
                    .map(|diags| {
                        let offsets = offsets_of_line(buffer, line);
                        diags
                            .on_line(&offsets)
                            .filter_map(|diagnostic| {
                                let diag = &diagnostic.diagnostic;
                                if offsets.contains(&diagnostic.last_offset()?)
                                    && diag.severity < Some(DiagnosticSeverity::HINT)
                                {
                                    let fg = {
                                        let severity = diag
                                            .severity
                                            .unwrap_or(DiagnosticSeverity::WARNING);
                                        let theme_prop = if severity
                                            == DiagnosticSeverity::ERROR
                                        {
                                            LapceColor::ERROR_LENS_ERROR_FOREGROUND
                                        } else if severity
                                            == DiagnosticSeverity::WARNING
                                        {
                                            LapceColor::ERROR_LENS_WARNING_FOREGROUND
                                        } else {
                                            // information + hint (if we keep that) + things without a severity
                                            LapceColor::ERROR_LENS_OTHER_FOREGROUND
                                        };

                                        config.color(theme_prop)
                                    };

                                    let text =
                                        if config.editor.only_render_error_styling {
                                            "".to_string()
                                        } else if config.editor.error_lens_multiline
                                        {
                                            format!("    {}", diag.message)
                                        } else {
                                            format!(
                                                "    {}",
                                                diag.message.lines().join(" ")
                                            )
                                        };
                                    Some(PhantomText {
                                        kind: PhantomTextKind::Diagnostic,
                                        col: end_offset - start_offset,
                                        affinity: Some(CursorAffinity::Backward),
                                        text,
                                        fg: Some(fg),
                                        font_size: Some(
                                            config.editor.error_lens_font_size(),
                                        ),
                                        bg: None,
                                        under_line: None,
                                    })
                                } else {
                                    None
                                }
                            })
                            .collect::<SmallVec<[PhantomText; 6]>>()
                    })
                    .unwrap_or_default()
            });

        text.append(&mut diag_text);

        let (completion_line, completion_col) = self.completion_pos.get_untracked();
        let completion_text = config
            .editor
            .enable_completion_lens
            .then_some(())
            .and(self.completion_lens.get_untracked())
            // TODO: We're probably missing on various useful completion things to include here!
            .filter(|_| line == completion_line)
            .map(|completion| PhantomText {
                kind: PhantomTextKind::Completion,
                col: completion_col,
                text: completion.clone(),
                fg: Some(config.color(LapceColor::COMPLETION_LENS_FOREGROUND)),
                font_size: Some(config.editor.completion_lens_font_size()),
                affinity: Some(CursorAffinity::Backward),
                // font_family: Some(config.editor.completion_lens_font_family()),
                bg: None,
                under_line: None,
                // TODO: italics?
            });
        if let Some(completion_text) = completion_text {
            text.push(completion_text);
        }

        // TODO: don't display completion lens and inline completion at the same time
        // and/or merge them so that they can be shifted between like multiple inline completions
        // can
        let (inline_completion_line, inline_completion_col) =
            self.inline_completion_pos.get_untracked();
        let inline_completion_text = config
            .editor
            .enable_inline_completion
            .then_some(())
            .and(self.inline_completion.get_untracked())
            .filter(|_| line == inline_completion_line)
            .map(|completion| PhantomText {
                kind: PhantomTextKind::Completion,
                col: inline_completion_col,
                text: completion.clone(),
                affinity: Some(CursorAffinity::Backward),
                fg: Some(config.color(LapceColor::COMPLETION_LENS_FOREGROUND)),
                font_size: Some(config.editor.completion_lens_font_size()),
                // font_family: Some(config.editor.completion_lens_font_family()),
                bg: None,
                under_line: None,
                // TODO: italics?
            });
        if let Some(inline_completion_text) = inline_completion_text {
            text.push(inline_completion_text);
        }

        if let Some(preedit) = self
            .preedit_phantom(Some(config.color(LapceColor::EDITOR_FOREGROUND)), line)
        {
            text.push(preedit)
        }

        text.sort_by(|a, b| {
            if a.col == b.col {
                a.kind.cmp(&b.kind)
            } else {
                a.col.cmp(&b.col)
            }
        });

        PhantomTextLine { text }
    }

    fn has_multiline_phantom(&self, _: EditorId, _: &EditorStyle) -> bool {
        // TODO: actually check
        true
    }
}
impl CommonAction for Doc {
    fn exec_motion_mode(
        &self,
        _ed: &Editor,
        cursor: &mut Cursor,
        motion_mode: MotionMode,
        range: Range<usize>,
        is_vertical: bool,
        register: &mut Register,
    ) {
        let copies = matches!(motion_mode, MotionMode::Yank { .. });
        // A delete places the cursor itself.
        let places = matches!(motion_mode, MotionMode::Delete { .. });
        let run = move |buffer: &mut Buffer| {
            let deltas = Action::execute_motion_mode(
                cursor,
                buffer,
                motion_mode,
                range,
                is_vertical,
                register,
            );
            if !places {
                for (_, delta, _) in &deltas {
                    cursor.apply_delta(delta);
                    cursor.horiz = None;
                }
            }
            deltas
        };
        let deltas = if copies {
            self.loaded_buffer(run)
        } else {
            self.edit_buffer(run)
        };
        if let Some(deltas) = deltas.filter(|deltas| !deltas.is_empty()) {
            self.apply_deltas(&deltas);
        }
    }

    fn do_edit(
        &self,
        _ed: &Editor,
        cursor: &mut Cursor,
        cmd: &EditCommand,
        modal: bool,
        register: &mut Register,
        smart_tab: bool,
    ) -> bool {
        let deltas = Doc::do_edit(self, cursor, cmd, modal, register, smart_tab);
        !deltas.is_empty()
    }
}

#[derive(Clone)]
pub struct DocStyling {
    config: ReadSignal<Arc<LapceConfig>>,
    doc: Rc<Doc>,
}
impl DocStyling {
    fn apply_colorization(
        &self,
        edid: EditorId,
        style: &EditorStyle,
        line: usize,
        attrs: &Attrs,
        attrs_list: &mut AttrsList,
    ) {
        let config = self.config.get_untracked();
        let phantom_text = self.doc.phantom_text(edid, style, line);
        let origin = self.doc.origin_of(line);
        let (doc, line) = match &origin {
            Some((doc, line)) => (doc, *line),
            None => (&self.doc, line),
        };
        if let Some(bracket_styles) = doc.parser.borrow().bracket_pos.get(&line) {
            for bracket_style in bracket_styles.iter() {
                if let Some(fg_color) = bracket_style.style.fg_color.as_ref() {
                    if let Some(fg_color) = config.style_color(fg_color) {
                        let start = phantom_text.col_at(bracket_style.start);
                        let end = phantom_text.col_at(bracket_style.end);
                        attrs_list
                            .add_span(start..end, attrs.clone().color(fg_color));
                    }
                }
            }
        }
    }
}
impl Styling for DocStyling {
    fn id(&self) -> u64 {
        self.config.with_untracked(|config| config.id)
    }

    fn font_size(&self, _: EditorId, _line: usize) -> usize {
        self.config
            .with_untracked(|config| config.editor.font_size())
    }

    fn line_height(&self, _: EditorId, _line: usize) -> f32 {
        self.config
            .with_untracked(|config| config.editor.line_height()) as f32
    }

    fn font_family(
        &self,
        _: EditorId,
        _line: usize,
    ) -> std::borrow::Cow<'_, [floem::text::FamilyOwned]> {
        // TODO: cache this
        Cow::Owned(self.config.with_untracked(|config| {
            FamilyOwned::parse_list(&config.editor.font_family).collect()
        }))
    }

    fn weight(&self, _: EditorId, _line: usize) -> floem::text::FontWeight {
        floem::text::FontWeight::NORMAL
    }

    fn italic_style(&self, _: EditorId, _line: usize) -> floem::text::FontStyle {
        floem::text::FontStyle::Normal
    }

    fn font_width(&self, _: EditorId, _line: usize) -> floem::text::FontWidth {
        floem::text::FontWidth::NORMAL
    }

    fn indent_line(&self, _: EditorId, line: usize, line_content: &str) -> usize {
        if line_content.trim().is_empty() {
            let text = self.doc.rope_text();
            let offset = text.offset_of_line(line);
            let parses = self.doc.parses.borrow();
            let parent = self.doc.syntax.with_untracked(|syntax| {
                let parent = |syntax: &Syntax, offset| {
                    Some(vec![syntax.parent_offset(offset)?])
                };
                parses.ask_tree(syntax, self.doc.rev(), offset, parent)
            });
            if let Some(parent) = parent {
                return text.line_of_offset(parent[0]);
            }
        }

        line
    }

    fn tab_width(&self, _: EditorId, _line: usize) -> usize {
        self.config.with_untracked(|config| config.editor.tab_width)
    }

    fn atomic_soft_tabs(&self, _: EditorId, _line: usize) -> bool {
        self.config
            .with_untracked(|config| config.editor.atomic_soft_tabs)
    }

    fn apply_attr_styles(
        &self,
        edid: EditorId,
        style: &EditorStyle,
        line: usize,
        default: Attrs,
        attrs_list: &mut AttrsList,
    ) {
        #[cfg(feature = "test-support")]
        crate::test_support::count_a_line_laid_out();
        let config = self.doc.common.config.get_untracked();

        self.apply_colorization(edid, style, line, &default, attrs_list);

        let phantom_text = self.doc.phantom_text(edid, style, line);
        // A style that changes how wide a letter is, such as bold, has to be in the key of a line
        // in diff_counts.rs too, and in the widest letter there: a diff keeps the number of a
        // line's rows over a change of styles.
        for line_style in self.doc.line_style(line).iter() {
            if let Some(fg_color) = line_style.style.fg_color.as_ref() {
                if let Some(fg_color) = config.style_color(fg_color) {
                    let start = phantom_text.col_at(line_style.start);
                    let end = phantom_text.col_at(line_style.end);
                    attrs_list.add_span(start..end, default.clone().color(fg_color));
                }
            }
        }
    }

    fn apply_layout_styles(
        &self,
        edid: EditorId,
        style: &EditorStyle,
        line: usize,
        layout_line: &mut TextLayoutLine,
    ) {
        let doc = &self.doc;
        let config = doc.common.config.get_untracked();

        layout_line.extra_style.clear();
        let layout = &layout_line.text;

        let phantom_text = doc.phantom_text(edid, style, line);

        let phantom_styles = phantom_text
            .offset_size_iter()
            .filter(move |(_, _, _, p)| p.bg.is_some() || p.under_line.is_some())
            .flat_map(move |(col_shift, size, col, phantom)| {
                let start = col + col_shift;
                let end = start + size;

                extra_styles_for_range(
                    layout,
                    start,
                    end,
                    phantom.bg,
                    phantom.under_line,
                    None,
                )
            });
        layout_line.extra_style.extend(phantom_styles);

        let origin = doc.origin_of(line);
        let (doc, line) = match &origin {
            Some((doc, line)) => (doc, *line),
            None => (doc, line),
        };
        let on_line: Vec<_> = doc.buffer.with_untracked(|buffer| {
            let offsets = offsets_of_line(buffer, line);
            let of_line = |diagnostic: &EditorDiagnostic| {
                let (start, end) = diagnostic.range?;
                let (start, end) = underlined(buffer, line, start, end);
                let col = |offset: usize| offset.saturating_sub(offsets.start);
                Some((col(start), col(end), diagnostic.diagnostic.severity))
            };
            doc.diagnostics.diagnostics.with_untracked(|all| {
                all.on_line(&offsets).filter_map(of_line).collect()
            })
        });

        let mut max_severity: Option<DiagnosticSeverity> = None;
        for (start, end, severity) in on_line {
            if severity < Some(DiagnosticSeverity::HINT) {
                let start = phantom_text.col_after(start, true);
                let end = phantom_text.col_after(end, false);

                match (severity, max_severity) {
                    (Some(severity), Some(max)) => {
                        if severity < max {
                            max_severity = Some(severity);
                        }
                    }
                    (Some(severity), None) => {
                        max_severity = Some(severity);
                    }
                    _ => {}
                }

                let color_name = match severity {
                    Some(DiagnosticSeverity::ERROR) => LapceColor::LAPCE_ERROR,
                    _ => LapceColor::LAPCE_WARN,
                };
                let color = config.color(color_name);
                let styles = extra_styles_for_range(
                    layout,
                    start,
                    end,
                    None,
                    None,
                    Some(color),
                );
                layout_line.extra_style.extend(styles);
            }
        }

        // Add the styling for the diagnostic severity, if applicable
        if let Some(max_severity) = max_severity {
            let theme_prop = if max_severity == DiagnosticSeverity::ERROR {
                LapceColor::ERROR_LENS_ERROR_BACKGROUND
            } else if max_severity == DiagnosticSeverity::WARNING {
                LapceColor::ERROR_LENS_WARNING_BACKGROUND
            } else {
                LapceColor::ERROR_LENS_OTHER_BACKGROUND
            };

            let size = layout.size();
            let x1 = if !config.editor.error_lens_end_of_line {
                let error_end_x = size.width;
                Some(error_end_x.max(size.width))
            } else {
                None
            };

            // TODO(minor): Should we show the background only on wrapped lines that have the
            // diagnostic actually on that line?
            // That would make it more obvious where it is from and matches other editors.
            layout_line.extra_style.push(LineExtraStyle {
                x: 0.0,
                y: 0.0,
                width: x1,
                height: size.height,
                bg_color: Some(config.color(theme_prop)),
                under_line: None,
                wave_line: None,
            });
        }
    }

    fn paint_caret(&self, edid: EditorId, _line: usize) -> bool {
        let Some(e_data) = self.doc.editor_data(edid) else {
            return true;
        };

        // If the find is active, then we don't want to paint the caret
        !e_data.find_focus.get_untracked() && !e_data.has_a_block_caret()
    }
}

impl std::fmt::Debug for Doc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&format!("Document {:?}", self.buffer_id))
    }
}

/// How many bytes to each side of the caret are searched for its brackets where there is no parse.
const BRACKETS_WITHIN: usize = 100_000;

/// Whether the offsets in the tree are those of the text at `rev`. After an edit they are of an
/// older one until the parse is done.
fn has_tree_of(syntax: &Syntax, rev: u64) -> bool {
    syntax.layers.is_some() && !syntax.text.is_empty() && syntax.rev == rev
}

/// Get the previous unmatched character `c` from the `offset` using `syntax` if applicable
fn syntax_prev_unmatched(
    buffer: &Buffer,
    syntax: &Syntax,
    c: char,
    offset: usize,
) -> Option<usize> {
    if has_tree_of(syntax, buffer.rev()) {
        syntax.find_tag(offset, true, &CharBuffer::new(c))
    } else {
        WordCursor::new(buffer.text(), offset).previous_unmatched(c)
    }
}

fn should_blink(
    focus: RwSignal<Focus>,
    keyboard_focus: RwSignal<Option<FocusedField>>,
) -> impl Fn() -> bool {
    move || {
        let Some(focus) = focus.try_get_untracked() else {
            return false;
        };
        if matches!(
            focus,
            Focus::Workbench
                | Focus::Palette
                | Focus::Panel(PanelKind::Plugin)
                | Focus::Panel(PanelKind::Search)
                | Focus::Panel(PanelKind::SourceControl)
        ) {
            return true;
        }

        if keyboard_focus.with_untracked(|field| field.is_some()) {
            return true;
        }
        false
    }
}

fn extra_styles_for_range(
    text_layout: &TextLayout,
    start: usize,
    end: usize,
    bg_color: Option<Color>,
    under_line: Option<Color>,
    wave_line: Option<Color>,
) -> impl Iterator<Item = LineExtraStyle> + '_ {
    let mut styles = Vec::new();
    let selection = text_layout.selection_from_byte_range(start, end);
    text_layout.selection_geometry_with(&selection, |x0, y0, x1, y1| {
        let width = x1 - x0;
        if width == 0.0 {
            return;
        }
        let mid = (y0 + y1) / 2.0;
        let (y, height) = (0..text_layout.visual_line_count())
            .filter_map(|n| text_layout.visual_line_metrics(n))
            .find(|m| (m.top as f64) <= mid && mid < m.bottom as f64)
            .map(|m| {
                (
                    (m.baseline - m.ascent) as f64,
                    (m.ascent + m.descent) as f64,
                )
            })
            .unwrap_or((y0, y1 - y0));
        styles.push(LineExtraStyle {
            x: x0,
            y,
            width: Some(width),
            height,
            bg_color,
            under_line,
            wave_line,
        });
    });
    styles.into_iter()
}

fn move_selection(selection: &mut Selection, new_offset: impl Fn(usize) -> usize) {
    let Some(last) = selection.last_inserted().cloned() else {
        return;
    };
    let others = selection.regions().iter().filter(|region| **region != last);
    let mut moved = Selection::new();
    // The region added last is the main one.
    for region in others.chain([&last]) {
        moved.add_region(SelRegion::new(
            new_offset(region.start),
            new_offset(region.end),
            region.affinity,
            region.horiz.clone(),
        ));
    }
    *selection = moved;
}

fn move_cursor(cursor: &mut Cursor, new_offset: impl Fn(usize) -> usize) {
    let move_selection =
        |selection: &mut Selection| move_selection(selection, &new_offset);
    match &mut cursor.mode {
        CursorMode::Normal { offset, .. } => *offset = new_offset(*offset),
        CursorMode::Visual { start, end, .. } => {
            *start = new_offset(*start);
            *end = new_offset(*end);
        }
        CursorMode::Insert(selection) => move_selection(selection),
    }
    cursor
        .history_selections
        .iter_mut()
        .for_each(move_selection);
}

/// Holds the cursor's offsets, those of its earlier selections too, within `text`.
pub fn hold_within(cursor: &mut Cursor, text: &Rope) {
    move_cursor(cursor, |offset| offset_within(text, offset));
}

/// `offset`, or the end of `text` past it, at the start of a character. A `\r\n` counts as one.
pub fn offset_within(text: &Rope, offset: usize) -> usize {
    let offset = text
        .at_or_prev_codepoint_boundary(offset.min(text.len()))
        .unwrap_or(0);
    let is_in_break = offset > 0
        && offset < text.len()
        && text.byte_at(offset - 1) == b'\r'
        && text.byte_at(offset) == b'\n';
    offset - usize::from(is_in_break)
}

/// Whether `delta` leaves nothing of the text before it.
pub fn replaces_all(delta: &RopeDelta) -> bool {
    !delta
        .els
        .iter()
        .any(|el| matches!(el, DeltaElement::Copy(..)))
}

/// An edit as all that stands in the text goes along with it.
struct Change<'a> {
    before: &'a Rope,
    delta: Cow<'a, RopeDelta>,
    old_text: &'a Rope,
    /// The new text, if the delta is from a comparison of the two: nobody has typed just that.
    compared: Option<Rope>,
    /// Where the old text's end was replaced, and how far what stood there can go.
    end: Option<(usize, usize)>,
}

impl<'a> Change<'a> {
    fn new(
        (before, delta, inval): &'a (Rope, RopeDelta, InvalLines),
        is_reload: bool,
    ) -> Self {
        let is_swap = replaces_all(delta);
        let delta = if is_swap {
            Cow::Owned(line_delta(before, &delta.apply(before)))
        } else {
            Cow::Borrowed(delta)
        };
        let compared = (is_reload || is_swap).then(|| delta.apply(before));
        let end = compared
            .as_ref()
            .and_then(|after| replaced_end(before, &delta, after));
        Self {
            before,
            delta,
            old_text: &inval.old_text,
            compared,
            end,
        }
    }

    fn from_edits(deltas: &'a [(Rope, RopeDelta, InvalLines)]) -> Vec<Self> {
        deltas.iter().map(|delta| Self::new(delta, false)).collect()
    }

    /// Where the text at `offset` is now. `after`: whether an offset where text is put in goes
    /// behind it.
    fn new_offset(&self, offset: usize, after: bool) -> usize {
        let to = Transformer::new(&self.delta).transform(offset, after);
        let to = match self.end {
            Some((from, furthest)) if offset >= from => to.min(furthest),
            _ => to,
        };
        match &self.compared {
            Some(text) => offset_within(text, to),
            None => to,
        }
    }
}

/// If `delta` puts text in at the end of `before`, where that begins in `before`, and the end of
/// the line it begins on in the new text. What stood on a last line without a break stays with the
/// first of the lines there now, and does not go to the last.
fn replaced_end(
    before: &Rope,
    delta: &RopeDelta,
    after: &Rope,
) -> Option<(usize, usize)> {
    if !matches!(delta.els.last(), Some(DeltaElement::Insert(_))) {
        return None;
    }
    if before.is_empty() {
        return Some((0, 0));
    }
    if before.line_content(before.last_line()).is_empty() {
        return None;
    }
    let (mut from, mut to) = (0, 0);
    let mut len = 0;
    for el in &delta.els {
        match el {
            DeltaElement::Copy(start, end) => {
                len += end - start;
                (from, to) = (*end, len);
            }
            DeltaElement::Insert(text) => len += text.len(),
        }
    }
    Some((from, after.line_end_offset(after.line_of_offset(to), true)))
}

#[cfg(test)]
mod tests {
    use floem::{
        peniko::Color,
        text::{
            Affinity, Attrs, AttrsList, FONT_CONTEXT, FamilyOwned, LineHeightValue,
            TextLayout,
        },
    };

    use floem_rope::{Rope, RopeDelta};
    use lapce_core::{
        buffer::InvalLines,
        cursor::{Cursor, CursorAffinity, CursorMode},
        mode::VisualMode,
        selection::Selection,
    };

    use super::{Change, extra_styles_for_range, move_cursor, offset_within};

    // DejaVu Sans Mono: 2048 units per em, ascent 1901 and descent 483. At 20 px the
    // glyphs reach 18.56 above the baseline and 4.72 below it; a 30 px line adds 3.36
    // of leading above them.
    const DEJAVU_SANS_MONO: &[u8] =
        include_bytes!("../../extra/fonts/DejaVu/DejaVuSansMono.ttf");
    const ASCENT: f64 = 1901.0 * 20.0 / 2048.0;
    const DESCENT: f64 = 483.0 * 20.0 / 2048.0;

    fn layout(text: &str) -> TextLayout {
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
    fn a_name_on_the_disk_has_its_number_before_its_end() {
        for (name, file) in [
            ("a.rs (2)", "a (2).rs"),
            ("a.tar.gz (12)", "a.tar (12).gz"),
            ("Makefile (2)", "Makefile (2)"),
            ("a.rs", "a.rs"),
        ] {
            assert_eq!(super::numbered_file(name), file);
        }
    }

    #[test]
    fn a_line_extra_style_spans_the_glyphs_from_ascent_to_descent() {
        let layout = layout("let x = 1;");
        let baseline = layout.cursor_point(0, Affinity::Downstream).y;
        let styles: Vec<_> =
            extra_styles_for_range(&layout, 4, 5, Some(Color::BLACK), None, None)
                .collect();
        assert_eq!(styles.len(), 1, "one line");
        let (top, bottom) = (styles[0].y, styles[0].y + styles[0].height);
        assert!(
            (top - (baseline - ASCENT)).abs() <= 0.5
                && (bottom - (baseline + DESCENT)).abs() <= 0.5,
            "the style spans {top} to {bottom} about the baseline {baseline}"
        );
    }

    /// Where offsets of `before` go when `after` takes its place whole.
    fn moved(before: &str, after: &str, offsets: &[usize]) -> Vec<usize> {
        let before = Rope::from(before);
        let swap =
            RopeDelta::simple_edit(0..before.len(), after.into(), before.len());
        let inval = InvalLines {
            start_line: 0,
            inval_count: 0,
            new_count: 0,
            old_text: before.clone(),
        };
        let edit = (before, swap, inval);
        let change = Change::new(&edit, false);
        assert_eq!(String::from(change.delta.apply(&edit.0)), after);
        let place = |&offset| change.new_offset(offset, true);
        offsets.iter().map(place).collect()
    }

    #[test]
    fn a_swapped_text_keeps_what_stands_on_its_lines() {
        assert_eq!(moved("a\u{e9}b", "a\u{e8}b", &[0, 1, 3, 4]), [0, 3, 3, 4]);
        assert_eq!(moved("abc def", "wxyz def", &[3, 7]), [4, 8]);
        let before = "a\nb\n}\nheld line\n}\nc\n";
        let held = before.find("held").unwrap();
        let after = "new\na\nb\n}\nnew\nheld line\n}\nC\n";
        let now = after.find("held").unwrap();
        assert_eq!(moved(before, after, &[held, held + 5]), [now, now + 5]);
    }

    #[test]
    fn nothing_goes_between_the_two_letters_of_a_break() {
        let (unix, windows) = ("one\ntwo\n", "one\r\ntwo\r\n");
        assert_eq!(moved(unix, windows, &[3, 4, 7, 8]), [3, 5, 8, 10]);
        assert_eq!(moved(windows, unix, &[3, 5, 8, 10]), [3, 4, 7, 8]);
        assert_eq!(offset_within(&windows.into(), 4), 3);
    }

    #[test]
    fn what_stands_on_a_last_line_without_a_break_stays_on_its_line() {
        // Select All and a letter, then the undo of it.
        assert_eq!(moved("q", "alpha\nbeta\n", &[0, 1]), [5, 5]);
        assert_eq!(moved("a\nlast", "a\nother\nc\nd", &[1, 4, 6]), [1, 7, 7]);
        assert_eq!(moved("a\nlast", "a\nlast\nc\nd", &[2, 6]), [2, 6]);
        assert_eq!(moved("a\nlast", "a\nnew\nlast", &[2, 6]), [6, 10]);
        // Select All and Delete, then the undo of it.
        assert_eq!(moved("", "alpha\nbeta", &[0]), [0]);
        assert_eq!(moved("alpha\nbeta", "", &[0, 7]), [0, 0]);
    }

    #[test]
    fn the_cursors_of_modal_editing_move_too() {
        let mut cursor = Cursor::new(
            CursorMode::Normal {
                offset: 9,
                affinity: CursorAffinity::Backward,
            },
            None,
            None,
        );
        move_cursor(&mut cursor, |offset| offset - 5);
        assert_eq!(cursor.offset(), 4);
        cursor.mode = CursorMode::Visual {
            start: 9,
            end: 7,
            mode: VisualMode::Normal,
            affinity: CursorAffinity::Backward,
        };
        move_cursor(&mut cursor, |offset| offset - 5);
        assert!(matches!(
            cursor.mode,
            CursorMode::Visual {
                start: 4,
                end: 2,
                ..
            }
        ));
    }

    #[test]
    fn the_selections_a_cursor_had_before_move_with_it() {
        let caret = |offset| Selection::caret(offset, CursorAffinity::Backward);
        let mut cursor = Cursor::new(CursorMode::Insert(caret(9)), None, None);
        cursor.history_selections.push(caret(8));
        move_cursor(&mut cursor, |offset| offset - 5);
        assert_eq!(cursor.mode, CursorMode::Insert(caret(4)));
        assert_eq!(cursor.history_selections, [caret(3)]);
    }
}
