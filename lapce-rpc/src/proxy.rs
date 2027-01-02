use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use crossbeam_channel::{Receiver, Sender};
use floem_rope::RopeDelta;
use indexmap::IndexMap;
use lsp_types::{
    CallHierarchyIncomingCall, CallHierarchyItem, CodeAction, CodeActionResponse,
    CodeLens, CompletionItem, Diagnostic, DocumentHighlight, DocumentSymbolResponse,
    FoldingRange, GotoDefinitionResponse, Hover, InlayHint,
    InlineCompletionResponse, InlineCompletionTriggerKind, Location, Position,
    PrepareRenameResponse, SelectionRange, SymbolInformation, TextDocumentItem,
    TextEdit, WorkspaceEdit,
    request::{GotoImplementationResponse, GotoTypeDefinitionResponse},
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use strum_macros::IntoStaticStr;

use super::plugin::VoltID;
use crate::{
    RequestId, RpcError, RpcMessage,
    buffer::BufferId,
    clean_up::{AppHas, CanGo, CleanedUp, ToGo, WhatCanGo},
    dap_types::{self, DapId, RunDebugConfig, SourceBreakpoint, ThreadId},
    disk::{DiskStamp, Overwrite},
    file::{FileNodeItem, PathObject},
    file_line::FileLine,
    github::{GithubError, GithubRepository, OpenPullRequests},
    plugin::{PluginId, VoltInfo, VoltMetadata},
    source_control::{
        FileDiff, MadeWorktree, NewWorktree, NotMade, OldText, PlaceOfWorktree,
        Reference, ReviewBase, ReviewText, WorkFiles, WorkId, WorktreeOf,
    },
    style::SemanticStyles,
    terminal::{InFront, PasteAnswer, TermId, TerminalProfile, TerminalProgram},
};

#[allow(clippy::large_enum_variant)]
pub enum ProxyRpc {
    Request(RequestId, ProxyRequest),
    Notification(ProxyNotification),
    Shutdown,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum ProxyStatus {
    Connecting,
    Connected,
    Disconnected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchMatch {
    pub line: usize,
    /// Where the match starts in `line_content`, in bytes, and where it ends.
    pub start: usize,
    pub end: usize,
    /// The line, or the part around the match of a long one.
    pub line_content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum PathRequest {
    Home,
    Path(PathBuf),
}

#[derive(Debug, Clone, Serialize, Deserialize, IntoStaticStr)]
#[serde(rename_all = "snake_case")]
#[serde(tag = "method", content = "params")]
pub enum ProxyRequest {
    NewBuffer {
        buffer_id: BufferId,
        path: PathBuf,
    },
    /// The text of the file at `path` in the commit `version`: [`HEAD`](crate::source_control::HEAD) or
    /// an id. Or [`INDEX`](crate::source_control::INDEX) for that of git's index.
    BufferHead {
        path: PathBuf,
        version: String,
    },
    /// Both texts of a file in a review, as they are at once with their ids.
    ReviewTexts {
        /// The file in the base, with the version that `BufferHead` takes.
        old: Option<(PathBuf, String)>,
        /// The file now, and whether that is in git's index alone.
        new: Option<(PathBuf, bool)>,
    },
    GlobalSearch {
        pattern: String,
        case_sensitive: bool,
        whole_word: bool,
        is_regex: bool,
    },
    CompletionResolve {
        plugin_id: PluginId,
        completion_item: Box<CompletionItem>,
    },
    CodeActionResolve {
        plugin_id: PluginId,
        action_item: Box<CodeAction>,
    },
    GetHover {
        request_id: usize,
        path: PathBuf,
        position: Position,
    },
    GetSignature {
        buffer_id: BufferId,
        position: Position,
    },
    GetSelectionRange {
        path: PathBuf,
        positions: Vec<Position>,
    },
    GitCommit {
        message: String,
        diffs: Vec<FileDiff>,
    },
    GitGetRemoteFileUrl {
        file: PathBuf,
        /// The commit of the link, as in `BufferHead`.
        version: String,
    },
    GitReferences {},
    /// Where a worktree of `of` would be. `folder` is the setting, empty for the usual place.
    PlaceWorktree {
        of: WorktreeOf,
        folder: String,
    },
    /// Asks GitHub for some of all that are open, those after `after`.
    OpenPullRequests {
        repository: GithubRepository,
        after: Option<String>,
    },
    /// Has git make a worktree of `of`. The answer comes once git has ended.
    MakeWorktree {
        of: WorktreeOf,
        new: NewWorktree,
    },
    /// Asks for a piece of work as it is now, with its files and their texts only if it `has_files`.
    WorkFiles {
        id: WorkId,
        has_files: bool,
    },
    /// Asks what of the work that is done can be deleted, by what git and the disk have now.
    WhatCanGo {
        of: WhatCanGo,
    },
    /// Deletes these, by the answers of [`Self::WhatCanGo`] that a person was shown. It is answered
    /// once that has begun, and [`crate::core::CoreNotification::CleanedUp`] tells how it goes on.
    CleanUp {
        of: WhatCanGo,
        to_go: Vec<ToGo>,
    },
    /// Makes all again that one of them has deleted.
    UndoCleanUp {
        number: u64,
    },
    /// Ends the undo: what git had left out goes to the trash.
    CloseCleanUp {
        number: u64,
    },
    /// Asks for those that are not closed. What was not brought to an end is, by then.
    CleanUps {},
    /// Whether the worktree is deleted just now, so that nobody is to open it.
    IsBeingCleanedUp {
        folder: PathBuf,
    },
    /// The program that a terminal's keys go to.
    TerminalInFront {
        term_id: TermId,
    },
    /// Pastes `text`, if `program` is still in front as it is written. A text that has a control
    /// character is refused, so no byte that ends a line is written, and a shell that reads UTF-8
    /// never carries the text out.
    ///
    /// The program can end before it has read all of it, and three take the rest for something else
    /// then:
    ///
    /// - A shell in vi mode that does not know the marks of a paste takes the first letters as
    ///   commands, which can run a line of its history again. So have `text` begin with a letter
    ///   that starts to type in vi's command mode, such as R.
    /// - A program that takes single keys takes the first letters as answers.
    /// - A shell that does not read UTF-8 takes letters beyond ASCII as commands, and a bash can run
    ///   what is in backticks then.
    TerminalPaste {
        term_id: TermId,
        program: TerminalProgram,
        text: String,
    },
    GetReferences {
        path: PathBuf,
        position: Position,
    },
    GotoImplementation {
        path: PathBuf,
        position: Position,
    },
    GetDefinition {
        request_id: usize,
        path: PathBuf,
        position: Position,
    },
    ShowCallHierarchy {
        path: PathBuf,
        position: Position,
    },
    CallHierarchyIncoming {
        path: PathBuf,
        call_hierarchy_item: CallHierarchyItem,
    },
    GetTypeDefinition {
        request_id: usize,
        path: PathBuf,
        position: Position,
    },
    GetInlayHints {
        path: PathBuf,
    },
    GetInlineCompletions {
        path: PathBuf,
        position: Position,
        trigger_kind: InlineCompletionTriggerKind,
    },
    GetSemanticTokens {
        path: PathBuf,
    },
    LspFoldingRange {
        path: PathBuf,
    },
    PrepareRename {
        path: PathBuf,
        position: Position,
    },
    Rename {
        path: PathBuf,
        position: Position,
        new_name: String,
    },
    GetCodeActions {
        path: PathBuf,
        position: Position,
        diagnostics: Vec<Diagnostic>,
    },
    GetCodeLens {
        path: PathBuf,
    },
    GetCodeLensResolve {
        code_lens: CodeLens,
        path: PathBuf,
    },
    GetDocumentSymbols {
        path: PathBuf,
    },
    GetWorkspaceSymbols {
        /// The search query
        query: String,
    },
    GetDocumentFormatting {
        path: PathBuf,
    },
    GetOpenFilesContent {},
    GetFiles {
        path: String,
    },
    ReadDir {
        path: PathRequest,
    },
    Save {
        rev: u64,
        path: PathBuf,
        /// Whether to create the parent directories if they do not exist.
        create_parents: bool,
        /// Whether no user asked for it. It writes no file that another program has deleted, and
        /// fails with [`RpcError::FILE_DELETED`] then.
        #[serde(default)]
        autosave: bool,
        /// The file is not written over anything else. [`ProxyResponse::SaveRefused`] says what is
        /// there.
        #[serde(default)]
        over: Overwrite,
    },
    /// Whether a save could write over what is on disk now. An app that formats as it saves asks
    /// first, so that a save that is refused leaves the text as it was.
    CheckSave {
        path: PathBuf,
        over: Overwrite,
    },
    /// The file's text as it is on disk now.
    ReadDiskText {
        path: PathBuf,
    },
    SaveBufferAs {
        buffer_id: BufferId,
        path: PathBuf,
        rev: u64,
        content: String,
        /// Whether to create the parent directories if they do not exist.
        create_parents: bool,
    },
    CreateFile {
        path: PathBuf,
    },
    CreateDirectory {
        path: PathBuf,
    },
    TrashPath {
        path: PathBuf,
    },
    DuplicatePath {
        existing_path: PathBuf,
        new_path: PathBuf,
    },
    RenamePath {
        from: PathBuf,
        to: PathBuf,
    },
    TestCreateAtPath {
        path: PathBuf,
    },
    DapVariable {
        dap_id: DapId,
        reference: usize,
    },
    DapGetScopes {
        dap_id: DapId,
        frame_id: usize,
    },
    ReferencesResolve {
        items: Vec<Location>,
    },
    GetDocumentHighlights {
        path: PathBuf,
        position: Position,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(tag = "method", content = "params")]
pub enum ProxyNotification {
    Initialize {
        workspace: Option<PathBuf>,
        disabled_volts: Vec<VoltID>,
        /// Paths to extra plugins that should be loaded
        extra_plugin_paths: Vec<PathBuf>,
        plugin_configurations: HashMap<String, HashMap<String, serde_json::Value>>,
        window_id: usize,
        tab_id: usize,
    },
    OpenFileChanged {
        path: PathBuf,
    },
    OpenPaths {
        paths: Vec<PathObject>,
    },
    Shutdown {},
    Completion {
        request_id: usize,
        path: PathBuf,
        input: String,
        position: Position,
    },
    SignatureHelp {
        request_id: usize,
        path: PathBuf,
        position: Position,
    },
    Update {
        path: PathBuf,
        delta: RopeDelta,
        rev: u64,
    },
    /// The text of an open file is the disk's, which another program has written.
    TookDiskText {
        path: PathBuf,
    },
    /// The text of an open file comes from what `on_disk` stands for.
    TextComesFrom {
        path: PathBuf,
        on_disk: DiskStamp,
    },
    /// No tab shows the file at `path` any more.
    CloseBuffer {
        path: PathBuf,
    },
    UpdatePluginConfigs {
        configs: HashMap<String, HashMap<String, serde_json::Value>>,
    },
    NewTerminal {
        term_id: TermId,
        profile: TerminalProfile,
    },
    InstallVolt {
        volt: VoltInfo,
    },
    RemoveVolt {
        volt: VoltMetadata,
    },
    ReloadVolt {
        volt: VoltMetadata,
    },
    DisableVolt {
        volt: VoltInfo,
    },
    EnableVolt {
        volt: VoltInfo,
    },
    GitCheckout {
        reference: String,
    },
    GitDiscardFilesChanges {
        files: Vec<PathBuf>,
    },
    /// Takes the file back to its old name, once its new file is gone.
    GitDiscardRename {
        old: PathBuf,
        new: PathBuf,
    },
    GitInit {},
    /// Asks to be told of the review against `base`, now and as it changes, or of none any more.
    Review {
        base: Option<ReviewBase>,
    },
    /// The files that have comments, whose texts the answers to a review tell of. Their paths are
    /// from the root of the repository, with slashes, as the two machines can have other ones.
    CommentedFiles {
        paths: Vec<String>,
    },
    /// Asks to be told of all work there is in the repository, now and as it changes, with the bases
    /// that a person chose for some of it. None asks for no more.
    ListWork {
        bases: Option<Vec<(WorkId, ReviewBase)>>,
    },
    /// Asks to be told of the pull requests at GitHub: what is known of them, and then what is new.
    AskGithub {},
    /// Whether to look seldom at what nothing is heard of, while the list is only seen behind
    /// another app.
    LookSeldom {
        is_seldom: bool,
    },
    /// What only the app knows has changed while work is deleted.
    AppHas {
        app: AppHas,
    },
    /// Asks for a walk through each of these, in this order, and through no others any more. One
    /// that began less than `within` ago will do.
    WalkWorktrees {
        folders: Vec<PathBuf>,
        within: Duration,
    },
    LspCancel {
        id: i32,
    },
    TerminalWrite {
        term_id: TermId,
        content: String,
    },
    TerminalResize {
        term_id: TermId,
        width: usize,
        height: usize,
    },
    TerminalClose {
        term_id: TermId,
    },
    DapStart {
        config: RunDebugConfig,
        breakpoints: HashMap<PathBuf, Vec<SourceBreakpoint>>,
    },
    DapProcessId {
        dap_id: DapId,
        process_id: Option<u32>,
        term_id: TermId,
    },
    DapContinue {
        dap_id: DapId,
        thread_id: ThreadId,
    },
    DapStepOver {
        dap_id: DapId,
        thread_id: ThreadId,
    },
    DapStepInto {
        dap_id: DapId,
        thread_id: ThreadId,
    },
    DapStepOut {
        dap_id: DapId,
        thread_id: ThreadId,
    },
    DapPause {
        dap_id: DapId,
        thread_id: ThreadId,
    },
    DapStop {
        dap_id: DapId,
    },
    DapDisconnect {
        dap_id: DapId,
    },
    DapRestart {
        dap_id: DapId,
        breakpoints: HashMap<PathBuf, Vec<SourceBreakpoint>>,
    },
    DapSetBreakpoints {
        dap_id: DapId,
        path: PathBuf,
        breakpoints: Vec<SourceBreakpoint>,
    },
}

/// What a proxy that says nothing of it means.
fn on_disk() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(tag = "method", content = "params")]
pub enum ProxyResponse {
    GitGetRemoteFileUrl {
        file_url: String,
    },
    GitReferences {
        references: Vec<Reference>,
        /// What an automatic base comes to, as it is shown.
        automatic: Option<String>,
    },
    PlaceWorktree {
        place: PlaceOfWorktree,
    },
    MakeWorktree {
        made: Result<MadeWorktree, NotMade>,
    },
    WhatCanGo {
        can_go: Vec<CanGo>,
    },
    /// None for work that is not here, that is merged without a worktree, and that has more files than
    /// are counted. Without `has_files` it is None too for work that cannot be read now, which is an
    /// error else.
    WorkFiles {
        work: Option<WorkFiles>,
    },
    CleanUp {
        line: CleanedUp,
    },
    CleanUps {
        open: Vec<CleanedUp>,
    },
    IsBeingCleanedUp {
        is_it: bool,
    },
    OpenPullRequests {
        answer: Result<OpenPullRequests, GithubError>,
    },
    TerminalInFront {
        in_front: InFront,
    },
    TerminalPaste {
        answer: PasteAnswer,
    },
    NewBufferResponse {
        content: String,
        read_only: bool,
        /// Whether there is a file at the path.
        #[serde(default = "on_disk")]
        on_disk: bool,
        /// What `content` comes from.
        #[serde(default)]
        text_from: Option<DiskStamp>,
    },
    BufferHeadResponse {
        version: String,
        content: OldText,
    },
    ReviewTextsResponse {
        /// None for a side that has no such file.
        texts: [Option<ReviewText>; 2],
    },
    ReadDirResponse {
        dir: FileNodeItem,
        items: Vec<FileNodeItem>,
    },
    CompletionResolveResponse {
        item: Box<CompletionItem>,
    },
    CodeActionResolveResponse {
        item: Box<CodeAction>,
    },
    HoverResponse {
        request_id: usize,
        hover: Hover,
    },
    GetDefinitionResponse {
        request_id: usize,
        definition: GotoDefinitionResponse,
    },
    ShowCallHierarchyResponse {
        items: Option<Vec<CallHierarchyItem>>,
    },
    CallHierarchyIncomingResponse {
        items: Option<Vec<CallHierarchyIncomingCall>>,
    },
    GetTypeDefinition {
        request_id: usize,
        definition: GotoTypeDefinitionResponse,
    },
    GetReferencesResponse {
        references: Vec<Location>,
    },
    GetCodeActionsResponse {
        plugin_id: PluginId,
        resp: CodeActionResponse,
    },
    LspFoldingRangeResponse {
        plugin_id: PluginId,
        resp: Option<Vec<FoldingRange>>,
    },
    GetCodeLensResponse {
        plugin_id: PluginId,
        resp: Option<Vec<CodeLens>>,
    },
    GetCodeLensResolveResponse {
        plugin_id: PluginId,
        resp: CodeLens,
    },
    GotoImplementationResponse {
        plugin_id: PluginId,
        resp: Option<GotoImplementationResponse>,
    },
    GetFilesResponse {
        items: Vec<PathBuf>,
    },
    GetDocumentFormatting {
        edits: Vec<TextEdit>,
    },
    GetDocumentSymbols {
        resp: DocumentSymbolResponse,
    },
    GetWorkspaceSymbols {
        symbols: Vec<SymbolInformation>,
    },
    GetSelectionRange {
        ranges: Vec<SelectionRange>,
    },
    GetInlayHints {
        hints: Vec<InlayHint>,
    },
    GetInlineCompletions {
        completions: InlineCompletionResponse,
    },
    GetSemanticTokens {
        styles: SemanticStyles,
    },
    PrepareRename {
        resp: PrepareRenameResponse,
    },
    Rename {
        edit: WorkspaceEdit,
    },
    GetOpenFilesContentResponse {
        items: Vec<TextDocumentItem>,
    },
    GlobalSearchResponse {
        matches: IndexMap<PathBuf, Vec<SearchMatch>>,
    },
    DapVariableResponse {
        variables: Vec<dap_types::Variable>,
    },
    DapGetScopesResponse {
        scopes: Vec<(dap_types::Scope, Vec<dap_types::Variable>)>,
    },
    CreatePathResponse {
        path: PathBuf,
    },
    Success {},
    SaveResponse {
        /// What the save left on disk.
        #[serde(default)]
        on_disk: Option<DiskStamp>,
    },
    /// Nothing was written: the disk has `on_disk`, which the save cannot write over.
    SaveRefused {
        on_disk: DiskStamp,
    },
    /// The save failed after it had begun to write, and left `on_disk`.
    SaveBroken {
        message: String,
        on_disk: Option<DiskStamp>,
    },
    DiskText {
        content: String,
        on_disk: DiskStamp,
    },
    ReferencesResolveResponse {
        items: Vec<FileLine>,
    },
    GetDocumentHighlights {
        highlights: Option<Vec<DocumentHighlight>>,
    },
}

pub type ProxyMessage = RpcMessage<ProxyRequest, ProxyNotification, ProxyResponse>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadDirResponse {
    pub items: HashMap<PathBuf, FileNodeItem>,
}

pub trait ProxyCallback: Send + FnOnce(Result<ProxyResponse, RpcError>) {}

impl<F: Send + FnOnce(Result<ProxyResponse, RpcError>)> ProxyCallback for F {}

enum ResponseHandler {
    Callback(Box<dyn ProxyCallback>),
    Chan(Sender<Result<ProxyResponse, RpcError>>),
}

impl ResponseHandler {
    fn invoke(self, result: Result<ProxyResponse, RpcError>) {
        match self {
            ResponseHandler::Callback(f) => f(result),
            ResponseHandler::Chan(tx) => {
                if let Err(err) = tx.send(result) {
                    tracing::error!("{:?}", err);
                }
            }
        }
    }
}

/// Makes a token that marks work as pending while it lives; the label names the work.
pub type PendingHook =
    Arc<dyn Fn(String) -> Box<dyn std::any::Any + Send> + Send + Sync>;

/// A sent request's response handler, and its pending token if a hook made one.
struct Pending {
    handler: ResponseHandler,
    _token: Option<Box<dyn std::any::Any + Send>>,
}

pub trait ProxyHandler {
    fn handle_notification(&mut self, rpc: ProxyNotification);
    fn handle_request(&mut self, id: RequestId, rpc: ProxyRequest);
}

#[derive(Clone)]
pub struct ProxyRpcHandler {
    tx: Sender<ProxyRpc>,
    rx: Receiver<ProxyRpc>,
    id: Arc<AtomicU64>,
    /// The requests with no answer yet, `None` once the proxy has shut down: none comes after that.
    pending: Arc<Mutex<Option<HashMap<u64, Pending>>>>,
    pending_hook: Arc<Mutex<Option<PendingHook>>>,
}

impl ProxyRpcHandler {
    pub fn new() -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        Self {
            tx,
            rx,
            id: Arc::new(AtomicU64::new(0)),
            pending: Arc::new(Mutex::new(Some(HashMap::new()))),
            pending_hook: Arc::new(Mutex::new(None)),
        }
    }

    /// Marks each request sent from now on as pending, with a token from `hook`, until its
    /// response handler has run.
    pub fn set_pending_hook(&self, hook: PendingHook) {
        *self.pending_hook.lock() = Some(hook);
    }

    pub fn rx(&self) -> &Receiver<ProxyRpc> {
        &self.rx
    }

    pub fn mainloop<H>(&self, handler: &mut H)
    where
        H: ProxyHandler,
    {
        use ProxyRpc::*;
        for msg in &self.rx {
            match msg {
                Request(id, request) => {
                    handler.handle_request(id, request);
                }
                Notification(notification) => {
                    handler.handle_notification(notification);
                }
                Shutdown => {
                    let unanswered = self.pending.lock().take();
                    drop(unanswered);
                    return;
                }
            }
        }
    }

    fn request_common(&self, request: ProxyRequest, rh: ResponseHandler) {
        let id = self.id.fetch_add(1, Ordering::Relaxed);
        let hook = self.pending_hook.lock().clone();
        let name: &str = (&request).into();
        let token = hook.map(|hook| hook(format!("proxy request {id}, {name}")));

        if let Some(pending) = self.pending.lock().as_mut() {
            pending.insert(
                id,
                Pending {
                    handler: rh,
                    _token: token,
                },
            );
        } else {
            return;
        }

        if let Err(err) = self.tx.send(ProxyRpc::Request(id, request)) {
            tracing::error!("{:?}", err);
        }
    }

    fn request(&self, request: ProxyRequest) -> Result<ProxyResponse, RpcError> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.request_common(request, ResponseHandler::Chan(tx));
        rx.recv().unwrap_or_else(|_| {
            Err(RpcError {
                code: 0,
                message: "io error".to_string(),
            })
        })
    }

    pub fn request_async(
        &self,
        request: ProxyRequest,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_common(request, ResponseHandler::Callback(Box::new(f)))
    }

    pub fn handle_response(
        &self,
        id: RequestId,
        result: Result<ProxyResponse, RpcError>,
    ) {
        let pending = {
            let mut pending = self.pending.lock();
            pending.as_mut().and_then(|pending| pending.remove(&id))
        };
        if let Some(pending) = pending {
            // The token drops after the handler has run, so the work stays pending until then.
            pending.handler.invoke(result);
        }
    }

    pub fn notification(&self, notification: ProxyNotification) {
        if let Err(err) = self.tx.send(ProxyRpc::Notification(notification)) {
            tracing::error!("{:?}", err);
        }
    }

    pub fn lsp_cancel(&self, id: i32) {
        self.notification(ProxyNotification::LspCancel { id });
    }

    pub fn git_init(&self) {
        self.notification(ProxyNotification::GitInit {});
    }

    pub fn list_work(&self, bases: Option<Vec<(WorkId, ReviewBase)>>) {
        self.notification(ProxyNotification::ListWork { bases });
    }

    pub fn ask_github(&self) {
        self.notification(ProxyNotification::AskGithub {});
    }

    pub fn app_has(&self, app: AppHas) {
        self.notification(ProxyNotification::AppHas { app });
    }

    pub fn walk_worktrees(&self, folders: Vec<PathBuf>, within: Duration) {
        let it = ProxyNotification::WalkWorktrees { folders, within };
        self.notification(it);
    }

    pub fn look_seldom(&self, is_seldom: bool) {
        self.notification(ProxyNotification::LookSeldom { is_seldom });
    }

    pub fn review(&self, base: Option<ReviewBase>) {
        self.notification(ProxyNotification::Review { base });
    }

    pub fn commented_files(&self, paths: Vec<String>) {
        self.notification(ProxyNotification::CommentedFiles { paths });
    }

    pub fn git_commit(
        &self,
        message: String,
        diffs: Vec<FileDiff>,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::GitCommit { message, diffs }, f);
    }

    pub fn git_checkout(&self, reference: String) {
        self.notification(ProxyNotification::GitCheckout { reference });
    }

    pub fn install_volt(&self, volt: VoltInfo) {
        self.notification(ProxyNotification::InstallVolt { volt });
    }

    pub fn reload_volt(&self, volt: VoltMetadata) {
        self.notification(ProxyNotification::ReloadVolt { volt });
    }

    pub fn remove_volt(&self, volt: VoltMetadata) {
        self.notification(ProxyNotification::RemoveVolt { volt });
    }

    pub fn disable_volt(&self, volt: VoltInfo) {
        self.notification(ProxyNotification::DisableVolt { volt });
    }

    pub fn enable_volt(&self, volt: VoltInfo) {
        self.notification(ProxyNotification::EnableVolt { volt });
    }

    pub fn shutdown(&self) {
        self.notification(ProxyNotification::Shutdown {});
        if let Err(err) = self.tx.send(ProxyRpc::Shutdown) {
            tracing::error!("{:?}", err);
        }
    }

    pub fn initialize(
        &self,
        workspace: Option<PathBuf>,
        disabled_volts: Vec<VoltID>,
        extra_plugin_paths: Vec<PathBuf>,
        plugin_configurations: HashMap<String, HashMap<String, serde_json::Value>>,
        window_id: usize,
        tab_id: usize,
    ) {
        self.notification(ProxyNotification::Initialize {
            workspace,
            disabled_volts,
            extra_plugin_paths,
            plugin_configurations,
            window_id,
            tab_id,
        });
    }

    pub fn completion(
        &self,
        request_id: usize,
        path: PathBuf,
        input: String,
        position: Position,
    ) {
        self.notification(ProxyNotification::Completion {
            request_id,
            path,
            input,
            position,
        });
    }

    pub fn signature_help(
        &self,
        request_id: usize,
        path: PathBuf,
        position: Position,
    ) {
        self.notification(ProxyNotification::SignatureHelp {
            request_id,
            path,
            position,
        });
    }

    pub fn new_terminal(&self, term_id: TermId, profile: TerminalProfile) {
        self.notification(ProxyNotification::NewTerminal { term_id, profile })
    }

    pub fn terminal_close(&self, term_id: TermId) {
        self.notification(ProxyNotification::TerminalClose { term_id });
    }

    pub fn terminal_in_front(
        &self,
        term_id: TermId,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::TerminalInFront { term_id }, f);
    }

    pub fn terminal_paste(
        &self,
        term_id: TermId,
        program: TerminalProgram,
        text: String,
        f: impl ProxyCallback + 'static,
    ) {
        let paste = ProxyRequest::TerminalPaste {
            term_id,
            program,
            text,
        };
        self.request_async(paste, f);
    }

    pub fn terminal_resize(&self, term_id: TermId, width: usize, height: usize) {
        self.notification(ProxyNotification::TerminalResize {
            term_id,
            width,
            height,
        });
    }

    pub fn terminal_write(&self, term_id: TermId, content: String) {
        self.notification(ProxyNotification::TerminalWrite { term_id, content });
    }

    pub fn new_buffer(
        &self,
        buffer_id: BufferId,
        path: PathBuf,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::NewBuffer { buffer_id, path }, f);
    }

    pub fn close_buffer(&self, path: PathBuf) {
        self.notification(ProxyNotification::CloseBuffer { path });
    }

    pub fn get_buffer_head(
        &self,
        path: PathBuf,
        version: String,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::BufferHead { path, version }, f);
    }

    pub fn review_texts(
        &self,
        old: Option<(PathBuf, String)>,
        new: Option<(PathBuf, bool)>,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::ReviewTexts { old, new }, f);
    }

    pub fn create_file(&self, path: PathBuf, f: impl ProxyCallback + 'static) {
        self.request_async(ProxyRequest::CreateFile { path }, f);
    }

    pub fn create_directory(&self, path: PathBuf, f: impl ProxyCallback + 'static) {
        self.request_async(ProxyRequest::CreateDirectory { path }, f);
    }

    pub fn trash_path(&self, path: PathBuf, f: impl ProxyCallback + 'static) {
        self.request_async(ProxyRequest::TrashPath { path }, f);
    }

    pub fn duplicate_path(
        &self,
        existing_path: PathBuf,
        new_path: PathBuf,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(
            ProxyRequest::DuplicatePath {
                existing_path,
                new_path,
            },
            f,
        );
    }

    pub fn rename_path(
        &self,
        from: PathBuf,
        to: PathBuf,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::RenamePath { from, to }, f);
    }

    pub fn test_create_at_path(
        &self,
        path: PathBuf,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::TestCreateAtPath { path }, f);
    }

    pub fn check_save(
        &self,
        path: PathBuf,
        over: Overwrite,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::CheckSave { path, over }, f);
    }

    pub fn read_disk_text(&self, path: PathBuf, f: impl ProxyCallback + 'static) {
        self.request_async(ProxyRequest::ReadDiskText { path }, f);
    }

    pub fn took_disk_text(&self, path: PathBuf) {
        self.notification(ProxyNotification::TookDiskText { path });
    }

    pub fn text_comes_from(&self, path: PathBuf, on_disk: DiskStamp) {
        self.notification(ProxyNotification::TextComesFrom { path, on_disk });
    }

    pub fn save_buffer_as(
        &self,
        buffer_id: BufferId,
        path: PathBuf,
        rev: u64,
        content: String,
        create_parents: bool,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(
            ProxyRequest::SaveBufferAs {
                buffer_id,
                path,
                rev,
                content,
                create_parents,
            },
            f,
        );
    }

    pub fn global_search(
        &self,
        pattern: String,
        case_sensitive: bool,
        whole_word: bool,
        is_regex: bool,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(
            ProxyRequest::GlobalSearch {
                pattern,
                case_sensitive,
                whole_word,
                is_regex,
            },
            f,
        );
    }

    pub fn save(
        &self,
        rev: u64,
        path: PathBuf,
        create_parents: bool,
        autosave: bool,
        over: Overwrite,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(
            ProxyRequest::Save {
                rev,
                path,
                create_parents,
                autosave,
                over,
            },
            f,
        );
    }

    pub fn get_files(&self, f: impl ProxyCallback + 'static) {
        self.request_async(
            ProxyRequest::GetFiles {
                path: "path".into(),
            },
            f,
        );
    }

    pub fn get_open_files_content(&self) -> Result<ProxyResponse, RpcError> {
        self.request(ProxyRequest::GetOpenFilesContent {})
    }

    pub fn read_dir(&self, path: PathRequest, f: impl ProxyCallback + 'static) {
        self.request_async(ProxyRequest::ReadDir { path }, f);
    }

    pub fn completion_resolve(
        &self,
        plugin_id: PluginId,
        completion_item: CompletionItem,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(
            ProxyRequest::CompletionResolve {
                plugin_id,
                completion_item: Box::new(completion_item),
            },
            f,
        );
    }

    pub fn code_action_resolve(
        &self,
        action_item: CodeAction,
        plugin_id: PluginId,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(
            ProxyRequest::CodeActionResolve {
                action_item: Box::new(action_item),
                plugin_id,
            },
            f,
        );
    }

    pub fn get_hover(
        &self,
        request_id: usize,
        path: PathBuf,
        position: Position,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(
            ProxyRequest::GetHover {
                request_id,
                path,
                position,
            },
            f,
        );
    }

    pub fn get_definition(
        &self,
        request_id: usize,
        path: PathBuf,
        position: Position,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(
            ProxyRequest::GetDefinition {
                request_id,
                path,
                position,
            },
            f,
        );
    }

    pub fn show_call_hierarchy(
        &self,
        path: PathBuf,
        position: Position,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::ShowCallHierarchy { path, position }, f);
    }

    pub fn call_hierarchy_incoming(
        &self,
        path: PathBuf,
        call_hierarchy_item: CallHierarchyItem,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(
            ProxyRequest::CallHierarchyIncoming {
                path,
                call_hierarchy_item,
            },
            f,
        );
    }

    pub fn get_type_definition(
        &self,
        request_id: usize,
        path: PathBuf,
        position: Position,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(
            ProxyRequest::GetTypeDefinition {
                request_id,
                path,
                position,
            },
            f,
        );
    }

    pub fn get_lsp_folding_range(
        &self,
        path: PathBuf,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::LspFoldingRange { path }, f);
    }

    pub fn get_references(
        &self,
        path: PathBuf,
        position: Position,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::GetReferences { path, position }, f);
    }

    pub fn references_resolve(
        &self,
        items: Vec<Location>,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::ReferencesResolve { items }, f);
    }

    pub fn go_to_implementation(
        &self,
        path: PathBuf,
        position: Position,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::GotoImplementation { path, position }, f);
    }

    pub fn get_code_actions(
        &self,
        path: PathBuf,
        position: Position,
        diagnostics: Vec<Diagnostic>,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(
            ProxyRequest::GetCodeActions {
                path,
                position,
                diagnostics,
            },
            f,
        );
    }

    pub fn get_code_lens(&self, path: PathBuf, f: impl ProxyCallback + 'static) {
        self.request_async(ProxyRequest::GetCodeLens { path }, f);
    }

    pub fn get_code_lens_resolve(
        &self,
        code_lens: CodeLens,
        path: PathBuf,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::GetCodeLensResolve { code_lens, path }, f);
    }

    pub fn get_document_formatting(
        &self,
        path: PathBuf,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::GetDocumentFormatting { path }, f);
    }

    pub fn get_semantic_tokens(
        &self,
        path: PathBuf,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::GetSemanticTokens { path }, f);
    }

    pub fn get_document_symbols(
        &self,
        path: PathBuf,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::GetDocumentSymbols { path }, f);
    }

    pub fn get_document_highlights(
        &self,
        path: PathBuf,
        position: Position,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(
            ProxyRequest::GetDocumentHighlights { path, position },
            f,
        );
    }

    pub fn get_workspace_symbols(
        &self,
        query: String,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::GetWorkspaceSymbols { query }, f);
    }

    pub fn prepare_rename(
        &self,
        path: PathBuf,
        position: Position,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::PrepareRename { path, position }, f);
    }

    pub fn git_get_remote_file_url(
        &self,
        file: PathBuf,
        version: String,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::GitGetRemoteFileUrl { file, version }, f);
    }

    /// The branches and the tags.
    pub fn git_references(&self, f: impl ProxyCallback + 'static) {
        self.request_async(ProxyRequest::GitReferences {}, f);
    }

    pub fn place_worktree(
        &self,
        of: WorktreeOf,
        folder: String,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::PlaceWorktree { of, folder }, f);
    }

    pub fn work_files(
        &self,
        id: WorkId,
        has_files: bool,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::WorkFiles { id, has_files }, f);
    }

    pub fn what_can_go(&self, of: WhatCanGo, f: impl ProxyCallback + 'static) {
        self.request_async(ProxyRequest::WhatCanGo { of }, f);
    }

    pub fn clean_up(
        &self,
        of: WhatCanGo,
        to_go: Vec<ToGo>,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::CleanUp { of, to_go }, f);
    }

    pub fn undo_clean_up(&self, number: u64, f: impl ProxyCallback + 'static) {
        self.request_async(ProxyRequest::UndoCleanUp { number }, f);
    }

    pub fn close_clean_up(&self, number: u64, f: impl ProxyCallback + 'static) {
        self.request_async(ProxyRequest::CloseCleanUp { number }, f);
    }

    pub fn clean_ups(&self, f: impl ProxyCallback + 'static) {
        self.request_async(ProxyRequest::CleanUps {}, f);
    }

    pub fn is_being_cleaned_up(
        &self,
        folder: PathBuf,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::IsBeingCleanedUp { folder }, f);
    }

    pub fn open_pull_requests(
        &self,
        repository: GithubRepository,
        after: Option<String>,
        f: impl ProxyCallback + 'static,
    ) {
        let request = ProxyRequest::OpenPullRequests { repository, after };
        self.request_async(request, f);
    }

    pub fn make_worktree(
        &self,
        of: WorktreeOf,
        new: NewWorktree,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::MakeWorktree { of, new }, f);
    }

    pub fn rename(
        &self,
        path: PathBuf,
        position: Position,
        new_name: String,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(
            ProxyRequest::Rename {
                path,
                position,
                new_name,
            },
            f,
        );
    }

    pub fn get_inlay_hints(&self, path: PathBuf, f: impl ProxyCallback + 'static) {
        self.request_async(ProxyRequest::GetInlayHints { path }, f);
    }

    pub fn get_inline_completions(
        &self,
        path: PathBuf,
        position: Position,
        trigger_kind: InlineCompletionTriggerKind,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(
            ProxyRequest::GetInlineCompletions {
                path,
                position,
                trigger_kind,
            },
            f,
        );
    }

    pub fn update(&self, path: PathBuf, delta: RopeDelta, rev: u64) {
        self.notification(ProxyNotification::Update { path, delta, rev });
    }

    pub fn update_plugin_configs(
        &self,
        configs: HashMap<String, HashMap<String, serde_json::Value>>,
    ) {
        self.notification(ProxyNotification::UpdatePluginConfigs { configs });
    }

    pub fn git_discard_files_changes(&self, files: Vec<PathBuf>) {
        self.notification(ProxyNotification::GitDiscardFilesChanges { files });
    }

    pub fn git_discard_rename(&self, old: PathBuf, new: PathBuf) {
        self.notification(ProxyNotification::GitDiscardRename { old, new });
    }

    pub fn get_selection_range(
        &self,
        path: PathBuf,
        positions: Vec<Position>,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::GetSelectionRange { path, positions }, f);
    }

    pub fn dap_start(
        &self,
        config: RunDebugConfig,
        breakpoints: HashMap<PathBuf, Vec<SourceBreakpoint>>,
    ) {
        self.notification(ProxyNotification::DapStart {
            config,
            breakpoints,
        })
    }

    pub fn dap_process_id(
        &self,
        dap_id: DapId,
        process_id: Option<u32>,
        term_id: TermId,
    ) {
        self.notification(ProxyNotification::DapProcessId {
            dap_id,
            process_id,
            term_id,
        })
    }

    pub fn dap_restart(
        &self,
        dap_id: DapId,
        breakpoints: HashMap<PathBuf, Vec<SourceBreakpoint>>,
    ) {
        self.notification(ProxyNotification::DapRestart {
            dap_id,
            breakpoints,
        })
    }

    pub fn dap_continue(&self, dap_id: DapId, thread_id: ThreadId) {
        self.notification(ProxyNotification::DapContinue { dap_id, thread_id })
    }

    pub fn dap_step_over(&self, dap_id: DapId, thread_id: ThreadId) {
        self.notification(ProxyNotification::DapStepOver { dap_id, thread_id })
    }

    pub fn dap_step_into(&self, dap_id: DapId, thread_id: ThreadId) {
        self.notification(ProxyNotification::DapStepInto { dap_id, thread_id })
    }

    pub fn dap_step_out(&self, dap_id: DapId, thread_id: ThreadId) {
        self.notification(ProxyNotification::DapStepOut { dap_id, thread_id })
    }

    pub fn dap_pause(&self, dap_id: DapId, thread_id: ThreadId) {
        self.notification(ProxyNotification::DapPause { dap_id, thread_id })
    }

    pub fn dap_stop(&self, dap_id: DapId) {
        self.notification(ProxyNotification::DapStop { dap_id })
    }

    pub fn dap_disconnect(&self, dap_id: DapId) {
        self.notification(ProxyNotification::DapDisconnect { dap_id })
    }

    pub fn dap_set_breakpoints(
        &self,
        dap_id: DapId,
        path: PathBuf,
        breakpoints: Vec<SourceBreakpoint>,
    ) {
        self.notification(ProxyNotification::DapSetBreakpoints {
            dap_id,
            path,
            breakpoints,
        })
    }

    pub fn dap_variable(
        &self,
        dap_id: DapId,
        reference: usize,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::DapVariable { dap_id, reference }, f);
    }

    pub fn dap_get_scopes(
        &self,
        dap_id: DapId,
        frame_id: usize,
        f: impl ProxyCallback + 'static,
    ) {
        self.request_async(ProxyRequest::DapGetScopes { dap_id, frame_id }, f);
    }
}

impl Default for ProxyRpcHandler {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use super::{
        ProxyHandler, ProxyNotification, ProxyRequest, ProxyRpc, ProxyRpcHandler,
    };
    use crate::{RequestId, RpcError};

    /// A handler whose hook counts the live tokens it made.
    fn counted() -> (ProxyRpcHandler, Arc<AtomicUsize>) {
        struct Token(Arc<AtomicUsize>);
        impl Drop for Token {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::SeqCst);
            }
        }
        let rpc = ProxyRpcHandler::new();
        let live = Arc::new(AtomicUsize::new(0));
        let made = live.clone();
        rpc.set_pending_hook(Arc::new(move |_label| {
            made.fetch_add(1, Ordering::SeqCst);
            Box::new(Token(made.clone()))
        }));
        (rpc, live)
    }

    #[test]
    fn no_request_is_pending_once_the_proxy_has_shut_down() {
        struct NoAnswer;
        impl ProxyHandler for NoAnswer {
            fn handle_notification(&mut self, _: ProxyNotification) {}
            fn handle_request(&mut self, _: RequestId, _: ProxyRequest) {}
        }
        let (rpc, live) = counted();
        let request = || ProxyRequest::BufferHead {
            path: "a.txt".into(),
            version: "head".into(),
        };
        rpc.request_async(request(), |_| {});
        rpc.shutdown();
        rpc.request_async(request(), |_| {});
        assert_eq!(live.load(Ordering::SeqCst), 2);
        rpc.mainloop(&mut NoAnswer);
        assert_eq!(live.load(Ordering::SeqCst), 0, "sent before the shutdown");
        rpc.request_async(request(), |_| {});
        assert_eq!(live.load(Ordering::SeqCst), 0, "sent after it");
    }

    #[test]
    fn a_request_is_pending_from_sent_until_its_response_handler_has_run() {
        let (rpc, live) = counted();
        let during = Arc::new(AtomicUsize::new(usize::MAX));
        let (seen, counter) = (during.clone(), live.clone());
        rpc.request_async(
            ProxyRequest::BufferHead {
                path: "a.txt".into(),
                version: "head".into(),
            },
            move |_| seen.store(counter.load(Ordering::SeqCst), Ordering::SeqCst),
        );
        let after_send = live.load(Ordering::SeqCst);
        let Ok(ProxyRpc::Request(id, _)) = rpc.rx().try_recv() else {
            panic!("the request was not sent");
        };
        rpc.handle_response(
            id,
            Err(RpcError {
                code: 0,
                message: "test".to_string(),
            }),
        );
        assert_eq!(
            (
                after_send,
                during.load(Ordering::SeqCst),
                live.load(Ordering::SeqCst)
            ),
            (1, 1, 0),
            "pending requests (once sent, while its handler runs, after it)"
        );
    }
}
