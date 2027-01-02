use std::{
    cell::Cell,
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        mpsc::{Sender, channel},
    },
    time::Instant,
};

use alacritty_terminal::vte::ansi::Handler;
use floem::{
    Timer, ViewId,
    event::ImeEvent,
    file::FileDialog,
    kurbo::Size,
    peniko::kurbo::{Point, Rect, Vec2},
    prelude::SignalTrack,
    reactive::ChannelSignal,
    reactive::{
        Effect, Memo, ReadSignal, RwSignal, Scope, SignalGet, SignalUpdate,
        SignalWith, WriteSignal,
    },
    text::{Attrs, AttrsList, FamilyOwned, LineHeightValue, TextLayout},
    ui_events::keyboard::Modifiers,
    views::editor::{
        core::buffer::rope_text::RopeText, id::EditorId, text::SystemClipboard,
    },
    window::Window,
};
use im::HashMap;
use indexmap::IndexMap;
use itertools::Itertools;
use lapce_core::{
    command::{EditCommand, FocusCommand},
    cursor::{CursorAffinity, CursorMode},
    directory::Directory,
    mode::{Mode, Modes},
    process::Start as _,
    register::{Clipboard, Register},
};
use lapce_rpc::{
    RpcError,
    core::CoreNotification,
    dap_types::{ConfigSource, RunDebugConfig},
    disk::Overwrite,
    file::{Naming, PathObject},
    github::PullRequest,
    plugin::PluginId,
    proxy::{PathRequest, ProxyResponse, ProxyRpcHandler, ProxyStatus},
    source_control::{FileDiff, HEAD, INDEX, ListedWork, ReviewBase, WorkName},
    terminal::TermId,
};
use lsp_types::{
    CodeActionOrCommand, CodeLens, ProgressParams, ProgressToken, ShowMessageParams,
};
use serde_json::Value;
use tracing::{Level, debug, error, event};

use crate::{
    about::AboutData,
    alert::{AlertBoxData, AlertButton},
    all_work::{AllWorkData, Sight},
    caret_note::{CaretNote, ReadOnly, Why},
    clean_up::CleanUpData,
    code_action::{CodeActionData, CodeActionStatus},
    command::{
        CommandExecuted, CommandKind, InternalCommand, LapceCommand,
        LapceWorkbenchCommand, OnText, WindowCommand,
    },
    completion::{CompletionData, CompletionStatus},
    config::LapceConfig,
    db::LapceDb,
    debug::{DapData, LapceBreakpoint, RunDebugMode, RunDebugProcess},
    diagnostics::EditorDiagnostic,
    doc::{DocContent, DocHistory, LeftOut, SaveBy},
    editor::{
        EditorData, InlineFindDirection,
        location::{EditorLocation, EditorPosition, JumpLists},
        reading::mode_to_read,
        unified::DiffView,
    },
    editor_tab::EditorTabChild,
    file_dialog::chosen,
    file_explorer::data::FileExplorerData,
    find::Find,
    focus_target::{FocusTarget, FocusTargets, FocusedField},
    global_search::GlobalSearchData,
    hover::HoverData,
    id::{WindowMessageId, WindowTabId},
    inline_completion::InlineCompletionData,
    kept_soon::{Keeps, KeptSoon},
    keypress::{EventRef, KeyPressData, KeyPressFocus, condition::Condition},
    listener::Listener,
    lsp::path_from_url,
    main_split::{MainSplitData, SplitDirection, SplitInfo, SplitMoveDirection},
    palette::{DEFAULT_RUN_TOML, PaletteData, PaletteStatus, kind::PaletteKind},
    panel::{
        call_hierarchy_view::{CallHierarchyData, CallHierarchyItemData},
        data::{PanelData, PanelSection, default_panel_order},
        kind::PanelKind,
        position::PanelContainerPosition,
    },
    plugin::PluginData,
    proxy::{ProxyData, new_proxy},
    rename::RenameData,
    review::{
        ReviewData, Reviewing, Step,
        comment_box::OpenBoxKeys,
        commented::CommentedWork,
        diff_marks::Marking,
        reviewed::{ReviewedFiles, Whole},
        turn::{Compared, DiffOrigin},
    },
    source_control::SourceControlData,
    terminal::{
        event::{TermEvent, TermNotification, terminal_update_process},
        panel::TerminalPanelData,
    },
    tracing::*,
    unsaved_tabs::Unsaved,
    window::WindowCommonData,
    work_search,
    workspace::{LapceWorkspace, LapceWorkspaceType, WorkspaceInfo},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Focus {
    Workbench,
    Palette,
    CodeAction,
    Rename,
    AboutPopup,
    Panel(PanelKind),
}

#[derive(Clone)]
pub enum DragContent {
    Panel(PanelKind),
    EditorTab(EditorTabChild),
}

/// Arguments for the osascript that links Lapce into /usr/local/bin.
///
/// The executable path is passed as an argument and put into the shell
/// command with `quoted form of`, instead of being written into the
/// script text. A path with an apostrophe (for example in a folder
/// called "Ann's apps"), a quote or a backslash therefore cannot break
/// out of the quoting or change the command that runs with
/// administrator privileges.
#[cfg(any(target_os = "macos", test))]
fn install_to_path_arguments(executable: String) -> Vec<String> {
    vec![
        String::from("-e"),
        String::from("on run argv"),
        String::from("-e"),
        String::from(
            "do shell script \"ln -sf \" & quoted form of (item 1 of argv) \
             & \" /usr/local/bin/lapce\" with administrator privileges",
        ),
        String::from("-e"),
        String::from("end run"),
        String::from("--"),
        executable,
    ]
}

impl DragContent {
    pub fn is_panel(&self) -> bool {
        matches!(self, DragContent::Panel(_))
    }
}

#[derive(Clone)]
pub struct WorkProgress {
    pub token: ProgressToken,
    pub title: String,
    pub message: Option<String>,
    pub percentage: Option<u32>,
}

#[derive(Clone)]
pub struct CommonData {
    pub workspace: Arc<LapceWorkspace>,
    pub scope: Scope,
    pub focus: RwSignal<Focus>,
    pub keypress: RwSignal<KeyPressData>,
    pub completion: RwSignal<CompletionData>,
    pub inline_completion: RwSignal<InlineCompletionData>,
    pub hover: HoverData,
    pub register: RwSignal<Register>,
    pub find: Find,
    pub workbench_size: RwSignal<Size>,
    pub window_origin: RwSignal<Point>,
    pub internal_command: Listener<InternalCommand>,
    pub lapce_command: Listener<LapceCommand>,
    pub workbench_command: Listener<LapceWorkbenchCommand>,
    pub term_tx: Sender<(TermId, TermEvent)>,
    pub term_notification_tx: Sender<TermNotification>,
    pub proxy: ProxyRpcHandler,
    pub view_id: RwSignal<ViewId>,
    pub ui_line_height: Memo<f64>,
    pub dragging: RwSignal<Option<DragContent>>,
    pub config: ReadSignal<Arc<LapceConfig>>,
    pub proxy_status: RwSignal<Option<ProxyStatus>>,
    pub mouse_hover_timer: RwSignal<Option<Timer>>,
    pub breakpoints: RwSignal<BTreeMap<PathBuf, BTreeMap<usize, LapceBreakpoint>>>,
    // the current focused view which will receive keyboard events
    pub keyboard_focus: RwSignal<Option<FocusedField>>,
    pub focus_targets: FocusTargets,
    pub window_common: Rc<WindowCommonData>,
    /// There while review is on.
    pub reviewing: RwSignal<Option<Reviewing>>,
    /// How each difference of the window tab is shown.
    pub diff_view: RwSignal<DiffView>,
    pub caret_note: RwSignal<Option<CaretNote>>,
    pub jump_lists: JumpLists,
    /// The comments of the work that is reviewed.
    pub commented: CommentedWork,
    pub marking: Marking,
    /// The note's place in the window.
    pub caret_note_rect: RwSignal<Rect>,
    /// The key pressed last found the note that there is no change further on.
    no_change_told: Rc<Cell<Option<Step>>>,
    pub kept_soon: KeptSoon,
    /// Whether a file was saved here since Review last told what the work has.
    pub(crate) has_saved: Rc<Cell<bool>>,
}

/// Till [`KeptSoon::end`], as the tab has that itself.
struct KeepsTab(WindowTabData);

impl Keeps for KeepsTab {
    fn keep(&self) -> usize {
        LapceDb::global().keep_unsaved_soon(&self.0)
    }
}

impl CommonData {
    /// Whether review is on: no command changes a file then.
    pub fn is_reviewing(&self) -> bool {
        self.reviewing.with(Option::is_some)
    }

    /// Whether the keys are the Review panel's.
    pub fn has_review_focus(&self) -> bool {
        self.focus.get_untracked() == Focus::Panel(PanelKind::Review)
    }

    pub fn is_reviewing_untracked(&self) -> bool {
        self.reviewing.with_untracked(Option::is_some)
    }

    pub fn show_error(&self, title: &str, message: String) {
        self.internal_command.send(InternalCommand::ShowError {
            title: title.to_string(),
            message,
        });
    }

    /// Moves a file or a folder to the trash, and closes the tabs that have no unsaved text of it.
    pub fn trash(&self, path: PathBuf) {
        self.trash_then(path, || {});
    }

    /// [`trash`](Self::trash), and then runs `then` if the file or folder went there.
    pub fn trash_then(&self, path: PathBuf, then: impl FnOnce() + 'static) {
        let internal_command = self.internal_command;
        let trashed = path.clone();
        let send = self.scope.create_sender(move |result| match result {
            Ok(_) => {
                internal_command
                    .send(InternalCommand::PathDeleted { path: trashed });
                then();
            }
            Err(RpcError { message, .. }) => {
                internal_command.send(InternalCommand::ShowError {
                    title: "Move to Trash".to_string(),
                    message: format!(
                        "Can't move {} to the trash: {}",
                        trashed.display(),
                        message
                    ),
                })
            }
        });
        self.proxy.trash_path(path, send);
    }
}

impl std::fmt::Debug for CommonData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommonData")
            .field("workspace", &self.workspace)
            .finish()
    }
}

/// A message shown over the window until it is closed.
#[derive(Clone)]
pub struct WindowMessage {
    pub id: WindowMessageId,
    pub title: String,
    pub message: ShowMessageParams,
    pub action: Option<MessageAction>,
}

/// A button under a message, which goes once it is pressed.
#[derive(Clone)]
pub struct MessageAction {
    pub text: String,
    pub run: Rc<dyn Fn()>,
}

#[derive(Clone)]
pub struct WindowTabData {
    pub scope: Scope,
    pub window_tab_id: WindowTabId,
    pub workspace: Arc<LapceWorkspace>,
    pub palette: PaletteData,
    pub main_split: MainSplitData,
    pub file_explorer: FileExplorerData,
    pub panel: PanelData,
    pub terminal: TerminalPanelData,
    pub plugin: PluginData,
    pub code_action: RwSignal<CodeActionData>,
    pub code_lens: RwSignal<Option<ViewId>>,
    pub source_control: SourceControlData,
    pub review: ReviewData,
    pub all_work: AllWorkData,
    pub clean_up: CleanUpData,
    /// Whether it is the tab that its window shows.
    pub is_in_front: RwSignal<bool>,
    pub rename: RenameData,
    pub global_search: GlobalSearchData,
    pub call_hierarchy_data: CallHierarchyData,
    pub about_data: AboutData,
    pub alert_data: AlertBoxData,
    pub layout_rect: RwSignal<Rect>,
    pub title_height: RwSignal<f64>,
    pub status_height: RwSignal<f64>,
    pub proxy: ProxyData,
    pub set_config: WriteSignal<Arc<LapceConfig>>,
    pub progresses: RwSignal<IndexMap<ProgressToken, WorkProgress>>,
    pub messages: RwSignal<Vec<WindowMessage>>,
    pub common: Rc<CommonData>,
}

impl std::fmt::Debug for WindowTabData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowTabData")
            .field("window_tab_id", &self.window_tab_id)
            .finish()
    }
}

impl KeyPressFocus for WindowTabData {
    fn get_mode(&self) -> Mode {
        Mode::Normal
    }

    /// Without modal editing the keys bound for inserting are for a tab without an editor too.
    fn is_in_modes(&self, modes: Modes) -> bool {
        let is_modal = self.common.config.get_untracked().core.modal;
        let is_workbench = self.common.focus.get_untracked() == Focus::Workbench;
        modes.contains(Modes::NORMAL)
            || (is_workbench && !is_modal && modes.contains(Modes::INSERT))
    }

    fn check_condition(&self, condition: Condition) -> bool {
        match condition {
            Condition::PanelFocus => {
                matches!(self.common.focus.get_untracked(), Focus::Panel(_))
            }
            Condition::SourceControlFocus => {
                self.common.focus.get_untracked()
                    == Focus::Panel(PanelKind::SourceControl)
            }
            Condition::ReviewFocus => self.common.has_review_focus(),
            Condition::FileExplorerFocus => {
                self.common.focus.get_untracked()
                    == Focus::Panel(PanelKind::FileExplorer)
            }
            _ => false,
        }
    }

    fn run_command(
        &self,
        command: &LapceCommand,
        count: Option<usize>,
        mods: Modifiers,
    ) -> CommandExecuted {
        match &command.kind {
            CommandKind::Workbench(cmd) => {
                self.run_workbench_command(cmd.clone(), None);
            }
            CommandKind::Focus(FocusCommand::Search)
                if self.is_in_a_panel_of_lapces_own() =>
            {
                let active_editor = self.main_split.active_editor.get_untracked();
                let Some(editor) = active_editor else {
                    return CommandExecuted::No;
                };
                self.common.focus.set(Focus::Workbench);
                return editor.run_command(command, count, mods);
            }
            CommandKind::Focus(
                cmd @ (FocusCommand::NextDiff | FocusCommand::PreviousDiff),
            ) if self.common.has_review_focus() => {
                match self.main_split.key_editor() {
                    Some(editor) => {
                        editor.run_command(command, count, mods);
                    }
                    None => self.go_to_change_beside(match cmd {
                        FocusCommand::NextDiff => Step::Next,
                        _ => Step::Previous,
                    }),
                }
                self.go_into_the_text_to_read();
            }
            CommandKind::Focus(cmd) => {
                if self.common.focus.get_untracked() == Focus::Workbench {
                    match cmd {
                        FocusCommand::SplitClose => {
                            self.main_split.editor_tab_child_close_active();
                        }
                        FocusCommand::SplitVertical => {
                            self.main_split.split_active(SplitDirection::Vertical);
                        }
                        FocusCommand::SplitHorizontal => {
                            self.main_split.split_active(SplitDirection::Horizontal);
                        }
                        FocusCommand::SplitRight => {
                            self.main_split
                                .split_move_active(SplitMoveDirection::Right);
                        }
                        FocusCommand::SplitLeft => {
                            self.main_split
                                .split_move_active(SplitMoveDirection::Left);
                        }
                        FocusCommand::SplitUp => {
                            self.main_split
                                .split_move_active(SplitMoveDirection::Up);
                        }
                        FocusCommand::SplitDown => {
                            self.main_split
                                .split_move_active(SplitMoveDirection::Down);
                        }
                        FocusCommand::SplitExchange => {
                            self.main_split.split_exchange_active();
                        }
                        _ => {
                            return CommandExecuted::No;
                        }
                    }
                }
            }
            _ => {
                return CommandExecuted::No;
            }
        }

        CommandExecuted::Yes
    }

    fn receive_char(&self, _c: &str) {}

    fn takes_text(&self) -> bool {
        false
    }
}

impl WindowTabData {
    /// Ends its proxy, with the plugins, the terminals and the file watchers. It gets no answer more.
    pub fn end(&self) {
        self.clean_up.end();
        self.proxy.shutdown();
    }

    pub fn new(
        cx: Scope,
        workspace: Arc<LapceWorkspace>,
        window_common: Rc<WindowCommonData>,
    ) -> Self {
        Self::again(cx, workspace, window_common, None)
    }

    /// As it was in a window that is opened again, with the `name` that its unsaved texts are kept by.
    pub fn again(
        cx: Scope,
        workspace: Arc<LapceWorkspace>,
        window_common: Rc<WindowCommonData>,
        name: Option<String>,
    ) -> Self {
        let cx = cx.create_child();
        // Signals made without a scope (`ChannelSignal`, `RwSignal::new`) join the current one,
        // which is the caller's: another window tab's when its palette runs New Window Tab.
        cx.enter(|| Self::new_in(cx, workspace, window_common, name))
    }

    fn new_in(
        cx: Scope,
        workspace: Arc<LapceWorkspace>,
        window_common: Rc<WindowCommonData>,
        name: Option<String>,
    ) -> Self {
        let db = LapceDb::global();

        let disabled_volts = db.get_disabled_volts().unwrap_or_default();
        let workspace_disabled_volts = db
            .get_workspace_disabled_volts(&workspace)
            .unwrap_or_default();
        let mut all_disabled_volts = disabled_volts.clone();
        all_disabled_volts.extend(workspace_disabled_volts.clone());

        let window_tab_id = WindowTabId::next();
        let (workspace_info, split, commit_message) =
            db.open_tab(window_tab_id, name, &workspace);

        let config = LapceConfig::load(
            &workspace,
            &all_disabled_volts,
            &window_common.extra_plugin_paths,
        );
        let lapce_command = Listener::new_empty(cx);
        let workbench_command = Listener::new_empty(cx);
        let internal_command = Listener::new_empty(cx);
        let keypress = cx.create_rw_signal(KeyPressData::new(cx, &config));
        let proxy_status = cx.create_rw_signal(None);

        let (term_tx, term_rx) = channel();
        let (term_notification_tx, term_notification_rx) = channel();
        {
            let term_notification_tx = term_notification_tx.clone();
            std::thread::Builder::new()
                .name("terminal update process".to_owned())
                .spawn(move || {
                    terminal_update_process(term_rx, term_notification_tx);
                })
                .unwrap();
        }

        let proxy = new_proxy(
            cx,
            workspace.clone(),
            all_disabled_volts,
            window_common.extra_plugin_paths.as_ref().clone(),
            config.plugins.clone(),
            term_tx.clone(),
        );
        let (config, set_config) = cx.create_signal(Arc::new(config));

        let focus = cx.create_rw_signal(Focus::Workbench);
        let completion = cx.create_rw_signal(CompletionData::new(cx, config));
        let inline_completion = cx.create_rw_signal(InlineCompletionData::new(cx));
        let hover = HoverData::new(cx);

        let register = cx.create_rw_signal(Register::default());
        let view_id = cx.create_rw_signal(ViewId::new());
        let find = Find::new(cx);

        let ui_line_height = cx.create_memo(move |_| {
            let config = config.get();
            let mut text_layout = TextLayout::new();

            let family: Vec<FamilyOwned> =
                FamilyOwned::parse_list(&config.ui.font_family).collect();
            let attrs = Attrs::new()
                .family(&family)
                .font_size(config.ui.font_size() as f32)
                .line_height(LineHeightValue::Normal(1.8));
            let attrs_list = AttrsList::new(attrs);
            text_layout.set_text("W", attrs_list, None);
            text_layout.size().height
        });

        let common = Rc::new(CommonData {
            workspace: workspace.clone(),
            scope: cx,
            keypress,
            focus,
            completion,
            inline_completion,
            hover,
            register,
            find,
            internal_command,
            lapce_command,
            workbench_command,
            term_tx,
            term_notification_tx,
            proxy: proxy.proxy_rpc.clone(),
            view_id,
            ui_line_height,
            dragging: cx.create_rw_signal(None),
            workbench_size: cx.create_rw_signal(Size::ZERO),
            config,
            proxy_status,
            mouse_hover_timer: cx.create_rw_signal(None),
            window_origin: cx.create_rw_signal(Point::ZERO),
            breakpoints: cx.create_rw_signal(BTreeMap::new()),
            keyboard_focus: cx.create_rw_signal(None),
            focus_targets: FocusTargets::new(cx),
            window_common: window_common.clone(),
            reviewing: cx.create_rw_signal(
                workspace_info.as_ref().and_then(|info| info.reviewing),
            ),
            diff_view: cx.create_rw_signal(
                workspace_info
                    .as_ref()
                    .and_then(|info| info.diff_view)
                    .unwrap_or_else(|| LapceDb::global().get_diff_view()),
            ),
            caret_note: cx.create_rw_signal(None),
            jump_lists: JumpLists::default(),
            commented: CommentedWork::new(cx),
            marking: Marking::new(cx),
            caret_note_rect: cx.create_rw_signal(Rect::ZERO),
            kept_soon: KeptSoon::default(),
            has_saved: Rc::default(),
            no_change_told: Rc::default(),
        });

        let main_split = MainSplitData::new(cx, common.clone());
        {
            let main_split = main_split.clone();
            let hover = common.hover.clone();
            cx.create_effect(move |_| {
                let is_there = || {
                    let editor_id = hover.editor_id.get();
                    let editor = main_split.editors.editor(editor_id);
                    let shown = editor.map(|e| e.doc_signal().get().buffer_id);
                    shown == hover.buffer_id.get()
                        && main_split.is_in_front(editor_id)
                };
                if hover.active.get() && !is_there() {
                    hover.active.set(false);
                }
            });
        }
        let code_action =
            cx.create_rw_signal(CodeActionData::new(cx, common.clone()));
        let source_control = SourceControlData::new(cx, common.clone());
        source_control.message.set(commit_message);
        let file_explorer =
            FileExplorerData::new(cx, main_split.editors, common.clone());

        split.to_data(main_split.clone(), None, main_split.root_split);

        let review_base =
            workspace_info.as_ref().map(|info| info.review_base.clone());
        let review = ReviewData::new(
            cx,
            review_base.unwrap_or(ReviewBase::Automatic),
            main_split.clone(),
        );
        common
            .marking
            .files
            .set(Some(ReviewedFiles::new(cx, review.clone())));
        let all_work = AllWorkData::new(cx, common.proxy.clone())
            .kept(review.kept_work())
            .in_front(common.window_common.work_in_front.clone());
        let messages = cx.create_rw_signal(Vec::new());
        let clean_up = CleanUpData::new(
            cx,
            workspace.kind.clone(),
            all_work.clone(),
            review.clone(),
            window_common.clean_ups.clone(),
            messages,
            common.proxy.clone(),
        );
        let palette = PaletteData::new(
            cx,
            workspace.clone(),
            main_split.clone(),
            keypress.read_only(),
            source_control.clone(),
            review.clone(),
            common.clone(),
        );

        let title_height = cx.create_rw_signal(0.0);
        let status_height = cx.create_rw_signal(0.0);
        let panel_available_size = cx.create_memo(move |_| {
            let title_height = title_height.get();
            let status_height = status_height.get();
            let num_window_tabs = window_common.num_window_tabs.get();
            let window_size = window_common.layout_size.get();
            Size::new(
                window_size.width,
                window_size.height
                    - title_height
                    - status_height
                    - if num_window_tabs > 1 {
                        window_common.window_tab_header_height.get()
                    } else {
                        0.0
                    },
            )
        });
        let panel = workspace_info
            .as_ref()
            .map(|i| {
                let panel_order = db
                    .get_panel_orders()
                    .unwrap_or_else(|_| default_panel_order());
                PanelData {
                    styles: cx.create_rw_signal(i.panel.styles_in(&panel_order)),
                    panels: cx.create_rw_signal(panel_order),
                    size: cx.create_rw_signal(i.panel.size.clone()),
                    available_size: panel_available_size,
                    sections: cx.create_rw_signal(
                        i.panel
                            .sections
                            .iter()
                            .map(|(key, value)| (*key, cx.create_rw_signal(*value)))
                            .collect(),
                    ),
                    problem_collapsed: cx.create_rw_signal(im::HashSet::new()),
                    common: common.clone(),
                }
            })
            .unwrap_or_else(|| {
                let panel_order = db
                    .get_panel_orders()
                    .unwrap_or_else(|_| default_panel_order());
                PanelData::new(
                    cx,
                    panel_order,
                    panel_available_size,
                    im::HashMap::new(),
                    common.clone(),
                )
            });

        let terminal = TerminalPanelData::new(
            workspace.clone(),
            common.config.get_untracked().terminal.get_default_profile(),
            common.clone(),
            main_split.clone(),
        );
        if let Some(workspace_info) = workspace_info.as_ref() {
            terminal.debug.breakpoints.set(
                workspace_info
                    .breakpoints
                    .clone()
                    .into_iter()
                    .map(|(path, breakpoints)| {
                        (
                            path,
                            breakpoints
                                .into_iter()
                                .map(|b| (b.line, b))
                                .collect::<BTreeMap<usize, LapceBreakpoint>>(),
                        )
                    })
                    .collect(),
            );
        }

        let rename = RenameData::new(cx, main_split.editors, common.clone());
        let global_search = GlobalSearchData::new(cx, main_split.clone());

        let plugin = PluginData::new(
            cx,
            HashSet::from_iter(disabled_volts),
            HashSet::from_iter(workspace_disabled_volts),
            common.clone(),
            proxy.core_rpc.clone(),
        );

        {
            let notification = ChannelSignal::new(term_notification_rx);
            let terminal = terminal.clone();
            cx.create_effect(move |_| {
                notification.with(|notification| {
                    if let Some(notification) = notification.as_ref() {
                        match notification {
                            TermNotification::SetTitle { term_id, title } => {
                                terminal.set_title(term_id, title);
                            }
                            TermNotification::RequestPaint(unpainted) => {
                                view_id.get_untracked().request_paint();
                                unpainted.painted();
                            }
                        }
                    }
                });
            });
        }

        let about_data = AboutData::new(cx, common.focus);
        let alert_data = AlertBoxData::new(cx, common.clone());

        let window_tab_data = Self {
            scope: cx,
            window_tab_id,
            workspace,
            palette,
            main_split,
            terminal,
            panel,
            file_explorer,
            code_action,
            code_lens: cx.create_rw_signal(None),
            source_control,
            review,
            all_work,
            clean_up,
            is_in_front: cx.create_rw_signal(false),
            plugin,
            rename,
            global_search,
            call_hierarchy_data: CallHierarchyData {
                root: cx.create_rw_signal(None),
                common: common.clone(),
                scroll_to_line: cx.create_rw_signal(None),
            },
            about_data,
            alert_data,
            layout_rect: cx.create_rw_signal(Rect::ZERO),
            title_height,
            status_height,
            proxy,
            set_config,
            progresses: cx.create_rw_signal(IndexMap::new()),
            messages,
            common,
        };
        window_tab_data.follow_comments(cx);
        window_tab_data
            .common
            .kept_soon
            .begin(KeepsTab(window_tab_data.clone()));
        {
            let message = window_tab_data.source_control.message;
            let composed = window_tab_data.source_control.composed;
            let kept_soon = window_tab_data.common.kept_soon.clone();
            cx.create_effect(move |_| {
                message.track();
                composed.with(|_| ());
                kept_soon.has_changed();
            });
        }
        window_tab_data.review.follow_asked(cx);
        window_tab_data.review.follow_front(cx);
        window_tab_data.review.follow_first_open(cx);

        {
            let focus = window_tab_data.common.focus;
            let active_editor = window_tab_data.main_split.active_editor;
            let rename_active = window_tab_data.rename.active;
            let internal_command = window_tab_data.common.internal_command;
            cx.create_effect(move |_| {
                let focus = focus.get();
                active_editor.track();
                internal_command.send(InternalCommand::ResetBlinkCursor);

                if focus != Focus::Rename && rename_active.get_untracked() {
                    rename_active.set(false);
                }
            });
        }

        {
            let editors = window_tab_data.main_split.editors;
            let common = window_tab_data.common.clone();
            cx.create_effect(move |before: Option<(bool, bool)>| {
                let is_modal = common.config.with(|config| config.core.modal);
                let now = (is_modal, common.is_reviewing());
                let has_review = |(_, is_reviewing): (bool, bool)| is_reviewing;
                if before.is_some_and(|before| {
                    before != now && (has_review(before) || has_review(now))
                }) {
                    let editors = editors.0.get_untracked();
                    editors.values().for_each(EditorData::take_the_mode_left);
                }
                now
            });
        }

        {
            let panel = window_tab_data.panel.clone();
            let review = window_tab_data.review.clone();
            let common = window_tab_data.common.clone();
            let shown = cx.create_memo(move |_| {
                panel.is_panel_shown(&PanelKind::Review, true)
            });
            cx.create_effect(move |_| {
                let is_asked = shown.get() || common.is_reviewing();
                let base = is_asked.then(|| review.choice());
                Effect::untrack(|| review.set_base(base));
            });
            window_tab_data
                .review
                .list_comments(cx, move || shown.get());
        }

        {
            let panel = window_tab_data.panel.clone();
            let review = window_tab_data.review.clone();
            let is_tab_in_front = window_tab_data.is_in_front;
            let is_window_in_front =
                window_tab_data.common.window_common.is_in_front;
            let sight = cx.create_memo(move |_| {
                let is_shown = panel.is_panel_shown(&PanelKind::Branches, true)
                    && is_tab_in_front.get();
                match (is_shown, is_window_in_front.get()) {
                    (false, _) => Sight::No,
                    (true, true) => Sight::Front,
                    (true, false) => Sight::Behind,
                }
            });
            let all_work = &window_tab_data.all_work;
            let bases = move || review.chosen_bases();
            all_work.ask_while(cx, move || sight.get(), bases);
            all_work.ask_github_while(cx, move || sight.get() == Sight::Front);
            let is_cleaned = window_tab_data.clean_up.is_open;
            all_work.search_while(cx, move || {
                sight.get() == Sight::Front && !is_cleaned.get()
            });
            let clean_up = &window_tab_data.clean_up;
            clean_up.look_while(move || sight.get() != Sight::No);
            if window_tab_data.workspace.path.is_some() {
                clean_up.ask_for_lines();
            }
        }
        window_tab_data.follow_looking(cx);

        window_tab_data.main_split.turn_what_is_in_sight();

        {
            let window_tab_data = window_tab_data.clone();
            window_tab_data.common.lapce_command.listen(move |cmd| {
                window_tab_data.run_lapce_command(cmd);
            });
        }

        {
            let window_tab_data = window_tab_data.clone();
            window_tab_data.common.workbench_command.listen(move |cmd| {
                window_tab_data.run_workbench_command(cmd, None);
            });
        }

        {
            let window_tab_data = window_tab_data.clone();
            let internal_command = window_tab_data.common.internal_command;
            internal_command.listen(move |cmd| {
                window_tab_data.run_internal_command(cmd);
            });
        }

        {
            let window_tab_data = window_tab_data.clone();
            let notification = window_tab_data.proxy.notification;
            cx.create_effect(move |_| {
                notification.with(|rpc| {
                    if let Some(notice) = rpc.as_ref() {
                        window_tab_data.handle_core_notification(&notice.rpc);
                        notice.applied();
                    }
                });
            });
        }

        window_tab_data
    }

    pub fn reload_config(&self) {
        let db = LapceDb::global();

        let disabled_volts = db.get_disabled_volts().unwrap_or_default();
        let workspace_disabled_volts = db
            .get_workspace_disabled_volts(&self.workspace)
            .unwrap_or_default();
        let mut all_disabled_volts = disabled_volts;
        all_disabled_volts.extend(workspace_disabled_volts);

        let config = LapceConfig::load(
            &self.workspace,
            &all_disabled_volts,
            &self.common.window_common.extra_plugin_paths,
        );
        self.common.keypress.update(|keypress| {
            keypress.update_keymaps(&config);
        });

        let mut change_plugins = Vec::new();
        for (key, configs) in self.common.config.get_untracked().plugins.iter() {
            if config
                .plugins
                .get(key)
                .map(|x| x != configs)
                .unwrap_or_default()
            {
                change_plugins.push(key.clone());
            }
        }
        self.set_config.set(Arc::new(config.clone()));
        if !change_plugins.is_empty() {
            self.common
                .proxy
                .update_plugin_configs(config.plugins.clone());
            if config.core.auto_reload_plugin {
                let mut plugin_metas: HashMap<
                    String,
                    lapce_rpc::plugin::VoltMetadata,
                > = self
                    .plugin
                    .installed
                    .get_untracked()
                    .values()
                    .map(|x| {
                        let meta = x.meta.get_untracked();
                        (meta.name.clone(), meta)
                    })
                    .collect();
                for name in change_plugins {
                    if let Some(meta) = plugin_metas.remove(&name) {
                        self.common.proxy.reload_volt(meta);
                    } else {
                        tracing::error!("not found volt metadata of {}", name);
                    }
                }
            }
        }
    }

    pub fn run_lapce_command(&self, cmd: LapceCommand) {
        match cmd.kind {
            CommandKind::Workbench(command) => {
                self.run_workbench_command(command, cmd.data);
            }
            CommandKind::Scroll(_)
            | CommandKind::Focus(_)
            | CommandKind::Edit(_)
            | CommandKind::Move(_) => {
                if self.palette.status.get_untracked() != PaletteStatus::Inactive {
                    self.palette.run_command(&cmd, None, Modifiers::empty());
                } else if let Some(editor_data) =
                    self.main_split.active_editor.get_untracked()
                {
                    editor_data.run_command(&cmd, None, Modifiers::empty());
                } else {
                    // TODO: dispatch to current focused view?
                }
            }
            CommandKind::MotionMode(_) => {}
            CommandKind::MultiSelection(_) => {}
        }
    }

    pub fn run_workbench_command(
        &self,
        cmd: LapceWorkbenchCommand,
        data: Option<Value>,
    ) {
        use LapceWorkbenchCommand::*;
        if cmd.on_text() == OnText::Edits && self.common.is_reviewing_untracked() {
            // Of the others none is about the text.
            let is_of_the_text = matches!(cmd, ChangeFileLineEnding | ReplaceNext);
            let editor = self.main_split.active_editor.get_untracked();
            let why = editor.filter(|_| is_of_the_text);
            let why = why.and_then(|editor| editor.read_only());
            self.refuse_edit(why.unwrap_or(ReadOnly::InReview));
            return;
        }
        match cmd {
            // ==== Modal ====
            EnableModal => {
                let internal_command = self.common.internal_command;
                internal_command.send(InternalCommand::SetModal { modal: true });
            }
            DisableModal => {
                let internal_command = self.common.internal_command;
                internal_command.send(InternalCommand::SetModal { modal: false });
            }

            // ==== Files / Folders ====
            OpenFolder => {
                if !self.workspace.kind.is_remote() {
                    let window_command = self.common.window_common.window_command;
                    let mut options = FileDialog::new().title("Choose a folder").select_directories();
                    options = if let Some(parent) = self.workspace.path.as_ref().and_then(|x| x.parent()) {
                        options.force_starting_directory(parent)
                    } else {
                        options
                    };
                    options.open(move |file| {
                        if let Some(path) = chosen(file) {
                            let workspace = LapceWorkspace {
                                kind: LapceWorkspaceType::Local,
                                path: Some(path),
                                last_open: std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .unwrap()
                                    .as_secs(),
                            };
                            window_command
                                .send(WindowCommand::SetWorkspace { workspace });
                        }
                    });
                } else {
                    self.palette.run(PaletteKind::FileChooser);
                }
            }
            CloseFolder => {
                if !self.workspace.kind.is_remote() {
                    let window_command = self.common.window_common.window_command;
                    let workspace = LapceWorkspace {
                        kind: LapceWorkspaceType::Local,
                        path: None,
                        last_open: 0,
                    };
                    window_command.send(WindowCommand::SetWorkspace { workspace });
                }
            }
            OpenFile => {
                if !self.workspace.kind.is_remote() {
                    let internal_command = self.common.internal_command;
                    let options = FileDialog::new().title("Choose a file");
                    options.open(move |file| {
                        if let Some(path) = chosen(file) {
                            internal_command.send(InternalCommand::OpenFile { path })
                        }
                    });
                } else { // TODO: Force only choosing files?
                    self.palette.run(PaletteKind::FileChooser);
                }
            }
            NewFile => {
                self.main_split.new_file();
            }
            RevealActiveFileInFileExplorer => {
                if let Some(editor_data) = self.main_split.active_editor.get() {
                    let doc = editor_data.file_doc();
                    let path = if let DocContent::File { path, .. } =
                        doc.content.get_untracked()
                    {
                        Some(path)
                    } else {
                        None
                    };
                    let Some(path) = path else { return };
                    let path = path.parent().unwrap_or(&path);

                    open_uri(path);
                }
            }

            SaveAll => {
                let left_out = Rc::new(LeftOut::new(self.common.clone()));
                self.main_split.editors.with_editors_untracked(|editors| {
                    let mut paths = HashSet::new();
                    for (editor_id, editor_data) in editors.iter() {
                        let Some(doc) = editor_data.try_doc_untracked() else {
                            tracing::warn!(
                                "Save All passes over an editor that has ended: {:?}",
                                editor_id
                            );
                            continue;
                        };

                        let should_save = if let DocContent::File { path, .. } =
                            doc.content.get_untracked()
                        {
                            if paths.contains(&path) {
                                false
                            } else {
                                paths.insert(path.clone());
                                true
                            }
                        } else {
                            false
                        };

                        if should_save {
                            editor_data.save_by(
                                SaveBy::SaveAll(left_out.clone()),
                                true,
                                Overwrite::Nothing,
                                Box::new(|| {}),
                            );
                        }
                    }
                });
            }

            // ==== Configuration / Info Files and Folders ====
            OpenSettings => {
                self.main_split.open_settings();
            }
            OpenSettingsFile => {
                if let Some(path) = LapceConfig::settings_file() {
                    self.main_split.jump_to_location(
                        EditorLocation {
                            path,
                            position: None,
                            scroll_offset: None,
                            ignore_unconfirmed: false,
                            same_editor_tab: false,
                        },
                        None,
                    );
                }
            }
            OpenSettingsDirectory => {
                if let Some(dir) = Directory::config_directory() {
                    open_uri(&dir);
                }
            }
            OpenThemeColorSettings => {
                self.main_split.open_theme_color_settings();
            }
            OpenKeyboardShortcuts => {
                self.main_split.open_keymap();
            }
            OpenKeyboardShortcutsFile => {
                if let Some(path) = LapceConfig::keymaps_file() {
                    self.main_split.jump_to_location(
                        EditorLocation {
                            path,
                            position: None,
                            scroll_offset: None,
                            ignore_unconfirmed: false,
                            same_editor_tab: false,
                        },
                        None,
                    );
                }
            }
            OpenLogFile => {
                if let Some(dir) = Directory::logs_directory() {
                    self.open_paths(&[PathObject::from_path(
                        dir.join(format!(
                            "lapce.{}.log",
                            chrono::prelude::Local::now().format("%Y-%m-%d")
                        )),
                        false,
                    )])
                }
            }
            OpenLogsDirectory => {
                if let Some(dir) = Directory::logs_directory() {
                    open_uri(&dir);
                }
            }
            OpenProxyDirectory => {
                if let Some(dir) = Directory::proxy_directory() {
                    open_uri(&dir);
                }
            }
            OpenThemesDirectory => {
                if let Some(dir) = Directory::themes_directory() {
                    open_uri(&dir);
                }
            }
            OpenPluginsDirectory => {
                if let Some(dir) = Directory::plugins_directory() {
                    open_uri(&dir);
                }
            }
            OpenGrammarsDirectory => {
                if let Some(dir) = Directory::grammars_directory() {
                    open_uri(&dir);
                }
            }
            OpenQueriesDirectory => {
                if let Some(dir) = Directory::queries_directory() {
                    open_uri(&dir);
                }
            }

            ExportCurrentThemeSettings => {
                self.main_split.export_theme();
            }
            ToggleInlayHints => {
                let shown = self
                    .common
                    .config
                    .with_untracked(|config| config.editor.enable_inlay_hints);
                LapceConfig::update_file(
                    "editor",
                    "enable-inlay-hints",
                    toml_edit::Value::from(!shown),
                );
            }

            // ==== Window ====
            ReloadWindow => {
                self.common.window_common.window_command.send(
                    WindowCommand::SetWorkspace {
                        workspace: (*self.workspace).clone(),
                    },
                );
            }
            NewWindow => {
                self.common
                    .window_common
                    .window_command
                    .send(WindowCommand::NewWindow);
            }
            CloseWindow => {
                self.common
                    .window_common
                    .window_command
                    .send(WindowCommand::CloseWindow);
            }
            // ==== Window Tabs ====
            NewWindowTab => {
                self.common.window_common.window_command.send(
                    WindowCommand::NewWorkspaceTab {
                        workspace: LapceWorkspace::default(),
                        end: false,
                    },
                );
            }
            CloseWindowTab => {
                self.common
                    .window_common
                    .window_command
                    .send(WindowCommand::CloseWorkspaceTab { index: None });
            }
            NextWindowTab => {
                self.common
                    .window_common
                    .window_command
                    .send(WindowCommand::NextWorkspaceTab);
            }
            PreviousWindowTab => {
                self.common
                    .window_common
                    .window_command
                    .send(WindowCommand::PreviousWorkspaceTab);
            }

            // ==== Editor Tabs ====
            NextEditorTab => {
                if let Some(editor_tab_id) =
                    self.main_split.active_editor_tab.get_untracked()
                {
                    self.main_split.editor_tabs.with_untracked(|editor_tabs| {
                        let Some(editor_tab) = editor_tabs.get(&editor_tab_id)
                        else {
                            return;
                        };

                        let new_index = editor_tab.with_untracked(|editor_tab| {
                            if editor_tab.children.is_empty() {
                                None
                            } else if editor_tab.active
                                == editor_tab.children.len() - 1
                            {
                                Some(0)
                            } else {
                                Some(editor_tab.active + 1)
                            }
                        });

                        if let Some(new_index) = new_index {
                            editor_tab.update(|editor_tab| {
                                editor_tab.active = new_index;
                            });
                        }
                    });
                }
            }
            PreviousEditorTab => {
                if let Some(editor_tab_id) =
                    self.main_split.active_editor_tab.get_untracked()
                {
                    self.main_split.editor_tabs.with_untracked(|editor_tabs| {
                        let Some(editor_tab) = editor_tabs.get(&editor_tab_id)
                        else {
                            return;
                        };

                        let new_index = editor_tab.with_untracked(|editor_tab| {
                            if editor_tab.children.is_empty() {
                                None
                            } else if editor_tab.active == 0 {
                                Some(editor_tab.children.len() - 1)
                            } else {
                                Some(editor_tab.active - 1)
                            }
                        });

                        if let Some(new_index) = new_index {
                            editor_tab.update(|editor_tab| {
                                editor_tab.active = new_index;
                            });
                        }
                    });
                }
            }

            // ==== File Explorer ====
            FileExplorerRename => {
                self.file_explorer.rename_selected();
            }
            FileExplorerTrash => {
                self.file_explorer.trash_selected();
            }

            // ==== Terminal ====
            NewTerminalTab => {
                self.terminal.new_tab(self.terminal.default_profile());
                if !self.panel.is_panel_visible(&PanelKind::Terminal) {
                    self.panel.show_panel(&PanelKind::Terminal);
                }
                self.common.focus.set(Focus::Panel(PanelKind::Terminal));
            }
            CloseTerminalTab => {
                self.terminal.close_tab(None);
                if self
                    .terminal
                    .tab_info
                    .with_untracked(|info| info.tabs.is_empty())
                {
                    if self.panel.is_panel_visible(&PanelKind::Terminal) {
                        self.panel.hide_panel(&PanelKind::Terminal);
                    }
                    self.common.focus.set(Focus::Workbench);
                } else {
                    if !self.panel.is_panel_visible(&PanelKind::Terminal) {
                        self.panel.show_panel(&PanelKind::Terminal);
                    }
                    self.common.focus.set(Focus::Panel(PanelKind::Terminal));
                }
            }
            NextTerminalTab => {
                self.terminal.next_tab();
                if !self.panel.is_panel_visible(&PanelKind::Terminal) {
                    self.panel.show_panel(&PanelKind::Terminal);
                }
                self.common.focus.set(Focus::Panel(PanelKind::Terminal));
            }
            PreviousTerminalTab => {
                self.terminal.previous_tab();
                if !self.panel.is_panel_visible(&PanelKind::Terminal) {
                    self.panel.show_panel(&PanelKind::Terminal);
                }
                self.common.focus.set(Focus::Panel(PanelKind::Terminal));
            }

            // ==== Remote ====
            ConnectSshHost => {
                self.palette.run(PaletteKind::SshHost);
            }
            #[cfg(windows)]
            ConnectWslHost => {
                self.palette.run(PaletteKind::WslHost);
            }
            DisconnectRemote => {
                self.common.window_common.window_command.send(
                    WindowCommand::SetWorkspace {
                        workspace: LapceWorkspace {
                            kind: LapceWorkspaceType::Local,
                            path: None,
                            last_open: 0,
                        },
                    },
                );
            }

            // ==== Palette Commands ====
            PaletteHelp => self.palette.run(PaletteKind::PaletteHelp),
            PaletteHelpAndFile => self.palette.run(PaletteKind::HelpAndFile),
            PaletteLine => {
                self.palette.run(PaletteKind::Line);
            }
            Palette => {
                self.palette.run(PaletteKind::File);
            },
            PaletteSymbol => {
                self.palette.run(PaletteKind::DocumentSymbol);
            }
            PaletteWorkspaceSymbol => {
                self.palette.run(PaletteKind::WorkspaceSymbol);
            }
            PaletteCommand => {
                self.palette.run(PaletteKind::Command);
            }
            PaletteWorkspace => {
                self.palette.run(PaletteKind::Workspace);
            }
            PaletteRunAndDebug => {
                self.palette.run(PaletteKind::RunAndDebug);
            }
            PaletteSCMReferences => {
                self.palette.run(PaletteKind::SCMReferences);
            }
            ChangeColorTheme => {
                self.palette.run(PaletteKind::ColorTheme);
            }
            ChangeIconTheme => {
                self.palette.run(PaletteKind::IconTheme);
            }
            ChangeFileLanguage => {
                self.palette.run(PaletteKind::Language);
            }
            ChangeFileLineEnding => {
                let editor = self.main_split.active_editor.get_untracked();
                let why = editor.as_ref().and_then(|editor| {
                    editor.doc().content.with_untracked(|content| match content {
                        DocContent::History(_) => {
                            Some(editor.read_only().unwrap_or(ReadOnly::Old))
                        }
                        DocContent::Both { .. } => editor.read_only(),
                        _ => None,
                    })
                });
                if let Some((editor, why)) = editor.zip(why) {
                    editor.show_note(Why::ReadOnly(why));
                    return;
                }
                self.palette.run(PaletteKind::LineEnding);
            }
            DiffFiles => self.palette.run(PaletteKind::DiffFiles),

            // ==== Running / Debugging ====
            RunAndDebugRestart => {
                let active_term = self.terminal.debug.active_term.get_untracked();
                if let Some(is_debug) = active_term
                    .and_then(|term_id| self.terminal.restart_run_debug(term_id))
                {
                    self.panel.show_panel(&PanelKind::Terminal);
                    if is_debug {
                        self.panel.show_panel(&PanelKind::Debug);
                    }
                } else {
                    self.palette.run(PaletteKind::RunAndDebug);
                }
            }
            RunAndDebugStop => {
                let active_term = self.terminal.debug.active_term.get_untracked();
                if let Some(term_id) = active_term {
                    self.terminal.stop_run_debug(term_id);
                }
            }

            // ==== UI ====
            ZoomIn => {
                let mut scale =
                    self.common.window_common.window_scale.get_untracked();
                scale += 0.1;
                if scale > 4.0 {
                    scale = 4.0
                }
                self.common.window_common.window_scale.set(scale);

                LapceConfig::update_file(
                    "ui",
                    "scale",
                    toml_edit::Value::from(scale),
                );
            }
            ZoomOut => {
                let mut scale =
                    self.common.window_common.window_scale.get_untracked();
                scale -= 0.1;
                if scale < 0.1 {
                    scale = 0.1
                }
                self.common.window_common.window_scale.set(scale);

                LapceConfig::update_file(
                    "ui",
                    "scale",
                    toml_edit::Value::from(scale),
                );
            }
            ZoomReset => {
                self.common.window_common.window_scale.set(1.0);

                LapceConfig::update_file(
                    "ui",
                    "scale",
                    toml_edit::Value::from(1.0),
                );
            }

            ToggleMaximizedPanel => {
                if let Some(data) = data {
                    if let Ok(kind) = serde_json::from_value::<PanelKind>(data) {
                        self.panel.toggle_maximize(&kind);
                    }
                } else {
                    self.panel.toggle_active_maximize();
                }
            }
            HidePanel => {
                if let Some(data) = data {
                    if let Ok(kind) = serde_json::from_value::<PanelKind>(data) {
                        self.hide_panel(kind);
                    }
                }
            }
            ShowPanel => {
                if let Some(data) = data {
                    if let Ok(kind) = serde_json::from_value::<PanelKind>(data) {
                        self.show_panel(kind);
                    }
                }
            }
            TogglePanelFocus => {
                if let Some(data) = data {
                    if let Ok(kind) = serde_json::from_value::<PanelKind>(data) {
                        self.toggle_panel_focus(kind);
                    }
                }
            }
            TogglePanelVisual => {
                if let Some(data) = data {
                    if let Ok(kind) = serde_json::from_value::<PanelKind>(data) {
                        self.toggle_panel_visual(kind);
                    }
                }
            }
            TogglePanelLeftVisual => {
                self.toggle_container_visual(&PanelContainerPosition::Left);
            }
            TogglePanelRightVisual => {
                self.toggle_container_visual(&PanelContainerPosition::Right);
            }
            TogglePanelBottomVisual => {
                self.toggle_container_visual(&PanelContainerPosition::Bottom);
            }
            ToggleTerminalFocus => {
                let sending = &self.common.window_common.sending;
                if !(self.is_panel_focused(PanelKind::Terminal)
                    && sending.go_back(self))
                {
                    self.toggle_panel_focus(PanelKind::Terminal);
                }
            }
            ToggleSourceControlFocus => {
                self.toggle_panel_focus(PanelKind::SourceControl);
            }
            ToggleBranchesFocus => {
                self.toggle_panel_focus(PanelKind::Branches);
                if self.is_panel_focused(PanelKind::Branches)
                    && !self.clean_up.is_open.get_untracked()
                {
                    work_search::take_keys(self.all_work.search);
                }
            }
            ToggleReviewFocus => {
                self.toggle_panel_focus(PanelKind::Review);
            }
            TogglePluginFocus => {
                self.toggle_panel_focus(PanelKind::Plugin);
            }
            ToggleFileExplorerFocus => {
                self.toggle_panel_focus(PanelKind::FileExplorer);
            }
            ToggleProblemFocus => {
                self.toggle_panel_focus(PanelKind::Problem);
            }
            ReplaceNext => {
                let main_split = &self.main_split;
                let editor = main_split.active_editor.get_untracked();
                if let Some(editor) = editor
                    && self.common.find.visual.get_untracked()
                {
                    let text = main_split.replace_editor.text().to_string();
                    editor.replace_next(&text);
                }
            }
            ToggleSearchFocus => {
                self.toggle_panel_focus(PanelKind::Search);
            }
            ToggleTerminalVisual => {
                self.toggle_panel_visual(PanelKind::Terminal);
            }
            ToggleSourceControlVisual => {
                self.toggle_panel_visual(PanelKind::SourceControl);
            }
            ToggleBranchesVisual => {
                self.toggle_panel_visual(PanelKind::Branches);
            }
            ToggleReviewVisual => {
                self.toggle_panel_visual(PanelKind::Review);
            }
            TogglePluginVisual => {
                self.toggle_panel_visual(PanelKind::Plugin);
            }
            ToggleFileExplorerVisual => {
                self.toggle_panel_visual(PanelKind::FileExplorer);
            }
            ToggleProblemVisual => {
                self.toggle_panel_visual(PanelKind::Problem);
            }
            ToggleDebugVisual => {
                self.toggle_panel_visual(PanelKind::Debug);
            }
            ToggleSearchVisual => {
                self.toggle_panel_visual(PanelKind::Search);
            }
            FocusEditor => {
                self.common.focus.set(Focus::Workbench);
            }
            FocusTerminal => {
                self.common.focus.set(Focus::Panel(PanelKind::Terminal));
            }
            OpenUIInspector => {
                self.common.view_id.get_untracked().inspect();
            }
            ShowEnvironment => {
                self.main_split.show_env();
            }

            // ==== Source Control ====
            SourceControlInit => {
                self.proxy.proxy_rpc.git_init();
            }
            CheckoutReference => match data {
                Some(reference) => {
                    if let Some(reference) = reference.as_str() {
                        self.proxy.proxy_rpc.git_checkout(reference.to_string());
                    }
                }
                None => error!("No ref provided"),
            },
            SourceControlCommit => {
                self.source_control.commit();
            }
            SourceControlCopyActiveFileRemoteUrl => {
                self.with_active_file_remote_url(|url| {
                    SystemClipboard::new().put_string(url);
                });
            }
            SourceControlDiscardActiveFileChanges => {
                self.discard_active_file_changes();
            }
            SourceControlDiscardTargetFileChanges => {
                if let Some(diff) = data
                    .and_then(|data| serde_json::from_value::<FileDiff>(data).ok())
                {
                    self.discard_changes(diff);
                }
            }

            // ==== Review ====
            ToggleReview => self.toggle_review(),
            SignInToGithub => self.sign_in_to_github(None),
            CleanUp => {
                self.show_panel(PanelKind::Branches);
                self.clean_up.open();
            }
            GetGh => {
                let uri = "https://cli.github.com".to_string();
                let command = InternalCommand::OpenWebUri { uri };
                self.common.internal_command.send(command);
            }
            ReviewChooseBase => {
                self.palette.run(PaletteKind::ReviewBase);
            }
            ReviewToggleTree => self.review.toggle_tree(),
            ReviewNextFile => self.review_step(Step::Next),
            ReviewPreviousFile => self.review_step(Step::Previous),
            DiffSideBySide => self.show_diffs_as(|_| DiffView::SideBySide),
            DiffUnified => self.show_diffs_as(|_| DiffView::Unified),
            DiffFullFile => self.show_diffs_as(|_| DiffView::FullFile),
            NextDiffView => self.show_diffs_as(DiffView::next),
            Comment => self.comment(),
            UndoReview => self.review.undo(),
            MarkChange => self.mark_in_the_text(ReviewData::mark_change),
            MarkFunction => self.mark_in_the_text(ReviewData::mark_function),
            MarkFile => self.review.mark_file(),
            MarkAll => self.review.act_on_all(Whole::Mark),
            NextOpenChange => self.review.go_to_next_open_change(),
            NextComment => self.review.go_to_next_comment(),
            CopyComments => self.review.copy_comments(false),
            CopyAllComments => self.review.copy_comments(true),
            SendComments => self.review.send_comments(false, false),
            SendAllComments => self.review.send_comments(true, false),
            SendCommentsTo => self.review.send_comments(false, true),
            OtherSideOfDiff => {
                if let Some(diff) = Effect::untrack(|| self.main_split.active_diff())
                {
                    diff.go_to_other_side();
                }
            }

            // ==== UI ====
            ShowAbout => {
                self.about_data.open();
            }

            // ==== Updating ====
            RestartToUpdate => {
                let window_command = self.common.window_common.window_command;
                window_command.send(WindowCommand::RestartToUpdate);
            }

            // ==== Movement ====
            #[cfg(target_os = "macos")]
            InstallToPATH => {
                self.common.internal_command.send(
                    InternalCommand::ExecuteProcess {
                        program: String::from("osascript"),
                        arguments: install_to_path_arguments(
                            std::env::args().next().unwrap(),
                        ),
                    }
                )
            }
            #[cfg(target_os = "macos")]
            UninstallFromPATH => {
                self.common.internal_command.send(
                    InternalCommand::ExecuteProcess {
                        program: String::from("osascript"),
                        arguments: vec![String::from("-e"), String::from(r#"do shell script "rm /usr/local/bin/lapce" with administrator privileges"#)],
                    }
                )
            }
            JumpLocationForward => {
                self.main_split.jump_location_forward(false);
            }
            JumpLocationBackward => {
                self.main_split.jump_location_backward(false);
            }
            JumpLocationForwardLocal => {
                self.main_split.jump_location_forward(true);
            }
            JumpLocationBackwardLocal => {
                self.main_split.jump_location_backward(true);
            }
            NextError => {
                self.main_split.next_error();
            }
            PreviousError => {
                self.main_split.previous_error();
            }
            Quit => {
                self.common
                    .window_common
                    .window_command
                    .send(WindowCommand::Quit);
            }
            RevealInPanel => {
                if let Some(editor_data) =
                    self.main_split.active_editor.get_untracked()
                {
                    self.show_panel(PanelKind::FileExplorer);
                    self.panel
                        .section_open(PanelSection::FileExplorer).update(|x| {
                        *x = true;
                    });
                    if let DocContent::File {path, ..} = editor_data.file_doc().content.get_untracked() {
                        self.file_explorer.reveal_in_file_tree(path);
                    }
                }
            }
            SourceControlOpenActiveFileRemoteUrl => {
                self.with_active_file_remote_url(|url| {
                    if let Err(err) = open::that(url) {
                        error!("Failed to open file in github: {}", err);
                    }
                });
            }
            RevealInFileExplorer => {
                if let Some(editor_data) =
                    self.main_split.active_editor.get_untracked()
                {
                    if let DocContent::File {path, ..} = editor_data.file_doc().content.get_untracked() {
                        let path = path.parent().unwrap_or(&path);
                        if !path.exists() {
                            return;
                        }
                        if let Err(err) = open::that(path) {
                            error!(
                            "Failed to reveal file in system file explorer: {}",
                            err
                        );
                        }
                    }
                }
            }
            ShowCallHierarchy => {
                if let Some(editor_data) =
                    self.main_split.active_editor.get_untracked()
                {
                    editor_data.call_hierarchy(self.clone());
                }
            }
            FindReferences => {
                if let Some(editor_data) =
                    self.main_split.active_editor.get_untracked()
                {
                    editor_data.find_reference(self.clone());
                }
            }
            GoToImplementation => {
                if let Some(editor_data) =
                    self.main_split.active_editor.get_untracked()
                {
                    editor_data.go_to_implementation(self.clone());
                }
            }
            RunInTerminal => {
                if let Some(editor_data) =
                    self.main_split.active_editor.get_untracked()
                {
                    let name = editor_data.word_at_cursor();
                    if !name.is_empty() {
                        let mut args_str = name.split(" ");
                        let program = args_str.next().map(|x| x.to_string()).unwrap();
                        let args: Vec<String> = args_str.map(|x| x.to_string()).collect();
                        let args = if args.is_empty() {
                            None
                        } else {
                            Some(args)
                        };

                        let config = RunDebugConfig {
                            ty: None,
                            name,
                            program,
                            args,
                            cwd: None,
                            env: None,
                            prelaunch: None,
                            debug_command: None,
                            dap_id: Default::default(),
                            tracing_output: false,
                            config_source: ConfigSource::RunInTerminal,
                        };
                        self.common
                            .internal_command
                            .send(InternalCommand::RunAndDebug { mode: RunDebugMode::Run, config });
                    }
                }
            }
            GoToLocation => {
                if let Some(editor_data) =
                    self.main_split.active_editor.get_untracked()
                {
                    let Some((path, offset)) = editor_data.place_in_file() else {
                        return;
                    };
                    let internal_command = self.common.internal_command;

                    internal_command.send(InternalCommand::MakeConfirmed);
                    internal_command.send(InternalCommand::GoToLocation { location: EditorLocation {
                        path,
                        position: Some(EditorPosition::Offset(offset)),
                        scroll_offset: None,
                        ignore_unconfirmed: false,
                        same_editor_tab: false,
                    } });
                }
            }
            AddRunDebugConfig => {
                if let Some(editor_data) =
                    self.main_split.active_editor.get_untracked()
                {
                    editor_data.receive_char(DEFAULT_RUN_TOML);
                }
            }

            JumpHighlightNext => {
                if let Some(editor_data) =
                    self.main_split.active_editor.get_untracked()
                {
                    editor_data.jump_highlight(InlineFindDirection::Right);
                }
            }
            JumpHighlightPrev => {
                if let Some(editor_data) =
                    self.main_split.active_editor.get_untracked()
                {
                    editor_data.jump_highlight(InlineFindDirection::Left);
                }
            }
        }
    }

    pub fn run_internal_command(&self, cmd: InternalCommand) {
        let cx = self.scope;
        match cmd {
            InternalCommand::ReloadConfig => {
                self.reload_config();
            }
            InternalCommand::EditInFocus { command } => {
                self.edit_in_focus(command);
            }
            InternalCommand::UpdateLogLevel { level } => {
                // TODO: implement logging panel, runtime log level change
                debug!("{level}");
            }
            InternalCommand::MakeConfirmed => {
                if let Some(editor) = self.main_split.active_editor.get_untracked() {
                    editor.confirmed.set(true);
                }
            }
            InternalCommand::OpenFile { path } => {
                self.main_split.jump_to_location(
                    EditorLocation {
                        path,
                        position: None,
                        scroll_offset: None,
                        ignore_unconfirmed: false,
                        same_editor_tab: false,
                    },
                    None,
                );
            }
            InternalCommand::OpenAndConfirmedFile { path } => {
                self.main_split.jump_to_location(
                    EditorLocation {
                        path,
                        position: None,
                        scroll_offset: None,
                        ignore_unconfirmed: false,
                        same_editor_tab: false,
                    },
                    None,
                );
                if let Some(editor) = self.main_split.active_editor.get_untracked() {
                    editor.confirmed.set(true);
                }
            }
            InternalCommand::OpenFileInNewTab { path } => {
                self.main_split.jump_to_location(
                    EditorLocation {
                        path,
                        position: None,
                        scroll_offset: None,
                        ignore_unconfirmed: true,
                        same_editor_tab: false,
                    },
                    None,
                );
            }
            InternalCommand::OpenFileChanges {
                old,
                version,
                path,
                is_left_out,
            } => {
                let old = DocHistory { path: old, version };
                let since = Compared { old, is_left_out };
                self.main_split
                    .open_changes(&path, since, DiffOrigin::Elsewhere);
            }
            InternalCommand::SetReviewBase { base } => {
                self.review.choose(base);
                self.panel.show_panel(&PanelKind::Review);
            }
            InternalCommand::LeaveLastChange { step } => {
                self.leave_last_change(step);
            }
            InternalCommand::LeaveReviewedFile { name } => {
                self.review.leave_reviewed(name);
            }
            InternalCommand::ReloadFileExplorer => {
                self.file_explorer.reload();
            }
            InternalCommand::TestPathCreation { new_path } => {
                let naming = self.file_explorer.naming;

                let send = self.scope.create_sender(
                    move |response: Result<ProxyResponse, RpcError>| match response {
                        Ok(_) => {
                            naming.update(Naming::set_ok);
                        }
                        Err(err) => {
                            naming.update(|naming| naming.set_err(err.message));
                        }
                    },
                );

                self.common.proxy.test_create_at_path(new_path, send);
            }
            InternalCommand::FinishRenamePath {
                current_path,
                new_path,
            } => {
                let naming = self.file_explorer.naming;
                if let Some(open) = self.main_split.open_in_a_tab(&new_path) {
                    naming.update(|naming| naming.set_err(open));
                    return;
                }
                let from = current_path.clone();
                let file_explorer = self.file_explorer.clone();
                let main_split = self.main_split.clone();

                let send = self.scope.create_sender(
                    move |response: Result<ProxyResponse, RpcError>| match response {
                        Ok(ProxyResponse::CreatePathResponse { path }) => {
                            main_split.path_renamed(&from, &path);
                            file_explorer.reload();
                            naming.set(Naming::None);
                        }
                        Ok(response) => {
                            tracing::error!("Not a rename's answer: {response:?}");
                        }
                        Err(err) => {
                            naming.update(|naming| naming.set_err(err.message));
                        }
                    },
                );

                naming.update(Naming::set_pending);
                self.common.proxy.rename_path(current_path, new_path, send);
            }
            InternalCommand::FinishNewNode { is_dir, path } => {
                let file_explorer = self.file_explorer.clone();
                let internal_command = self.common.internal_command;

                let send = self.scope.create_sender(
                    move |response: Result<ProxyResponse, RpcError>| {
                        match response {
                            Ok(response) => {
                                file_explorer.reload();
                                file_explorer.naming.set(Naming::None);

                                // Open a new file in the editor
                                if let ProxyResponse::CreatePathResponse { path } =
                                    response
                                {
                                    if !is_dir {
                                        internal_command.send(
                                            InternalCommand::OpenFile { path },
                                        );
                                    }
                                }
                            }
                            Err(err) => {
                                file_explorer
                                    .naming
                                    .update(|naming| naming.set_err(err.message));
                            }
                        }
                    },
                );

                self.file_explorer.naming.update(Naming::set_pending);
                if is_dir {
                    self.common.proxy.create_directory(path, send);
                } else {
                    self.common.proxy.create_file(path, send);
                }
            }
            InternalCommand::FinishDuplicate { source, path } => {
                let file_explorer = self.file_explorer.clone();

                let send = self.scope.create_sender(
                    move |response: Result<_, RpcError>| {
                        if let Err(err) = response {
                            file_explorer
                                .naming
                                .update(|naming| naming.set_err(err.message));
                        } else {
                            file_explorer.reload();
                            file_explorer.naming.set(Naming::None);
                        }
                    },
                );

                self.file_explorer.naming.update(Naming::set_pending);
                self.common.proxy.duplicate_path(source, path, send);
            }
            InternalCommand::GoToLocation { location } => {
                self.main_split.go_to_location(location, None);
            }
            InternalCommand::JumpToLocation { location } => {
                self.main_split.jump_to_location(location, None);
            }
            InternalCommand::PaletteReferences { references } => {
                self.palette.references.set(references);
                self.palette.run(PaletteKind::Reference);
            }
            InternalCommand::Split {
                direction,
                editor_tab_id,
            } => {
                self.main_split.split(direction, editor_tab_id);
            }
            InternalCommand::SplitMove {
                direction,
                editor_tab_id,
            } => {
                self.main_split.split_move(direction, editor_tab_id);
            }
            InternalCommand::SplitExchange { editor_tab_id } => {
                self.main_split.split_exchange(editor_tab_id);
            }
            InternalCommand::EditorTabClose { editor_tab_id } => {
                self.main_split.editor_tab_close(editor_tab_id);
            }
            InternalCommand::EditorTabChildClose {
                editor_tab_id,
                child,
            } => {
                self.main_split
                    .editor_tab_child_close(editor_tab_id, child, &[]);
            }
            InternalCommand::EditorTabCloseByKind {
                editor_tab_id,
                child,
                kind,
            } => {
                self.main_split.editor_tab_child_close_by_kind(
                    editor_tab_id,
                    child,
                    kind,
                );
            }
            InternalCommand::ShowCodeActions {
                offset,
                mouse_click,
                plugin_id,
                code_actions,
            } => {
                let mut code_action = self.code_action.get_untracked();
                code_action.show(plugin_id, code_actions, offset, mouse_click);
                self.code_action.set(code_action);
            }
            InternalCommand::RunCodeAction { plugin_id, action } => {
                self.main_split.run_code_action(plugin_id, action);
            }
            InternalCommand::RefuseEdit => self.refuse_edit(ReadOnly::InReview),
            InternalCommand::ChooseTerminal => {
                self.palette.run(PaletteKind::SendTo);
            }
            InternalCommand::ApplyWorkspaceEdit { edit } => {
                self.main_split.apply_workspace_edit(&edit);
            }
            InternalCommand::ToggleBreakpoint { path, line, offset } => {
                let debug = &self.terminal.debug;
                debug.toggle_breakpoint(path, line, offset, &self.common.proxy);
            }
            InternalCommand::SaveJumpLocation {
                path,
                offset,
                scroll_offset,
            } => {
                self.main_split.save_jump_location(
                    path,
                    offset,
                    Some(scroll_offset),
                );
            }
            InternalCommand::NewTerminal { profile } => {
                self.terminal.new_tab(profile);
            }
            InternalCommand::SplitTerminal { term_id } => {
                self.terminal.split(term_id);
            }
            InternalCommand::SplitTerminalNext { term_id } => {
                self.terminal.split_next(term_id);
            }
            InternalCommand::SplitTerminalPrevious { term_id } => {
                self.terminal.split_previous(term_id);
            }
            InternalCommand::SplitTerminalExchange { term_id } => {
                self.terminal.split_exchange(term_id);
            }
            InternalCommand::RunAndDebug { mode, config } => {
                self.run_and_debug(cx, &mode, &config);
            }
            InternalCommand::StartRename {
                path,
                placeholder,
                position,
                start,
            } if !self.common.is_reviewing_untracked() => {
                self.rename.start(path, placeholder, start, position);
            }
            InternalCommand::StartRename { .. } => {}
            InternalCommand::Search { pattern } => {
                self.main_split.set_find_pattern(pattern);
            }
            InternalCommand::FindEditorReceiveChar { s } => {
                self.main_split.find_editor.receive_char(&s);
            }
            InternalCommand::ReplaceEditorReceiveChar { s } => {
                self.main_split.replace_editor.receive_char(&s);
            }
            InternalCommand::FindEditorCommand {
                command,
                count,
                mods,
            } => {
                self.main_split
                    .find_editor
                    .run_command(&command, count, mods);
            }
            InternalCommand::ReplaceEditorCommand {
                command,
                count,
                mods,
            } => {
                self.main_split
                    .replace_editor
                    .run_command(&command, count, mods);
            }
            InternalCommand::FocusEditorTab { editor_tab_id } => {
                self.main_split.active_editor_tab.set(Some(editor_tab_id));
            }
            InternalCommand::SetColorTheme { name, save } => {
                if save {
                    // The config file is watched
                    LapceConfig::update_file(
                        "core",
                        "color-theme",
                        toml_edit::Value::from(name),
                    );
                } else {
                    let mut new_config = self.common.config.get_untracked();
                    Arc::make_mut(&mut new_config)
                        .set_color_theme(&self.workspace, &name);
                    self.set_config.set(new_config);
                }
            }
            InternalCommand::SetIconTheme { name, save } => {
                if save {
                    // The config file is watched
                    LapceConfig::update_file(
                        "core",
                        "icon-theme",
                        toml_edit::Value::from(name),
                    );
                } else {
                    let mut new_config = self.common.config.get_untracked();
                    Arc::make_mut(&mut new_config)
                        .set_icon_theme(&self.workspace, &name);
                    self.set_config.set(new_config);
                }
            }
            InternalCommand::SetModal { modal } => {
                LapceConfig::update_file(
                    "core",
                    "modal",
                    toml_edit::Value::from(modal),
                );
            }
            InternalCommand::OpenWebUri { uri } => {
                if !uri.is_empty() {
                    match open::that(&uri) {
                        Ok(_) => {
                            trace!(TraceLevel::TRACE, "opened web uri: {uri:?}");
                        }
                        Err(e) => {
                            trace!(
                                TraceLevel::ERROR,
                                "failed to open web uri: {uri:?}, error: {e}"
                            );
                        }
                    }
                }
            }
            InternalCommand::ShowAlert {
                title,
                msg,
                buttons,
                is_warning,
            } => {
                self.show_alert(title, msg, buttons, is_warning);
            }
            InternalCommand::HideAlert => {
                self.alert_data.active.set(false);
            }
            InternalCommand::ShowError { title, message } => {
                let typ = lsp_types::MessageType::ERROR;
                self.show_message(&title, &ShowMessageParams { typ, message });
            }
            InternalCommand::PathDeleted { path } => {
                self.main_split.close_unchanged_in(&path);
            }
            InternalCommand::SaveAs { doc, after } => {
                self.main_split.ask_and_save_as(doc, move || after.go());
            }
            InternalCommand::UpdateProxyStatus { status } => {
                self.common.proxy_status.set(Some(status));
            }
            InternalCommand::DapFrameScopes { dap_id, frame_id } => {
                self.terminal.dap_frame_scopes(dap_id, frame_id);
            }
            InternalCommand::OpenVoltView { volt_id } => {
                self.main_split.open_volt_view(volt_id);
            }
            InternalCommand::ResetBlinkCursor => {
                // All the editors share the blinking information and logic, so we can just reset
                // one of them.
                if let Some(e_data) = self.main_split.active_editor.get_untracked() {
                    e_data.editor.cursor_info.reset();
                }
            }
            InternalCommand::OpenDiffFiles {
                left_path,
                right_path,
            } => self.main_split.open_diff_files(left_path, right_path),
            InternalCommand::ExecuteProcess { program, arguments } => {
                let mut cmd = match std::process::Command::new(program)
                    .args(arguments)
                    .start()
                {
                    Ok(v) => v,
                    Err(e) => {
                        return event!(Level::ERROR, "Failed to spawn process: {e}");
                    }
                };

                match cmd.wait() {
                    Ok(v) => event!(Level::TRACE, "Process exited with status {v}"),
                    Err(e) => {
                        event!(Level::ERROR, "Process exited with an error: {e}")
                    }
                };
            }
            InternalCommand::ClearTerminalBuffer {
                view_id,
                tab_index,
                terminal_index,
            } => {
                let Some(tab) = self.terminal.tab_info.with_untracked(|x| {
                    x.tabs.iter().find_map(|(index, data)| {
                        if index.get_untracked() == tab_index {
                            Some(data.clone())
                        } else {
                            None
                        }
                    })
                }) else {
                    error!("could not find terminal tab data: index={tab_index}");
                    return;
                };
                let Some(raw) = tab.terminals.with_untracked(|x| {
                    x.iter().find_map(|(index, data)| {
                        if index.get_untracked() == terminal_index {
                            Some(data.raw.get_untracked())
                        } else {
                            None
                        }
                    })
                }) else {
                    error!("could not find terminal data: index={terminal_index}");
                    return;
                };
                raw.write().term.reset_state();
                view_id.request_paint();
            }
            InternalCommand::StopTerminal { term_id } => {
                self.terminal.stop_run_debug(term_id);
            }
            InternalCommand::RestartTerminal { term_id } => {
                if let Some(is_debug) = self.terminal.restart_run_debug(term_id) {
                    self.panel.show_panel(&PanelKind::Terminal);
                    if is_debug {
                        self.panel.show_panel(&PanelKind::Debug);
                    }
                } else {
                    self.palette.run(PaletteKind::RunAndDebug);
                }
            }
            InternalCommand::CallHierarchyIncoming { item_id } => {
                self.call_hierarchy_incoming(item_id);
            }
        }
    }

    fn handle_core_notification(&self, rpc: &CoreNotification) {
        let cx = self.scope;
        match rpc {
            CoreNotification::ProxyStatus { status } => {
                self.common.proxy_status.set(Some(status.to_owned()));
            }
            CoreNotification::DiffInfo { diff } => {
                self.source_control.branch.set(diff.head.clone());
                self.source_control
                    .branches
                    .set(diff.branches.iter().cloned().collect());
                self.source_control
                    .tags
                    .set(diff.tags.iter().cloned().collect());
                self.source_control.file_diffs.update(|file_diffs| {
                    *file_diffs = diff
                        .diffs
                        .iter()
                        .cloned()
                        .map(|diff| {
                            let checked =
                                file_diffs.get(diff.path()).is_none_or(|(_, c)| *c);
                            (diff.path().clone(), (diff, checked))
                        })
                        .collect();
                });

                let docs = self.main_split.docs.get_untracked();
                for (_, doc) in docs {
                    doc.retrieve_head();
                }
                self.main_split.follow_head(|path| {
                    self.source_control.file_diffs.with_untracked(
                        |diffs| match diffs.get(path) {
                            Some((FileDiff::Renamed { old, .. }, _)) => old.clone(),
                            _ => path.to_path_buf(),
                        },
                    )
                });
            }
            CoreNotification::PieceOfWork { work, now } => {
                self.review.receive_work(work, *now);
            }
            CoreNotification::Review {
                base,
                review,
                read,
                texts,
            } => {
                self.review.receive(base, review, *read, texts);
            }
            CoreNotification::AllWork { all, now } => {
                self.all_work.receive(all, *now);
            }
            CoreNotification::FromGithub {
                repositories,
                branches,
                program,
            } => {
                self.all_work
                    .receive_from_github(repositories, branches, program);
            }
            CoreNotification::WorktreeWalked { walked } => {
                self.clean_up.receive_walked(walked);
            }
            CoreNotification::CleanedUp { line } => {
                self.clean_up.receive_line(line.clone());
            }
            CoreNotification::WorkChanged {
                changed,
                gone,
                is_all,
                now,
            } => {
                self.all_work.receive_changes(changed, gone, *is_all, *now);
            }
            CoreNotification::CompletionResponse {
                request_id,
                input,
                resp,
                plugin_id,
            } => {
                self.common.completion.update(|completion| {
                    completion.receive(*request_id, input, resp, *plugin_id);
                });

                let completion = self.common.completion.get_untracked();
                let editor_data = completion
                    .latest_editor_id
                    .and_then(|id| self.main_split.editors.editor_untracked(id));
                if let Some(editor_data) = editor_data {
                    let cursor_offset =
                        editor_data.cursor().with_untracked(|c| c.offset());
                    completion
                        .update_document_completion(&editor_data, cursor_offset);
                }
            }
            CoreNotification::PublishDiagnostics { diagnostics } => {
                let path = path_from_url(&diagnostics.uri);
                let diagnostics: im::Vector<EditorDiagnostic> = diagnostics
                    .diagnostics
                    .clone()
                    .into_iter()
                    .sorted_by_key(|d| d.range.start)
                    .map(EditorDiagnostic::from)
                    .collect();

                Effect::batch(|| {
                    self.main_split
                        .get_diagnostic_data(&path)
                        .diagnostics
                        .set(diagnostics.into());

                    // inform the document about the diagnostics
                    if let Some(doc) = self
                        .main_split
                        .docs
                        .with_untracked(|docs| docs.get(&path).cloned())
                    {
                        doc.init_diagnostics();
                    }
                });
            }
            CoreNotification::ServerStatus { params } => {
                if params.is_ok() {
                    // todo filter by language
                    self.main_split.docs.with_untracked(|x| {
                        for doc in x.values() {
                            doc.get_code_lens();
                            doc.get_document_symbol();
                            doc.get_semantic_styles();
                            doc.get_folding_range();
                            doc.get_inlay_hints();
                        }
                    });
                }
            }
            CoreNotification::ServersChanged {} => {
                let docs = self.main_split.docs.get_untracked();
                for doc in docs.values() {
                    doc.renew_what_servers_gave();
                }
                if let Some(editor) = self.main_split.active_editor.get_untracked() {
                    editor.ask_again_for_completions();
                }
            }
            CoreNotification::TerminalProcessStopped { term_id, exit_code } => {
                debug!("TerminalProcessStopped {:?}, {:?}", term_id, exit_code);
                if let Err(err) = self
                    .common
                    .term_tx
                    .send((*term_id, TermEvent::CloseTerminal))
                {
                    tracing::error!("{:?}", err);
                }
                self.terminal.terminal_stopped(term_id, *exit_code);
                if self
                    .terminal
                    .tab_info
                    .with_untracked(|info| info.tabs.is_empty())
                {
                    if self.panel.is_panel_visible(&PanelKind::Terminal) {
                        self.panel.hide_panel(&PanelKind::Terminal);
                    }
                    self.common.focus.set(Focus::Workbench);
                }
            }
            CoreNotification::TerminalLaunchFailed { term_id, error } => {
                self.terminal.launch_failed(term_id, error);
            }
            CoreNotification::RunInTerminal { config } => {
                self.run_in_terminal(cx, &RunDebugMode::Debug, config, true);
            }
            CoreNotification::TerminalProcessId {
                term_id,
                process_id,
            } => {
                self.terminal.set_process_id(term_id, *process_id);
            }
            CoreNotification::DapStopped {
                dap_id,
                stopped,
                stack_frames,
                variables,
            } => {
                self.show_panel(PanelKind::Debug);
                self.terminal
                    .dap_stopped(dap_id, stopped, stack_frames, variables);
            }
            CoreNotification::OpenPaths { paths } => {
                self.open_paths(paths);
            }
            CoreNotification::DapContinued { dap_id } => {
                self.terminal.dap_continued(dap_id);
            }
            CoreNotification::DapBreakpointsResp {
                path, breakpoints, ..
            } => {
                self.terminal.debug.breakpoints.update(|all_breakpoints| {
                    if let Some(current_breakpoints) = all_breakpoints.get_mut(path)
                    {
                        let mut line_changed = HashSet::new();
                        let mut i = 0;
                        for (_, current_breakpoint) in current_breakpoints.iter_mut()
                        {
                            if !current_breakpoint.active {
                                continue;
                            }
                            if let Some(breakpoint) = breakpoints.get(i) {
                                current_breakpoint.id = breakpoint.id;
                                current_breakpoint.verified = breakpoint.verified;
                                current_breakpoint
                                    .message
                                    .clone_from(&breakpoint.message);
                                if let Some(new_line) = breakpoint.line {
                                    if current_breakpoint.line + 1 != new_line {
                                        line_changed.insert(current_breakpoint.line);
                                        current_breakpoint.line =
                                            new_line.saturating_sub(1);
                                    }
                                }
                            }
                            i += 1;
                        }
                        for line in line_changed {
                            if let Some(changed) = current_breakpoints.remove(&line)
                            {
                                current_breakpoints.insert(changed.line, changed);
                            }
                        }
                    }
                });
            }
            CoreNotification::OpenFileChanged {
                path,
                content,
                on_disk,
            } => {
                self.main_split
                    .open_file_changed(path, content, on_disk.clone());
            }
            CoreNotification::VoltInstalled { volt, icon } => {
                self.plugin.volt_installed(volt, icon);
            }
            CoreNotification::VoltInstalling { volt, error } => {
                self.plugin.volt_not_installed(volt, error);
            }
            CoreNotification::VoltRemoved { volt, .. } => {
                self.plugin.volt_removed(volt);
            }
            CoreNotification::WorkDoneProgress { progress } => {
                self.update_progress(progress);
            }
            CoreNotification::ShowMessage { title, message } => {
                self.show_message(title, message);
            }
            CoreNotification::Log {
                level,
                message,
                target,
            } => {
                use lapce_rpc::core::LogLevel;
                use tracing_log::log::{Level, log};

                let target = target.clone().unwrap_or(String::from("unknown"));

                match level {
                    LogLevel::Trace => {
                        log!(target: &target, Level::Trace, "{}", message);
                    }
                    LogLevel::Debug => {
                        log!(target: &target, Level::Debug, "{}", message);
                    }
                    LogLevel::Info => {
                        log!(target: &target, Level::Info, "{}", message);
                    }
                    LogLevel::Warn => {
                        log!(target: &target, Level::Warn, "{}", message);
                    }
                    LogLevel::Error => {
                        log!(target: &target, Level::Error, "{}", message);
                    }
                }
            }
            CoreNotification::LogMessage { message, target } => {
                use lsp_types::MessageType;
                use tracing_log::log::{Level, log};
                match message.typ {
                    MessageType::ERROR => {
                        log!(target: target, Level::Error, "{}", message.message)
                    }
                    MessageType::WARNING => {
                        log!(target: target, Level::Warn, "{}", message.message)
                    }
                    MessageType::INFO => {
                        log!(target: target, Level::Info, "{}", message.message)
                    }
                    MessageType::DEBUG => {
                        log!(target: target, Level::Debug, "{}", message.message)
                    }
                    MessageType::LOG => {
                        log!(target: target, Level::Debug, "{}", message.message)
                    }
                    _ => {}
                }
            }
            CoreNotification::WorkspaceFileChange => {
                self.file_explorer.reload();
            }
            _ => {}
        }
    }

    /// Sends an input method's event to what has Lapce's keyboard focus, as [`Self::key_down`]
    /// sends key presses; dropped when that takes no text.
    pub fn ime(&self, event: &ImeEvent) {
        if self.alert_data.active.get_untracked() {
            return;
        }
        let send = |focus: &dyn KeyPressFocus| match event {
            ImeEvent::Preedit { text, cursor } => focus.ime_preedit(text, *cursor),
            ImeEvent::Commit(text) => focus.ime_commit(text),
            _ => {}
        };
        match self.common.focus.get_untracked() {
            Focus::Workbench => {
                let Some(editor) = self.main_split.key_editor() else {
                    return;
                };
                let find = &self.common.find;
                if find.visual.get_untracked() && editor.find_focus.get_untracked() {
                    if find.replace_focus.get_untracked() {
                        send(&self.main_split.replace_editor);
                    } else {
                        send(&self.main_split.find_editor);
                    }
                } else {
                    send(&editor);
                }
            }
            Focus::Palette => send(&self.palette),
            Focus::Rename => send(&self.rename),
            Focus::Panel(PanelKind::Search) => send(&self.global_search),
            Focus::Panel(PanelKind::Plugin) => send(&self.plugin),
            Focus::Panel(PanelKind::SourceControl) => send(&self.source_control),
            Focus::Panel(PanelKind::FileExplorer) => send(&self.file_explorer),
            Focus::Panel(PanelKind::Terminal) => {
                let tab = self.terminal.active_tab(false);
                if let Some(terminal) =
                    tab.and_then(|tab| tab.active_terminal(false))
                {
                    send(&terminal);
                }
            }
            _ => {}
        }
    }

    /// What Lapce sends keys to for its focus, tracked.
    pub fn focus_target(&self) -> Option<FocusTarget> {
        if self.alert_data.active.get() {
            return Some(FocusTarget::Alert);
        }
        self.focus_state_target()
    }

    /// What Lapce's focus state sends keys to, tracked: [`WindowTabData::focus_target`] with no
    /// alert showing.
    pub fn focus_state_target(&self) -> Option<FocusTarget> {
        Some(match self.common.focus.get() {
            Focus::Workbench => return self.main_split.focus_target(),
            Focus::Palette => FocusTarget::Editor(self.palette.input_editor.id()),
            Focus::CodeAction => FocusTarget::CodeAction,
            Focus::Rename => FocusTarget::Editor(self.rename.editor.id()),
            Focus::AboutPopup => FocusTarget::About,
            Focus::Panel(PanelKind::Terminal) => self
                .terminal
                .active_tab(true)
                .and_then(|tab| tab.active_terminal(true))
                .map(|terminal| FocusTarget::Terminal(terminal.term_id))
                .unwrap_or(FocusTarget::Panel(PanelKind::Terminal)),
            Focus::Panel(PanelKind::Search) => {
                FocusTarget::Editor(self.global_search.editor.id())
            }
            Focus::Panel(PanelKind::Plugin) => FocusTarget::ExtensionSearch,
            Focus::Panel(PanelKind::SourceControl) => FocusTarget::CommitMessage,
            Focus::Panel(PanelKind::Branches)
                if self.all_work.search.has_keys().get()
                    && self.all_work.search.is_shown().get() =>
            {
                FocusTarget::BranchSearch
            }
            Focus::Panel(kind) => FocusTarget::Panel(kind),
        })
    }

    /// Sets Lapce's focus to `target`, which floem's focus has moved into, untracked. The alert
    /// and the panels Lapce sends no keys to leave it as it is.
    pub fn follow_floem_focus(&self, target: &FocusTarget) {
        if !matches!(target, FocusTarget::Comment(_)) {
            self.common.commented.close();
        }
        let is_search = *target == FocusTarget::BranchSearch;
        let has_keys = self.all_work.search.has_keys();
        if (is_search || *target == FocusTarget::Panel(PanelKind::Branches))
            && has_keys.get_untracked() != is_search
        {
            has_keys.set(is_search);
        }
        let focus = match target {
            FocusTarget::Editor(id) if *id == self.palette.input_editor.id() => {
                Focus::Palette
            }
            FocusTarget::Editor(id) if *id == self.rename.editor.id() => {
                Focus::Rename
            }
            FocusTarget::Editor(id) if *id == self.global_search.editor.id() => {
                Focus::Panel(PanelKind::Search)
            }
            FocusTarget::Editor(id) | FocusTarget::Comment(id) => {
                if !self.main_split.focus_editor(*id, None) {
                    return;
                }
                Focus::Workbench
            }
            FocusTarget::Find(id) | FocusTarget::Replace(id) => {
                let replace = matches!(target, FocusTarget::Replace(_));
                if !self.main_split.focus_editor(*id, Some(replace)) {
                    return;
                }
                Focus::Workbench
            }
            FocusTarget::EditorTabChild(child) => {
                if !self.main_split.focus_child(child) {
                    return;
                }
                Focus::Workbench
            }
            FocusTarget::CommitMessage => Focus::Panel(PanelKind::SourceControl),
            FocusTarget::ExtensionSearch => Focus::Panel(PanelKind::Plugin),
            FocusTarget::BranchSearch => Focus::Panel(PanelKind::Branches),
            FocusTarget::CodeAction => Focus::CodeAction,
            FocusTarget::About => Focus::AboutPopup,
            FocusTarget::Alert => return,
            FocusTarget::Panel(
                kind @ (PanelKind::FileExplorer
                | PanelKind::Search
                | PanelKind::Plugin
                | PanelKind::SourceControl
                | PanelKind::Branches
                | PanelKind::Review
                | PanelKind::Terminal),
            ) => Focus::Panel(*kind),
            FocusTarget::Panel(_) => return,
            FocusTarget::Terminal(term_id) => {
                self.terminal.focus_terminal(*term_id);
                return;
            }
        };
        if self.common.focus.get_untracked() != focus {
            self.common.focus.set(focus);
        }
    }

    /// Whether every key goes to Lapce while floem's focus is in `target`: an editor view or a
    /// terminal, not a single-line input.
    pub fn takes_every_key(&self, target: &FocusTarget) -> bool {
        match target {
            FocusTarget::Editor(id) => ![
                self.palette.input_editor.id(),
                self.rename.editor.id(),
                self.global_search.editor.id(),
            ]
            .contains(id),
            FocusTarget::Terminal(_) => true,
            _ => false,
        }
    }

    /// Sets Lapce's focus to the workbench if it is still on a popup that has closed, untracked.
    pub fn leave_closed_popup(&self) {
        let closed = match self.common.focus.get_untracked() {
            Focus::Palette => {
                self.palette.status.get_untracked() == PaletteStatus::Inactive
            }
            Focus::Rename => !self.rename.active.get_untracked(),
            Focus::CodeAction => {
                self.code_action.get_untracked().status.get_untracked()
                    == CodeActionStatus::Inactive
            }
            Focus::AboutPopup => !self.about_data.visible.get_untracked(),
            Focus::Workbench | Focus::Panel(_) => false,
        };
        if closed {
            self.common.focus.set(Focus::Workbench);
        }
    }

    /// The view [`WindowTabData::focus_target`] is shown in, tracked.
    pub fn focus_target_view(&self) -> Option<ViewId> {
        let target = self.focus_target()?;
        self.common.focus_targets.view(&target)
    }

    /// Takes a key of a shortcut that a field that edits its text itself would take for its text.
    pub fn key_down_before_field<'a>(
        &self,
        event: impl Into<EventRef<'a>> + Copy,
    ) -> bool {
        let keypress = self.common.keypress.get_untracked();
        let comes_first = match self.common.focus.get_untracked() {
            Focus::Workbench => keypress.comes_before_a_field(event, &OpenBoxKeys),
            Focus::Panel(PanelKind::SourceControl) => {
                keypress.comes_before_a_field(event, &self.source_control)
            }
            Focus::Panel(PanelKind::Plugin) => {
                keypress.comes_before_a_field(event, &self.plugin)
            }
            _ => false,
        };
        comes_first && self.key_down(event)
    }

    /// Runs `run` with what Lapce sends keys to for its focus, untracked.
    fn with_key_focus<R>(
        &self,
        run: impl FnOnce(&dyn KeyPressFocus) -> R,
    ) -> Option<R> {
        Some(match self.common.focus.get_untracked() {
            Focus::Workbench => {
                let editor = self.main_split.key_editor()?;
                match self.main_split.is_box_open_in(&editor) {
                    true => run(&OpenBoxKeys),
                    false => run(&editor),
                }
            }
            Focus::Palette => run(&self.palette),
            Focus::CodeAction => run(&self.code_action.get_untracked()),
            Focus::Rename => run(&self.rename),
            Focus::AboutPopup => run(&self.about_data),
            Focus::Panel(PanelKind::Terminal) => {
                run(&self.terminal.active_tab(false)?.active_terminal(false)?)
            }
            Focus::Panel(PanelKind::Search) => run(&self.global_search),
            Focus::Panel(PanelKind::Plugin) => run(&self.plugin),
            Focus::Panel(PanelKind::SourceControl) => run(&self.source_control),
            Focus::Panel(_) => return None,
        })
    }

    /// Whether what a person types goes into a field, or a dialog waits for them.
    pub fn is_in_a_field(&self) -> bool {
        let is_in_the_editor = || {
            let is_at_it = self.common.focus.get_untracked() == Focus::Workbench;
            let editor = self.main_split.key_editor().filter(|_| is_at_it);
            editor.is_some_and(|editor| {
                let has_find = self.common.find.visual.get_untracked()
                    && editor.find_focus.get_untracked();
                has_find || self.main_split.is_box_open_in(&editor)
            })
        };
        self.alert_data.active.get_untracked()
            || self.common.keyboard_focus.with_untracked(Option::is_some)
            || is_in_the_editor()
    }

    /// Edits what has the focus as the command's key would, and nothing if that has no text.
    pub fn edit_in_focus(&self, command: EditCommand) {
        if self.alert_data.active.get_untracked() {
            return;
        }
        if let Some(field) = self.common.keyboard_focus.get_untracked() {
            field.edit(command);
            return;
        }
        let command = LapceCommand {
            kind: CommandKind::Edit(command),
            data: None,
        };
        self.with_key_focus(|focus| {
            focus.run_command(&command, None, Modifiers::empty())
        });
    }

    pub fn key_down<'a>(&self, event: impl Into<EventRef<'a>> + Copy) -> bool {
        if self.alert_data.active.get_untracked() {
            return false;
        }
        let keypress = self.common.keypress.get_untracked();
        // Shift is held for the key that comes.
        if KeyPressData::keypress(event).is_none_or(|key| !key.is_modifier()) {
            let note = self.common.caret_note.get_untracked();
            let told = &self.common.no_change_told;
            match note.map(|note| note.why) {
                Some(Why::NoChange { step, .. }) => told.set(Some(step)),
                _ if !keypress.is_in_a_sequence() => told.set(None),
                _ => {}
            }
            self.begin_act();
        }
        let focus = self.common.focus.get_untracked();
        let handle = match focus {
            Focus::Workbench => self.main_split.key_down(event, &keypress),
            Focus::Panel(PanelKind::Terminal) => {
                self.terminal.key_down(event, &keypress)
            }
            _ => self.with_key_focus(|focus| keypress.key_down(event, focus)),
        };

        if let Some(handle) = &handle {
            if handle.handled {
                true
            } else {
                keypress
                    .handle_keymatch(
                        self,
                        handle.keymatch.clone(),
                        handle.keypress.clone(),
                    )
                    .handled
            }
        } else {
            keypress.key_down(event, self).handled
        }
    }

    /// Has the letters that an input method composes be text as they are in its editors, and
    /// tells the input method that it is over.
    pub fn end_compositions(&self) {
        let mut has_ended = false;
        for editor in self.main_split.editors.in_tabs() {
            has_ended |= editor.end_composition();
        }
        if has_ended {
            self.common.window_common.flush_input_method();
        }
    }

    /// What is not saved in its editors, and the commit message.
    pub fn unsaved(&self) -> Unsaved {
        let root = self.main_split.root_split;
        let root = self
            .main_split
            .splits
            .with_untracked(|all| all.get(&root).copied());
        let mut split = root.map_or_else(SplitInfo::empty, |root| {
            root.get_untracked().split_info(self)
        });
        Unsaved {
            tabs: split.take_unsaved(),
            commit_message: self.source_control.message_to_keep(),
            written: 0,
        }
    }

    pub fn workspace_info(&self) -> WorkspaceInfo {
        let main_split_data = self
            .main_split
            .splits
            .get_untracked()
            .get(&self.main_split.root_split)
            .cloned()
            .unwrap();
        WorkspaceInfo {
            split: main_split_data.get_untracked().split_info(self),
            panel: self.panel.panel_info(),
            breakpoints: self
                .terminal
                .debug
                .breakpoints
                .get_untracked()
                .into_iter()
                .map(|(path, breakpoints)| {
                    (path, breakpoints.into_values().collect::<Vec<_>>())
                })
                .collect(),
            review_base: self.review.choice_untracked(),
            commit_message: self.source_control.message_to_keep(),
            reviewing: self.common.reviewing.get_untracked(),
            diff_view: Some(self.common.diff_view.get_untracked()),
        }
    }

    pub fn hover_origin(&self) -> Option<Point> {
        if !self.common.hover.active.get_untracked() {
            return None;
        }

        let editor_id = self.common.hover.editor_id.get_untracked();
        let editor_data = self.main_split.editors.editor(editor_id)?;

        let (window_origin, viewport, editor) = (
            editor_data.window_origin(),
            editor_data.viewport(),
            &editor_data.editor,
        );

        // TODO(minor): affinity should be gotten from where the hover was started at.
        let (point_above, point_below) = editor.points_of_offset(
            self.common.hover.offset.get_untracked(),
            CursorAffinity::Forward,
        );

        let window_origin =
            window_origin.get() - self.common.window_origin.get().to_vec2();
        let viewport = viewport.get();
        let hover_size = self.common.hover.layout_rect.get().size();
        let tab_size = self.layout_rect.get().size();

        let mut origin = window_origin
            + Vec2::new(
                point_below.x - viewport.x0,
                (point_above.y - viewport.y0) - hover_size.height,
            );
        if origin.y < 0.0 {
            origin.y = window_origin.y + point_below.y - viewport.y0;
        }
        if origin.x + hover_size.width + 1.0 > tab_size.width {
            origin.x = tab_size.width - hover_size.width - 1.0;
        }
        if origin.x <= 0.0 {
            origin.x = 0.0;
        }

        Some(origin)
    }

    pub fn completion_origin(&self) -> Point {
        let completion = self.common.completion.get();
        if completion.status == CompletionStatus::Inactive {
            return Point::ZERO;
        }
        let config = self.common.config.get();
        let editor_data =
            if let Some(editor) = self.main_split.active_editor.get_untracked() {
                editor
            } else {
                return Point::ZERO;
            };

        let (window_origin, viewport, editor) = (
            editor_data.window_origin(),
            editor_data.viewport(),
            &editor_data.editor,
        );

        // TODO(minor): What affinity should we use for this? Probably just use the cursor's
        // original affinity..
        let (point_above, point_below) =
            editor.points_of_offset(completion.offset, CursorAffinity::Forward);

        let window_origin =
            window_origin.get() - self.common.window_origin.get().to_vec2();
        let viewport = viewport.get();
        let completion_size = completion.layout_rect.size();
        let tab_size = self.layout_rect.get().size();

        let mut origin = window_origin
            + Vec2::new(
                point_below.x
                    - viewport.x0
                    - config.editor.line_height() as f64
                    - 5.0,
                point_below.y - viewport.y0,
            );
        if origin.y + completion_size.height > tab_size.height {
            origin.y = window_origin.y + (point_above.y - viewport.y0)
                - completion_size.height;
        }
        if origin.x + completion_size.width + 1.0 > tab_size.width {
            origin.x = tab_size.width - completion_size.width - 1.0;
        }
        if origin.x <= 0.0 {
            origin.x = 0.0;
        }

        origin
    }

    pub fn code_action_origin(&self) -> Point {
        let code_action = self.code_action.get();
        let config = self.common.config.get();
        if code_action.status.get_untracked() == CodeActionStatus::Inactive {
            return Point::ZERO;
        }

        let tab_size = self.layout_rect.get().size();
        let code_action_size = code_action.layout_rect.size();

        let editor_data =
            if let Some(editor) = self.main_split.active_editor.get_untracked() {
                editor
            } else {
                return Point::ZERO;
            };

        let (window_origin, viewport, editor) = (
            editor_data.window_origin(),
            editor_data.viewport(),
            &editor_data.editor,
        );

        // TODO(minor): What affinity should we use for this?
        let (_point_above, point_below) =
            editor.points_of_offset(code_action.offset, CursorAffinity::Forward);

        let window_origin =
            window_origin.get() - self.common.window_origin.get().to_vec2();
        let viewport = viewport.get();

        let mut origin = window_origin
            + Vec2::new(
                if code_action.mouse_click {
                    0.0
                } else {
                    point_below.x - viewport.x0
                },
                point_below.y - viewport.y0,
            );

        if origin.y + code_action_size.height > tab_size.height {
            origin.y = origin.y
                - config.editor.line_height() as f64
                - code_action_size.height;
        }
        if origin.x + code_action_size.width + 1.0 > tab_size.width {
            origin.x = tab_size.width - code_action_size.width - 1.0;
        }
        if origin.x <= 0.0 {
            origin.x = 0.0;
        }

        origin
    }

    pub fn rename_origin(&self) -> Point {
        let config = self.common.config.get();
        if !self.rename.active.get() {
            return Point::ZERO;
        }

        let tab_size = self.layout_rect.get().size();
        let rename_size = self.rename.layout_rect.get().size();

        let editor_data =
            if let Some(editor) = self.main_split.active_editor.get_untracked() {
                editor
            } else {
                return Point::ZERO;
            };

        let (window_origin, viewport, editor) = (
            editor_data.window_origin(),
            editor_data.viewport(),
            &editor_data.editor,
        );

        // TODO(minor): What affinity should we use for this?
        let (_point_above, point_below) = editor.points_of_offset(
            self.rename.start.get_untracked(),
            CursorAffinity::Forward,
        );

        let window_origin =
            window_origin.get() - self.common.window_origin.get().to_vec2();
        let viewport = viewport.get();

        let mut origin = window_origin
            + Vec2::new(point_below.x - viewport.x0, point_below.y - viewport.y0);

        if origin.y + rename_size.height > tab_size.height {
            origin.y =
                origin.y - config.editor.line_height() as f64 - rename_size.height;
        }
        if origin.x + rename_size.width + 1.0 > tab_size.width {
            origin.x = tab_size.width - rename_size.width - 1.0;
        }
        if origin.x <= 0.0 {
            origin.x = 0.0;
        }

        origin
    }

    /// Get the mode for the current editor or terminal
    pub fn mode(&self) -> Mode {
        let is_reviewing = self.common.is_reviewing();
        if self.common.config.get().core.modal || is_reviewing {
            let mode = if self.common.focus.get() == Focus::Workbench {
                self.main_split.active_editor.get().map(|editor| {
                    editor.cursor().with(|c| match is_reviewing {
                        true => mode_to_read(c),
                        false => c.get_mode(),
                    })
                })
            } else {
                None
            };

            mode.unwrap_or(Mode::Normal)
        } else {
            Mode::Insert
        }
    }

    /// By the command or its key. Out of an editor it leaves the panels as they are.
    fn toggle_review(&self) {
        if self.common.is_reviewing_untracked() {
            let is_in_an_editor = self.common.focus.get_untracked()
                == Focus::Workbench
                && self.main_split.active_editor.get_untracked().is_some();
            self.turn_review_off(!is_in_an_editor);
        } else {
            self.turn_review_on();
        }
    }

    /// By the button.
    pub fn press_review(&self) {
        if self.common.is_reviewing_untracked() {
            self.turn_review_off(true);
        } else {
            self.turn_review_on();
        }
    }

    /// Whether there is a repository to review.
    pub fn can_review(&self) -> bool {
        self.source_control.branch.with(|branch| !branch.is_empty())
    }

    /// Shows the Review panel, and leaves the focus where it is unless that panel is covered by it.
    fn turn_review_on(&self) {
        if !Effect::untrack(|| self.can_review()) {
            let message = ShowMessageParams {
                typ: lsp_types::MessageType::INFO,
                message: "There is no Git repository to review.".to_string(),
            };
            self.show_message("Review Changes", &message);
            return;
        }
        self.begin_review();
    }

    /// The branch that is checked out in its folder by its short name, tracked.
    pub fn branch(&self) -> Option<String> {
        let name = self.full_branch()?;
        Some(
            name.strip_prefix("refs/heads/")
                .unwrap_or(&name)
                .to_string(),
        )
    }

    /// The pull request of that branch by what GitHub said last, tracked.
    pub fn pull_request(&self) -> Option<PullRequest> {
        let branch = self.full_branch()?;
        self.all_work
            .of_branches
            .with(|of| of.get(&branch).cloned())
    }

    fn full_branch(&self) -> Option<String> {
        match self.review.work()??.name {
            WorkName::Branch(name) => Some(name),
            WorkName::Commit(_) => None,
        }
    }

    /// Has review on from the start, before git is looked at, with the keys in its list, at the first
    /// file that is not reviewed.
    pub(crate) fn open_in_review(&self) {
        self.begin_review();
        self.common.focus.set(Focus::Panel(PanelKind::Review));
        self.review.show_first_open();
    }

    fn begin_review(&self) {
        let review = PanelKind::Review;
        let position = self.panel.panel_position(&review);
        let panel_before = position
            .and_then(|(_, at)| self.panel.active_panel_at_position(&at, false))
            .and_then(|(kind, is_shown)| is_shown.then_some(kind));
        self.file_explorer.cancel_naming();
        self.rename.active.set(false);
        if let Some(editor) = self.main_split.active_editor.get_untracked() {
            editor.cancel_completion();
            editor.cancel_inline_completion();
        }
        let had_keys = panel_before.is_some_and(|kind| self.is_panel_focused(kind));
        self.common.reviewing.set(Some(Reviewing {
            panel_before,
            had_keys,
        }));
        self.panel.show_panel(&review);
        if let Focus::Panel(kind) = self.common.focus.get_untracked()
            && !self.panel.is_panel_visible(&kind)
        {
            self.common.focus.set(Focus::Panel(review));
        }
    }

    /// Goes to the folder of `work`, which has it for this window as it is. For a branch without one
    /// it asks whether to make it.
    pub fn open_work(&self, work: &ListedWork, in_new_window: bool) {
        if work.is_this_windows {
            self.show_panel(PanelKind::Review);
            return;
        }
        let Some(folder) = work.worktree.clone() else {
            self.ask_for_worktree(work);
            return;
        };
        let folder_asked = folder.clone();
        let request = PathRequest::Path(folder.clone());
        let workspace = self.workspace.with_folder(folder.clone());
        let tab = self.clone();
        let send = self.scope.create_sender(move |(is_going, is_there)| {
            if is_going {
                tab.say_is_cleaned_up(&workspace);
                return;
            }
            if is_there {
                let commands = tab.common.window_common.window_command;
                commands.send(WindowCommand::GoToWorkspace {
                    workspace,
                    in_new_window,
                    message: None,
                });
                return;
            }
            let message = ShowMessageParams {
                typ: lsp_types::MessageType::WARNING,
                message: format!("The folder {} is not there.", folder.display()),
            };
            tab.show_message("Branches and Pull Requests", &message);
        });
        let proxy = self.common.proxy.clone();
        let asked = proxy.clone();
        asked.is_being_cleaned_up(folder_asked, move |answer| {
            let is_it = matches!(
                answer,
                Ok(ProxyResponse::IsBeingCleanedUp { is_it: true })
            );
            if is_it {
                send((true, false));
                return;
            }
            proxy.read_dir(request, move |answer| send((false, answer.is_ok())));
        });
    }

    /// Why the folder of `workspace` can't be opened now.
    pub(crate) fn say_is_cleaned_up(&self, workspace: &LapceWorkspace) {
        let folder = workspace.path.clone().unwrap_or_default();
        let message = ShowMessageParams {
            typ: lsp_types::MessageType::INFO,
            message: self.clean_up.shown(&format!(
                "{} is being deleted by Clean Up.",
                folder.display()
            )),
        };
        self.show_message("Clean Up", &message);
    }

    /// `restores_panel`: the panel that Review took the place of is back, if Review is still in
    /// front.
    pub fn turn_review_off(&self, restores_panel: bool) {
        let Some(before) = self.common.reviewing.get_untracked() else {
            return;
        };
        self.common.reviewing.set(None);
        self.common.caret_note.set(None);
        if restores_panel {
            self.restore_panel(before);
        }
        let list_is_in_front = self.panel.is_panel_visible(&PanelKind::Review);
        self.main_split.turn_back(list_is_in_front);
    }

    fn restore_panel(&self, before: Reviewing) {
        let review = PanelKind::Review;
        if !self.panel.is_panel_visible(&review) {
            return;
        }
        let had_focus = self.is_panel_focused(review);
        match before.panel_before {
            Some(kind) => self.panel.show_panel(&kind),
            None => self.panel.hide_panel(&review),
        }
        if had_focus && !self.panel.is_panel_visible(&review) {
            let back = before.panel_before.filter(|_| before.had_keys);
            let focus = back.map_or(Focus::Workbench, Focus::Panel);
            self.common.focus.set(focus);
        }
    }

    /// Says that nothing is edited: under the caret, or in a message if no editor has the focus.
    fn refuse_edit(&self, why: ReadOnly) {
        let editor = self.main_split.active_editor.get_untracked();
        let editor =
            editor.filter(|_| self.common.focus.get_untracked() == Focus::Workbench);
        if let Some(editor) = editor {
            editor.show_note(Why::ReadOnly(why));
            return;
        }
        let message = ShowMessageParams {
            typ: lsp_types::MessageType::INFO,
            message: why.words().to_string(),
        };
        let is_told = self.messages.with_untracked(|all| {
            all.iter().any(|of| of.message.message == message.message)
        });
        if !is_told {
            self.show_message("Review Changes", &message);
        }
    }

    /// Chooses the view of the differences, unless the active one has one alone.
    fn show_diffs_as(&self, view: impl FnOnce(DiffView) -> DiffView) {
        let diff = Effect::untrack(|| self.main_split.active_diff());
        if let Some(diff) = diff
            && let Some(only) = diff.only_view.get_untracked()
        {
            let editor = Effect::untrack(|| diff.editor_in_front().clone());
            editor.show_note(Why::OnlyView(only));
            return;
        }
        let before = self.common.diff_view.get_untracked();
        let view = view(before);
        if view != before {
            self.common.diff_view.set(view);
        }
        LapceDb::global().save_diff_view(view);
    }

    /// Has the text in front take the keys, unless they would type into it.
    fn go_into_the_text_to_read(&self) {
        let Some(editor) = self.main_split.key_editor() else {
            return;
        };
        let is_local = editor.doc().content.with_untracked(|of| of.is_local());
        if self.common.is_reviewing_untracked() && !is_local {
            editor.find_focus.set(false);
            self.common.focus.set(Focus::Workbench);
        }
    }

    /// Marks in the text in front, or goes on to a file that is not open yet, and from the list the
    /// keys go along. With review off they stay there.
    fn mark_in_the_text(&self, mark: impl FnOnce(&ReviewData)) {
        if self.common.has_review_focus() {
            if !self.common.is_reviewing_untracked() {
                return;
            }
            self.go_into_the_text_to_read();
        }
        mark(&self.review);
        if self.common.has_review_focus() {
            self.go_into_the_text_to_read();
        }
    }

    /// Opens a comment where the caret is.
    pub fn comment(&self) {
        let Some(editor) = self.main_split.key_editor() else {
            return;
        };
        if self.common.has_review_focus() {
            if !self.common.is_reviewing_untracked() {
                return;
            }
            self.go_into_the_text_to_read();
        }
        editor.comment(|comments| comments.comment(&editor));
    }

    /// The selection that a comment was opened on in review ends as that closes.
    fn end_selections_of_comments(&self, cx: Scope) {
        struct Opened {
            comment: String,
            editor: EditorId,
            mode: Option<CursorMode>,
        }
        let commented = self.common.commented;
        let editors = self.main_split.editors;
        cx.create_effect(move |before: Option<Option<Opened>>| {
            let now = commented.open();
            let mode_in = |editor| {
                let editor = editors.editor_untracked(editor)?;
                let mode = editor.cursor().with_untracked(|c| c.mode.clone());
                Some((editor, mode))
            };
            let before = before.flatten();
            if let Some(before) = &before
                && now.as_ref().is_none_or(|now| now.id() != before.comment)
                && let Some((editor, mode)) = mode_in(before.editor)
                && before.mode.as_ref() == Some(&mode)
            {
                Effect::untrack(|| editor.end_selection_to_read());
            }
            let now = now?;
            Some(match before {
                Some(before)
                    if before.comment == now.id() && before.editor == now.editor =>
                {
                    before
                }
                _ => Opened {
                    comment: now.id().to_string(),
                    editor: now.editor,
                    mode: mode_in(now.editor)
                        .filter(|_| now.is_on_selection)
                        .map(|(_, mode)| mode),
                },
            })
        });
    }

    /// The open comment closes as another editor comes to the front, unless that has taken the place
    /// of its own, and as it is shown in no text any more. With another file the deleted ones of the
    /// one before cannot be brought back.
    fn follow_comments(&self, cx: Scope) {
        let commented = self.common.commented;
        commented.follow_open(cx);
        self.end_selections_of_comments(cx);
        let main_split = self.main_split.clone();
        cx.create_effect(move |before: Option<Option<PathBuf>>| {
            let editor = main_split.active_editor.get();
            let path = editor.as_ref().and_then(|editor| {
                let doc = editor
                    .sides
                    .get()
                    .map_or_else(|| editor.doc_signal().get(), |[_, new]| new.get());
                let content = doc.content;
                content.with(|content| content.path_now().cloned())
            });
            Effect::untrack(|| {
                if let Some(open) = commented.open()
                    && editor.as_ref().is_none_or(|of| of.id() != open.editor)
                {
                    let diff = main_split.active_diff();
                    let diff = diff.filter(|diff| !diff.shows(open.editor));
                    let goes_on = diff.is_some_and(|diff| diff.go_on_with(&open));
                    if !goes_on {
                        commented.close();
                    }
                }
                if let Some(Some(before)) = &before
                    && path.as_ref() != Some(before)
                {
                    commented.end_ways_back(before);
                }
            });
            path
        });
        let main_split = self.main_split.clone();
        cx.create_effect(move |_| {
            let comments = main_split.active_editor.get();
            let comments = comments.and_then(|editor| editor.comments.get());
            if comments.is_some_and(|comments| comments.is_open_nowhere()) {
                commented.close();
            }
        });
        let reviewing = self.common.reviewing;
        cx.create_effect(move |_| {
            if reviewing.with(Option::is_none) {
                commented.close();
            }
        });
    }

    /// Begins with a key or a press of the pointer, which takes a note away, and ends what was still
    /// to come of the act before.
    pub fn begin_act(&self) {
        self.review.begin_act();
        self.leave_caret_note();
    }

    /// As [`Self::begin_act`] for a key, before a list or a field takes it. A note under the caret
    /// goes as Lapce hears the key, which can ask what it was.
    pub fn begin_act_by_key<'a>(&self, event: impl Into<EventRef<'a>> + Copy) {
        // Shift is held for the key that comes.
        if KeyPressData::keypress(event).is_none_or(|key| !key.is_modifier()) {
            self.review.begin_act();
            self.review.leave_note_in_panel();
            self.all_work.leave_note();
        }
    }

    /// Takes the note under the caret away, and that in the panel.
    pub fn leave_caret_note(&self) {
        if self.common.caret_note.with_untracked(Option::is_some) {
            self.common.caret_note.set(None);
        }
        self.review.leave_note_in_panel();
        self.all_work.leave_note();
    }

    /// From the last change of a file, or the first: tells so, and the next time goes on.
    fn leave_last_change(&self, step: Step) {
        let diff = Effect::untrack(|| self.main_split.active_diff());
        if diff.as_ref().is_some_and(|diff| diff.is_to_be_compared()) {
            return;
        }
        if diff.is_some() && self.common.no_change_told.take() != Some(step) {
            if let Some(editor) = self.main_split.key_editor() {
                let file = self.review.beside_active(step);
                editor.show_note(Why::NoChange {
                    step,
                    file: file.map(|file| file.diff.path().clone()),
                });
            }
            return;
        }
        self.go_to_change_beside(step);
    }

    /// Goes to the next change in another file. One that is in the list and open as itself shows
    /// its own changes first.
    pub fn go_to_change_beside(&self, step: Step) {
        let is_diff = Effect::untrack(|| self.main_split.active_diff()).is_some();
        let itself = (!is_diff).then(|| self.review.active_in_list()).flatten();
        let Some(file) = itself.or_else(|| self.review.beside_active(step)) else {
            return;
        };
        if let Some(diff) = self.review.open(&file) {
            diff.start_at(step);
        }
    }

    /// Shows the panel too, as there is a list only with it, and leaves the focus where it is.
    fn review_step(&self, step: Step) {
        if !self.panel.is_panel_visible(&PanelKind::Review) {
            self.panel.show_panel(&PanelKind::Review);
        }
        self.review.step(step);
    }

    pub fn toggle_panel_visual(&self, kind: PanelKind) {
        if self.panel.is_panel_visible(&kind) {
            self.hide_panel(kind);
        } else {
            self.show_panel(kind);
        }
    }

    /// Toggle a specific kind of panel.
    fn toggle_panel_focus(&self, kind: PanelKind) {
        let should_hide = match kind {
            PanelKind::Plugin
            | PanelKind::Problem
            | PanelKind::Debug
            | PanelKind::CallHierarchy
            | PanelKind::DocumentSymbol
            | PanelKind::References
            | PanelKind::Implementation => {
                // Some panels don't accept focus (yet). Fall back to visibility check
                // in those cases.
                self.panel.is_panel_visible(&kind)
            }
            PanelKind::Terminal
            | PanelKind::SourceControl
            | PanelKind::Branches
            | PanelKind::Review
            | PanelKind::Search
            | PanelKind::FileExplorer => self.is_panel_focused(kind),
        };
        if should_hide {
            self.hide_panel(kind);
        } else {
            self.show_panel(kind);
        }
    }

    /// Toggle a panel on one of the sides.
    fn toggle_container_visual(&self, position: &PanelContainerPosition) {
        let shown = !self.panel.is_container_shown(position, false);
        self.panel.set_shown(&position.first(), shown);
        self.panel.set_shown(&position.second(), shown);

        if shown {
            if let Some((kind, _)) = self
                .panel
                .active_panel_at_position(&position.second(), false)
            {
                self.show_panel(kind);
            }

            if let Some((kind, _)) = self
                .panel
                .active_panel_at_position(&position.first(), false)
            {
                self.show_panel(kind);
            }
        } else {
            if let Some((kind, _)) = self
                .panel
                .active_panel_at_position(&position.second(), false)
            {
                self.hide_panel(kind);
            }

            if let Some((kind, _)) = self
                .panel
                .active_panel_at_position(&position.first(), false)
            {
                self.hide_panel(kind);
            }
        }
    }

    /// Whether the keys go to a panel other than the terminal, which has them for its program.
    fn is_in_a_panel_of_lapces_own(&self) -> bool {
        match self.common.focus.get_untracked() {
            Focus::Panel(kind) => kind != PanelKind::Terminal,
            _ => false,
        }
    }

    pub(crate) fn is_panel_focused(&self, kind: PanelKind) -> bool {
        // Moving between e.g. Search and Problems doesn't affect focus, so we need to also check
        // visibility.
        self.common.focus.get_untracked() == Focus::Panel(kind)
            && self.panel.is_panel_visible(&kind)
    }

    pub(crate) fn hide_panel(&self, kind: PanelKind) {
        self.panel.hide_panel(&kind);
        self.common.focus.set(Focus::Workbench);
    }

    /// At `host`, or at the first one of the repository's remotes where nobody is signed in.
    pub fn sign_in_to_github(&self, host: Option<String>) {
        let all_work = &self.all_work;
        let host = host.unwrap_or_else(|| all_work.host_to_sign_in_at());
        self.terminal
            .sign_in_to_github(&host, all_work.gh.get_untracked());
        self.panel.show_panel(&PanelKind::Terminal);
        self.common.focus.set(Focus::Panel(PanelKind::Terminal));
    }

    pub fn show_panel(&self, kind: PanelKind) {
        if kind == PanelKind::Terminal
            && self
                .terminal
                .tab_info
                .with_untracked(|info| info.tabs.is_empty())
        {
            self.terminal.new_tab(self.terminal.default_profile());
        }
        self.panel.show_panel(&kind);
        if kind == PanelKind::Branches {
            self.all_work.search.has_keys().set(false);
        }
        if kind == PanelKind::Search {
            let is_in_an_editor =
                self.common.focus.get_untracked() == Focus::Workbench;
            let word = is_in_an_editor
                .then(|| self.main_split.active_editor.get_untracked())
                .flatten()
                .map(|editor| editor.word_at_cursor());
            match word.filter(|word| !word.is_empty() && !word.contains('\n')) {
                Some(word) => self.global_search.set_pattern(word),
                None => self.global_search.select_pattern(),
            }
        }
        self.common.focus.set(Focus::Panel(kind));
    }

    fn run_and_debug(
        &self,
        cx: Scope,
        mode: &RunDebugMode,
        config: &RunDebugConfig,
    ) {
        debug!("{:?}", config);
        match mode {
            RunDebugMode::Run => {
                self.run_in_terminal(cx, mode, config, false);
            }
            RunDebugMode::Debug => {
                if config.prelaunch.is_some() {
                    self.run_in_terminal(cx, mode, config, false);
                } else {
                    self.common.proxy.dap_start(
                        config.clone(),
                        self.terminal.debug.source_breakpoints(),
                    )
                };
                if !self.panel.is_panel_visible(&PanelKind::Debug) {
                    self.panel.show_panel(&PanelKind::Debug);
                }
            }
        }
    }

    fn run_in_terminal(
        &self,
        cx: Scope,
        mode: &RunDebugMode,
        config: &RunDebugConfig,
        from_dap: bool,
    ) {
        // if not from dap, then run prelaunch first
        let is_prelaunch = !from_dap;
        let term_id = if let Some(terminal) =
            self.terminal.get_stopped_run_debug_terminal(mode, config)
        {
            terminal.new_process(Some(RunDebugProcess {
                mode: *mode,
                config: config.clone(),
                stopped: false,
                created: Instant::now(),
                is_prelaunch,
            }));

            terminal.term_id
        } else {
            let new_terminal_tab = self.terminal.new_tab_run_debug(
                Some(RunDebugProcess {
                    mode: *mode,
                    config: config.clone(),
                    stopped: false,
                    created: Instant::now(),
                    is_prelaunch,
                }),
                None,
            );
            new_terminal_tab.active_terminal(false).unwrap().term_id
        };
        self.common.focus.set(Focus::Panel(PanelKind::Terminal));
        self.terminal.focus_terminal(term_id);

        self.terminal.debug.active_term.set(Some(term_id));
        self.terminal.debug.daps.update(|daps| {
            daps.insert(
                config.dap_id,
                DapData::new(cx, config.dap_id, term_id, self.common.clone()),
            );
        });

        if !self.panel.is_panel_visible(&PanelKind::Terminal) {
            self.panel.show_panel(&PanelKind::Terminal);
        }
    }

    pub fn open_paths(&self, paths: &[PathObject]) {
        let (folders, files): (Vec<&PathObject>, Vec<&PathObject>) =
            paths.iter().partition(|p| p.is_dir);

        for folder in folders {
            self.common.window_common.window_command.send(
                WindowCommand::NewWorkspaceTab {
                    workspace: LapceWorkspace {
                        kind: self.workspace.kind.clone(),
                        path: Some(folder.path.clone()),
                        last_open: 0,
                    },
                    end: false,
                },
            );
        }

        for file in files {
            let position = file.linecol.map(|pos| {
                EditorPosition::Position(lsp_types::Position {
                    line: pos.line.saturating_sub(1) as u32,
                    character: pos.column.saturating_sub(1) as u32,
                })
            });

            self.common
                .internal_command
                .send(InternalCommand::GoToLocation {
                    location: EditorLocation {
                        path: file.path.clone(),
                        position,
                        scroll_offset: None,
                        // Create a new editor for the file, so we don't change any current unconfirmed
                        // editor
                        ignore_unconfirmed: true,
                        same_editor_tab: false,
                    },
                });
        }
    }

    pub fn show_alert(
        &self,
        title: String,
        msg: String,
        buttons: Vec<AlertButton>,
        is_warning: bool,
    ) {
        self.alert_data.is_warning.set(is_warning);
        self.alert_data.title.set(title);
        self.alert_data.msg.set(msg);
        self.alert_data.buttons.set(buttons);
        self.alert_data.enter_answers.set(false);
        self.alert_data.is_leaving.set(false);
        self.alert_data.on_cancel.set(None);
        self.alert_data.active.set(true);
    }

    fn update_progress(&self, progress: &ProgressParams) {
        let token = progress.token.clone();
        match &progress.value {
            lsp_types::ProgressParamsValue::WorkDone(progress) => match progress {
                lsp_types::WorkDoneProgress::Begin(progress) => {
                    let progress = WorkProgress {
                        token: token.clone(),
                        title: progress.title.clone(),
                        message: progress.message.clone(),
                        percentage: progress.percentage,
                    };
                    self.progresses.update(|p| {
                        p.insert(token, progress);
                    });
                }
                lsp_types::WorkDoneProgress::Report(report) => {
                    self.progresses.update(|p| {
                        if let Some(progress) = p.get_mut(&token) {
                            progress.message.clone_from(&report.message);
                            progress.percentage = report.percentage;
                        }
                    })
                }
                lsp_types::WorkDoneProgress::End(_) => {
                    self.progresses.update(|p| {
                        p.swap_remove(&token);
                    });
                }
            },
        }
    }

    fn discard_changes(&self, diff: FileDiff) {
        match diff {
            FileDiff::Added(path) => {
                self.common.trash(path);
            }
            FileDiff::Modified(path) | FileDiff::Deleted(path) => {
                self.common.proxy.git_discard_files_changes(vec![path]);
            }
            FileDiff::Renamed { old, new, .. } => {
                let proxy = self.common.proxy.clone();
                self.common.trash_then(new.clone(), move || {
                    proxy.git_discard_rename(old, new);
                });
            }
        }
    }

    /// Calls `f` with the link of the active file to its line, or to the lines selected in it.
    fn with_active_file_remote_url(&self, f: impl Fn(String) + 'static) {
        let Some(editor) = self.main_split.active_editor.get_untracked() else {
            return;
        };
        let doc = editor.file_doc();
        // The old text of a diff is a commit's, as the link is, by the name it has there.
        let DocHistory { path, version } = match doc.content.get_untracked() {
            DocContent::File { path, .. } => DocHistory {
                path,
                version: HEAD.to_string(),
            },
            DocContent::History(mut history) => {
                // A link leads to a commit.
                if history.version == INDEX {
                    history.version = HEAD.to_string();
                }
                history
            }
            DocContent::Local
            | DocContent::Scratch { .. }
            | DocContent::Both { .. } => return,
        };
        let (start, end, ends_before) = editor.cursor().with_untracked(|cursor| {
            let caret = cursor.offset();
            let (start, end, _) = cursor
                .regions_iter()
                .find(|(_, end, _)| *end == caret)
                .unwrap_or((caret, caret, cursor.affinity()));
            (start.min(end), start.max(end), cursor.is_insert())
        });
        let [start, end] = [start, end].map(|offset| editor.offset_in_file(offset));
        let (first, last) = doc.buffer.with_untracked(|buffer| {
            let (first, last) =
                (buffer.line_of_offset(start), buffer.line_of_offset(end));
            // One that ends where a line starts has nothing of that line.
            let is_before =
                ends_before && last > first && buffer.offset_of_line(last) == end;
            (first + 1, last + 1 - usize::from(is_before))
        });
        let lines = if first == last {
            format!("L{first}")
        } else {
            format!("L{first}-L{last}")
        };
        let send = self.scope.create_sender(move |result| {
            if let Ok(ProxyResponse::GitGetRemoteFileUrl { file_url }) = result {
                f(format!("{file_url}#{lines}"));
            }
        });
        self.common
            .proxy
            .git_get_remote_file_url(path, version, send);
    }

    fn discard_active_file_changes(&self) {
        let Some(doc) = self.main_split.active_doc() else {
            return;
        };
        let Some(path) = doc.file_path() else {
            return;
        };
        let diff = self
            .source_control
            .file_diffs
            .with_untracked(|diffs| diffs.get(&path).map(|(diff, _)| diff.clone()));
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        // A tab with unsaved text outlives its file's way to the trash.
        let goes_to_the_trash =
            matches!(diff, Some(FileDiff::Added(_) | FileDiff::Renamed { .. }));
        if goes_to_the_trash || doc.is_pristine() {
            match diff {
                Some(diff) => self.discard_changes(diff),
                None => {
                    let message = format!("{name} has no changes to discard");
                    self.common.show_error("Discard Changes", message);
                }
            }
            return;
        }
        let tab = self.clone();
        let discard = move || {
            tab.common.internal_command.send(InternalCommand::HideAlert);
            if let Some(diff) = diff.clone() {
                tab.discard_changes(diff);
            }
            // The proxy reads the file after it has restored it.
            doc.use_disk_text(Box::new(|| {}));
        };
        self.show_alert(
            format!("Discard the changes of {name}?"),
            "Its unsaved text goes too. One undo brings the text back.".to_string(),
            vec![AlertButton {
                text: "Discard Changes".to_string(),
                action: Rc::new(discard),
            }],
            true,
        );
    }

    pub fn show_message(&self, title: &str, message: &ShowMessageParams) {
        self.show_message_with(title, message, None);
    }

    pub fn show_message_with(
        &self,
        title: &str,
        message: &ShowMessageParams,
        action: Option<MessageAction>,
    ) {
        self.messages.update(|messages| {
            messages.push(WindowMessage {
                id: WindowMessageId::next(),
                title: title.to_string(),
                message: message.clone(),
                action,
            });
        });
    }

    pub fn update_code_lens_id(&self, view_id: Option<ViewId>) {
        if let Some(Some(old_id)) = self.code_lens.try_update(|x| {
            let old = x.take();
            if let Some(id) = view_id {
                let _ = x.insert(id);
            }
            old
        }) {
            Window::current().remove_overlay(old_id);
        }
    }

    pub fn show_code_lens(
        &self,
        mouse_click: bool,
        plugin_id: PluginId,
        offset: usize,
        lens: im::Vector<CodeLens>,
    ) {
        self.common
            .internal_command
            .send(InternalCommand::ShowCodeActions {
                offset,
                mouse_click,
                plugin_id,
                code_actions: lens
                    .into_iter()
                    .filter_map(|lens| {
                        Some(CodeActionOrCommand::Command(lens.command?))
                    })
                    .collect(),
            });
    }

    pub fn call_hierarchy_incoming(&self, item_id: ViewId) {
        let Some(root) = self.call_hierarchy_data.root.get_untracked() else {
            return;
        };
        let Some(item) = CallHierarchyItemData::find_by_id(root, item_id) else {
            return;
        };
        let root_item = item;
        let path: PathBuf = item.get_untracked().item.uri.to_file_path().unwrap();
        let scope = self.scope;
        let send = scope.create_sender(
            move |_rs: Result<ProxyResponse, RpcError>| match _rs {
                Ok(ProxyResponse::CallHierarchyIncomingResponse { items }) => {
                    if let Some(items) = items {
                        let mut item_children = Vec::new();
                        for x in items {
                            let item = Rc::new(x.from);
                            for range in x.from_ranges {
                                item_children.push(scope.create_rw_signal(
                                    CallHierarchyItemData {
                                        view_id: floem::ViewId::new(),
                                        item: item.clone(),
                                        from_range: range,
                                        init: false,
                                        open: scope.create_rw_signal(false),
                                        children: scope.create_rw_signal(Vec::new()),
                                    },
                                ))
                            }
                        }
                        root_item.update(|x| {
                            x.init = true;
                            x.children.update(|children| {
                                *children = item_children;
                            })
                        });
                    }
                }
                Err(err) => {
                    tracing::error!("{:?}", err);
                }
                Ok(_) => {}
            },
        );
        self.common.proxy.call_hierarchy_incoming(
            path,
            item.get_untracked().item.as_ref().clone(),
            send,
        );
    }
}

/// Open path with the default application without blocking.
fn open_uri(path: &Path) {
    match open::that(path) {
        Ok(_) => {
            debug!("opened active file: {path:?}");
        }
        Err(e) => {
            error!("failed to open active file: {path:?}, error: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::install_to_path_arguments;

    #[test]
    fn install_to_path_passes_the_path_as_an_argument() {
        let path = "/Applications/Ann's apps/Lapce.app/Contents/MacOS/lapce";
        let arguments = install_to_path_arguments(String::from(path));
        // The path itself is never part of the script text, so its
        // apostrophe cannot end any quoting early.
        assert_eq!(arguments.last().map(String::as_str), Some(path));
        assert!(
            arguments[..arguments.len() - 1]
                .iter()
                .all(|argument| !argument.contains(path))
        );
        assert!(arguments
            .iter()
            .any(|argument| argument.contains("quoted form of (item 1 of argv)")));
    }
}
