use std::{path::PathBuf, rc::Rc};

pub use floem::views::editor::command::CommandExecuted;
use floem::{
    ViewId, peniko::kurbo::Vec2, ui_events::keyboard::Modifiers,
    views::editor::command::Command,
};
use indexmap::IndexMap;
use lapce_core::command::{
    EditCommand, FocusCommand, MotionModeCommand, MoveCommand,
    MultiSelectionCommand, ScrollCommand,
};
use lapce_rpc::{
    dap_types::{DapId, RunDebugConfig},
    plugin::{PluginId, VoltID},
    proxy::ProxyStatus,
    source_control::ReviewBase,
    terminal::{TermId, TerminalProfile},
};
use lsp_types::{CodeActionOrCommand, Position, ShowMessageParams, WorkspaceEdit};
use serde_json::Value;
use strum::{EnumMessage, IntoEnumIterator};
use strum_macros::{Display, EnumIter, EnumString, IntoStaticStr};

use crate::{
    alert::AlertButton,
    debug::RunDebugMode,
    doc::{Doc, Once},
    editor::location::EditorLocation,
    editor_tab::EditorTabChild,
    id::EditorTabId,
    main_split::{SplitDirection, SplitMoveDirection, TabCloseKind},
    review::Step,
    workspace::LapceWorkspace,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LapceCommand {
    pub kind: CommandKind,
    pub data: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandKind {
    Workbench(LapceWorkbenchCommand),
    Edit(EditCommand),
    Move(MoveCommand),
    Scroll(ScrollCommand),
    Focus(FocusCommand),
    MotionMode(MotionModeCommand),
    MultiSelection(MultiSelectionCommand),
}

impl CommandKind {
    pub fn desc(&self) -> Option<&'static str> {
        match &self {
            CommandKind::Workbench(cmd) => cmd.get_message(),
            CommandKind::Edit(cmd) => cmd.get_message(),
            CommandKind::Move(cmd) => cmd.get_message(),
            CommandKind::Scroll(cmd) => cmd.get_message(),
            CommandKind::Focus(cmd) => cmd.get_message(),
            CommandKind::MotionMode(cmd) => cmd.get_message(),
            CommandKind::MultiSelection(cmd) => cmd.get_message(),
        }
    }

    pub fn str(&self) -> &'static str {
        match &self {
            CommandKind::Workbench(cmd) => cmd.into(),
            CommandKind::Edit(cmd) => cmd.into(),
            CommandKind::Move(cmd) => cmd.into(),
            CommandKind::Scroll(cmd) => cmd.into(),
            CommandKind::Focus(cmd) => cmd.into(),
            CommandKind::MotionMode(cmd) => cmd.into(),
            CommandKind::MultiSelection(cmd) => cmd.into(),
        }
    }
}

/// What a command does to the text or the files a person works on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnText {
    Edits,
    /// It edits nothing, but there is no use for it where nothing can be typed.
    LeadsToTyping,
    Keeps,
}

impl CommandKind {
    pub fn on_text(&self) -> OnText {
        match self {
            CommandKind::Workbench(command) => command.on_text(),
            CommandKind::Edit(command) => edit_on_text(command),
            CommandKind::Focus(command) => focus_on_text(command),
            CommandKind::MotionMode(command) => match command {
                MotionModeCommand::MotionModeDelete
                | MotionModeCommand::MotionModeIndent
                | MotionModeCommand::MotionModeOutdent => OnText::Edits,
                MotionModeCommand::MotionModeYank => OnText::Keeps,
            },
            CommandKind::Move(_)
            | CommandKind::Scroll(_)
            | CommandKind::MultiSelection(_) => OnText::Keeps,
        }
    }
}

fn edit_on_text(command: &EditCommand) -> OnText {
    use EditCommand::*;
    match command {
        MoveLineUp
        | MoveLineDown
        | InsertNewLine
        | InsertTab
        | NewLineAbove
        | NewLineBelow
        | DeleteBackward
        | DeleteForward
        | DeleteSelection
        | DeleteLine
        | DeleteForwardAndInsert
        | DeleteWordAndInsert
        | DeleteLineAndInsert
        | DeleteWordForward
        | DeleteWordBackward
        | DeleteToBeginningOfLine
        | DeleteToEndOfLine
        | DeleteToEndOfLineAndInsert
        | JoinLines
        | IndentLine
        | OutdentLine
        | ToggleLineComment
        | Undo
        | Redo
        | ClipboardCut
        | ClipboardPaste
        | Paste
        | PasteBefore
        | DuplicateLineUp
        | DuplicateLineDown
        | NormalizeLineEndings => OnText::Edits,
        InsertMode | InsertFirstNonBlank | Append | AppendEndOfLine => {
            OnText::LeadsToTyping
        }
        ClipboardCopy
        | Yank
        | NormalMode
        | ToggleVisualMode
        | ToggleLinewiseVisualMode
        | ToggleBlockwiseVisualMode => OnText::Keeps,
    }
}

fn focus_on_text(command: &FocusCommand) -> OnText {
    use FocusCommand::*;
    match command {
        FormatDocument | Rename | ConfirmRename | InlineCompletionSelect => {
            OnText::Edits
        }
        GetCompletion | InlineCompletionInvoke => OnText::LeadsToTyping,
        SplitVertical
        | SplitHorizontal
        | SplitExchange
        | SplitClose
        | SplitRight
        | SplitLeft
        | SplitUp
        | SplitDown
        | SearchWholeWordForward
        | SearchForward
        | SearchBackward
        | ToggleCaseSensitive
        | GlobalSearchRefresh
        | ClearSearch
        | SearchInView
        | ListSelect
        | ListNext
        | ListNextPage
        | ListPrevious
        | ListPreviousPage
        | ListExpand
        | JumpToNextSnippetPlaceholder
        | JumpToPrevSnippetPlaceholder
        | ShowCodeActions
        | GetSignature
        | ToggleBreakpoint
        | ModalClose
        | GotoDefinition
        | GotoTypeDefinition
        | ShowHover
        | NextDiff
        | PreviousDiff
        | ToggleCodeLens
        | ToggleHistory
        | Search
        | FocusReplaceEditor
        | FocusFindEditor
        | InlineFindRight
        | InlineFindLeft
        | OnScreenFind
        | CreateMark
        | GoToMark
        | RepeatLastInlineFind
        | Save
        | SaveWithoutFormatting
        | SaveAndExit
        | ForceExit
        | SelectNextSyntaxItem
        | SelectPreviousSyntaxItem
        | OpenSourceFile
        | InlineCompletionNext
        | InlineCompletionPrevious
        | InlineCompletionCancel => OnText::Keeps,
    }
}

impl From<Command> for CommandKind {
    fn from(cmd: Command) -> Self {
        use Command::*;
        match cmd {
            Edit(edit) => CommandKind::Edit(edit),
            Move(movement) => CommandKind::Move(movement),
            Scroll(scroll) => CommandKind::Scroll(scroll),
            MotionMode(motion_mode) => CommandKind::MotionMode(motion_mode),
            MultiSelection(multi_selection) => {
                CommandKind::MultiSelection(multi_selection)
            }
        }
    }
}

pub fn lapce_internal_commands() -> IndexMap<String, LapceCommand> {
    let mut commands = IndexMap::new();

    for c in LapceWorkbenchCommand::iter() {
        let command = LapceCommand {
            kind: CommandKind::Workbench(c.clone()),
            data: None,
        };
        commands.insert(c.to_string(), command);
    }

    for c in EditCommand::iter() {
        let command = LapceCommand {
            kind: CommandKind::Edit(c.clone()),
            data: None,
        };
        commands.insert(c.to_string(), command);
    }

    for c in MoveCommand::iter() {
        let command = LapceCommand {
            kind: CommandKind::Move(c.clone()),
            data: None,
        };
        commands.insert(c.to_string(), command);
    }

    for c in ScrollCommand::iter() {
        let command = LapceCommand {
            kind: CommandKind::Scroll(c.clone()),
            data: None,
        };
        commands.insert(c.to_string(), command);
    }

    for c in FocusCommand::iter() {
        let command = LapceCommand {
            kind: CommandKind::Focus(c.clone()),
            data: None,
        };
        commands.insert(c.to_string(), command);
    }

    for c in MotionModeCommand::iter() {
        let command = LapceCommand {
            kind: CommandKind::MotionMode(c.clone()),
            data: None,
        };
        commands.insert(c.to_string(), command);
    }

    for c in MultiSelectionCommand::iter() {
        let command = LapceCommand {
            kind: CommandKind::MultiSelection(c.clone()),
            data: None,
        };
        commands.insert(c.to_string(), command);
    }

    commands
}

#[derive(
    Display,
    EnumString,
    EnumIter,
    Clone,
    PartialEq,
    Eq,
    Debug,
    EnumMessage,
    IntoStaticStr,
)]
pub enum LapceWorkbenchCommand {
    #[strum(serialize = "enable_modal_editing")]
    #[strum(message = "Enable Modal Editing")]
    EnableModal,

    #[strum(serialize = "disable_modal_editing")]
    #[strum(message = "Disable Modal Editing")]
    DisableModal,

    #[strum(serialize = "open_folder")]
    #[strum(message = "Open Folder")]
    OpenFolder,

    #[strum(serialize = "close_folder")]
    #[strum(message = "Close Folder")]
    CloseFolder,

    #[strum(serialize = "open_file")]
    #[strum(message = "Open File")]
    OpenFile,

    #[strum(serialize = "show_call_hierarchy")]
    #[strum(message = "Show Call Hierarchy")]
    ShowCallHierarchy,

    #[strum(serialize = "find_references")]
    #[strum(message = "Find References")]
    FindReferences,

    #[strum(serialize = "go_to_implementation")]
    #[strum(message = "Go to Implementation")]
    GoToImplementation,

    #[strum(serialize = "reveal_in_panel")]
    #[strum(message = "Reveal in Panel")]
    RevealInPanel,

    #[strum(serialize = "source_control_open_active_file_remote_url")]
    #[strum(message = "Source Control: Open Remote File Url")]
    SourceControlOpenActiveFileRemoteUrl,

    #[cfg(not(target_os = "macos"))]
    #[strum(serialize = "reveal_in_file_explorer")]
    #[strum(message = "Reveal in System File Explorer")]
    RevealInFileExplorer,

    #[cfg(target_os = "macos")]
    #[strum(serialize = "reveal_in_file_explorer")]
    #[strum(message = "Reveal in Finder")]
    RevealInFileExplorer,

    #[strum(serialize = "run_in_terminal")]
    #[strum(message = "Run in Terminal")]
    RunInTerminal,

    #[strum(serialize = "reveal_active_file_in_file_explorer")]
    #[strum(message = "Reveal Active File in File Explorer")]
    RevealActiveFileInFileExplorer,

    #[strum(serialize = "file_explorer.rename")]
    #[strum(message = "Rename File")]
    FileExplorerRename,

    #[strum(serialize = "file_explorer.trash")]
    #[strum(message = "Trash File")]
    FileExplorerTrash,

    #[strum(serialize = "open_ui_inspector")]
    #[strum(message = "Open Internal UI Inspector")]
    OpenUIInspector,

    #[strum(serialize = "show_env")]
    #[strum(message = "Show Environment")]
    ShowEnvironment,

    #[strum(serialize = "change_color_theme")]
    #[strum(message = "Change Color Theme")]
    ChangeColorTheme,

    #[strum(serialize = "change_icon_theme")]
    #[strum(message = "Change Icon Theme")]
    ChangeIconTheme,

    #[strum(serialize = "open_settings")]
    #[strum(message = "Open Settings")]
    OpenSettings,

    #[strum(serialize = "open_settings_file")]
    #[strum(message = "Open Settings File")]
    OpenSettingsFile,

    #[strum(serialize = "open_settings_directory")]
    #[strum(message = "Open Settings Directory")]
    OpenSettingsDirectory,

    #[strum(serialize = "open_theme_color_settings")]
    #[strum(message = "Open Theme Color Settings")]
    OpenThemeColorSettings,

    #[strum(serialize = "open_keyboard_shortcuts")]
    #[strum(message = "Open Keyboard Shortcuts")]
    OpenKeyboardShortcuts,

    #[strum(serialize = "open_keyboard_shortcuts_file")]
    #[strum(message = "Open Keyboard Shortcuts File")]
    OpenKeyboardShortcutsFile,

    #[strum(serialize = "open_log_file")]
    #[strum(message = "Open Log File")]
    OpenLogFile,

    #[strum(serialize = "open_logs_directory")]
    #[strum(message = "Open Logs Directory")]
    OpenLogsDirectory,

    #[strum(serialize = "open_proxy_directory")]
    #[strum(message = "Open Proxy Directory")]
    OpenProxyDirectory,

    #[strum(serialize = "open_themes_directory")]
    #[strum(message = "Open Themes Directory")]
    OpenThemesDirectory,

    #[strum(serialize = "open_plugins_directory")]
    #[strum(message = "Open Plugins Directory")]
    OpenPluginsDirectory,

    #[strum(serialize = "open_grammars_directory")]
    #[strum(message = "Open Grammars Directory")]
    OpenGrammarsDirectory,

    #[strum(serialize = "open_queries_directory")]
    #[strum(message = "Open Queries Directory")]
    OpenQueriesDirectory,

    #[strum(serialize = "zoom_in")]
    #[strum(message = "Zoom In")]
    ZoomIn,

    #[strum(serialize = "zoom_out")]
    #[strum(message = "Zoom Out")]
    ZoomOut,

    #[strum(serialize = "zoom_reset")]
    #[strum(message = "Reset Zoom")]
    ZoomReset,

    #[strum(serialize = "close_window_tab")]
    #[strum(message = "Close Current Window Tab")]
    CloseWindowTab,

    #[strum(serialize = "new_window_tab")]
    #[strum(message = "Create New Window Tab")]
    NewWindowTab,

    #[strum(serialize = "new_terminal_tab")]
    #[strum(message = "Create New Terminal Tab")]
    NewTerminalTab,

    #[strum(serialize = "close_terminal_tab")]
    #[strum(message = "Close Terminal Tab")]
    CloseTerminalTab,

    #[strum(serialize = "next_terminal_tab")]
    #[strum(message = "Next Terminal Tab")]
    NextTerminalTab,

    #[strum(serialize = "previous_terminal_tab")]
    #[strum(message = "Previous Terminal Tab")]
    PreviousTerminalTab,

    #[strum(serialize = "next_window_tab")]
    #[strum(message = "Go To Next Window Tab")]
    NextWindowTab,

    #[strum(serialize = "previous_window_tab")]
    #[strum(message = "Go To Previous Window Tab")]
    PreviousWindowTab,

    #[strum(serialize = "reload_window")]
    #[strum(message = "Reload Window")]
    ReloadWindow,

    #[strum(message = "New Window")]
    #[strum(serialize = "new_window")]
    NewWindow,

    #[strum(message = "Close Window")]
    #[strum(serialize = "close_window")]
    CloseWindow,

    #[strum(message = "New File")]
    #[strum(serialize = "new_file")]
    NewFile,

    #[strum(serialize = "connect_ssh_host")]
    #[strum(message = "Connect to SSH Host")]
    ConnectSshHost,

    #[cfg(windows)]
    #[strum(serialize = "connect_wsl_host")]
    #[strum(message = "Connect to WSL Host")]
    ConnectWslHost,

    #[strum(serialize = "disconnect_remote")]
    #[strum(message = "Disconnect From Remote")]
    DisconnectRemote,

    #[strum(message = "Go To Line")]
    #[strum(serialize = "palette.line")]
    PaletteLine,

    #[strum(serialize = "palette")]
    #[strum(message = "Go to File")]
    Palette,

    #[strum(message = "Go To Symbol In File")]
    #[strum(serialize = "palette.symbol")]
    PaletteSymbol,

    #[strum(message = "Go To Symbol In Workspace")]
    #[strum(serialize = "palette.workspace_symbol")]
    PaletteWorkspaceSymbol,

    #[strum(message = "Command Palette")]
    #[strum(serialize = "palette.command")]
    PaletteCommand,

    #[strum(message = "Open Recent Workspace")]
    #[strum(serialize = "palette.workspace")]
    PaletteWorkspace,

    #[strum(message = "Run and Debug")]
    #[strum(serialize = "palette.run_and_debug")]
    PaletteRunAndDebug,

    #[strum(message = "Source Control: Checkout")]
    #[strum(serialize = "palette.scm_references")]
    PaletteSCMReferences,

    #[strum(message = "List Palette Types")]
    #[strum(serialize = "palette.palette_help")]
    PaletteHelp,

    #[strum(message = "List Palette Types and Files")]
    #[strum(serialize = "palette.palette_help_and_file")]
    PaletteHelpAndFile,

    #[strum(message = "Run and Debug Restart Current Running")]
    #[strum(serialize = "palette.run_and_debug_restart")]
    RunAndDebugRestart,

    #[strum(message = "Run and Debug Stop Current Running")]
    #[strum(serialize = "palette.run_and_debug_stop")]
    RunAndDebugStop,

    #[strum(serialize = "source_control.checkout_reference")]
    CheckoutReference,

    #[strum(serialize = "toggle_maximized_panel")]
    ToggleMaximizedPanel,

    #[strum(serialize = "hide_panel")]
    HidePanel,

    #[strum(serialize = "show_panel")]
    ShowPanel,

    /// Toggles the panel passed in parameter.
    #[strum(serialize = "toggle_panel_focus")]
    TogglePanelFocus,

    /// Toggles the panel passed in parameter.
    #[strum(serialize = "toggle_panel_visual")]
    TogglePanelVisual,

    #[strum(message = "Toggle Left Panel")]
    #[strum(serialize = "toggle_panel_left_visual")]
    TogglePanelLeftVisual,

    #[strum(message = "Toggle Right Panel")]
    #[strum(serialize = "toggle_panel_right_visual")]
    TogglePanelRightVisual,

    #[strum(message = "Toggle Bottom Panel")]
    #[strum(serialize = "toggle_panel_bottom_visual")]
    TogglePanelBottomVisual,

    // Focus toggle commands
    #[strum(message = "Toggle Terminal Focus")]
    #[strum(serialize = "toggle_terminal_focus")]
    ToggleTerminalFocus,

    #[strum(serialize = "toggle_source_control_focus")]
    ToggleSourceControlFocus,

    #[strum(message = "Toggle Branches and Pull Requests Focus")]
    #[strum(serialize = "toggle_branches_focus")]
    ToggleBranchesFocus,

    #[strum(message = "Toggle Review Focus")]
    #[strum(serialize = "toggle_review_focus")]
    ToggleReviewFocus,

    #[strum(message = "Toggle Plugin Focus")]
    #[strum(serialize = "toggle_plugin_focus")]
    TogglePluginFocus,

    #[strum(message = "Toggle File Explorer Focus")]
    #[strum(serialize = "toggle_file_explorer_focus")]
    ToggleFileExplorerFocus,

    #[strum(message = "Toggle Problem Focus")]
    #[strum(serialize = "toggle_problem_focus")]
    ToggleProblemFocus,

    #[strum(message = "Toggle Search Focus")]
    #[strum(serialize = "toggle_search_focus")]
    ToggleSearchFocus,

    // Visual toggle commands
    #[strum(serialize = "toggle_terminal_visual")]
    ToggleTerminalVisual,

    #[strum(serialize = "toggle_source_control_visual")]
    ToggleSourceControlVisual,

    #[strum(message = "Toggle Branches and Pull Requests")]
    #[strum(serialize = "toggle_branches_visual")]
    ToggleBranchesVisual,

    #[strum(message = "Toggle Review")]
    #[strum(serialize = "toggle_review_visual")]
    ToggleReviewVisual,

    #[strum(serialize = "toggle_plugin_visual")]
    TogglePluginVisual,

    #[strum(serialize = "toggle_file_explorer_visual")]
    ToggleFileExplorerVisual,

    #[strum(serialize = "toggle_problem_visual")]
    ToggleProblemVisual,

    #[strum(serialize = "toggle_debug_visual")]
    ToggleDebugVisual,

    #[strum(serialize = "toggle_search_visual")]
    ToggleSearchVisual,

    #[strum(serialize = "replace_next")]
    #[strum(message = "Replace Next")]
    ReplaceNext,

    #[strum(serialize = "focus_editor")]
    FocusEditor,

    #[strum(serialize = "focus_terminal")]
    FocusTerminal,

    #[strum(message = "Source Control: Init")]
    #[strum(serialize = "source_control_init")]
    SourceControlInit,

    #[strum(serialize = "source_control_commit")]
    SourceControlCommit,

    #[strum(message = "Source Control: Copy Remote File Url")]
    #[strum(serialize = "source_control_copy_active_file_remote_url")]
    SourceControlCopyActiveFileRemoteUrl,

    #[strum(message = "Source Control: Discard File Changes")]
    #[strum(serialize = "source_control_discard_active_file_changes")]
    SourceControlDiscardActiveFileChanges,

    #[strum(serialize = "source_control_discard_target_file_changes")]
    SourceControlDiscardTargetFileChanges,

    #[strum(message = "Sign In to GitHub")]
    #[strum(serialize = "sign_in_to_github")]
    SignInToGithub,

    #[strum(message = "Clean Up Merged Branches...")]
    #[strum(serialize = "clean_up")]
    CleanUp,

    #[strum(message = "Get gh, GitHub's Own Command")]
    #[strum(serialize = "get_gh")]
    GetGh,

    #[strum(message = "Review Changes")]
    #[strum(serialize = "toggle_review")]
    ToggleReview,

    #[strum(message = "Review: Choose Base")]
    #[strum(serialize = "review_choose_base")]
    ReviewChooseBase,

    #[strum(message = "Review: Toggle Tree")]
    #[strum(serialize = "review_toggle_tree")]
    ReviewToggleTree,

    #[strum(message = "Review: Next File")]
    #[strum(serialize = "review_next_file")]
    ReviewNextFile,

    #[strum(message = "Review: Previous File")]
    #[strum(serialize = "review_previous_file")]
    ReviewPreviousFile,

    #[strum(message = "Go to Other Side of Difference")]
    #[strum(serialize = "other_side_of_diff")]
    OtherSideOfDiff,

    #[strum(message = "Diff: Side by Side")]
    #[strum(serialize = "diff_side_by_side")]
    DiffSideBySide,

    #[strum(message = "Diff: Unified")]
    #[strum(serialize = "diff_unified")]
    DiffUnified,

    #[strum(message = "Diff: Full File")]
    #[strum(serialize = "diff_full_file")]
    DiffFullFile,

    #[strum(message = "Diff: Next View")]
    #[strum(serialize = "next_diff_view")]
    NextDiffView,

    #[strum(message = "Comment")]
    #[strum(serialize = "comment")]
    Comment,

    #[strum(message = "Next Comment")]
    #[strum(serialize = "next_comment")]
    NextComment,

    #[strum(message = "Copy Comments")]
    #[strum(serialize = "copy_comments")]
    CopyComments,

    #[strum(message = "Copy All Comments")]
    #[strum(serialize = "copy_all_comments")]
    CopyAllComments,

    #[strum(message = "Send Comments")]
    #[strum(serialize = "send_comments")]
    SendComments,

    #[strum(message = "Send All Comments")]
    #[strum(serialize = "send_all_comments")]
    SendAllComments,

    #[strum(message = "Send Comments To...")]
    #[strum(serialize = "send_comments_to")]
    SendCommentsTo,

    #[strum(message = "Mark Change as Reviewed")]
    #[strum(serialize = "mark_change")]
    MarkChange,

    #[strum(message = "Mark Function as Reviewed")]
    #[strum(serialize = "mark_function")]
    MarkFunction,

    #[strum(message = "Mark File as Reviewed")]
    #[strum(serialize = "mark_file")]
    MarkFile,

    #[strum(message = "Mark All as Reviewed")]
    #[strum(serialize = "mark_all")]
    MarkAll,

    #[strum(message = "Go to Next Change Not Reviewed")]
    #[strum(serialize = "next_open_change")]
    NextOpenChange,

    #[strum(message = "Undo Last Mark or Deleted Comment")]
    #[strum(serialize = "undo_review")]
    UndoReview,

    #[strum(serialize = "export_current_theme_settings")]
    #[strum(message = "Export current settings to a theme file")]
    ExportCurrentThemeSettings,

    #[strum(serialize = "change_file_language")]
    #[strum(message = "Change current file language")]
    ChangeFileLanguage,

    #[strum(serialize = "change_file_line_ending")]
    #[strum(message = "Change current file line ending")]
    ChangeFileLineEnding,

    #[strum(serialize = "next_editor_tab")]
    #[strum(message = "Next Editor Tab")]
    NextEditorTab,

    #[strum(serialize = "previous_editor_tab")]
    #[strum(message = "Previous Editor Tab")]
    PreviousEditorTab,

    #[strum(serialize = "toggle_inlay_hints")]
    #[strum(message = "Toggle Inlay Hints")]
    ToggleInlayHints,

    #[strum(serialize = "restart_to_update")]
    RestartToUpdate,

    #[strum(serialize = "show_about")]
    #[strum(message = "About Lapce")]
    ShowAbout,

    #[strum(message = "Save All Files")]
    #[strum(serialize = "save_all")]
    SaveAll,

    #[cfg(target_os = "macos")]
    #[strum(message = "Install Lapce to PATH")]
    #[strum(serialize = "install_to_path")]
    InstallToPATH,

    #[cfg(target_os = "macos")]
    #[strum(message = "Uninstall Lapce from PATH")]
    #[strum(serialize = "uninstall_from_path")]
    UninstallFromPATH,

    #[strum(serialize = "jump_location_backward")]
    JumpLocationBackward,

    #[strum(serialize = "jump_location_forward")]
    JumpLocationForward,

    #[strum(serialize = "jump_location_backward_local")]
    JumpLocationBackwardLocal,

    #[strum(serialize = "jump_location_forward_local")]
    JumpLocationForwardLocal,

    #[strum(message = "Next Error in Workspace")]
    #[strum(serialize = "next_error")]
    NextError,

    #[strum(message = "Previous Error in Workspace")]
    #[strum(serialize = "previous_error")]
    PreviousError,

    #[strum(message = "Diff Files")]
    #[strum(serialize = "diff_files")]
    DiffFiles,

    #[strum(serialize = "quit")]
    #[strum(message = "Quit Editor")]
    Quit,

    #[strum(serialize = "go_to_location")]
    #[strum(message = "Go to Location")]
    GoToLocation,

    #[strum(serialize = "add_run_debug_config")]
    #[strum(message = "Add Run Debug Config")]
    AddRunDebugConfig,

    #[strum(serialize = "jump_highlight_next")]
    #[strum(message = "Jump to next document highlight")]
    JumpHighlightNext,

    #[strum(serialize = "jump_highlight_prev")]
    #[strum(message = "Jump to previous document highlight")]
    JumpHighlightPrev,
}

impl LapceWorkbenchCommand {
    pub fn on_text(&self) -> OnText {
        use LapceWorkbenchCommand::*;
        match self {
            NewFile
            | FileExplorerRename
            | FileExplorerTrash
            | ChangeFileLineEnding
            | ReplaceNext
            | PaletteSCMReferences
            | CheckoutReference
            | SourceControlDiscardActiveFileChanges
            | SourceControlDiscardTargetFileChanges
            | AddRunDebugConfig => OnText::Edits,
            EnableModal
            | DisableModal
            | OpenFolder
            | CloseFolder
            | OpenFile
            | ShowCallHierarchy
            | FindReferences
            | GoToImplementation
            | RevealInPanel
            | SourceControlOpenActiveFileRemoteUrl
            | RevealInFileExplorer
            | RunInTerminal
            | RevealActiveFileInFileExplorer
            | OpenUIInspector
            | ShowEnvironment
            | ChangeColorTheme
            | ChangeIconTheme
            | OpenSettings
            | OpenSettingsFile
            | OpenSettingsDirectory
            | OpenThemeColorSettings
            | OpenKeyboardShortcuts
            | OpenKeyboardShortcutsFile
            | OpenLogFile
            | OpenLogsDirectory
            | OpenProxyDirectory
            | OpenThemesDirectory
            | OpenPluginsDirectory
            | OpenGrammarsDirectory
            | OpenQueriesDirectory
            | ZoomIn
            | ZoomOut
            | ZoomReset
            | CloseWindowTab
            | NewWindowTab
            | NewTerminalTab
            | CloseTerminalTab
            | NextTerminalTab
            | PreviousTerminalTab
            | NextWindowTab
            | PreviousWindowTab
            | ReloadWindow
            | NewWindow
            | CloseWindow
            | ConnectSshHost
            | DisconnectRemote
            | PaletteLine
            | Palette
            | PaletteSymbol
            | PaletteWorkspaceSymbol
            | PaletteCommand
            | PaletteWorkspace
            | PaletteRunAndDebug
            | PaletteHelp
            | PaletteHelpAndFile
            | RunAndDebugRestart
            | RunAndDebugStop
            | ToggleMaximizedPanel
            | HidePanel
            | ShowPanel
            | TogglePanelFocus
            | TogglePanelVisual
            | TogglePanelLeftVisual
            | TogglePanelRightVisual
            | TogglePanelBottomVisual
            | ToggleTerminalFocus
            | ToggleSourceControlFocus
            | ToggleBranchesFocus
            | ToggleReviewFocus
            | TogglePluginFocus
            | ToggleFileExplorerFocus
            | ToggleProblemFocus
            | ToggleSearchFocus
            | ToggleTerminalVisual
            | ToggleSourceControlVisual
            | ToggleBranchesVisual
            | ToggleReviewVisual
            | TogglePluginVisual
            | ToggleFileExplorerVisual
            | ToggleProblemVisual
            | ToggleDebugVisual
            | ToggleSearchVisual
            | FocusEditor
            | FocusTerminal
            | SourceControlInit
            | SignInToGithub
            | CleanUp
            | GetGh
            | SourceControlCommit
            | SourceControlCopyActiveFileRemoteUrl
            | ToggleReview
            | ReviewChooseBase
            | ReviewToggleTree
            | ReviewNextFile
            | ReviewPreviousFile
            | OtherSideOfDiff
            | DiffSideBySide
            | DiffUnified
            | DiffFullFile
            | NextDiffView
            | Comment
            | NextComment
            | CopyComments
            | CopyAllComments
            | SendComments
            | SendAllComments
            | SendCommentsTo
            | MarkChange
            | MarkFunction
            | MarkFile
            | MarkAll
            | NextOpenChange
            | UndoReview
            | ExportCurrentThemeSettings
            | ChangeFileLanguage
            | NextEditorTab
            | PreviousEditorTab
            | ToggleInlayHints
            | RestartToUpdate
            | ShowAbout
            | SaveAll
            | JumpLocationBackward
            | JumpLocationForward
            | JumpLocationBackwardLocal
            | JumpLocationForwardLocal
            | NextError
            | PreviousError
            | DiffFiles
            | Quit
            | GoToLocation
            | JumpHighlightNext
            | JumpHighlightPrev => OnText::Keeps,
            #[cfg(windows)]
            ConnectWslHost => OnText::Keeps,
            #[cfg(target_os = "macos")]
            InstallToPATH | UninstallFromPATH => OnText::Keeps,
        }
    }
}

#[derive(Clone, Debug)]
pub enum InternalCommand {
    ReloadConfig,
    OpenFile {
        path: PathBuf,
    },
    OpenAndConfirmedFile {
        path: PathBuf,
    },
    OpenFileInNewTab {
        path: PathBuf,
    },
    MakeConfirmed,
    /// Edits what has the focus, as the command's key would.
    EditInFocus {
        command: EditCommand,
    },
    /// Shows the file at `path` beside the one that was at `old` in the commit `version`, which is
    /// [`HEAD`](lapce_rpc::source_control::HEAD) or an id. One that is left out of the disk is
    /// shown as git's index has it.
    OpenFileChanges {
        old: PathBuf,
        version: String,
        path: PathBuf,
        is_left_out: bool,
    },
    SetReviewBase {
        base: ReviewBase,
    },
    /// Goes on in review from the last change of a file, or with [`Step::Previous`] the first.
    LeaveLastChange {
        step: Step,
    },
    /// Goes on from the file of this name, as nothing of it is left to be reviewed.
    LeaveReviewedFile {
        name: String,
    },
    ReloadFileExplorer,
    /// Test whether a file/directory can be created at that path
    TestPathCreation {
        new_path: PathBuf,
    },
    FinishRenamePath {
        current_path: PathBuf,
        new_path: PathBuf,
    },
    FinishNewNode {
        is_dir: bool,
        path: PathBuf,
    },
    FinishDuplicate {
        source: PathBuf,
        path: PathBuf,
    },
    GoToLocation {
        location: EditorLocation,
    },
    JumpToLocation {
        location: EditorLocation,
    },
    PaletteReferences {
        references: Vec<EditorLocation>,
    },
    ToggleBreakpoint {
        path: PathBuf,
        line: usize,
        offset: usize,
    },
    SaveJumpLocation {
        path: PathBuf,
        offset: usize,
        scroll_offset: Vec2,
    },
    Split {
        direction: SplitDirection,
        editor_tab_id: EditorTabId,
    },
    SplitMove {
        direction: SplitMoveDirection,
        editor_tab_id: EditorTabId,
    },
    SplitExchange {
        editor_tab_id: EditorTabId,
    },
    NewTerminal {
        profile: Option<TerminalProfile>,
    },
    SplitTerminal {
        term_id: TermId,
    },
    SplitTerminalPrevious {
        term_id: TermId,
    },
    SplitTerminalNext {
        term_id: TermId,
    },
    SplitTerminalExchange {
        term_id: TermId,
    },
    EditorTabClose {
        editor_tab_id: EditorTabId,
    },
    EditorTabChildClose {
        editor_tab_id: EditorTabId,
        child: EditorTabChild,
    },
    EditorTabCloseByKind {
        editor_tab_id: EditorTabId,
        child: EditorTabChild,
        kind: TabCloseKind,
    },
    ShowCodeActions {
        offset: usize,
        mouse_click: bool,
        plugin_id: PluginId,
        code_actions: im::Vector<CodeActionOrCommand>,
    },
    RunCodeAction {
        plugin_id: PluginId,
        action: CodeActionOrCommand,
    },
    /// Tells the person why nothing is edited.
    RefuseEdit,
    /// Asks to which terminal the comments go.
    ChooseTerminal,
    ApplyWorkspaceEdit {
        edit: WorkspaceEdit,
    },
    RunAndDebug {
        mode: RunDebugMode,
        config: RunDebugConfig,
    },
    StartRename {
        path: PathBuf,
        placeholder: String,
        start: usize,
        position: Position,
    },
    Search {
        pattern: Option<String>,
    },
    FindEditorReceiveChar {
        s: String,
    },
    ReplaceEditorReceiveChar {
        s: String,
    },
    FindEditorCommand {
        command: LapceCommand,
        count: Option<usize>,
        mods: Modifiers,
    },
    ReplaceEditorCommand {
        command: LapceCommand,
        count: Option<usize>,
        mods: Modifiers,
    },
    FocusEditorTab {
        editor_tab_id: EditorTabId,
    },

    SetColorTheme {
        name: String,
        /// Whether to save the theme to the config file
        save: bool,
    },
    SetIconTheme {
        name: String,
        /// Whether to save the theme to the config file
        save: bool,
    },
    SetModal {
        modal: bool,
    },
    UpdateLogLevel {
        level: tracing_subscriber::filter::LevelFilter,
    },
    OpenWebUri {
        uri: String,
    },
    ShowAlert {
        title: String,
        msg: String,
        buttons: Vec<AlertButton>,
        /// See `AlertBoxData`.
        is_warning: bool,
    },
    HideAlert,
    ShowError {
        title: String,
        message: String,
    },
    /// Lapce itself has deleted the file, or the folder with what is in it.
    PathDeleted {
        path: PathBuf,
    },
    /// Asks for a new file for a document, and does `after` once it is saved there.
    SaveAs {
        doc: Rc<Doc>,
        after: Once,
    },
    UpdateProxyStatus {
        status: ProxyStatus,
    },
    DapFrameScopes {
        dap_id: DapId,
        frame_id: usize,
    },
    OpenVoltView {
        volt_id: VoltID,
    },
    ResetBlinkCursor,
    OpenDiffFiles {
        left_path: PathBuf,
        right_path: PathBuf,
    },
    ExecuteProcess {
        program: String,
        arguments: Vec<String>,
    },
    ClearTerminalBuffer {
        view_id: ViewId,
        tab_index: usize,
        terminal_index: usize,
    },
    CallHierarchyIncoming {
        item_id: ViewId,
    },
    StopTerminal {
        term_id: TermId,
    },
    RestartTerminal {
        term_id: TermId,
    },
}

#[derive(Clone)]
pub enum WindowCommand {
    SetWorkspace {
        workspace: LapceWorkspace,
    },
    CloseWorkspaceTab {
        index: Option<usize>,
    },
    NewWorkspaceTab {
        workspace: LapceWorkspace,
        end: bool,
    },
    /// Goes to the tab that has it, in whichever window, or opens one with review on.
    GoToWorkspace {
        workspace: LapceWorkspace,
        in_new_window: bool,
        /// Shown there, under its title.
        message: Option<(String, ShowMessageParams)>,
    },
    NextWorkspaceTab,
    PreviousWorkspaceTab,
    NewWindow,
    CloseWindow,
    /// Quits Lapce, all its windows.
    Quit,
    /// Quits Lapce as [`Quit`](Self::Quit) does, and starts the new version.
    RestartToUpdate,
}
