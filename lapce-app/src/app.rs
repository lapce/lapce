use crate::viewport::OnViewport;
use floem::style::CustomStylable;
use floem::ui_events::pointer::PointerButton;
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;
use std::{
    cell::Cell,
    io::{BufReader, IsTerminal, Read, Write},
    ops::Range,
    path::PathBuf,
    process::Stdio,
    rc::Rc,
    sync::{
        Arc,
        atomic::AtomicU64,
        mpsc::{SyncSender, channel, sync_channel},
    },
    time::Duration,
};

use anyhow::{Context, Result, anyhow};
use clap::Parser;
use floem::{
    IntoView, ParentView, View,
    accesskit::Role,
    event::{EventCallbackConfig, EventPropagation, ImeEvent, Phases, listener},
    menu::{Menu, PredefinedMenuItem, Submenu},
    peniko::{
        Color,
        kurbo::{Point, Rect, Size},
    },
    prelude::SignalTrack,
    reactive::ChannelSignal,
    reactive::{
        Effect, Memo, RcRwSignal, ReadSignal, RwSignal, Scope, SignalGet,
        SignalUpdate, SignalWith,
    },
    style::{
        AlignItems, CursorStyle, Display, FlexDirection, JustifyContent, Position,
        Style, Transition,
    },
    taffy::{
        Line,
        style_helpers::{self, auto, fr},
    },
    text::{FontStyle, FontWeight, TextBoxEdge},
    unit::{LengthAuto, UnitExt},
    views::{
        Clip, Decorators, DragResizeWindowArea, DragWindowArea, Empty, Label,
        RichText, Stack, Svg, Tab, Tooltip, VirtualStack, VirtualVector,
        editor::{core::register::Clipboard, text::SystemClipboard},
        scroll::{PropagatePointerWheel, Scroll, VerticalScrollAsHorizontal},
    },
    window::{ResizeDirection, Window, WindowConfig, WindowId},
};
use lapce_core::{
    command::{EditCommand, FocusCommand},
    directory::Directory,
    meta,
    process::Start as _,
    syntax::{Syntax, highlight::reset_highlight_configs},
};
use lapce_rpc::{
    RpcMessage,
    core::{CoreMessage, CoreNotification},
    file::PathObject,
    source_control::ReferenceKind,
};
use lsp_types::{CompletionItemKind, MessageType, ShowMessageParams};
use notify::Watcher;
use serde::{Deserialize, Serialize};
use tracing_subscriber::{filter::Targets, reload::Handle};

use crate::{
    about, alert,
    caret_note::CaretNoteView,
    clean_up::AllCleanUps,
    code_action::CodeActionStatus,
    command::{
        CommandKind, InternalCommand, LapceCommand, LapceWorkbenchCommand,
        WindowCommand,
    },
    config::{
        LapceConfig, color::LapceColor, icon::LapceIcons, ui::TabSeparatorHeight,
        watcher::ConfigWatcher,
    },
    db::LapceDb,
    debug::RunDebugMode,
    editor::{
        diff_tab::DiffTab,
        location::{EditorLocation, EditorPosition},
        view::editor_container_view,
    },
    editor_tab::{EditorTabChild, EditorTabData},
    file_dialog::as_on_the_disk,
    focus_target::{
        FocusTarget, button_beside_field, focus_target_view, popup_focus_scope,
    },
    focus_text::focus_text,
    id::{EditorTabId, SplitId, WindowTabId},
    keyed_stack::keyed_stack,
    keymap::keymap_view,
    keypress::{KeyPressData, keymap::KeyMap},
    listener::Listener,
    looking::InFront,
    main_split::{
        SplitContent, SplitData, SplitDirection, SplitMoveDirection, TabCloseKind,
        dispose_after_update,
    },
    markdown::MarkdownContent,
    palette::{
        PaletteStatus,
        item::{PaletteItem, PaletteItemContent},
    },
    panel::{
        kind::PanelKind, position::PanelContainerPosition,
        review_view::MessageButton, view::panel_container_view,
    },
    plugin::{PluginData, plugin_info_view},
    pointer::{DoneClick, keep_back_clicks},
    quit::Leaving,
    review::{
        all_comments::AllComments, all_marks::AllMarks, folds::AllFolds,
        kept_work::AllKeptWork, sending::Sending,
    },
    settings::{settings_view, theme_color_settings_view},
    status::status,
    tab_name::{self, TabName, TabNameView},
    text_input::TextInputBuilder,
    title::{title, window_controls_view},
    tracing::*,
    typing::Typing,
    update::ReleaseInfo,
    window::{TabsInfo, WindowData, WindowInfo},
    window_tab::{Focus, MessageAction, WindowMessage, WindowTabData},
    workspace::{LapceWorkspace, LapceWorkspaceType},
};

pub mod crash;
mod grammars;
pub(crate) mod logging;

#[derive(Parser)]
#[clap(name = "Lapce")]
#[clap(version=meta::VERSION)]
#[derive(Debug)]
struct Cli {
    /// Launch new window even if Lapce is already running
    #[clap(short, long, action)]
    new: bool,
    /// Don't return instantly when opened in a terminal
    #[clap(short, long, action)]
    wait: bool,

    /// Path(s) to plugins to load.
    ///
    /// This is primarily used for plugin development to make it easier to test changes to the
    /// plugin without needing to copy the plugin to the plugins directory.
    /// This will cause any plugin with the same author & name to not run.
    #[clap(long, action)]
    plugin_path: Vec<PathBuf>,

    /// Keep every Lapce folder (settings, keymaps, data, logs, plugins, themes) under this
    /// folder instead of the usual ones. LAPCE_PROFILE_DIR sets it too.
    #[clap(long, value_name = "DIR")]
    profile_dir: Option<PathBuf>,

    /// Start floem's MCP automation server, which reads and drives Lapce's windows. It listens
    /// on 127.0.0.1 only and needs the token Lapce prints to standard output with its URL.
    /// Lapce stays in the foreground and opens its own window, as with --wait and --new. Its
    /// windows open without taking focus from the app in front, and its own focus requests do
    /// nothing.
    #[cfg(feature = "automation")]
    #[clap(long, action)]
    automation: bool,

    /// Make no network request: grammar and query downloads, the update check, the plugin
    /// registry, plugin installs and the remote proxy download all fail at once.
    #[clap(long, action)]
    offline: bool,

    /// Load and activate no plugin, read no plugin theme, and do not fetch the plugin registry.
    #[clap(long, action)]
    disable_plugins: bool,

    /// Paths to file(s) and/or folder(s) to open.
    /// When path is a file (that exists or not),
    /// it accepts `path:line:column` syntax
    /// to specify line and column at which it should open the file
    #[clap(value_parser = lapce_proxy::cli::parse_file_line_column)]
    #[clap(value_hint = clap::ValueHint::AnyPath)]
    paths: Vec<PathObject>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppInfo {
    pub windows: Vec<WindowInfo>,
}

#[derive(Clone)]
pub enum AppCommand {
    SaveApp,
    NewWindow {
        folder: Option<PathBuf>,
    },
    CloseWindow(WindowId),
    /// Goes to the window tab that has it, or opens one with review on in the window `from`. Without
    /// that one it opens a window of its own.
    GoToWorkspace {
        workspace: LapceWorkspace,
        from: Option<WindowId>,
        /// Shown there, under its title. Not in a window of its own.
        message: Option<(String, ShowMessageParams)>,
    },
    WindowGotFocus(WindowId),
    BringForward(WindowId),
    WindowClosed(WindowId),
    /// Quits Lapce, after a question if there is unsaved text.
    Quit,
    /// Quits Lapce as [`Quit`](Self::Quit) does, and starts the new version.
    RestartToUpdate,
}

#[derive(Clone)]
pub struct AppData {
    pub windows: RwSignal<im::HashMap<WindowId, WindowData>>,
    pub active_window: RwSignal<WindowId>,
    pub window_scale: RwSignal<f64>,
    pub app_command: Listener<AppCommand>,
    pub app_terminated: RwSignal<bool>,
    /// The latest release information
    pub latest_release: RwSignal<Arc<Option<ReleaseInfo>>>,
    /// Whether a new version is got ready, or what is unsaved is asked about for it.
    pub is_updating: RwSignal<bool>,
    pub watcher: Arc<notify::RecommendedWatcher>,
    pub tracing_handle: Handle<Targets>,
    pub config: RwSignal<Arc<LapceConfig>>,
    /// Paths to extra plugins to load
    pub plugin_paths: Arc<Vec<PathBuf>>,
    /// What Lapce was last asked to leave for.
    pub leaving: Leaving,
    pub typing: Typing,
    pub done_click: DoneClick,
    /// The comments in Review.
    pub comments: AllComments,
    pub marks: AllMarks,
    pub sending: Sending,
    pub clean_ups: AllCleanUps,
    pub folds: AllFolds,
    pub kept_work: AllKeptWork,
    /// The work in front of a person, in whichever window.
    pub work_in_front: RcRwSignal<Option<InFront>>,
}

impl AppData {
    pub fn reload_config(&self) {
        let config =
            LapceConfig::load(&LapceWorkspace::default(), &[], &self.plugin_paths);

        self.config.set(Arc::new(config));
        self.window_scale.set(self.config.get().ui.scale());

        let windows = self.windows.get_untracked();
        for (_, window) in windows {
            window.reload_config();
        }
    }

    pub fn active_window_tab(&self) -> Option<Rc<WindowTabData>> {
        if let Some(window) = self.active_window() {
            return window.active_window_tab();
        }
        None
    }

    pub(crate) fn active_window(&self) -> Option<WindowData> {
        let windows = self.windows.get_untracked();
        let active_window = self.active_window.get_untracked();
        windows
            .get(&active_window)
            .cloned()
            .or_else(|| windows.iter().next().map(|(_, window)| window.clone()))
    }

    /// Lapce's app state, and its windows for `paths` (or the last session's) added to `app`,
    /// with `db` as the global database and app commands run as they come.
    pub(crate) fn start(
        app: floem::Application,
        db: Arc<LapceDb>,
        paths: Vec<PathObject>,
        plugin_paths: Arc<Vec<PathBuf>>,
        tracing_handle: Handle<Targets>,
        watcher: notify::RecommendedWatcher,
    ) -> (AppData, floem::Application) {
        let scope = Scope::new();
        LapceDb::set_global(db.clone());
        LapceDb::global().begin();
        let config =
            LapceConfig::load(&LapceWorkspace::default(), &[], &plugin_paths);
        let windows = scope.create_rw_signal(im::HashMap::new());
        let active_window = scope.create_rw_signal(WindowId::from_raw(0));
        let app_command = Listener::new_empty(scope);
        let app_data = AppData {
            windows,
            active_window,
            window_scale: scope.create_rw_signal(config.ui.scale()),
            app_terminated: scope.create_rw_signal(false),
            watcher: Arc::new(watcher),
            latest_release: scope.create_rw_signal(Arc::new(None)),
            is_updating: scope.create_rw_signal(false),
            app_command,
            tracing_handle,
            config: scope.create_rw_signal(Arc::new(config)),
            plugin_paths,
            leaving: Rc::default(),
            done_click: DoneClick::default(),
            typing: Typing::new(move || {
                windows.get_untracked().values().any(WindowData::is_asked)
            }),
            comments: AllComments::new(db.comments_folder()),
            marks: AllMarks::new(db.comments_folder()),
            sending: Sending::new(
                scope,
                windows.read_only(),
                active_window.read_only(),
                app_command,
            ),
            clean_ups: AllCleanUps::new(scope, windows),
            folds: AllFolds::new(db.comments_folder()),
            kept_work: AllKeptWork::new(db.comments_folder()),
            work_in_front: RcRwSignal::new(None),
        };
        let app = app_data.create_windows(app, db.clone(), paths);
        {
            let app_data = app_data.clone();
            app_data.app_command.listen(move |command| {
                app_data.run_app_command(command);
            });
        }
        #[cfg(target_os = "macos")]
        app_data.keep_app_menu();
        let app = {
            let app_data = app_data.clone();
            app.on_open_files(move |paths| {
                let paths = paths.into_iter().map(|path| {
                    let path = as_on_the_disk(&path);
                    let is_dir = path.is_dir();
                    PathObject::from_path(path, is_dir)
                });
                let window = app_data.open_local_paths(paths.collect());
                if let Some(window) = window {
                    app_data.bring_forward(window);
                    // macOS brings the app in front, and leaves the window in its other space.
                    Window::from(window).focus();
                }
            })
        };
        let app = {
            let app_data = app_data.clone();
            app.on_event(move |event| match event {
                floem::AppEvent::WillTerminate => app_data.will_terminate(),
                floem::AppEvent::Reopen {
                    has_visible_windows,
                } => {
                    if !has_visible_windows {
                        app_data.new_window(None);
                    }
                }
            })
        };
        #[cfg(feature = "test-support")]
        crate::test_support::raise_diagnostic_if_asked();
        (app_data, app)
    }

    fn default_window_config(&self) -> WindowConfig {
        WindowConfig::default()
            .apply_default_theme(false)
            .title("Lapce")
    }

    pub fn new_window(&self, folder: Option<PathBuf>) {
        let workspaces = folder.map(LapceWorkspace::of_folder);
        self.new_window_with(workspaces.into_iter().collect(), Vec::new(), false);
    }

    /// Opens a window with a tab for each of `workspaces`, and `files` in that of the first one's
    /// folder, or else in the first tab, which has review on if `is_reviewing`.
    fn new_window_with(
        &self,
        mut workspaces: Vec<LapceWorkspace>,
        files: Vec<PathObject>,
        is_reviewing: bool,
    ) {
        let going = workspaces.iter().find(|of| self.clean_ups.has(of)).cloned();
        if let Some(going) = going {
            if let Some(tab) = self.active_window_tab() {
                tab.say_is_cleaned_up(&going);
            }
            workspaces.retain(|of| *of != going && !self.clean_ups.has(of));
            if workspaces.is_empty() && files.is_empty() {
                return;
            }
        }
        let place = self
            .active_window()
            .map(|window| {
                let pos = window.position.get_untracked() + (50.0, 50.0);
                (window.common.size.get_untracked(), pos)
            })
            .or_else(|| {
                let info = LapceDb::global().get_window().ok()?;
                Some((info.size, info.pos))
            });
        let config = self.default_window_config();
        // The window is told of its place only once it is moved, so it gets this one to begin with.
        let (config, size, pos) = match place {
            Some((size, pos)) => (config.position(pos), size, pos),
            None => (config, Size::new(800.0, 600.0), Point::ZERO),
        };
        let config = config.size(size);
        let config = if cfg!(target_os = "macos")
            || self.config.get_untracked().core.custom_titlebar
        {
            config.show_titlebar(false)
        } else {
            config
        };
        let holds = |workspace: &LapceWorkspace| {
            let folder = workspace.path.as_ref();
            folder.is_some_and(|folder| files[0].path.starts_with(folder))
        };
        let active_tab = match files.is_empty() {
            true => 0,
            false => workspaces.iter().position(holds).unwrap_or(0),
        };
        if workspaces.is_empty() {
            workspaces.push(LapceWorkspace::default());
        }
        let app_data = self.clone();
        Window::open(
            move |window| {
                let id = window.id();
                let view = app_data.app_view(
                    window,
                    WindowInfo {
                        size,
                        pos,
                        maximised: false,
                        tabs: TabsInfo {
                            active_tab,
                            workspaces,
                            unsaved: Vec::new(),
                        },
                    },
                    files,
                );
                if is_reviewing {
                    let windows = app_data.windows.get_untracked();
                    let window = id.and_then(|id| windows.get(&id));
                    if let Some(tab) = window.and_then(WindowData::active_window_tab)
                    {
                        tab.open_in_review();
                    }
                }
                view
            },
            Some(config),
        );
    }

    /// Opens files and folders of this machine: in the window in front, or in another one if
    /// that shows a folder of another machine, which the files are not on, or in a new one.
    /// Returns the window, unless it is new.
    fn open_local_paths(&self, paths: Vec<PathObject>) -> Option<WindowId> {
        let windows = self.windows.get_untracked();
        let mut windows = self
            .active_window()
            .into_iter()
            .chain(windows.values().cloned());
        let local = windows.find_map(|window| {
            let tab = window.active_window_tab()?;
            let is_local = tab.workspace.kind.is_local();
            is_local.then_some(window)
        });
        match local {
            Some(window) => {
                window.open_paths(&paths);
                Some(window.window_id)
            }
            None => {
                let (folders, files) =
                    paths.into_iter().partition(|path: &PathObject| path.is_dir);
                let folders: Vec<PathObject> = folders;
                let folders = folders.into_iter().map(|folder| folder.path);
                let workspaces = folders.map(LapceWorkspace::of_folder);
                self.new_window_with(workspaces.collect(), files, false);
                None
            }
        }
    }

    /// Opens what a second start of Lapce was given. Returns the window that comes forward for it,
    /// unless it is new.
    pub fn open_paths_of_another_start(
        &self,
        paths: Vec<PathObject>,
    ) -> Option<WindowId> {
        let window = match self.active_window() {
            // It is started to get to the Lapce that runs.
            Some(window) if paths.is_empty() => window.window_id,
            _ => self.open_local_paths(paths)?,
        };
        self.bring_forward(window);
        // The terminal that it was started from is in front.
        Window::from(window).focus();
        Some(window)
    }

    /// Stores all, as the app ends without a question: the system can end it too.
    pub fn will_terminate(&self) {
        self.app_terminated.set(true);
        for window in self.windows.get_untracked().values() {
            window.close_comments();
        }
        self.comments.flush();
        self.marks.flush();
        self.folds.flush();
        self.kept_work.flush();
        self.end_compositions();
        if let Err(err) = LapceDb::global().save_app_now(self) {
            tracing::error!("{:?}", err);
        }
    }

    /// Has all that is composed be text as it is, before anything looks for unsaved text.
    pub fn end_compositions(&self) {
        for tab in self.window_tabs() {
            tab.end_compositions();
        }
    }

    /// The window tabs of all windows, the oldest window's first.
    pub fn window_tabs(&self) -> Vec<Rc<WindowTabData>> {
        let windows = self.windows.get_untracked();
        let mut windows: Vec<_> = windows.values().collect();
        windows.sort_by_key(|window| window.window_id.into_raw());
        let tabs = windows
            .iter()
            .flat_map(|window| window.window_tabs.get_untracked());
        tabs.map(|(_, tab)| tab).collect()
    }

    /// Gives the tab, if it is not in a window of its own.
    fn go_to_workspace(
        &self,
        workspace: LapceWorkspace,
        from: Option<WindowId>,
    ) -> Option<Rc<WindowTabData>> {
        if self.clean_ups.has(&workspace) {
            if let Some(tab) = self.active_window_tab() {
                tab.say_is_cleaned_up(&workspace);
            }
            return None;
        }
        let Some(from) = from else {
            self.new_window_with(vec![workspace], Vec::new(), true);
            return None;
        };
        let windows = self.windows.get_untracked();
        let mut ids: Vec<_> = windows.keys().copied().collect();
        ids.sort_by_key(|id| *id != from);
        let is_it: [fn(&LapceWorkspace, &LapceWorkspace) -> bool; 2] =
            [LapceWorkspace::is_at, LapceWorkspace::is_within];
        for is_it in is_it {
            let tab = ids.iter().find_map(|id| {
                let tabs = windows[id].window_tabs.get_untracked();
                let mut tabs = tabs.iter();
                let index =
                    tabs.position(|(_, tab)| is_it(&tab.workspace, &workspace))?;
                Some((*id, index))
            });
            if let Some((id, index)) = tab {
                windows[&id].active.set(index);
                self.bring_forward(id);
                return windows[&id].active_window_tab();
            }
        }
        let window = windows.get(&from)?;
        let end = false;
        window.run_window_command(WindowCommand::NewWorkspaceTab { workspace, end });
        let tab = window.active_window_tab()?;
        tab.open_in_review();
        Some(tab)
    }

    pub fn run_app_command(&self, cmd: AppCommand) {
        match cmd {
            AppCommand::GoToWorkspace {
                workspace,
                from,
                message,
            } => {
                let tab = self.go_to_workspace(workspace, from);
                if let (Some(tab), Some((title, message))) = (tab, message) {
                    tab.show_message(&title, &message);
                }
            }
            AppCommand::SaveApp => {
                if let Err(err) = LapceDb::global().save_app(self) {
                    tracing::error!("{:?}", err);
                }
            }
            AppCommand::WindowClosed(window_id) => {
                self.typing.compose(window_id, false);
                if self.app_terminated.get_untracked() {
                    return;
                }
                let db = LapceDb::global();
                let is_last = self.windows.with_untracked(|w| w.len()) == 1;
                if let Some(window) = self.windows.get_untracked().get(&window_id) {
                    window.close_comments();
                }
                if is_last {
                    self.comments.flush();
                    self.marks.flush();
                    self.folds.flush();
                    self.kept_work.flush();
                    if let Err(err) = db.save_app_now(self) {
                        tracing::error!("{:?}", err);
                    }
                }
                let window_data = self
                    .windows
                    .try_update(|windows| windows.remove(&window_id))
                    .unwrap();
                if let Some(window_data) = window_data {
                    for (_, tab) in window_data.window_tabs.get_untracked() {
                        db.end_tab(&tab);
                    }
                    window_data.shutdown_proxies();
                    dispose_after_update(window_data.scope);
                }
                if let Err(err) = db.save_app(self) {
                    tracing::error!("{:?}", err);
                }
            }
            AppCommand::CloseWindow(window_id) => {
                Window::from(window_id).close();
            }
            AppCommand::NewWindow { folder } => {
                self.new_window(folder);
            }
            AppCommand::WindowGotFocus(window_id) => {
                self.active_window.set(window_id);
            }
            AppCommand::BringForward(window_id) => self.bring_forward(window_id),
            AppCommand::Quit => self.quit(),
            AppCommand::RestartToUpdate => self.restart_to_update(),
        }
    }

    fn create_windows(
        &self,
        mut app: floem::Application,
        db: Arc<LapceDb>,
        paths: Vec<PathObject>,
    ) -> floem::Application {
        let mut initial_windows = 0;

        // Split user input into known existing directors and
        // file paths that exist or not
        let (dirs, files): (Vec<&PathObject>, Vec<&PathObject>) =
            paths.iter().partition(|p| p.is_dir);

        let files: Vec<PathObject> = files.into_iter().cloned().collect();
        let mut files = if files.is_empty() { None } else { Some(files) };

        if !dirs.is_empty() {
            // There were directories specified, so we'll load those as windows

            // Use the last opened window's size and position as the default
            let (size, mut pos) = db
                .get_window()
                .map(|i| (i.size, i.pos))
                .unwrap_or_else(|_| (Size::new(800.0, 600.0), Point::new(0.0, 0.0)));

            for dir in dirs {
                #[cfg(windows)]
                let workspace_type = if !std::env::var("WSL_DISTRO_NAME")
                    .unwrap_or_default()
                    .is_empty()
                    || !std::env::var("WSL_INTEROP").unwrap_or_default().is_empty()
                {
                    LapceWorkspaceType::RemoteWSL(crate::workspace::WslHost {
                        host: String::new(),
                    })
                } else {
                    LapceWorkspaceType::Local
                };
                #[cfg(not(windows))]
                let workspace_type = LapceWorkspaceType::Local;

                let info = WindowInfo {
                    size,
                    pos,
                    maximised: false,
                    tabs: TabsInfo {
                        active_tab: 0,
                        workspaces: vec![LapceWorkspace {
                            kind: workspace_type,
                            path: Some(dir.path.to_owned()),
                            last_open: 0,
                        }],
                        unsaved: Vec::new(),
                    },
                };

                pos += (50.0, 50.0);

                let config = self
                    .default_window_config()
                    .size(info.size)
                    .position(info.pos);
                let config = if cfg!(target_os = "macos")
                    || self.config.get_untracked().core.custom_titlebar
                {
                    config.show_titlebar(false)
                } else {
                    config
                };
                let app_data = self.clone();
                let files = files.take().unwrap_or_default();
                app = app.open_window(
                    move |window| app_data.app_view(window, info, files),
                    Some(config),
                );
                initial_windows += 1;
            }
        } else if files.is_none() {
            // There were no dirs and no files specified, so we'll load the last windows
            match db.get_app() {
                Ok(app_info) => {
                    LapceDb::global().await_windows(&app_info.windows);
                    for info in app_info.windows {
                        let config = self
                            .default_window_config()
                            .size(info.size)
                            .position(info.pos);
                        let config = if cfg!(target_os = "macos")
                            || self.config.get_untracked().core.custom_titlebar
                        {
                            config.show_titlebar(false)
                        } else {
                            config
                        };
                        let app_data = self.clone();
                        app = app.open_window(
                            move |window| app_data.app_view(window, info, vec![]),
                            Some(config),
                        );
                        initial_windows += 1;
                    }
                }
                Err(err) => {
                    tracing::error!("{:?}", err);
                }
            }
        }

        if initial_windows == 0 {
            let mut info = db.get_window().unwrap_or_else(|_| WindowInfo {
                size: Size::new(800.0, 600.0),
                pos: Point::ZERO,
                maximised: false,
                tabs: TabsInfo {
                    active_tab: 0,
                    workspaces: vec![LapceWorkspace::default()],
                    unsaved: Vec::new(),
                },
            });
            info.tabs = TabsInfo {
                active_tab: 0,
                workspaces: vec![LapceWorkspace::default()],
                unsaved: Vec::new(),
            };
            let config = self
                .default_window_config()
                .size(info.size)
                .position(info.pos);
            let config = if cfg!(target_os = "macos")
                || self.config.get_untracked().core.custom_titlebar
            {
                config.show_titlebar(false)
            } else {
                config
            };
            let app_data = self.clone();
            app = app.open_window(
                move |window| {
                    app_data.app_view(window, info, files.take().unwrap_or_default())
                },
                Some(config),
            );
        }

        app
    }

    fn app_view(
        &self,
        app_window: Window,
        info: WindowInfo,
        files: Vec<PathObject>,
    ) -> impl View + use<> {
        let window_id = app_window.id().expect("a window that opens has an id");
        let app_view_id = RwSignal::new(floem::ViewId::new());
        let window_data = WindowData::new(
            window_id,
            app_view_id,
            info,
            self.window_scale,
            self.latest_release.read_only(),
            self.is_updating.read_only(),
            self.typing.clone(),
            self.done_click.clone(),
            self.plugin_paths.clone(),
            self.app_command,
            self.comments.clone(),
            self.marks.clone(),
            self.sending.clone(),
            self.clean_ups.clone(),
            self.folds.clone(),
            self.kept_work.clone(),
            self.work_in_front.clone(),
        );

        {
            let cur_window_tab = window_data.active.get_untracked();
            let (_, window_tab) =
                &window_data.window_tabs.get_untracked()[cur_window_tab];
            for file in files {
                let position = file.linecol.map(|pos| {
                    EditorPosition::Position(lsp_types::Position {
                        line: pos.line.saturating_sub(1) as u32,
                        character: pos.column.saturating_sub(1) as u32,
                    })
                });

                window_tab.run_internal_command(InternalCommand::GoToLocation {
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

        self.windows.update(|windows| {
            windows.insert(window_id, window_data.clone());
        });
        let window_size = window_data.common.size;
        let is_in_front = window_data.common.is_in_front;
        let position = window_data.position;
        let window_scale = window_data.window_scale;
        let app_command = window_data.app_command;
        let config = window_data.config;
        // The KeyDown and PointerDown event handlers both need ownership of a WindowData object.
        let key_down_window_data = window_data.clone();
        let capture_window_data = window_data.clone();
        let view = Stack::new()
            .children((
                workspace_tab_header(window_data.clone()),
                window(window_data.clone()),
                Stack::new()
                    .children((
                        DragResizeWindowArea::new(ResizeDirection::West)
                            .children(Empty::new())
                            .style(|s| {
                                s.absolute()
                                    .width(4.0)
                                    .height_full()
                                    .pointer_events_auto()
                            }),
                        DragResizeWindowArea::new(ResizeDirection::North)
                            .children(Empty::new())
                            .style(|s| {
                                s.absolute()
                                    .width_full()
                                    .height(4.0)
                                    .pointer_events_auto()
                            }),
                        DragResizeWindowArea::new(ResizeDirection::East)
                            .children(Empty::new())
                            .style(|s| {
                                s.absolute()
                                    .inset_right(0.0)
                                    .width(4.0)
                                    .height_full()
                                    .pointer_events_auto()
                            }),
                        DragResizeWindowArea::new(ResizeDirection::South)
                            .children(Empty::new())
                            .style(|s| {
                                s.absolute()
                                    .inset_bottom(0.0)
                                    .width_full()
                                    .height(4.0)
                                    .pointer_events_auto()
                            }),
                        DragResizeWindowArea::new(ResizeDirection::NorthWest)
                            .children(Empty::new())
                            .style(|s| {
                                s.absolute()
                                    .width(20.0)
                                    .height(4.0)
                                    .pointer_events_auto()
                            }),
                        DragResizeWindowArea::new(ResizeDirection::NorthWest)
                            .children(Empty::new())
                            .style(|s| {
                                s.absolute()
                                    .width(4.0)
                                    .height(20.0)
                                    .pointer_events_auto()
                            }),
                        DragResizeWindowArea::new(ResizeDirection::NorthEast)
                            .children(Empty::new())
                            .style(|s| {
                                s.absolute()
                                    .inset_right(0.0)
                                    .width(20.0)
                                    .height(4.0)
                                    .pointer_events_auto()
                            }),
                        DragResizeWindowArea::new(ResizeDirection::NorthEast)
                            .children(Empty::new())
                            .style(|s| {
                                s.absolute()
                                    .inset_right(0.0)
                                    .width(4.0)
                                    .height(20.0)
                                    .pointer_events_auto()
                            }),
                        DragResizeWindowArea::new(ResizeDirection::SouthWest)
                            .children(Empty::new())
                            .style(|s| {
                                s.absolute()
                                    .inset_bottom(0.0)
                                    .width(20.0)
                                    .height(4.0)
                                    .pointer_events_auto()
                            }),
                        DragResizeWindowArea::new(ResizeDirection::SouthWest)
                            .children(Empty::new())
                            .style(|s| {
                                s.absolute()
                                    .inset_bottom(0.0)
                                    .width(4.0)
                                    .height(20.0)
                                    .pointer_events_auto()
                            }),
                        DragResizeWindowArea::new(ResizeDirection::SouthEast)
                            .children(Empty::new())
                            .style(|s| {
                                s.absolute()
                                    .inset_right(0.0)
                                    .inset_bottom(0.0)
                                    .width(20.0)
                                    .height(4.0)
                                    .pointer_events_auto()
                            }),
                        DragResizeWindowArea::new(ResizeDirection::SouthEast)
                            .children(Empty::new())
                            .style(|s| {
                                s.absolute()
                                    .inset_right(0.0)
                                    .inset_bottom(0.0)
                                    .width(4.0)
                                    .height(20.0)
                                    .pointer_events_auto()
                            }),
                    ))
                    .debug_name("Drag Resize Areas")
                    .style(move |s| {
                        s.absolute()
                            .size_full()
                            .apply_if(
                                cfg!(target_os = "macos")
                                    || !config.get_untracked().core.custom_titlebar,
                                |s| s.hide(),
                            )
                            .pointer_events_none()
                    }),
            ))
            .style(|s| s.flex_col().size_full());
        let view_id = view.id();
        app_view_id.set(view_id);

        // floem's focus follows Lapce's onto the view Lapce sends keys to, or the root when there
        // is none.
        let target_view = {
            let window_data = window_data.clone();
            Memo::new(move |_| window_data.focus_target_view().unwrap_or(view_id))
        };
        view_id.request_focus();
        let target_changed = Rc::new(Cell::new(false));
        {
            let target_changed = target_changed.clone();
            Effect::new(move |_| {
                target_view.track();
                target_changed.set(true);
            });
        }
        // Set when Lapce writes its focus state to a new target, which an alert showing or a
        // popup's view closing does not do.
        let focus_written = Rc::new(Cell::new(false));
        {
            let window_data = window_data.clone();
            let focus_written = focus_written.clone();
            let written = Memo::new(move |_| window_data.focus_state_target());
            Effect::new(move |_| {
                written.track();
                focus_written.set(true);
            });
        }
        let pocket_before = Cell::new(false);
        let requested = Cell::new(None::<floem::ViewId>);
        let last_target = Cell::new(None::<floem::ViewId>);
        let last_focused = window_data.common.last_focused.clone();
        let complete_window_data = window_data.clone();
        let ime_allowed = window_data.common.ime_allowed;
        let done_click = window_data.common.done_click.clone();

        let (typing, composing) = (self.typing.clone(), self.typing.clone());
        let capture = || EventCallbackConfig {
            phases: Phases::CAPTURE,
        };

        let view = keep_back_clicks(view, move |_, press| {
            done_click.has_also(view_id, press.state.count)
        });
        view.window_scale(move || window_scale.get())
            .style(|s| s.focusable())
            .on_event_with_config(
                listener::KeyDown,
                capture(),
                move |cx, key_event| {
                    typing.key();
                    typing.act(key_event.repeat);
                    let tab = capture_window_data.active_window_tab();
                    let taken = tab.is_some_and(|tab| {
                        tab.begin_act_by_key(key_event);
                        let holder =
                            tab.common.focus_targets.holding_focus(|view| {
                                cx.window_state.is_focus_within(view.element_id())
                            });
                        holder.is_some_and(|(target, _)| target.edits_itself())
                            && tab.key_down_before_field(key_event)
                    });
                    if taken {
                        cx.prevent_default();
                        EventPropagation::Stop
                    } else {
                        EventPropagation::Continue
                    }
                },
            )
            .on_event_with_config(listener::PointerDown, capture(), {
                let typing = composing.clone();
                move |_, press| {
                    // The second press of a double click is no act of its own.
                    if press.state.count < 2 {
                        typing.act(false);
                    }
                    EventPropagation::Continue
                }
            })
            .on_event_with_config(listener::ImePreedit, capture(), {
                let typing = composing.clone();
                move |_, event| {
                    let composes = matches!(event, ImeEvent::Preedit { text, .. } if !text.is_empty());
                    typing.compose(window_id, composes);
                    EventPropagation::Continue
                }
            })
            .on_event_with_config(listener::ImeCommit, capture(), {
                let typing = composing.clone();
                move |_, _| {
                    typing.compose(window_id, false);
                    typing.key();
                    typing.act(false);
                    EventPropagation::Continue
                }
            })
            // Input methods go off and on as the focus moves, which ends a composition too.
            .on_event_with_config(listener::ImeDisabled, capture(), {
                let typing = composing.clone();
                move |_, _| {
                    typing.compose(window_id, false);
                    EventPropagation::Continue
                }
            })
            // A composition ends without a word as its window loses the keys.
            .on_event_cont(listener::WindowLostFocus, move |_, _| {
                composing.compose(window_id, false);
                is_in_front.set(false);
            })
            .on_event_stop(listener::KeyDown, move |cx, key_event| {
                // floem's default for a key (Tab and Alt+arrow focus moves, Enter and Space
                // clicks) acts only where Lapce neither handles the key nor routes every key.
                let handled = key_down_window_data.key_down(key_event);
                let keys_to_lapce = key_down_window_data
                    .active_window_tab()
                    .and_then(|tab| {
                        tab.common
                            .focus_targets
                            .holding_focus(|view| {
                                cx.window_state.is_focus_within(view.element_id())
                            })
                            .map(|(target, _)| tab.takes_every_key(&target))
                    })
                    .unwrap_or(false);
                if handled || keys_to_lapce {
                    cx.prevent_default();
                }
            })
            // Checked once each update has finished, so an input that asks for focus in the same
            // update as a change of target, before Lapce's focus has settled, keeps it.
            .on_event_cont(listener::UpdatePhaseComplete, move |cx, _| {
                let window_state = &cx.window_state;
                let tab = complete_window_data.active_window_tab();
                let holder = tab.as_ref().and_then(|tab| {
                    tab.common.focus_targets.holding_focus(|view| {
                        window_state.is_focus_within(view.element_id())
                    })
                });
                let focused = window_state.focused_view();
                let moved = last_focused.replace(focused) != focused;
                // A field that edits itself turns input methods on for itself, and off as it
                // loses the focus.
                let edits_itself = holder
                    .as_ref()
                    .is_some_and(|(target, _)| target.edits_itself());
                // An input that Lapce does not route keys to, such as a name in the explorer.
                let input = focused.is_some_and(|view| {
                    tab.as_ref()
                        .is_some_and(|tab| tab.common.focus_targets.is_input(view))
                });
                let has_text = tab
                    .as_ref()
                    .and_then(|tab| tab.focus_state_target())
                    .is_some_and(|target| target.has_text());
                if (input || !has_text) && ime_allowed.get_untracked() != input {
                    ime_allowed.set(input);
                    Window::current().set_ime_allowed(input);
                }
                if moved && !edits_itself {
                    // An alert has no text, and Lapce's focus stays where it was under it.
                    let in_an_alert = holder
                        .as_ref()
                        .is_some_and(|(target, _)| *target == FocusTarget::Alert);
                    Window::current().set_ime_allowed(
                        ime_allowed.get_untracked() && !in_an_alert,
                    );
                }
                let written = focus_written.replace(false);
                // A Lapce focus write earlier in this update wins over floem's move.
                if moved
                    && !written
                    && let (Some(tab), Some((held, view))) = (&tab, &holder)
                    && *view != target_view.get_untracked()
                    && !tab.alert_data.active.get_untracked()
                {
                    tab.follow_floem_focus(held);
                }
                if let Some(tab) = &tab {
                    tab.leave_closed_popup();
                }
                let target = target_view.get_untracked();
                let changed = target_changed.replace(false);
                if changed {
                    requested.set(None);
                }
                let previous = last_target.replace(Some(target));
                // The root holds every target, and is the one only for a focus in none of them.
                let on_target = window_state.is_focus_within(target.element_id())
                    && (target != view_id || holder.is_none());
                if on_target {
                    requested.set(None);
                    pocket_before.set(false);
                    return;
                }
                // Still on the view Lapce sent keys to before, which may be in another window tab.
                let on_previous = previous.is_some_and(|previous| {
                    previous != target
                        && window_state.is_focus_within(previous.element_id())
                });
                // A pocket: a view Lapce does not route keys to that took floem's focus itself, such
                // as an input or a list shown in an overlay.
                let outside_targets =
                    focused != Some(view_id) && tab.is_some() && holder.is_none();
                // A control beside a field of a panel, which Tab goes on to from there. A
                // click gives the focus to a label too, which has no use for keys.
                let beside_field = tab.as_ref().is_some_and(|tab| {
                    let search = FocusTarget::Editor(tab.global_search.editor.id());
                    let panel = FocusTarget::Panel(PanelKind::Search);
                    tab.focus_target().is_some_and(|target| {
                        let is_in_search = || {
                            holder.as_ref().is_some_and(|(held, _)| *held == panel)
                        };
                        target.edits_itself() || target == search && is_in_search()
                    })
                }) && holder
                    .as_ref()
                    .is_some_and(|(_, view)| focused != Some(*view))
                    && focused.is_some_and(|view| {
                        view.focus_nav_meta_for_element(view.element_id())
                            .is_some_and(|meta| meta.keyboard_navigable)
                    });
                let nothing_focused = focused.is_none();
                let pocket = !on_previous
                    && !nothing_focused
                    && (input || outside_targets || beside_field);
                let keep = pocket && !(changed && pocket_before.get());
                pocket_before.set(keep);
                // A hidden view takes no focus: it is asked again once it is shown.
                let hidden =
                    std::iter::successors(Some(target), floem::ViewId::parent)
                        .any(|view| view.is_hidden());
                if hidden {
                    requested.set(None);
                } else if !keep && requested.get() != Some(target) {
                    requested.set(Some(target));
                    target.request_focus();
                }
            })
            // floem sends IME events to the focused view, which is this one while Lapce routes
            // keyboard input by its own focus.
            .on_event_stop(listener::ImePreedit, {
                let window_data = window_data.clone();
                move |_, event| window_data.ime(event)
            })
            .on_event_stop(listener::ImeCommit, {
                let window_data = window_data.clone();
                move |_, text| {
                    window_data.ime(&floem::event::ImeEvent::Commit(text.clone()))
                }
            })
            .on_event_stop(listener::PointerDown, {
                let window_data = window_data.clone();
                move |_, pointer_event| {
                    window_data.key_down(pointer_event);
                }
            })
            .on_event_stop(listener::WindowResized, move |_, size| {
                window_size.set(*size);
            })
            .on_event_stop(listener::WindowMoved, move |_, point| {
                position.set(*point);
            })
            .on_event_stop(listener::WindowGainedFocus, move |_, _| {
                is_in_front.set(true);
                app_command.send(AppCommand::WindowGotFocus(window_id));
            })
            .on_event_stop(listener::WindowClosed, move |_, _| {
                app_command.send(AppCommand::WindowClosed(window_id));
            })
            .on_event_stop(listener::FileDragDrop, move |_, dropped| {
                for path in dropped.paths.iter().map(|path| as_on_the_disk(path)) {
                    if path.is_dir() {
                        app_command
                            .send(AppCommand::NewWindow { folder: Some(path) });
                    } else if let Some(win_tab_data) =
                        window_data.active_window_tab()
                    {
                        win_tab_data.common.internal_command.send(
                            InternalCommand::GoToLocation {
                                location: EditorLocation {
                                    path,
                                    position: None,
                                    scroll_offset: None,
                                    ignore_unconfirmed: false,
                                    same_editor_tab: false,
                                },
                            },
                        )
                    }
                }
            })
            .debug_name("App View")
    }
}

/// The top bar of an Editor tab. Includes the tab forward/back buttons, the tab scroll bar and the new split and tab close all button.
fn editor_tab_header(
    window_tab_data: Rc<WindowTabData>,
    active_editor_tab: ReadSignal<Option<EditorTabId>>,
    editor_tab: RwSignal<EditorTabData>,
    dragging: RwSignal<Option<(EditorTabChild, EditorTabId)>>,
) -> impl View {
    let main_split = window_tab_data.main_split.clone();
    let plugin = window_tab_data.plugin.clone();
    let editors = window_tab_data.main_split.editors;
    let diff_editors = window_tab_data.main_split.diff_editors;
    let focus = window_tab_data.common.focus;
    let config = window_tab_data.common.config;
    let internal_command = window_tab_data.common.internal_command;
    let workbench_command = window_tab_data.common.workbench_command;
    let editor_tab_id =
        editor_tab.with_untracked(|editor_tab| editor_tab.editor_tab_id);

    let editor_tab_active =
        Memo::new(move |_| editor_tab.with(|editor_tab| editor_tab.active));
    // Whether the strip was scrolled by hand to where its tab in front is not wholly in view.
    let is_away = Rc::new(Cell::new(false));
    let was_away = is_away.clone();
    // The tab in front with its file, and the rectangle that the strip shows of it. A new tab has
    // none before its layout, and until then this stays the one before.
    let shown_tab = Memo::new(move |before: Option<&Option<(_, Rect)>>| {
        let before = before.cloned().flatten();
        // The group can have lost its tabs by now.
        let shown = editor_tab.with(|editor_tab| {
            let (_, rect, child) = editor_tab.children.get(editor_tab.active)?;
            let rect = rect.get();
            (!rect.is_zero_area()).then(|| (child.clone(), rect))
        });
        let Some((child, rect)) = shown else {
            return before;
        };
        // A file that takes a preview's place keeps its editor and tab.
        let editor = match &child {
            EditorTabChild::Editor(id) => editors.editor(*id),
            _ => None,
        };
        let file = editor.map(|editor| editor.doc().buffer_id);
        let tab = (child, file);
        let is_same = before.as_ref().is_some_and(|(before, _)| *before == tab);
        if is_same && was_away.get() {
            return before;
        }
        was_away.set(false);
        Some((tab, rect))
    });
    let items = move || {
        let editor_tab = editor_tab.get();
        for (i, (index, _, _)) in editor_tab.children.iter().enumerate() {
            if index.get_untracked() != i {
                index.set(i);
            }
        }
        editor_tab.children
    };
    let key = |(_, _, child): &(RwSignal<usize>, RwSignal<Rect>, EditorTabChild)| {
        child.id()
    };
    let is_focused = move || {
        if let Focus::Workbench = focus.get() {
            editor_tab.with_untracked(|e| Some(e.editor_tab_id))
                == active_editor_tab.get()
        } else {
            false
        }
    };

    let view_fn = move |(i, layout_rect, child): (
        RwSignal<usize>,
        RwSignal<Rect>,
        EditorTabChild,
    )| {
        let local_child = child.clone();
        let child_for_close = child.clone();
        let child_for_mouse_close = child.clone();
        let child_for_mouse_close_2 = child.clone();
        let child_for_drag = child.clone();
        let main_split = main_split.clone();
        let plugin = plugin.clone();
        let info = child.view_info(editors, diff_editors, plugin, config);
        let child_view = {
            let hovered = RwSignal::new(false);

            use crate::config::ui::TabCloseButton;

            let tab_icon = Stack::new()
                .children({
                    Svg::new("")
                        .update_value(move || info.with(|info| info.icon.clone()))
                        .style(move |s| {
                            let config = config.get();
                            let size = config.ui.icon_size() as f32;
                            s.size(size, size)
                                .apply_opt(info.with(|info| info.color), |s, c| {
                                    s.color(c)
                                })
                                .apply_if(
                                    !info.with(|info| info.is_pristine)
                                        && config.ui.tab_close_button
                                            == TabCloseButton::Off,
                                    |s| {
                                        s.color(config.color(LapceColor::LAPCE_WARN))
                                    },
                                )
                        })
                })
                .style(|s| s.padding(4.));

            let tab_content = Tooltip::new(
                Label::new(move || info.with(|info| info.name.clone())).style(
                    move |s| {
                        s.apply_if(
                            !info
                                .with(|info| info.confirmed)
                                .map(|confirmed| confirmed.get())
                                .unwrap_or(true),
                            |s| s.font_style(FontStyle::Italic),
                        )
                        .selectable(false)
                    },
                ),
                move || {
                    tooltip_tip(
                        config,
                        Label::new(info.with(|info| {
                            info.path
                                .clone()
                                .map(|path| path.display().to_string())
                                .unwrap_or("local".to_string())
                        })),
                    )
                },
            );

            let tab_close_button = clickable_icon(
                move || {
                    if hovered.get() || info.with(|info| info.is_pristine) {
                        LapceIcons::CLOSE
                    } else {
                        LapceIcons::UNSAVED
                    }
                },
                move || {
                    let editor_tab_id =
                        editor_tab.with_untracked(|t| t.editor_tab_id);
                    internal_command.send(InternalCommand::EditorTabChildClose {
                        editor_tab_id,
                        child: child_for_close.clone(),
                    });
                },
                || false,
                || false,
                || "Close",
                config,
            )
            .on_event_stop(listener::PointerDown, |_, _| {})
            .on_event_stop(listener::PointerEnter, move |_, _| {
                hovered.set(true);
            })
            .on_event_stop(listener::PointerLeave, move |_, _| {
                hovered.set(false);
            });

            // Without a row, one placed left of the one before it goes to the next row.
            let in_tab_column = |s: Style, column| {
                let only = |line| Line {
                    start: style_helpers::line(line),
                    end: style_helpers::span(1),
                };
                s.grid_column(only(column)).grid_row(only(1))
            };

            Stack::new()
                .children((
                    tab_icon.style(move |s| {
                        let tab_close_button = config.get().ui.tab_close_button;
                        s.apply_if(tab_close_button == TabCloseButton::Left, |s| {
                            in_tab_column(s, 3)
                        })
                    }),
                    tab_content.style(move |s| {
                        let tab_close_button = config.get().ui.tab_close_button;
                        s.apply_if(tab_close_button == TabCloseButton::Left, |s| {
                            in_tab_column(s, 2)
                        })
                        .apply_if(tab_close_button == TabCloseButton::Off, |s| {
                            s.padding_right(4.)
                        })
                    }),
                    tab_close_button.style(move |s| {
                        let tab_close_button = config.get().ui.tab_close_button;
                        s.apply_if(tab_close_button == TabCloseButton::Left, |s| {
                            in_tab_column(s, 1)
                        })
                        .apply_if(tab_close_button == TabCloseButton::Off, |s| {
                            s.hide()
                        })
                    }),
                ))
                .style(move |s| {
                    s.items_center()
                        .justify_center()
                        .border_left(if i.get() == 0 { 1.0 } else { 0.0 })
                        .border_right(1.0)
                        .border_color(config.get().color(LapceColor::LAPCE_BORDER))
                        .padding_horiz(6.)
                        .gap(6.)
                        .grid()
                        .grid_template_columns(vec![auto(), fr(1_f32), auto()])
                        .apply_if(
                            config.get().ui.tab_separator_height
                                == TabSeparatorHeight::Full,
                            |s| s.height_full(),
                        )
                })
        };

        let confirmed = match local_child {
            EditorTabChild::Editor(editor_id) => {
                editors.editor_untracked(editor_id).map(|e| e.confirmed)
            }
            EditorTabChild::DiffEditor(diff_editor_id) => diff_editors
                .with_untracked(|diff_editors| {
                    diff_editors
                        .get(&diff_editor_id)
                        .map(|diff_editor_data| diff_editor_data.confirmed)
                }),
            _ => None,
        };

        let header_content_size = RwSignal::new(Size::ZERO);
        let drag_over_left: RwSignal<Option<bool>> = RwSignal::new(None);
        Stack::new()
            .children((
                child_view
                    .on_event_stop(listener::DoubleClick, move |_, _| {
                        if let Some(confirmed) = confirmed {
                            confirmed.set(true);
                        }
                    })
                    .on_event(listener::PointerDown, move |_, pointer_event| {
                        if pointer_event.button == Some(PointerButton::Auxiliary) {
                            let editor_tab_id =
                                editor_tab.with_untracked(|t| t.editor_tab_id);
                            internal_command.send(
                                InternalCommand::EditorTabChildClose {
                                    editor_tab_id,
                                    child: child_for_mouse_close.clone(),
                                },
                            );
                            EventPropagation::Stop
                        } else {
                            // A tab's menu leaves the one in front.
                            if pointer_event.button != Some(PointerButton::Secondary)
                            {
                                editor_tab.update(|editor_tab| {
                                    editor_tab.active = i.get_untracked();
                                });
                            }
                            EventPropagation::Continue
                        }
                    })
                    .on_event_stop(listener::SecondaryClick, move |_, _| {
                        let editor_tab_id =
                            editor_tab.with_untracked(|t| t.editor_tab_id);

                        tab_secondary_click(
                            internal_command,
                            editor_tab_id,
                            child_for_mouse_close_2.clone(),
                        );
                    })
                    .on_event_stop(listener::DragStart, {
                        let child = child_for_drag.clone();
                        move |_, _| {
                            dragging.set(Some((child.clone(), editor_tab_id)))
                        }
                    })
                    .on_cleanup(move || {
                        // A view that goes while dragged gets no DragEnd.
                        let dragged = dragging.with_untracked(|dragging| {
                            dragging
                                .as_ref()
                                .is_some_and(|(child, _)| *child == child_for_drag)
                        });
                        if dragged {
                            dragging.set(None);
                        }
                    })
                    .on_event_stop(listener::DragEnd, move |_, _| {
                        dragging.set(None);
                    })
                    .on_event_stop(listener::DragCancel, move |_, _| {
                        dragging.set(None);
                    })
                    .on_event_stop(
                        floem::event::listener::LayoutChanged,
                        move |_, e| {
                            let rect = e.new_box;
                            header_content_size.set(rect.size());
                        },
                    )
                    .draggable()
                    .dragging_style(move |s| {
                        let config = config.get();
                        s.border(1.0)
                            .border_radius(6.0)
                            .background(
                                config
                                    .color(LapceColor::PANEL_BACKGROUND)
                                    .multiply_alpha(0.7),
                            )
                            .border_color(config.color(LapceColor::LAPCE_BORDER))
                    })
                    .style(|s| s.align_items(AlignItems::CENTER).flex_grow(1.0f32)),
                Empty::new()
                    .style(move |s| {
                        s.size_full()
                            .border_bottom(if editor_tab_active.get() == i.get() {
                                2.0
                            } else {
                                0.0
                            })
                            .border_color(config.get().color(if is_focused() {
                                LapceColor::LAPCE_TAB_ACTIVE_UNDERLINE
                            } else {
                                LapceColor::LAPCE_TAB_INACTIVE_UNDERLINE
                            }))
                    })
                    .style(|s| {
                        s.absolute()
                            .padding_horiz(3.0)
                            .size_full()
                            .pointer_events_none()
                    })
                    .debug_name("Drop Indicator"),
                Empty::new()
                    .style(move |s| {
                        let i = i.get();
                        let drag_over_left = drag_over_left.get();
                        s.absolute()
                            .margin_left(if i == 0 { 0.0 } else { -2.0 })
                            .height_full()
                            .width(
                                header_content_size.get().width as f32
                                    + if i == 0 { 1.0 } else { 3.0 },
                            )
                            .apply_if(drag_over_left.is_none(), |s| s.hide())
                            .apply_if(drag_over_left.is_some(), |s| {
                                if let Some(drag_over_left) = drag_over_left {
                                    if drag_over_left {
                                        s.border_left(3.0)
                                    } else {
                                        s.border_right(3.0)
                                    }
                                } else {
                                    s
                                }
                            })
                            .border_color(
                                config
                                    .get()
                                    .color(LapceColor::LAPCE_TAB_ACTIVE_UNDERLINE)
                                    .multiply_alpha(0.5),
                            )
                    })
                    .debug_name("Active Tab Indicator"),
            ))
            .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
                let rect = e.new_box;
                layout_rect.set(rect);
            })
            .style(move |s| {
                let config = config.get();
                s.height_full()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .cursor(CursorStyle::Pointer)
                    .hover(|s| {
                        s.background(config.color(LapceColor::HOVER_BACKGROUND))
                    })
            })
            .debug_name("Tab and Active Indicator")
            .on_event_stop(listener::Click, move |_, _| {
                editor_tab.update(|editor_tab| {
                    editor_tab.active = i.get_untracked();
                });
            })
            .semantics(move |node| {
                node.set_role(Role::Tab);
                info.with(|info| {
                    node.set_label(info.name.clone());
                    if let Some(description) = info.description() {
                        node.set_description(description);
                    }
                });
                node.set_selected(editor_tab_active.get() == i.get());
            })
            .on_event_stop(listener::DragTargetMove, move |_, drag_event| {
                if dragging.with_untracked(|dragging| dragging.is_some()) {
                    let new_left = drag_event.current_state.logical_point().x
                        < header_content_size.get_untracked().width / 2.0;
                    if drag_over_left.get_untracked() != Some(new_left) {
                        drag_over_left.set(Some(new_left));
                    }
                }
            })
            .on_event(listener::DragTargetDrop, move |cx, drag_event| {
                if let Some((child, from_editor_tab_id)) = dragging.get_untracked() {
                    cx.prevent_default();
                    drag_over_left.set(None);
                    let left = drag_event.current_state.logical_point().x
                        < header_content_size.get_untracked().width / 2.0;
                    let index = i.get_untracked();
                    let new_index = if left { index } else { index + 1 };
                    main_split.move_editor_tab_child(
                        &child,
                        from_editor_tab_id,
                        editor_tab_id,
                        new_index,
                    );
                    EventPropagation::Stop
                } else {
                    EventPropagation::Continue
                }
            })
            .on_event_stop(listener::DragTargetLeave, move |_, _| {
                drag_over_left.set(None);
            })
    };

    let content_size = RwSignal::new(Size::ZERO);
    let scroll_offset = RwSignal::new(Rect::ZERO);
    Stack::new()
        .children((
            Stack::new()
                .children({
                    let size = RwSignal::new(Size::ZERO);
                    (
                        Clip::new()
                            .children(Empty::new().style(move |s| {
                                let config = config.get();
                                s.absolute()
                                    .height_full()
                                    .width(size.get().width as f32)
                                    .background(
                                        config.color(LapceColor::PANEL_BACKGROUND),
                                    )
                                    .box_shadow_blur(3.0)
                                    .box_shadow_color(
                                        config.color(
                                            LapceColor::LAPCE_DROPDOWN_SHADOW,
                                        ),
                                    )
                            }))
                            .style(move |s| {
                                let scroll_offset = scroll_offset.get();
                                s.absolute()
                                    .width(size.get().width as f32 + 30.0)
                                    .height_full()
                                    .apply_if(scroll_offset.x0 == 0.0, |s| s.hide())
                            }),
                        Stack::new()
                            .children((
                                clickable_icon(
                                    || LapceIcons::TAB_PREVIOUS,
                                    move || {
                                        workbench_command.send(
                                            LapceWorkbenchCommand::PreviousEditorTab,
                                        );
                                    },
                                    || false,
                                    || false,
                                    || "Previous Tab",
                                    config,
                                )
                                .style(|s| s.margin_horiz(6.0).margin_vert(7.0)),
                                clickable_icon(
                                    || LapceIcons::TAB_NEXT,
                                    move || {
                                        workbench_command.send(
                                            LapceWorkbenchCommand::NextEditorTab,
                                        );
                                    },
                                    || false,
                                    || false,
                                    || "Next Tab",
                                    config,
                                )
                                .style(|s| s.margin_right(6.0)),
                            ))
                            .on_event_stop(
                                floem::event::listener::LayoutChanged,
                                move |_, e| {
                                    let rect = e.new_box;
                                    size.set(rect.size());
                                },
                            )
                            .debug_name("Next/Previoius Tab Buttons")
                            .style(move |s| s.items_center()),
                    )
                })
                .style(|s| s.flex_shrink(0f32)),
            Stack::new()
                .children(
                    Scroll::new({
                        keyed_stack(items, key, view_fn)
                            .on_event_stop(
                                floem::event::listener::LayoutChanged,
                                move |_, e| {
                                    let rect = e.new_box;
                                    let size = rect.size();
                                    if content_size.get_untracked() != size {
                                        content_size.set(size);
                                    }
                                },
                            )
                            .debug_name("Horizontal Tab Stack")
                            .accessible_role(Role::TabList)
                            .style(|s| s.height_full().items_center())
                    })
                    .on_viewport(move |rect| {
                        let shown = shown_tab.get_untracked();
                        is_away.set(shown.is_some_and(|(_, shown)| {
                            shown.x0 < rect.x0 || shown.x1 > rect.x1
                        }));
                        scroll_offset.set(rect);
                    })
                    .ensure_visible(move || {
                        shown_tab.get().map_or(Rect::ZERO, |(_, rect)| rect)
                    })
                    .custom_style(|s| s.hide_bars(true))
                    .style(|s| {
                        s.set(VerticalScrollAsHorizontal, true)
                            .absolute()
                            .size_full()
                            .scrollbar_width(0.0)
                    }),
                )
                .style(|s| {
                    s.height_full()
                        .flex_grow(1.0f32)
                        .flex_basis(0.)
                        .min_width(10.)
                })
                .debug_name("Tab scroll"),
            Stack::new()
                .children({
                    let size = RwSignal::new(Size::ZERO);
                    (
                        Clip::new()
                            .children({
                                Empty::new().style(move |s| {
                                    let config = config.get();
                                    s.absolute()
                                        .height_full()
                                        .margin_left(30.0)
                                        .width(size.get().width as f32)
                                        .background(
                                            config
                                                .color(LapceColor::PANEL_BACKGROUND),
                                        )
                                        .box_shadow_blur(3.0)
                                        .box_shadow_color(config.color(
                                            LapceColor::LAPCE_DROPDOWN_SHADOW,
                                        ))
                                })
                            })
                            .style(move |s| {
                                let content_size = content_size.get();
                                let scroll_offset = scroll_offset.get();
                                s.absolute()
                                    .margin_left(-30.0)
                                    .width(size.get().width as f32 + 30.0)
                                    .height_full()
                                    .pointer_events_none()
                                    .apply_if(
                                        scroll_offset.x1 >= content_size.width,
                                        |s| s.hide(),
                                    )
                            }),
                        Stack::new()
                            .children((
                                clickable_icon(
                                    || LapceIcons::SPLIT_HORIZONTAL,
                                    move || {
                                        let editor_tab_id = editor_tab
                                            .with_untracked(|t| t.editor_tab_id);
                                        internal_command.send(
                                            InternalCommand::Split {
                                                direction: SplitDirection::Vertical,
                                                editor_tab_id,
                                            },
                                        );
                                    },
                                    || false,
                                    || false,
                                    || "Split Horizontally",
                                    config,
                                )
                                .style(|s| s.margin_left(6.0)),
                                clickable_icon(
                                    || LapceIcons::CLOSE,
                                    move || {
                                        let editor_tab_id = editor_tab
                                            .with_untracked(|t| t.editor_tab_id);
                                        internal_command.send(
                                            InternalCommand::EditorTabClose {
                                                editor_tab_id,
                                            },
                                        );
                                    },
                                    || false,
                                    || false,
                                    || "Close All",
                                    config,
                                )
                                .style(|s| s.margin_horiz(6.0)),
                            ))
                            .on_event_stop(
                                floem::event::listener::LayoutChanged,
                                move |_, e| {
                                    let rect = e.new_box;
                                    size.set(rect.size());
                                },
                            )
                            .style(|s| s.items_center().height_full()),
                    )
                })
                .debug_name("Split/Close Panel Buttons")
                .style(move |s| {
                    let content_size = content_size.get();
                    let scroll_offset = scroll_offset.get();
                    s.height_full()
                        .flex_shrink(0f32)
                        .margin_left(LengthAuto::Auto)
                        .apply_if(scroll_offset.x1 < content_size.width, |s| {
                            s.margin_left(0.)
                        })
                }),
        ))
        .style(move |s| {
            let config = config.get();
            s.items_center()
                .max_width_full()
                .border_bottom(1.0)
                .border_color(config.color(LapceColor::LAPCE_BORDER))
                .background(config.color(LapceColor::PANEL_BACKGROUND))
                .height(config.ui.header_height() as i32)
        })
        .debug_name("Editor Tab Header")
}

fn editor_tab_content(
    window_tab_data: Rc<WindowTabData>,
    plugin: PluginData,
    active_editor_tab: ReadSignal<Option<EditorTabId>>,
    editor_tab: RwSignal<EditorTabData>,
) -> impl View {
    let main_split = window_tab_data.main_split.clone();
    let common = main_split.common.clone();
    let workspace = common.workspace.clone();
    let editors = main_split.editors;
    let diff_editors = main_split.diff_editors;
    let focus = common.focus;
    let active_editor = main_split.active_editor;
    let items = move || {
        editor_tab
            .get()
            .children
            .into_iter()
            .map(|(_, _, child)| child)
    };
    let key = |child: &EditorTabChild| child.id();
    let in_front = Memo::new(move |_| {
        editor_tab.with(|tab| Some(tab.children.get(tab.active)?.2.id()))
    });
    let view_fn = move |child: EditorTabChild| {
        let id = child.id();
        let common = common.clone();
        let focus_targets = common.focus_targets;
        let target = child.clone();
        let child = match child {
            EditorTabChild::Editor(editor_id) => {
                if let Some(editor_data) = editors.editor_untracked(editor_id) {
                    let editor_scope = editor_data.scope;
                    let editor_tab_id = editor_data.editor_tab_id;
                    let is_active = move |tracked: bool| {
                        editor_scope.track();
                        let focus = if tracked {
                            focus.get()
                        } else {
                            focus.get_untracked()
                        };
                        if let Focus::Workbench = focus {
                            let active_editor_tab = if tracked {
                                active_editor_tab.get()
                            } else {
                                active_editor_tab.get_untracked()
                            };
                            let editor_tab = if tracked {
                                editor_tab_id.get()
                            } else {
                                editor_tab_id.get_untracked()
                            };
                            editor_tab.is_some() && editor_tab == active_editor_tab
                        } else {
                            false
                        }
                    };
                    editor_data.show_comments();
                    editor_data.view_is_new();
                    let editor_data = RwSignal::new(editor_data);
                    editor_container_view(
                        window_tab_data.clone(),
                        workspace.clone(),
                        is_active,
                        editor_data,
                    )
                    .into_any()
                } else {
                    Label::new("empty editor").into_any()
                }
            }
            EditorTabChild::DiffEditor(diff_editor_id) => {
                let diff_editor_data = diff_editors.with_untracked(|diff_editors| {
                    diff_editors.get(&diff_editor_id).cloned()
                });
                if let Some(diff) = diff_editor_data {
                    diff.follow_view(move || in_front.get() == Some(id));
                    diff.follow_sight(move || in_front.get() == Some(id));
                    DiffTab::new(window_tab_data.clone(), diff).into_any()
                } else {
                    Label::new("empty diff editor").into_any()
                }
            }
            EditorTabChild::Settings(_) => {
                settings_view(plugin.installed, editors, common).into_any()
            }
            EditorTabChild::ThemeColorSettings(_) => {
                theme_color_settings_view(editors, common).into_any()
            }
            EditorTabChild::Keymap(_) => keymap_view(editors, common).into_any(),
            EditorTabChild::Volt(_, id) => {
                plugin_info_view(plugin.clone(), id).into_any()
            }
        };
        let name = match &target {
            EditorTabChild::Editor(_) | EditorTabChild::DiffEditor(_) => None,
            EditorTabChild::Settings(_) => Some("Settings".to_string()),
            EditorTabChild::ThemeColorSettings(_) => {
                Some("Theme Colors".to_string())
            }
            EditorTabChild::Keymap(_) => Some("Keyboard Shortcuts".to_string()),
            EditorTabChild::Volt(_, id) => Some(id.name.clone()),
        };
        let child = match name {
            Some(name) => focus_target_view(
                child,
                focus_targets,
                FocusTarget::EditorTabChild(target),
                Role::Group,
                move || name.clone(),
            ),
            None => child,
        };
        // `Tab` hides one a layout later than it shows another, and with half the width each the
        // lines of both would wrap anew.
        child.style(move |s| {
            s.size_full()
                .apply_if(in_front.get() != Some(id), |s| s.hide())
        })
    };
    let active = move || editor_tab.with(|t| t.active);

    let content = Tab::new(move || Some(active()), items, key, view_fn)
        .style(|s| s.size_full())
        .debug_name("Editor Tab Content");
    crate::pointer::goes_on_with_clicks(content, active_editor)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DragOverPosition {
    Top,
    Bottom,
    Left,
    Right,
    Middle,
}

fn editor_tab(
    window_tab_data: Rc<WindowTabData>,
    plugin: PluginData,
    active_editor_tab: ReadSignal<Option<EditorTabId>>,
    editor_tab: RwSignal<EditorTabData>,
    dragging: RwSignal<Option<(EditorTabChild, EditorTabId)>>,
) -> impl View {
    let main_split = window_tab_data.main_split.clone();
    let common = main_split.common.clone();
    let editor_tabs = main_split.editor_tabs;
    let editor_tab_id =
        editor_tab.with_untracked(|editor_tab| editor_tab.editor_tab_id);
    let config = common.config;
    let focus = common.focus;
    let internal_command = main_split.common.internal_command;
    let tab_size = RwSignal::new(Size::ZERO);
    let drag_over: RwSignal<Option<DragOverPosition>> = RwSignal::new(None);
    Stack::new()
        .children((
            editor_tab_header(
                window_tab_data.clone(),
                active_editor_tab,
                editor_tab,
                dragging,
            ),
            Stack::new()
                .children((
                    editor_tab_content(
                        window_tab_data.clone(),
                        plugin.clone(),
                        active_editor_tab,
                        editor_tab,
                    ),
                    Empty::new()
                        .style(move |s| {
                            let pos = drag_over.get();
                            let width = match pos {
                                Some(pos) => match pos {
                                    DragOverPosition::Top => 100.0,
                                    DragOverPosition::Bottom => 100.0,
                                    DragOverPosition::Left => 50.0,
                                    DragOverPosition::Right => 50.0,
                                    DragOverPosition::Middle => 100.0,
                                },
                                None => 100.0,
                            };
                            let height = match pos {
                                Some(pos) => match pos {
                                    DragOverPosition::Top => 50.0,
                                    DragOverPosition::Bottom => 50.0,
                                    DragOverPosition::Left => 100.0,
                                    DragOverPosition::Right => 100.0,
                                    DragOverPosition::Middle => 100.0,
                                },
                                None => 100.0,
                            };
                            let size = tab_size.get_untracked();
                            let margin_left = match pos {
                                Some(pos) => match pos {
                                    DragOverPosition::Top => 0.0,
                                    DragOverPosition::Bottom => 0.0,
                                    DragOverPosition::Left => 0.0,
                                    DragOverPosition::Right => size.width / 2.0,
                                    DragOverPosition::Middle => 0.0,
                                },
                                None => 0.0,
                            };
                            let margin_top = match pos {
                                Some(pos) => match pos {
                                    DragOverPosition::Top => 0.0,
                                    DragOverPosition::Bottom => size.height / 2.0,
                                    DragOverPosition::Left => 0.0,
                                    DragOverPosition::Right => 0.0,
                                    DragOverPosition::Middle => 0.0,
                                },
                                None => 0.0,
                            };
                            s.absolute()
                                .size(width.pct(), height.pct())
                                .margin_top(margin_top as f32)
                                .margin_left(margin_left as f32)
                                .apply_if(pos.is_none(), |s| s.hide())
                                .background(
                                    config.get().color(
                                        LapceColor::EDITOR_DRAG_DROP_BACKGROUND,
                                    ),
                                )
                        })
                        .debug_name("Drag Over Handle"),
                    Empty::new()
                        .on_event_stop(listener::DragTargetMove, move |_, event| {
                            if dragging.with_untracked(|dragging| dragging.is_some())
                            {
                                {
                                    let pointer_event = event;
                                    let size = tab_size.get_untracked();
                                    let pos =
                                        pointer_event.current_state.logical_point();
                                    let new_drag_over = if pos.x < size.width / 4.0 {
                                        DragOverPosition::Left
                                    } else if pos.x > size.width * 3.0 / 4.0 {
                                        DragOverPosition::Right
                                    } else if pos.y < size.height / 4.0 {
                                        DragOverPosition::Top
                                    } else if pos.y > size.height * 3.0 / 4.0 {
                                        DragOverPosition::Bottom
                                    } else {
                                        DragOverPosition::Middle
                                    };
                                    if drag_over.get_untracked()
                                        != Some(new_drag_over)
                                    {
                                        drag_over.set(Some(new_drag_over));
                                    }
                                }
                            }
                        })
                        .on_event_stop(listener::DragTargetLeave, move |_, _| {
                            drag_over.set(None);
                        })
                        .on_event(listener::DragTargetDrop, move |_, _| {
                            if let Some((child, from_editor_tab_id)) =
                                dragging.get_untracked()
                            {
                                if let Some(pos) = drag_over.get_untracked() {
                                    match pos {
                                        DragOverPosition::Top => {
                                            main_split
                                                .move_editor_tab_child_to_new_split(
                                                    &child,
                                                    from_editor_tab_id,
                                                    editor_tab_id,
                                                    SplitMoveDirection::Up,
                                                );
                                        }
                                        DragOverPosition::Bottom => {
                                            main_split
                                                .move_editor_tab_child_to_new_split(
                                                    &child,
                                                    from_editor_tab_id,
                                                    editor_tab_id,
                                                    SplitMoveDirection::Down,
                                                );
                                        }
                                        DragOverPosition::Left => {
                                            main_split
                                                .move_editor_tab_child_to_new_split(
                                                    &child,
                                                    from_editor_tab_id,
                                                    editor_tab_id,
                                                    SplitMoveDirection::Left,
                                                );
                                        }
                                        DragOverPosition::Right => {
                                            main_split
                                                .move_editor_tab_child_to_new_split(
                                                    &child,
                                                    from_editor_tab_id,
                                                    editor_tab_id,
                                                    SplitMoveDirection::Right,
                                                );
                                        }
                                        DragOverPosition::Middle => {
                                            main_split.move_editor_tab_child(
                                                &child,
                                                from_editor_tab_id,
                                                editor_tab_id,
                                                editor_tab.with_untracked(
                                                    |editor_tab| {
                                                        editor_tab.active + 1
                                                    },
                                                ),
                                            );
                                        }
                                    }
                                }
                                drag_over.set(None);
                                EventPropagation::Stop
                            } else {
                                EventPropagation::Continue
                            }
                        })
                        .on_event_stop(
                            floem::event::listener::LayoutChanged,
                            move |_, e| {
                                let rect = e.new_box;
                                tab_size.set(rect.size());
                            },
                        )
                        .style(move |s| {
                            s.absolute()
                                .size_full()
                                .apply_if(dragging.get().is_none(), |s| {
                                    s.pointer_events_none()
                                })
                        }),
                ))
                .debug_name("Editor Content and Drag Over")
                .style(|s| s.size_full()),
        ))
        .on_event_cont(listener::PointerDown, move |_, _| {
            if focus.get_untracked() != Focus::Workbench {
                focus.set(Focus::Workbench);
            }
            let editor_tab_id = editor_tab.with_untracked(|t| t.editor_tab_id);
            internal_command.send(InternalCommand::FocusEditorTab { editor_tab_id });
        })
        .on_cleanup(move || {
            if editor_tabs.with_untracked(|editor_tabs| {
                editor_tabs.contains_key(&editor_tab_id)
            }) {
                return;
            }
            dispose_after_update(
                editor_tab.with_untracked(|editor_tab| editor_tab.scope),
            );
        })
        .style(|s| s.flex_col().size_full())
        .debug_name("Editor Tab (Content + Header)")
}

fn split_resize_border(
    splits: ReadSignal<im::HashMap<SplitId, RwSignal<SplitData>>>,
    editor_tabs: ReadSignal<im::HashMap<EditorTabId, RwSignal<EditorTabData>>>,
    split: ReadSignal<SplitData>,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let content_rect = move |content: &SplitContent, tracked: bool| {
        if tracked {
            match content {
                SplitContent::EditorTab(editor_tab_id) => {
                    let editor_tab_data =
                        editor_tabs.with(|tabs| tabs.get(editor_tab_id).cloned());
                    if let Some(editor_tab_data) = editor_tab_data {
                        editor_tab_data.with(|editor_tab| editor_tab.layout_rect)
                    } else {
                        Rect::ZERO
                    }
                }
                SplitContent::Split(split_id) => {
                    if let Some(split) =
                        splits.with(|splits| splits.get(split_id).cloned())
                    {
                        split.with(|split| split.layout_rect)
                    } else {
                        Rect::ZERO
                    }
                }
            }
        } else {
            match content {
                SplitContent::EditorTab(editor_tab_id) => {
                    let editor_tab_data = editor_tabs
                        .with_untracked(|tabs| tabs.get(editor_tab_id).cloned());
                    if let Some(editor_tab_data) = editor_tab_data {
                        editor_tab_data
                            .with_untracked(|editor_tab| editor_tab.layout_rect)
                    } else {
                        Rect::ZERO
                    }
                }
                SplitContent::Split(split_id) => {
                    if let Some(split) =
                        splits.with_untracked(|splits| splits.get(split_id).cloned())
                    {
                        split.with_untracked(|split| split.layout_rect)
                    } else {
                        Rect::ZERO
                    }
                }
            }
        }
    };
    let direction = move |tracked: bool| {
        if tracked {
            split.with(|split| split.direction)
        } else {
            split.with_untracked(|split| split.direction)
        }
    };
    keyed_stack(
        move || {
            let data = split.get();
            data.children.into_iter().enumerate().skip(1)
        },
        |(index, (_, content))| (*index, content.id()),
        move |(index, (_, content))| {
            let drag_start: RwSignal<Option<Point>> = RwSignal::new(None);
            let view = Empty::new();
            view.on_event(listener::PointerDown, move |cx, event| {
                if event
                    .button
                    .is_some_and(|button| button != PointerButton::Primary)
                {
                    return EventPropagation::Continue;
                }
                crate::pointer::capture_pointer(cx, event);
                drag_start.set(Some(event.state.logical_point()));
                EventPropagation::Stop
            })
            .on_event(listener::PointerUp, move |_, event| {
                if event
                    .button
                    .is_some_and(|button| button != PointerButton::Primary)
                {
                    return EventPropagation::Continue;
                }
                drag_start.set(None);
                EventPropagation::Stop
            })
            .on_event_stop(listener::PointerMove, move |_, event| {
                let pointer_event = event;
                if let Some(drag_start_point) = drag_start.get_untracked() {
                    let rects = split.with_untracked(|split| {
                        split
                            .children
                            .iter()
                            .map(|(_, c)| content_rect(c, false))
                            .collect::<Vec<Rect>>()
                    });
                    let direction = direction(false);
                    match direction {
                        SplitDirection::Vertical => {
                            let left = rects[index - 1].width();
                            let right = rects[index].width();
                            let shift = pointer_event.current.logical_point().x
                                - drag_start_point.x;
                            let left = left + shift;
                            let right = right - shift;
                            let total_width =
                                rects.iter().map(|r| r.width()).sum::<f64>();
                            split.with_untracked(|split| {
                                for (i, (size, _)) in
                                    split.children.iter().enumerate()
                                {
                                    if i == index - 1 {
                                        size.set(left / total_width);
                                    } else if i == index {
                                        size.set(right / total_width);
                                    } else {
                                        size.set(rects[i].width() / total_width);
                                    }
                                }
                            })
                        }
                        SplitDirection::Horizontal => {
                            let up = rects[index - 1].height();
                            let down = rects[index].height();
                            let shift = pointer_event.current.logical_point().y
                                - drag_start_point.y;
                            let up = up + shift;
                            let down = down - shift;
                            let total_height =
                                rects.iter().map(|r| r.height()).sum::<f64>();
                            split.with_untracked(|split| {
                                for (i, (size, _)) in
                                    split.children.iter().enumerate()
                                {
                                    if i == index - 1 {
                                        size.set(up / total_height);
                                    } else if i == index {
                                        size.set(down / total_height);
                                    } else {
                                        size.set(rects[i].height() / total_height);
                                    }
                                }
                            })
                        }
                    }
                }
            })
            .style(move |s| {
                let rect = content_rect(&content, true);
                let is_dragging = drag_start.get().is_some();
                let direction = direction(true);
                s.position(Position::Absolute)
                    .apply_if(direction == SplitDirection::Vertical, |style| {
                        style.margin_left(rect.x0 as f32 - 0.0)
                    })
                    .apply_if(direction == SplitDirection::Horizontal, |style| {
                        style.margin_top(rect.y0 as f32 - 0.0)
                    })
                    .width(match direction {
                        SplitDirection::Vertical => LengthAuto::Pt(4.0),
                        SplitDirection::Horizontal => LengthAuto::Pct(100.0),
                    })
                    .height(match direction {
                        SplitDirection::Vertical => LengthAuto::Pct(100.0),
                        SplitDirection::Horizontal => LengthAuto::Pt(4.0),
                    })
                    .flex_direction(match direction {
                        SplitDirection::Vertical => FlexDirection::Row,
                        SplitDirection::Horizontal => FlexDirection::Column,
                    })
                    .apply_if(is_dragging, |s| {
                        s.cursor(match direction {
                            SplitDirection::Vertical => CursorStyle::ColResize,
                            SplitDirection::Horizontal => CursorStyle::RowResize,
                        })
                        .background(config.get().color(LapceColor::EDITOR_CARET))
                    })
                    .hover(|s| {
                        s.cursor(match direction {
                            SplitDirection::Vertical => CursorStyle::ColResize,
                            SplitDirection::Horizontal => CursorStyle::RowResize,
                        })
                        .background(config.get().color(LapceColor::EDITOR_CARET))
                    })
                    .pointer_events_auto()
            })
        },
    )
    .style(|s| {
        s.position(Position::Absolute)
            .size_full()
            .pointer_events_none()
    })
    .debug_name("Split Resize Border")
}

fn split_border(
    splits: ReadSignal<im::HashMap<SplitId, RwSignal<SplitData>>>,
    editor_tabs: ReadSignal<im::HashMap<EditorTabId, RwSignal<EditorTabData>>>,
    split: ReadSignal<SplitData>,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let direction = move || split.with(|split| split.direction);
    keyed_stack(
        move || split.get().children.into_iter().skip(1),
        |(_, content)| content.id(),
        move |(_, content)| {
            Stack::new()
                .children(Empty::new().style(move |s| {
                    let direction = direction();
                    s.width(match direction {
                        SplitDirection::Vertical => LengthAuto::Pt(1.0),
                        SplitDirection::Horizontal => LengthAuto::Pct(100.0),
                    })
                    .height(match direction {
                        SplitDirection::Vertical => LengthAuto::Pct(100.0),
                        SplitDirection::Horizontal => LengthAuto::Pt(1.0),
                    })
                    .background(config.get().color(LapceColor::LAPCE_BORDER))
                }))
                .style(move |s| {
                    let rect = match &content {
                        SplitContent::EditorTab(editor_tab_id) => {
                            let editor_tab_data = editor_tabs
                                .with(|tabs| tabs.get(editor_tab_id).cloned());
                            if let Some(editor_tab_data) = editor_tab_data {
                                editor_tab_data
                                    .with(|editor_tab| editor_tab.layout_rect)
                            } else {
                                Rect::ZERO
                            }
                        }
                        SplitContent::Split(split_id) => {
                            if let Some(split) =
                                splits.with(|splits| splits.get(split_id).cloned())
                            {
                                split.with(|split| split.layout_rect)
                            } else {
                                Rect::ZERO
                            }
                        }
                    };
                    let direction = direction();
                    s.position(Position::Absolute)
                        .apply_if(direction == SplitDirection::Vertical, |style| {
                            style.margin_left(rect.x0 as f32 - 2.0)
                        })
                        .apply_if(direction == SplitDirection::Horizontal, |style| {
                            style.margin_top(rect.y0 as f32 - 2.0)
                        })
                        .width(match direction {
                            SplitDirection::Vertical => LengthAuto::Pt(4.0),
                            SplitDirection::Horizontal => LengthAuto::Pct(100.0),
                        })
                        .height(match direction {
                            SplitDirection::Vertical => LengthAuto::Pct(100.0),
                            SplitDirection::Horizontal => LengthAuto::Pt(4.0),
                        })
                        .flex_direction(match direction {
                            SplitDirection::Vertical => FlexDirection::Row,
                            SplitDirection::Horizontal => FlexDirection::Column,
                        })
                        .justify_content(JustifyContent::CENTER)
                })
        },
    )
    .style(|s| {
        s.position(Position::Absolute)
            .size_full()
            .pointer_events_none()
    })
    .debug_name("Split Border")
}

fn split_list(
    split: ReadSignal<SplitData>,
    window_tab_data: Rc<WindowTabData>,
    plugin: PluginData,
    dragging: RwSignal<Option<(EditorTabChild, EditorTabId)>>,
) -> impl View {
    let main_split = window_tab_data.main_split.clone();
    let editor_tabs = main_split.editor_tabs.read_only();
    let active_editor_tab = main_split.active_editor_tab.read_only();
    let splits = main_split.splits.read_only();
    let config = main_split.common.config;
    let split_id = split.with_untracked(|split| split.split_id);

    let direction = move || split.with(|split| split.direction);
    let items = move || split.get().children.into_iter().enumerate();
    let key = |(_index, (_, content)): &(usize, (RwSignal<f64>, SplitContent))| {
        content.id()
    };
    let view_fn = {
        let main_split = main_split.clone();
        let window_tab_data = window_tab_data.clone();
        move |(_index, (split_size, content)): (
            usize,
            (RwSignal<f64>, SplitContent),
        )| {
            let plugin = plugin.clone();
            let child = match &content {
                SplitContent::EditorTab(editor_tab_id) => {
                    let editor_tab_data = editor_tabs
                        .with_untracked(|tabs| tabs.get(editor_tab_id).cloned());
                    if let Some(editor_tab_data) = editor_tab_data {
                        editor_tab(
                            window_tab_data.clone(),
                            plugin.clone(),
                            active_editor_tab,
                            editor_tab_data,
                            dragging,
                        )
                        .into_any()
                    } else {
                        Label::new("empty editor tab").into_any()
                    }
                }
                SplitContent::Split(split_id) => {
                    if let Some(split) =
                        splits.with(|splits| splits.get(split_id).cloned())
                    {
                        split_list(
                            split.read_only(),
                            window_tab_data.clone(),
                            plugin.clone(),
                            dragging,
                        )
                        .into_any()
                    } else {
                        Label::new("empty split").into_any()
                    }
                }
            };
            let local_main_split = main_split.clone();
            let local_local_main_split = main_split.clone();
            child
                .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
                    let rect = e.new_box;
                    match &content {
                        SplitContent::EditorTab(editor_tab_id) => {
                            local_main_split.editor_tab_update_layout(
                                editor_tab_id,
                                None,
                                Some(rect),
                            );
                        }
                        SplitContent::Split(split_id) => {
                            let split_data =
                                splits.with(|splits| splits.get(split_id).cloned());
                            if let Some(split_data) = split_data {
                                split_data.update(|split| {
                                    split.layout_rect = rect;
                                });
                            }
                        }
                    }
                })
                .on_event_stop(floem::event::listener::VisualChanged, move |_, e| {
                    let point = e.visual_window_origin();
                    match &content {
                        SplitContent::EditorTab(editor_tab_id) => {
                            local_local_main_split.editor_tab_update_layout(
                                editor_tab_id,
                                Some(point),
                                None,
                            );
                        }
                        SplitContent::Split(split_id) => {
                            let split_data =
                                splits.with(|splits| splits.get(split_id).cloned());
                            if let Some(split_data) = split_data {
                                split_data.update(|split| {
                                    split.window_origin = point;
                                });
                            }
                        }
                    }
                })
                .style(move |s| s.flex_grow(split_size.get() as f32).flex_basis(0.0))
        }
    };
    Stack::new()
        .children(
            Stack::new()
                .children((
                    keyed_stack(items, key, view_fn).style(move |s| {
                        s.flex_direction(match direction() {
                            SplitDirection::Vertical => FlexDirection::Row,
                            SplitDirection::Horizontal => FlexDirection::Column,
                        })
                        .size_full()
                    }),
                    split_border(splits, editor_tabs, split, config),
                    split_resize_border(splits, editor_tabs, split, config),
                ))
                .style(|s| s.size_full()),
        )
        .on_cleanup(move || {
            if splits.with_untracked(|splits| splits.contains_key(&split_id)) {
                return;
            }
            dispose_after_update(
                split.with_untracked(|split_data| split_data.scope),
            );
        })
        .debug_name("Split List")
}

fn main_split(window_tab_data: Rc<WindowTabData>) -> impl View {
    let root_split = window_tab_data.main_split.root_split;
    let root_split = window_tab_data
        .main_split
        .splits
        .get_untracked()
        .get(&root_split)
        .unwrap()
        .read_only();
    let config = window_tab_data.main_split.common.config;
    let panel = window_tab_data.panel.clone();
    let plugin = window_tab_data.plugin.clone();
    let dragging: RwSignal<Option<(EditorTabChild, EditorTabId)>> =
        RwSignal::new(None);
    split_list(
        root_split,
        window_tab_data.clone(),
        plugin.clone(),
        dragging,
    )
    .style(move |s| {
        let config = config.get();
        let is_hidden = panel.panel_bottom_maximized(true)
            && panel.is_container_shown(&PanelContainerPosition::Bottom, true);
        s.border_color(config.color(LapceColor::LAPCE_BORDER))
            .background(config.color(LapceColor::EDITOR_BACKGROUND))
            .apply_if(is_hidden, |s| s.display(Display::None))
            .width_full()
            .flex_grow(1.0f32)
            .flex_basis(0.0)
    })
    .debug_name("Main Split")
}

pub fn scroll_handle_style(s: Style, config: &LapceConfig) -> Style {
    let lit = config
        .color(LapceColor::EDITOR_FOREGROUND)
        .multiply_alpha(0.5);
    s.background(config.color(LapceColor::LAPCE_SCROLL_BAR))
        .border_radius(4.0)
        .transition_background(Transition::ease_in_out(Duration::from_millis(300)))
        .hover(|s| s.background(lit))
        .active(|s| s.background(lit))
}

pub fn not_clickable_icon<S: std::fmt::Display + 'static>(
    icon: impl Fn() -> &'static str + 'static,
    active_fn: impl Fn() -> bool + 'static,
    disabled_fn: impl Fn() -> bool + 'static + Copy,
    tooltip_: impl Fn() -> S + 'static + Clone,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    tooltip_label(
        config,
        clickable_icon_base(
            icon,
            None::<Box<dyn Fn()>>,
            active_fn,
            disabled_fn,
            config,
        ),
        tooltip_,
    )
    .debug_name("Not Clickable Icon")
}

pub fn clickable_icon<S: std::fmt::Display + 'static>(
    icon: impl Fn() -> &'static str + 'static,
    on_click: impl Fn() + 'static,
    active_fn: impl Fn() -> bool + 'static,
    disabled_fn: impl Fn() -> bool + 'static + Copy,
    tooltip_: impl Fn() -> S + 'static + Clone,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    clickable_icon_with_state(
        icon,
        on_click,
        active_fn,
        disabled_fn,
        tooltip_,
        |_| {},
        config,
    )
}

/// A [`clickable_icon`] whose button node also takes `state`, such as toggled or selected.
pub fn clickable_icon_with_state<S: std::fmt::Display + 'static>(
    icon: impl Fn() -> &'static str + 'static,
    on_click: impl Fn() + 'static,
    active_fn: impl Fn() -> bool + 'static,
    disabled_fn: impl Fn() -> bool + 'static + Copy,
    tooltip_: impl Fn() -> S + 'static + Clone,
    state: impl Fn(&mut floem::accesskit::Node) + 'static,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let name = tooltip_.clone();
    tooltip_label(
        config,
        clickable_icon_base(icon, Some(on_click), active_fn, disabled_fn, config)
            .semantics(move |node| {
                node.set_role(Role::Button);
                node.set_label(name().to_string());
                state(node);
            }),
        tooltip_,
    )
}

/// A [`clickable_icon`] beside a field that Lapce sends keys to, which Tab reaches from there.
pub fn field_icon(
    icon: impl Fn() -> &'static str + 'static,
    on_click: impl Fn() + 'static,
    active_fn: impl Fn() -> bool + 'static,
    disabled_fn: impl Fn() -> bool + 'static + Copy,
    name: &'static str,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let button =
        clickable_icon_base(icon, Some(on_click), active_fn, disabled_fn, config)
            .semantics(move |node| {
                node.set_role(Role::Button);
                node.set_label(name);
            });
    tooltip_label(config, button_beside_field(button, config), move || name)
}

pub fn clickable_icon_base(
    icon: impl Fn() -> &'static str + 'static,
    on_click: Option<impl Fn() + 'static>,
    active_fn: impl Fn() -> bool + 'static,
    disabled_fn: impl Fn() -> bool + 'static + Copy,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let view = Stack::new()
        .children(
            Svg::new(move || config.get().ui_svg(icon()))
                .style(move |s| {
                    let config = config.get();
                    let size = config.ui.icon_size() as f32;
                    s.size(size, size)
                        .color(config.color(LapceColor::LAPCE_ICON_ACTIVE))
                        .disabled(|s| {
                            s.color(config.color(LapceColor::LAPCE_ICON_INACTIVE))
                                .cursor(CursorStyle::Default)
                        })
                })
                .style(move |s| s.set_disabled(disabled_fn())),
        )
        .style(move |s| s.set_disabled(disabled_fn()))
        .style(move |s| {
            let config = config.get();
            s.padding(4.0)
                .border_radius(6.0)
                .border(1.0)
                .border_color(Color::TRANSPARENT)
                .apply_if(active_fn(), |s| {
                    s.border_color(config.color(LapceColor::EDITOR_CARET))
                })
                .hover(|s| {
                    s.cursor(CursorStyle::Pointer).background(
                        config.color(LapceColor::PANEL_HOVERED_BACKGROUND),
                    )
                })
                .active(|s| {
                    s.background(
                        config.color(LapceColor::PANEL_HOVERED_ACTIVE_BACKGROUND),
                    )
                })
        });

    if let Some(on_click) = on_click {
        view.on_event_stop(listener::Click, move |_, _| {
            on_click();
        })
    } else {
        view
    }
}

/// A tooltip with a label inside.
///
/// When styling an element that has the tooltip, it will style the child rather than the tooltip
/// label.
pub fn tooltip_label<S: std::fmt::Display + 'static, V: View + 'static>(
    config: ReadSignal<Arc<LapceConfig>>,
    child: V,
    text: impl Fn() -> S + 'static + Clone,
) -> impl View {
    Tooltip::new(child, move || {
        tooltip_tip(
            config,
            Label::new(text.clone()).style(move |s| s.selectable(false)),
        )
    })
}

fn tooltip_tip<V: View + 'static>(
    config: ReadSignal<Arc<LapceConfig>>,
    child: V,
) -> impl IntoView {
    Stack::new().children(child).style(move |s| {
        let config = config.get();
        s.padding_horiz(10.0)
            .padding_vert(5.0)
            .font_size(config.ui.font_size() as f32)
            .font_family(config.ui.font_family.clone())
            .text_center_edge(TextBoxEdge::Cap)
            .color(config.color(LapceColor::TOOLTIP_FOREGROUND))
            .background(config.color(LapceColor::TOOLTIP_BACKGROUND))
            .border(1)
            .border_radius(6)
            .border_color(config.color(LapceColor::LAPCE_BORDER))
            .box_shadow_blur(3.0)
            .box_shadow_color(config.color(LapceColor::LAPCE_DROPDOWN_SHADOW))
            .margin_left(0.0)
            .margin_top(4.0)
    })
}

fn workbench(window_tab_data: Rc<WindowTabData>) -> impl View {
    let workbench_size = window_tab_data.common.workbench_size;
    let main_split_width = window_tab_data.main_split.width;
    Stack::new()
        .children((
            panel_container_view(
                window_tab_data.clone(),
                PanelContainerPosition::Left,
            ),
            {
                let window_tab_data = window_tab_data.clone();
                Stack::new()
                    .children((
                        main_split(window_tab_data.clone()),
                        panel_container_view(
                            window_tab_data,
                            PanelContainerPosition::Bottom,
                        ),
                    ))
                    .on_event_stop(
                        floem::event::listener::LayoutChanged,
                        move |_, e| {
                            let rect = e.new_box;
                            let width = rect.size().width;
                            if main_split_width.get_untracked() != width {
                                main_split_width.set(width);
                            }
                        },
                    )
                    .style(|s| s.flex_col().flex_grow(1.0f32))
            },
            panel_container_view(
                window_tab_data.clone(),
                PanelContainerPosition::Right,
            ),
            window_message_view(
                window_tab_data.messages,
                window_tab_data.common.config,
            ),
        ))
        .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
            let rect = e.new_box;
            let size = rect.size();
            if size != workbench_size.get_untracked() {
                workbench_size.set(size);
            }
        })
        .style(move |s| s.size_full())
        .debug_name("Workbench")
}

/// The text `palette_item` draws for `item`, a file's folder after a comma.
fn palette_item_name(item: &PaletteItem) -> String {
    match &item.content {
        PaletteItemContent::File { path, .. }
        | PaletteItemContent::Reference { path, .. } => {
            let file_name = path.file_name().unwrap_or_default().to_string_lossy();
            match path.parent().map(|folder| folder.to_string_lossy()) {
                Some(folder) if !folder.is_empty() => {
                    format!("{file_name}, {folder}")
                }
                _ => file_name.into_owned(),
            }
        }
        PaletteItemContent::DocumentSymbol { name, .. }
        | PaletteItemContent::WorkspaceSymbol { name, .. } => name.clone(),
        PaletteItemContent::RunAndDebug { mode, config } => {
            format!("{mode} {}", config.name)
        }
        PaletteItemContent::ConfirmFileChooserEntry { .. } => {
            format!("Open {}", item.filter_text)
        }
        _ => item.filter_text.clone(),
    }
}

fn palette_item(
    workspace: Arc<LapceWorkspace>,
    i: usize,
    item: PaletteItem,
    index: ReadSignal<usize>,
    palette_item_height: f64,
    config: ReadSignal<Arc<LapceConfig>>,
    keymap: Option<&KeyMap>,
    is_enabled: Memo<bool>,
) -> impl View + use<> {
    match &item.content {
        PaletteItemContent::File { path, .. }
        | PaletteItemContent::Reference { path, .. } => {
            let file_name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            // let (file_name, _) = create_signal(cx.scope, file_name);
            let folder = path
                .parent()
                .unwrap_or("".as_ref())
                .to_string_lossy()
                .into_owned();
            // let (folder, _) = create_signal(cx.scope, folder);
            let (file_name_indices, folder_indices) = item.marks();

            let path = path.to_path_buf();
            let style_path = path.clone();
            Stack::new().children(
                Stack::new()
                    .children((
                        Svg::new(move || config.get().file_svg(&path).0).style(
                            move |s| {
                                let config = config.get();
                                let size = config.ui.icon_size() as f32;
                                let color = config.file_svg(&style_path).1;
                                s.min_width(size)
                                    .size(size, size)
                                    .margin_right(5.0)
                                    .apply_opt(color, Style::color)
                            },
                        ),
                        focus_text(
                            move || file_name.clone(),
                            move || file_name_indices.clone(),
                            move || config.get().color(LapceColor::EDITOR_FOCUS),
                        )
                        .style(|s| s.margin_right(6.0).max_width_full()),
                        focus_text(
                            move || folder.clone(),
                            move || folder_indices.clone(),
                            move || config.get().color(LapceColor::EDITOR_FOCUS),
                        )
                        .style(move |s| {
                            s.color(config.get().color(LapceColor::EDITOR_DIM))
                                .min_width(0.0)
                                .flex_grow(1.0f32)
                                .flex_basis(0.0)
                        }),
                    ))
                    .style(|s| s.align_items(AlignItems::CENTER).max_width_full()),
            )
        }
        PaletteItemContent::DocumentSymbol {
            kind,
            name,
            container_name,
            ..
        } => {
            let kind = *kind;
            let text = name.to_string();
            let hint = container_name.clone().unwrap_or_default();
            let (text_indices, hint_indices) = item.marks();
            Stack::new().children(
                Stack::new()
                    .children((
                        Svg::new(move || {
                            let config = config.get();
                            config
                                .symbol_svg(&kind)
                                .unwrap_or_else(|| config.ui_svg(LapceIcons::FILE))
                        })
                        .style(move |s| {
                            let config = config.get();
                            let size = config.ui.icon_size() as f32;
                            s.min_width(size)
                                .size(size, size)
                                .margin_right(5.0)
                                .color(config.symbol_color(&kind).unwrap_or_else(
                                    || config.color(LapceColor::LAPCE_ICON_ACTIVE),
                                ))
                        }),
                        focus_text(
                            move || text.clone(),
                            move || text_indices.clone(),
                            move || config.get().color(LapceColor::EDITOR_FOCUS),
                        )
                        .style(|s| s.margin_right(6.0).max_width_full()),
                        focus_text(
                            move || hint.clone(),
                            move || hint_indices.clone(),
                            move || config.get().color(LapceColor::EDITOR_FOCUS),
                        )
                        .style(move |s| {
                            s.color(config.get().color(LapceColor::EDITOR_DIM))
                                .min_width(0.0)
                                .flex_grow(1.0f32)
                                .flex_basis(0.0)
                        }),
                    ))
                    .style(|s| s.align_items(AlignItems::CENTER).max_width_full()),
            )
        }
        PaletteItemContent::WorkspaceSymbol {
            kind,
            name,
            location,
            ..
        } => {
            let text = name.to_string();
            let kind = *kind;

            let path = location.path.clone();
            let full_path = location.path.clone();
            let path = if let Some(workspace_path) = workspace.path.as_ref() {
                path.strip_prefix(workspace_path)
                    .unwrap_or(&full_path)
                    .to_path_buf()
            } else {
                path
            };

            let hint = path.to_string_lossy().to_string();
            let (text_indices, hint_indices) = item.marks();
            Stack::new().children(
                Stack::new()
                    .children((
                        Svg::new(move || {
                            let config = config.get();
                            config
                                .symbol_svg(&kind)
                                .unwrap_or_else(|| config.ui_svg(LapceIcons::FILE))
                        })
                        .style(move |s| {
                            let config = config.get();
                            let size = config.ui.icon_size() as f32;
                            s.min_width(size)
                                .size(size, size)
                                .margin_right(5.0)
                                .color(config.color(LapceColor::LAPCE_ICON_ACTIVE))
                        }),
                        focus_text(
                            move || text.clone(),
                            move || text_indices.clone(),
                            move || config.get().color(LapceColor::EDITOR_FOCUS),
                        )
                        .style(|s| s.margin_right(6.0).max_width_full()),
                        focus_text(
                            move || hint.clone(),
                            move || hint_indices.clone(),
                            move || config.get().color(LapceColor::EDITOR_FOCUS),
                        )
                        .style(move |s| {
                            s.color(config.get().color(LapceColor::EDITOR_DIM))
                                .min_width(0.0)
                                .flex_grow(1.0f32)
                                .flex_basis(0.0)
                        }),
                    ))
                    .style(|s| s.align_items(AlignItems::CENTER).max_width_full()),
            )
        }
        PaletteItemContent::RunAndDebug {
            mode,
            config: run_config,
        } => {
            let mode = *mode;
            let text = format!("{mode} {}", run_config.name);
            let hint = format!(
                "{} {}",
                run_config.program,
                run_config.args.clone().unwrap_or_default().join(" ")
            );
            let (text_indices, hint_indices) = item.marks();
            Stack::new().children(
                Stack::new()
                    .children((
                        Svg::new(move || {
                            let config = config.get();
                            match mode {
                                RunDebugMode::Run => {
                                    config.ui_svg(LapceIcons::START)
                                }
                                RunDebugMode::Debug => {
                                    config.ui_svg(LapceIcons::DEBUG)
                                }
                            }
                        })
                        .style(move |s| {
                            let config = config.get();
                            let size = config.ui.icon_size() as f32;
                            s.min_width(size)
                                .size(size, size)
                                .margin_right(5.0)
                                .color(config.color(LapceColor::LAPCE_ICON_ACTIVE))
                        }),
                        focus_text(
                            move || text.clone(),
                            move || text_indices.clone(),
                            move || config.get().color(LapceColor::EDITOR_FOCUS),
                        )
                        .style(|s| s.margin_right(6.0).max_width_full()),
                        focus_text(
                            move || hint.clone(),
                            move || hint_indices.clone(),
                            move || config.get().color(LapceColor::EDITOR_FOCUS),
                        )
                        .style(move |s| {
                            s.color(config.get().color(LapceColor::EDITOR_DIM))
                                .min_width(0.0)
                                .flex_grow(1.0f32)
                                .flex_basis(0.0)
                        }),
                    ))
                    .style(|s| s.align_items(AlignItems::CENTER).max_width_full()),
            )
        }
        PaletteItemContent::SendTo { terminal } => {
            let (name, hint) = (terminal.name(), terminal.hint());
            let (name_indices, hint_indices) = item.marks();
            let color = move |of| config.get().color(of);
            let bright = move || match is_enabled.get() {
                true => color(LapceColor::EDITOR_FOCUS),
                false => color(LapceColor::EDITOR_DIM),
            };
            let icon = Svg::new(move || config.get().ui_svg(LapceIcons::TERMINAL))
                .style(move |s| {
                    let size = config.get().ui.icon_size() as f32;
                    let icon = match is_enabled.get() {
                        true => LapceColor::LAPCE_ICON_ACTIVE,
                        false => LapceColor::LAPCE_ICON_INACTIVE,
                    };
                    s.min_width(size)
                        .size(size, size)
                        .margin_right(5.0)
                        .color(color(icon))
                });
            let name = focus_text(
                move || name.clone(),
                move || name_indices.clone(),
                bright,
            )
            .style(move |s| {
                s.margin_right(6.0)
                    .max_width_full()
                    .apply_if(!is_enabled.get(), |s| {
                        s.color(color(LapceColor::EDITOR_DIM))
                    })
            });
            let hint = focus_text(
                move || hint.clone(),
                move || hint_indices.clone(),
                bright,
            )
            .style(move |s| {
                s.color(color(LapceColor::EDITOR_DIM))
                    .min_width(0.0)
                    .flex_grow(1.0f32)
                    .flex_basis(0.0)
            });
            Stack::new().children(
                Stack::new()
                    .children((icon, name, hint))
                    .style(|s| s.align_items(AlignItems::CENTER).max_width_full()),
            )
        }
        PaletteItemContent::PaletteHelp { .. }
        | PaletteItemContent::Command { .. } => {
            let text = item.filter_text;
            let indices = item.indices;
            let keys = if let Some(keymap) = keymap {
                keymap
                    .key
                    .iter()
                    .map(|key| key.label().trim().to_string())
                    .filter(|l| !l.is_empty())
                    .collect()
            } else {
                vec![]
            };
            Stack::new().children(
                Stack::new()
                    .children((
                        focus_text(
                            move || text.clone(),
                            move || indices.clone(),
                            move || {
                                config.get().color(if is_enabled.get() {
                                    LapceColor::EDITOR_FOCUS
                                } else {
                                    LapceColor::EDITOR_DIM
                                })
                            },
                        )
                        .style(move |s| {
                            s.flex_row()
                                .flex_grow(1.0f32)
                                .align_items(AlignItems::CENTER)
                                .apply_if(!is_enabled.get(), |s| {
                                    let config = config.get();
                                    s.color(config.color(LapceColor::EDITOR_DIM))
                                })
                        }),
                        Stack::new().children((keyed_stack(
                            move || keys.clone(),
                            |k| k.clone(),
                            move |key| {
                                Label::new(move || key.clone()).style(move |s| {
                                    s.padding_horiz(5.0)
                                        .padding_vert(1.0)
                                        .margin_right(5.0)
                                        .border(1.0)
                                        .border_radius(3.0)
                                        .border_color(
                                            config
                                                .get()
                                                .color(LapceColor::LAPCE_BORDER),
                                        )
                                        .selectable(false)
                                })
                            },
                        ),)),
                    ))
                    .style(|s| s.width_full().items_center()),
            )
        }
        PaletteItemContent::Line { .. }
        | PaletteItemContent::Workspace { .. }
        | PaletteItemContent::SshHost { .. }
        | PaletteItemContent::Language { .. }
        | PaletteItemContent::LineEnding { .. }
        | PaletteItemContent::ColorTheme { .. }
        | PaletteItemContent::SCMReference { .. }
        | PaletteItemContent::TerminalProfile { .. }
        | PaletteItemContent::IconTheme { .. } => {
            let text = item.filter_text;
            let indices = item.indices;
            Stack::new().children(
                focus_text(
                    move || text.clone(),
                    move || indices.clone(),
                    move || config.get().color(LapceColor::EDITOR_FOCUS),
                )
                .style(|s| s.align_items(AlignItems::CENTER).max_width_full()),
            )
        }
        PaletteItemContent::ReviewBase {
            kind, automatic, ..
        } => {
            let text = item.filter_text;
            let indices = item.indices;
            let shrink: f32 = if kind.is_none() { 1.0 } else { 0.0 };
            let beside = match kind {
                None => automatic.clone().unwrap_or_default(),
                Some(ReferenceKind::Branch) => "branch".to_string(),
                Some(ReferenceKind::RemoteBranch) => "remote branch".to_string(),
                Some(ReferenceKind::Tag) => "tag".to_string(),
            };
            Stack::new().children(
                Stack::new()
                    .children((
                        focus_text(
                            move || text.clone(),
                            move || indices.clone(),
                            move || config.get().color(LapceColor::EDITOR_FOCUS),
                        )
                        .style(|s| s.min_width(0.0).margin_right(6.0)),
                        Label::new(beside).style(move |s| {
                            s.flex_shrink(shrink)
                                .min_width(0.0)
                                .text_ellipsis()
                                .color(config.get().color(LapceColor::EDITOR_DIM))
                                .selectable(false)
                        }),
                    ))
                    .style(|s| s.items_center().max_width_full()),
            )
        }
        PaletteItemContent::FileChooserEntry { is_dir, .. } => {
            let file_name = item.filter_text;
            let indices = item.indices;

            let (svg_path, svg_color) = (
                config.get().ui_svg(if *is_dir {
                    LapceIcons::DIRECTORY_CLOSED
                } else {
                    LapceIcons::FILE
                }),
                Some(config.get().color(LapceColor::LAPCE_ICON_ACTIVE)),
            );
            Stack::new().children(
                Stack::new()
                    .children((
                        Svg::new(move || svg_path.clone()).style(move |s| {
                            let config = config.get();
                            let size = config.ui.icon_size() as f32;
                            let color = svg_color;
                            s.min_width(size)
                                .size(size, size)
                                .margin_right(5.0)
                                .apply_opt(color, Style::color)
                        }),
                        focus_text(
                            move || file_name.clone(),
                            move || indices.clone(),
                            move || config.get().color(LapceColor::EDITOR_FOCUS),
                        )
                        .style(|s| s.margin_right(6.0).max_width_full()),
                    ))
                    .style(|s| s.align_items(AlignItems::CENTER).max_width_full()),
            )
        }
        PaletteItemContent::ConfirmFileChooserEntry { .. } => {
            let text = format!("Open {}", item.filter_text);
            let indices = item.marks().0;

            let (svg_path, svg_color) = (
                config.get().ui_svg(LapceIcons::ADD),
                Some(config.get().color(LapceColor::LAPCE_ICON_ACTIVE)),
            );

            Stack::new().children(
                Stack::new()
                    .children((
                        Svg::new(move || svg_path.clone()).style(move |s| {
                            let config = config.get();
                            let size = config.ui.icon_size() as f32;
                            let color = svg_color;
                            s.min_width(size)
                                .size(size, size)
                                .margin_right(5.0)
                                .apply_opt(color, Style::color)
                        }),
                        focus_text(
                            move || text.clone(),
                            move || indices.clone(),
                            move || config.get().color(LapceColor::EDITOR_FOCUS),
                        )
                        .style(|s| s.margin_right(6.0).max_width_full()),
                    ))
                    .style(|s| s.align_items(AlignItems::CENTER).max_width_full()),
            )
        }
        #[cfg(windows)]
        PaletteItemContent::WslHost { .. } => {
            let text = item.filter_text;
            let indices = item.indices;
            Stack::new().children(
                focus_text(
                    move || text.clone(),
                    move || indices.clone(),
                    move || config.get().color(LapceColor::EDITOR_FOCUS),
                )
                .style(|s| s.align_items(AlignItems::CENTER).max_width_full()),
            )
        }
    }
    .style(move |s| {
        s.width_full()
            .height(palette_item_height as f32)
            .padding_horiz(10.0)
            .apply_if(index.get() == i, |style| {
                style.background(
                    config.get().color(LapceColor::PALETTE_CURRENT_BACKGROUND),
                )
            })
    })
}

fn palette_input(window_tab_data: Rc<WindowTabData>) -> impl View {
    let editor = window_tab_data.palette.input_editor.clone();
    let config = window_tab_data.common.config;
    let focus = window_tab_data.common.focus;
    let is_focused = move || focus.get() == Focus::Palette;

    let palette = window_tab_data.palette.clone();
    let input = TextInputBuilder::new()
        .routed()
        .is_focused(is_focused)
        .build_editor(editor)
        .placeholder(move || window_tab_data.palette.placeholder_text().into_owned())
        .semantics(move |node| {
            if palette.placeholder_text().is_empty() {
                node.set_label("Type to narrow down results.");
            }
        })
        .style(|s| s.width_full());

    Stack::new()
        .children(Stack::new().children(input).style(move |s| {
            let config = config.get();
            s.width_full()
                .height(25.0)
                .items_center()
                .border_bottom(1.0)
                .border_color(config.color(LapceColor::LAPCE_BORDER))
                .background(config.color(LapceColor::EDITOR_BACKGROUND))
        }))
        .style(|s| s.padding_bottom(5.0))
}

struct PaletteItems(im::Vector<PaletteItem>);

impl VirtualVector<(usize, PaletteItem)> for PaletteItems {
    fn total_len(&self) -> usize {
        self.0.len()
    }

    fn slice(
        &self,
        range: Range<usize>,
    ) -> impl Iterator<Item = (usize, PaletteItem)> {
        let start = range.start;
        Box::new(
            self.0
                .iter()
                .skip(start)
                .take(range.len())
                .cloned()
                .enumerate()
                .map(move |(i, item)| (i + start, item)),
        )
    }
}

fn palette_content(
    window_tab_data: Rc<WindowTabData>,
    layout_rect: ReadSignal<Rect>,
) -> impl View {
    let items = window_tab_data.palette.filtered_items;
    let keymaps = window_tab_data
        .palette
        .keypress
        .get_untracked()
        .command_keymaps;
    let index = window_tab_data.palette.index.read_only();
    let clicked_index = window_tab_data.palette.clicked_index.write_only();
    let config = window_tab_data.common.config;
    let lists = window_tab_data.palette.lists;
    let palette_item_height = 25.0;
    let workspace = window_tab_data.workspace.clone();
    let palette = window_tab_data.palette.clone();
    Stack::new()
        .children((
            Scroll::new({
                let workspace = workspace.clone();
                VirtualStack::full(
                    move || PaletteItems(items.get()),
                    move |(i, _item)| (lists.get_untracked(), *i),
                    move |(i, item)| {
                        let workspace = workspace.clone();
                        let keymap = {
                            let cmd_kind = match &item.content {
                                PaletteItemContent::PaletteHelp { cmd } => {
                                    Some(CommandKind::Workbench(cmd.clone()))
                                }
                                PaletteItemContent::Command {
                                    cmd: LapceCommand { kind, .. },
                                } => Some(kind.clone()),
                                _ => None,
                            };

                            cmd_kind
                                .and_then(|kind| keymaps.get(kind.str()))
                                .and_then(|maps| maps.first())
                        };
                        let name = palette_item_name(&item);
                        let is_enabled = {
                            let palette = palette.clone();
                            let item = item.clone();
                            Memo::new(move |_| palette.is_enabled(&item))
                        };
                        Stack::new()
                            .children(palette_item(
                                workspace,
                                i,
                                item,
                                index,
                                palette_item_height,
                                config,
                                keymap,
                                is_enabled,
                            ))
                            .on_event_stop(listener::Click, move |_, _| {
                                clicked_index.set(Some(i));
                            })
                            .semantics(move |node| {
                                node.set_role(Role::ListBoxOption);
                                node.set_label(name.clone());
                                node.set_selected(index.get() == i);
                                if !is_enabled.get() {
                                    node.set_disabled();
                                }
                            })
                            .style(move |s| {
                                s.width_full().cursor(CursorStyle::Pointer).hover(
                                    |s| {
                                        s.background(config.get().color(
                                            LapceColor::PANEL_HOVERED_BACKGROUND,
                                        ))
                                    },
                                )
                            })
                    },
                )
                .item_size_fixed(move || palette_item_height)
                .accessible_role(Role::ListBox)
                .style(|s| s.width_full().flex_col())
            })
            .style(|s| s.overflow_x(floem::taffy::Overflow::Hidden))
            .ensure_visible(move || {
                Size::new(1.0, palette_item_height).to_rect().with_origin(
                    Point::new(0.0, index.get() as f64 * palette_item_height),
                )
            })
            .style(|s| {
                s.width_full()
                    .min_height(0.0)
                    .set(PropagatePointerWheel, false)
            }),
            Label::new("No matching results").style(move |s| {
                s.display(if items.with(|items| items.is_empty()) {
                    Display::Flex
                } else {
                    Display::None
                })
                .padding_horiz(10.0)
                .align_items(AlignItems::CENTER)
                .height(palette_item_height as f32)
            }),
        ))
        .style(move |s| {
            s.flex_col()
            .width_full()
            .min_height(0.0)
            .max_height((layout_rect.get().height() * 0.45 - 36.0).round() as f32)
            .padding_bottom(5.0)
            .padding_bottom(5.0)
        })
}

fn palette_preview(window_tab_data: Rc<WindowTabData>) -> impl View {
    let palette_data = window_tab_data.palette.clone();
    let workspace = palette_data.workspace.clone();
    let preview_editor = palette_data.preview_editor;
    let has_preview = palette_data.has_preview;
    let config = palette_data.common.config;
    let preview_editor = RwSignal::new(preview_editor);
    Stack::new()
        .children(
            Stack::new()
                .children(editor_container_view(
                    window_tab_data,
                    workspace,
                    |_tracked: bool| true,
                    preview_editor,
                ))
                .style(move |s| {
                    let config = config.get();
                    s.position(Position::Absolute)
                        .border_top(1.0)
                        .border_color(config.color(LapceColor::LAPCE_BORDER))
                        .size_full()
                        .background(config.color(LapceColor::EDITOR_BACKGROUND))
                }),
        )
        .style(move |s| {
            s.display(if has_preview.get() {
                Display::Flex
            } else {
                Display::None
            })
            .flex_grow(1.0f32)
        })
}

fn palette(window_tab_data: Rc<WindowTabData>) -> impl View {
    let layout_rect = window_tab_data.layout_rect.read_only();
    let palette_data = window_tab_data.palette.clone();
    let status = palette_data.status.read_only();
    let config = palette_data.common.config;
    let has_preview = palette_data.has_preview.read_only();
    Stack::new()
        .children(
            Stack::new()
                .children((
                    palette_input(window_tab_data.clone()),
                    palette_content(window_tab_data.clone(), layout_rect),
                    palette_preview(window_tab_data.clone()),
                ))
                .on_event_stop(listener::PointerDown, move |_, _| {})
                .style(move |s| {
                    let config = config.get();
                    s.width(config.ui.palette_width() as f64)
                        .max_width_full()
                        .max_height(if has_preview.get() {
                            LengthAuto::Auto
                        } else {
                            LengthAuto::Pct(100.0)
                        })
                        .height(if has_preview.get() {
                            LengthAuto::Pt(layout_rect.get().height() - 10.0)
                        } else {
                            LengthAuto::Auto
                        })
                        .margin_top(4.0)
                        .border(1.0)
                        .border_radius(6.0)
                        .border_color(config.color(LapceColor::LAPCE_BORDER))
                        .flex_col()
                        .background(config.color(LapceColor::PALETTE_BACKGROUND))
                        .pointer_events_auto()
                }),
        )
        .style(move |s| {
            s.display(if status.get() == PaletteStatus::Inactive {
                Display::None
            } else {
                Display::Flex
            })
            .position(Position::Absolute)
            .size_full()
            .flex_col()
            .items_center()
            .pointer_events_none()
        })
        .debug_name("Palette Layer")
}

fn window_message_view(
    messages: RwSignal<Vec<WindowMessage>>,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let close = move |id| {
        messages.update(|messages| messages.retain(|message| message.id != id));
    };
    let view_fn = move |message: WindowMessage| {
        let WindowMessage {
            id,
            title,
            message,
            action,
        } = message;
        let action = action.map(|MessageAction { text, run }| {
            let press = move || {
                close(id);
                run();
            };
            MessageButton::new(move || text.clone(), press, config).into_view()
        });
        let action = Stack::new().children(action.into_iter().collect::<Vec<_>>());
        Stack::new()
            .children((
                Svg::new(move || {
                    if let MessageType::ERROR = message.typ {
                        config.get().ui_svg(LapceIcons::ERROR)
                    } else {
                        config.get().ui_svg(LapceIcons::WARNING)
                    }
                })
                .style(move |s| {
                    let config = config.get();
                    let size = config.ui.icon_size() as f32;
                    let color = if let MessageType::ERROR = message.typ {
                        config.color(LapceColor::LAPCE_ERROR)
                    } else {
                        config.color(LapceColor::LAPCE_WARN)
                    };
                    s.min_width(size)
                        .size(size, size)
                        .margin_right(10.0)
                        .margin_top(4.0)
                        .color(color)
                }),
                Stack::new()
                    .children((
                        Label::new(title.clone()).style(|s| {
                            alert::wrapped(s)
                                .min_width(0.0)
                                .line_height(1.8)
                                .font_weight(FontWeight::BOLD)
                        }),
                        Label::new(message.message.clone()).style(|s| {
                            alert::wrapped(s)
                                .min_width(0.0)
                                .line_height(1.8)
                                .margin_top(5.0)
                        }),
                        action,
                    ))
                    .style(move |s| {
                        s.flex_col()
                            .min_width(0.0)
                            .flex_basis(0.0)
                            .flex_grow(1.0f32)
                    }),
                clickable_icon(
                    || LapceIcons::CLOSE,
                    move || close(id),
                    || false,
                    || false,
                    || "Close",
                    config,
                )
                // A second quick click closes the message that has moved up. It is not a
                // double click on that one's text.
                .on_event_stop(listener::DoubleClick, |_, _| {})
                .style(|s| s.margin_left(6.0)),
            ))
            .on_event_stop(listener::DoubleClick, move |_, _| close(id))
            .on_event_stop(listener::SecondaryClick, {
                let message = message.message.clone();
                move |_, _| {
                    let mut clipboard = SystemClipboard::new();
                    if !message.is_empty() {
                        clipboard.put_string(&message);
                    }
                }
            })
            .on_event_stop(listener::PointerDown, |_, _| {})
            .style(move |s| {
                let config = config.get();
                s.width_full()
                    .items_start()
                    .padding(10.0)
                    .border(1.0)
                    .border_radius(6.0)
                    .border_color(config.color(LapceColor::LAPCE_BORDER))
                    .background(config.color(LapceColor::PANEL_BACKGROUND))
            })
    };

    Stack::new()
        .children(
            Stack::new()
                .children(
                    Stack::new()
                        .children(
                            Scroll::new(
                                keyed_stack(
                                    move || messages.get(),
                                    |message| message.id,
                                    view_fn,
                                )
                                .style(|s| s.flex_col().width_full().gap(10.0)),
                            )
                            .style(|s| s.overflow_x(floem::taffy::Overflow::Hidden))
                            .style(|s| {
                                s.absolute()
                                    .pointer_events_auto()
                                    .width_full()
                                    .min_height(0.0)
                                    .max_height_full()
                                    .set(PropagatePointerWheel, false)
                            }),
                        )
                        .style(|s| s.size_full()),
                )
                .style(|s| {
                    s.width(360.0)
                        .max_width(80.pct())
                        .padding(10.0)
                        .height_full()
                }),
        )
        .style(|s| s.absolute().size_full().justify_end().pointer_events_none())
        .debug_name("Window Message View")
}

struct VectorItems<V>(im::Vector<V>);

impl<V: Clone + 'static> VirtualVector<(usize, V)> for VectorItems<V> {
    fn total_len(&self) -> usize {
        self.0.len()
    }

    fn slice(&self, range: Range<usize>) -> impl Iterator<Item = (usize, V)> {
        let start = range.start;
        self.0
            .iter()
            .skip(start)
            .take(range.len())
            .cloned()
            .enumerate()
            .map(move |(i, item)| (i + start, item))
    }
}

fn completion_kind_to_str(kind: CompletionItemKind) -> &'static str {
    match kind {
        CompletionItemKind::METHOD => "f",
        CompletionItemKind::FUNCTION => "f",
        CompletionItemKind::CLASS => "c",
        CompletionItemKind::STRUCT => "s",
        CompletionItemKind::VARIABLE => "v",
        CompletionItemKind::INTERFACE => "i",
        CompletionItemKind::ENUM => "e",
        CompletionItemKind::ENUM_MEMBER => "e",
        CompletionItemKind::FIELD => "v",
        CompletionItemKind::PROPERTY => "p",
        CompletionItemKind::CONSTANT => "d",
        CompletionItemKind::MODULE => "m",
        CompletionItemKind::KEYWORD => "k",
        CompletionItemKind::SNIPPET => "n",
        _ => "t",
    }
}

fn hover(window_tab_data: Rc<WindowTabData>) -> impl View {
    let hover_data = window_tab_data.common.hover.clone();
    let config = window_tab_data.common.config;
    let id = AtomicU64::new(0);
    let layout_rect = window_tab_data.common.hover.layout_rect;

    Scroll::new(
        keyed_stack(
            move || hover_data.content.get(),
            move |_| id.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            move |content| match content {
                MarkdownContent::Text(text, attrs) => Stack::new()
                    .children(
                        RichText::new(move || (text.clone(), attrs.clone()))
                            .style(|s| s.max_width(600.0)),
                    )
                    .style(|s| s.max_width_full()),
                MarkdownContent::Image { .. } => Stack::new().children(Empty::new()),
                MarkdownContent::Separator => {
                    Stack::new().children(Empty::new().style(move |s| {
                        s.width_full()
                            .margin_vert(5.0)
                            .height(1.0)
                            .background(config.get().color(LapceColor::LAPCE_BORDER))
                    }))
                }
            },
        )
        .style(|s| s.flex_col().padding_horiz(10.0).padding_vert(5.0)),
    )
    .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
        let rect = e.new_box;
        layout_rect.set(rect);
    })
    .on_event_stop(listener::PointerMove, |_, _| {})
    .on_event_stop(listener::PointerDown, |_, _| {})
    .style(move |s| {
        let active = window_tab_data.common.hover.active.get();
        if !active {
            s.hide()
        } else {
            let config = config.get();
            if let Some(origin) = window_tab_data.hover_origin() {
                s.absolute()
                    .margin_left(origin.x as f32)
                    .margin_top(origin.y as f32)
                    .max_height(300.0)
                    .border(1.0)
                    .border_radius(6.0)
                    .border_color(config.color(LapceColor::LAPCE_BORDER))
                    .background(config.color(LapceColor::PANEL_BACKGROUND))
                    .set(PropagatePointerWheel, false)
            } else {
                s.hide()
            }
        }
    })
    .debug_name("Hover Layer")
}

fn completion(window_tab_data: Rc<WindowTabData>) -> impl View {
    let completion_data = window_tab_data.common.completion;
    let active_editor = window_tab_data.main_split.active_editor;
    let config = window_tab_data.common.config;
    let active = completion_data.with_untracked(|c| c.active);
    let request_id =
        move || completion_data.with_untracked(|c| (c.request_id, c.input_id));
    Scroll::new(
        VirtualStack::full(
            move || completion_data.with(|c| VectorItems(c.filtered_items.clone())),
            move |(i, _item)| (request_id(), *i),
            move |(i, item)| {
                Stack::new()
                    .children((
                        Stack::new()
                            .children(
                                Label::new(
                                    item.item
                                        .kind
                                        .map(completion_kind_to_str)
                                        .unwrap_or(""),
                                )
                                .style(move |s| {
                                    s.width_full()
                                        .justify_content(JustifyContent::CENTER)
                                }),
                            )
                            .style(move |s| {
                                let config = config.get();
                                let width = config.editor.line_height() as f32;
                                s.width(width)
                                    .min_width(width)
                                    .height_full()
                                    .align_items(AlignItems::CENTER)
                                    .font_weight(FontWeight::BOLD)
                                    .apply_opt(
                                        config.completion_color(item.item.kind),
                                        |s, c| {
                                            s.color(c)
                                                .background(c.multiply_alpha(0.3))
                                        },
                                    )
                            }),
                        focus_text(
                            {
                                let item = item.clone();
                                move || {
                                    let config = config.get();
                                    item.shown(
                                        config.editor.completion_item_show_detail,
                                    )
                                    .0
                                }
                            },
                            move || {
                                let config = config.get();
                                item.shown(config.editor.completion_item_show_detail)
                                    .1
                            },
                            move || config.get().color(LapceColor::EDITOR_FOCUS),
                        )
                        .on_event_stop(listener::Click, move |_, _| {
                            active.set(i);
                            if let Some(editor) = active_editor.get_untracked() {
                                editor.select_completion();
                            }
                        })
                        .on_event_stop(listener::PointerDown, |_, _| {})
                        .style(move |s| {
                            let config = config.get();
                            s.padding_horiz(5.0)
                                .min_width(0.0)
                                .align_items(AlignItems::CENTER)
                                .size_full()
                                .cursor(CursorStyle::Pointer)
                                .apply_if(active.get() == i, |s| {
                                    s.background(
                                        config.color(LapceColor::COMPLETION_CURRENT),
                                    )
                                })
                                .hover(move |s| {
                                    s.background(
                                        config.color(
                                            LapceColor::PANEL_HOVERED_BACKGROUND,
                                        ),
                                    )
                                })
                        }),
                    ))
                    .style(move |s| {
                        s.align_items(AlignItems::CENTER)
                            .width_full()
                            .height(config.get().editor.line_height() as f32)
                    })
            },
        )
        .item_size_fixed(move || config.get().editor.line_height() as f64)
        .style(|s| s.align_items(AlignItems::CENTER).width_full().flex_col()),
    )
    .style(|s| s.overflow_x(floem::taffy::Overflow::Hidden))
    .ensure_visible(move || {
        let config = config.get();
        let active = active.get();
        Size::new(1.0, config.editor.line_height() as f64)
            .to_rect()
            .with_origin(Point::new(
                0.0,
                active as f64 * config.editor.line_height() as f64,
            ))
    })
    .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
        let rect = e.new_box;
        completion_data.update(|c| {
            c.layout_rect = rect;
        });
    })
    .on_event_stop(listener::PointerMove, |_, _| {})
    .style(move |s| {
        let config = config.get();
        let origin = window_tab_data.completion_origin();
        s.position(Position::Absolute)
            .width(config.editor.completion_width as i32)
            .max_height(400.0)
            .margin_left(origin.x as f32)
            .margin_top(origin.y as f32)
            .background(config.color(LapceColor::COMPLETION_BACKGROUND))
            .font_family(config.editor.font_family.clone())
            .font_size(config.editor.font_size() as f32)
            .border_radius(6.0)
            .apply_if(completion_data.with(|c| c.filtered_items.is_empty()), |s| {
                s.hide()
            })
    })
    .debug_name("Completion Layer")
}

fn code_action(window_tab_data: Rc<WindowTabData>) -> impl View {
    let config = window_tab_data.common.config;
    let code_action = window_tab_data.code_action;
    let (status, active) = code_action
        .with_untracked(|code_action| (code_action.status, code_action.active));
    let request_id =
        move || code_action.with_untracked(|code_action| code_action.request_id);
    Scroll::new(
        Stack::new()
            .children(
                keyed_stack(
                    move || {
                        code_action.with(|code_action| {
                            code_action
                                .filtered_items
                                .clone()
                                .into_iter()
                                .enumerate()
                        })
                    },
                    move |(i, _item)| (request_id(), *i),
                    move |(i, item)| {
                        Stack::new()
                            .children(
                                Label::new(item.title().replace('\n', " "))
                                    .style(|s| s.text_ellipsis().min_width(0.0)),
                            )
                            .on_event_stop(listener::Click, move |_, _| {
                                let code_action = code_action.get_untracked();
                                code_action.active.set(i);
                                code_action.select();
                            })
                            .on_event_stop(listener::PointerDown, |_, _| {})
                            .style(move |s| {
                                let config = config.get();
                                s.padding_horiz(10.0)
                                    .align_items(AlignItems::CENTER)
                                    .min_width(0.0)
                                    .width_full()
                                    .line_height(1.8)
                                    .border_radius(6.0)
                                    .cursor(CursorStyle::Pointer)
                                    .apply_if(active.get() == i, |s| {
                                        s.background(
                                            config.color(
                                                LapceColor::COMPLETION_CURRENT,
                                            ),
                                        )
                                    })
                                    .hover(move |s| {
                                        s.background(config.color(
                                            LapceColor::PANEL_HOVERED_BACKGROUND,
                                        ))
                                    })
                            })
                    },
                )
                .style(|s| s.width_full().flex_col()),
            )
            .style(|s| s.width_full().padding_vert(4.0)),
    )
    .style(|s| s.overflow_x(floem::taffy::Overflow::Hidden))
    .ensure_visible(move || {
        let config = config.get();
        let active = active.get();
        Size::new(1.0, config.editor.line_height() as f64)
            .to_rect()
            .with_origin(Point::new(
                0.0,
                active as f64 * config.editor.line_height() as f64,
            ))
    })
    .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
        let rect = e.new_box;
        code_action.update(|c| {
            c.layout_rect = rect;
        });
    })
    .on_event_stop(listener::PointerMove, |_, _| {})
    .style(move |s| {
        let origin = window_tab_data.code_action_origin();
        s.display(match status.get() {
            CodeActionStatus::Inactive => Display::None,
            CodeActionStatus::Active => Display::Flex,
        })
        .position(Position::Absolute)
        .width(400.0)
        .max_height(400.0)
        .margin_left(origin.x as f32)
        .margin_top(origin.y as f32)
        .background(config.get().color(LapceColor::COMPLETION_BACKGROUND))
        .border_radius(6.0)
    })
    .debug_name("Code Action Layer")
}

fn rename(window_tab_data: Rc<WindowTabData>) -> impl View {
    let editor = window_tab_data.rename.editor.clone();
    let active = window_tab_data.rename.active;
    let layout_rect = window_tab_data.rename.layout_rect;
    let config = window_tab_data.common.config;

    Stack::new()
        .children(
            Stack::new()
                .children(
                    TextInputBuilder::new()
                        .routed()
                        .is_focused(move || active.get())
                        .build_editor(editor)
                        .accessible_label("Rename")
                        .style(|s| s.width(150.0)),
                )
                .style(move |s| {
                    let config = config.get();
                    s.font_family(config.editor.font_family.clone())
                        .font_size(config.editor.font_size() as f32)
                        .border(1.0)
                        .border_radius(6.0)
                        .border_color(config.color(LapceColor::LAPCE_BORDER))
                        .background(config.color(LapceColor::EDITOR_BACKGROUND))
                }),
        )
        .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
            let rect = e.new_box;
            layout_rect.set(rect);
        })
        .on_event_stop(listener::PointerMove, |_, _| {})
        .on_event_stop(listener::PointerDown, |_, _| {})
        .style(move |s| {
            let origin = window_tab_data.rename_origin();
            s.position(Position::Absolute)
                .apply_if(!active.get(), |s| s.hide())
                .margin_left(origin.x as f32)
                .margin_top(origin.y as f32)
                .background(config.get().color(LapceColor::PANEL_BACKGROUND))
                .border_radius(6.0)
                .padding(6.0)
        })
        .debug_name("Rename Layer")
}

fn window_tab(window_tab_data: Rc<WindowTabData>) -> impl View {
    let source_control = window_tab_data.source_control.clone();
    let window_origin = window_tab_data.common.window_origin;
    let layout_rect = window_tab_data.layout_rect;
    let config = window_tab_data.common.config;
    let workbench_command = window_tab_data.common.workbench_command;
    let window_tab_scope = window_tab_data.scope;
    let hover_active = window_tab_data.common.hover.active;
    let status_height = window_tab_data.status_height;
    let caret_note_rect = window_tab_data.common.caret_note_rect;
    let pressed_tab = window_tab_data.clone();

    let view = Stack::new()
        .children((
            Stack::new()
                .children((
                    title(window_tab_data.clone()),
                    workbench(window_tab_data.clone()),
                    status(
                        window_tab_data.clone(),
                        source_control,
                        workbench_command,
                        status_height,
                        config,
                    ),
                ))
                .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
                    let rect = e.new_box;
                    layout_rect.set(rect);
                })
                .on_event_stop(floem::event::listener::VisualChanged, move |_, e| {
                    let point = e.visual_window_origin();
                    window_origin.set(point);
                })
                .style(|s| s.size_full().flex_col())
                .debug_name("Base Layer"),
            completion(window_tab_data.clone()),
            hover(window_tab_data.clone()),
            CaretNoteView::new(window_tab_data.clone()),
            focus_target_view(
                code_action(window_tab_data.clone()),
                window_tab_data.common.focus_targets,
                FocusTarget::CodeAction,
                Role::ListBox,
                || "Code Actions".to_string(),
            )
            .style(popup_focus_scope),
            rename(window_tab_data.clone()).style(popup_focus_scope),
            palette(window_tab_data.clone()).style(popup_focus_scope),
            about::about_popup(window_tab_data.clone()).style(popup_focus_scope),
            alert::alert_box(
                window_tab_data.alert_data.clone(),
                window_tab_data.common.focus_targets,
            )
            .style(popup_focus_scope),
        ))
        .on_cleanup(move || {
            dispose_after_update(window_tab_scope);
        })
        .on_event_cont(listener::PointerMove, move |_, _| {
            if hover_active.get_untracked() {
                hover_active.set(false);
            }
        })
        .on_event_with_config(
            listener::PointerDown,
            EventCallbackConfig {
                phases: Phases::CAPTURE,
            },
            move |_, event| {
                let point = event.state.logical_point();
                if !caret_note_rect.get_untracked().contains(point) {
                    pressed_tab.begin_act();
                }
                EventPropagation::Continue
            },
        )
        .style(move |s| {
            let config = config.get();
            s.size_full()
                .color(config.color(LapceColor::EDITOR_FOREGROUND))
                .background(config.color(LapceColor::EDITOR_BACKGROUND))
                .font_size(config.ui.font_size() as f32)
                .apply_if(!config.ui.font_family.is_empty(), |s| {
                    s.font_family(config.ui.font_family.clone())
                })
                .class(floem::views::scroll::ScrollHandleClass, |s| {
                    scroll_handle_style(s, &config)
                })
        })
        .debug_name("Window Tab");

    let view_id = view.id();
    window_tab_data.common.view_id.set(view_id);
    view
}

fn workspace_tab_header(window_data: WindowData) -> impl View {
    let tabs = window_data.window_tabs;
    let active = window_data.active;
    let config = window_data.config;
    let window_tab_header_height = window_data.common.window_tab_header_height;
    let available_width = RwSignal::new(0.0);
    let add_icon_width = RwSignal::new(0.0);
    let window_control_width = RwSignal::new(0.0);
    let window_maximized = window_data.common.window_maximized;
    let num_window_tabs = window_data.num_window_tabs;
    let window_command = window_data.common.window_command;

    let tab_width = Memo::new(move |_| {
        let window_control_width = if !cfg!(target_os = "macos")
            && config.get_untracked().core.custom_titlebar
        {
            window_control_width.get()
        } else {
            0.0
        };
        let available_width = available_width.get()
            - add_icon_width.get()
            - if cfg!(target_os = "macos") { 75.0 } else { 0.0 }
            - window_control_width
            - 30.0;
        let tabs_len = tabs.with(|tabs| tabs.len());
        if tabs_len > 0 {
            (available_width / tabs_len as f64).min(200.0)
        } else {
            available_width
        }
    });

    let names = Memo::new(move |_| {
        let tabs: Vec<_> = tabs.get().into_iter().map(|(_, tab)| tab).collect();
        TabName::all(&tabs)
    });
    let local_window_data = window_data.clone();
    let dragging: RwSignal<Option<WindowTabId>> = RwSignal::new(None);
    let view_fn = move |(index, tab): (RwSignal<usize>, Rc<WindowTabData>)| {
        let window_tab_id = tab.window_tab_id;
        let name = Memo::new(move |_| {
            let of_it = names.with(|names| names.get(&window_tab_id).cloned());
            of_it.unwrap_or_default()
        });
        let path = tab_name::path_of(&tab.workspace);
        let drag_over_left = RwSignal::new(None);
        let window_data = local_window_data.clone();
        Stack::new()
            .children((
                Stack::new()
                    .children({
                        Stack::new()
                            .children((
                                Stack::new()
                                    .children((
                                        TabNameView::new(
                                            name,
                                            &tab.workspace,
                                            config.read_only(),
                                        )
                                        .into_view()
                                        .style(|s| {
                                            s.margin_left(10.0)
                                                .min_width(0.0)
                                                .flex_basis(0.0)
                                                .flex_grow(1.0f32)
                                        }),
                                        {
                                            let window_data =
                                                local_window_data.clone();
                                            clickable_icon(
                                                || LapceIcons::WINDOW_CLOSE,
                                                move || {
                                                    window_data.run_window_command(
                                        WindowCommand::CloseWorkspaceTab {
                                            index: Some(index.get_untracked()),
                                        },
                                    );
                                                },
                                                || false,
                                                || false,
                                                || "Close",
                                                config.read_only(),
                                            )
                                            .style(|s| s.margin_horiz(6.0))
                                        },
                                    ))
                                    .on_event_stop(
                                        listener::DragTargetMove,
                                        move |_, event| {
                                            if dragging.get_untracked().is_some() {
                                                {
                                                    let pointer_event = event;
                                                    let left = pointer_event
                                                        .current_state
                                                        .logical_point()
                                                        .x
                                                        < tab_width.get_untracked()
                                                            / 2.0;
                                                    if drag_over_left.get_untracked()
                                                        != Some(left)
                                                    {
                                                        drag_over_left
                                                            .set(Some(left));
                                                    }
                                                }
                                            }
                                        },
                                    )
                                    .on_event(
                                        listener::DragTargetDrop,
                                        move |_, event| {
                                            if let Some(tab) =
                                                dragging.get_untracked()
                                            {
                                                drag_over_left.set(None);
                                                {
                                                    let pointer_event = event;
                                                    let left = pointer_event
                                                        .current_state
                                                        .logical_point()
                                                        .x
                                                        < tab_width.get_untracked()
                                                            / 2.0;
                                                    let index =
                                                        index.get_untracked();
                                                    let new_index = if left {
                                                        index
                                                    } else {
                                                        index + 1
                                                    };
                                                    window_data
                                                        .move_tab(tab, new_index);
                                                    dragging.set(None);
                                                }
                                                EventPropagation::Stop
                                            } else {
                                                EventPropagation::Continue
                                            }
                                        },
                                    )
                                    .on_event_stop(
                                        listener::DragTargetLeave,
                                        move |_, _| {
                                            drag_over_left.set(None);
                                        },
                                    )
                                    .style(move |s| {
                                        let config = config.get();
                                        s.width_full()
                                            .min_width(0.0)
                                            .items_center()
                                            .border_right(1.0)
                                            .border_color(
                                                config
                                                    .color(LapceColor::LAPCE_BORDER),
                                            )
                                            .apply_if(
                                                cfg!(target_os = "macos")
                                                    && index.get() == 0,
                                                |s| s.border_left(1.0),
                                            )
                                    }),
                                Stack::new()
                                    .children(Empty::new().style(move |s| {
                                        s.size_full()
                            .apply_if(active.get() == index.get(), |s| {
                                s.border_bottom(2.0)
                            })
                            .border_color(
                                config
                                    .get()
                                    .color(LapceColor::LAPCE_TAB_ACTIVE_UNDERLINE),
                            )
                                    }))
                                    .style(move |s| {
                                        s.position(Position::Absolute)
                                            .padding_horiz(3.0)
                                            .size_full()
                                            .pointer_events_none()
                                    }),
                            ))
                            .style(move |s| s.size_full().items_center())
                    })
                    .draggable()
                    .on_event_stop(listener::DragStart, move |_, _| {
                        dragging.set(Some(window_tab_id));
                    })
                    .on_cleanup(move || {
                        // A view that goes while dragged gets no DragEnd.
                        if dragging.get_untracked() == Some(window_tab_id) {
                            dragging.set(None);
                        }
                    })
                    .on_event_stop(listener::DragEnd, move |_, _| {
                        dragging.set(None);
                    })
                    .on_event_stop(listener::DragCancel, move |_, _| {
                        dragging.set(None);
                    })
                    .dragging_style(move |s| {
                        let config = config.get();
                        s.border(1.0)
                            .border_radius(6.0)
                            .border_color(config.color(LapceColor::LAPCE_BORDER))
                            .color(
                                config
                                    .color(LapceColor::EDITOR_FOREGROUND)
                                    .multiply_alpha(0.7),
                            )
                            .background(
                                config
                                    .color(LapceColor::PANEL_BACKGROUND)
                                    .multiply_alpha(0.7),
                            )
                    })
                    .on_event_stop(listener::Click, move |_, _| {
                        active.set(index.get_untracked());
                    })
                    .semantics(move |node| {
                        node.set_role(Role::Tab);
                        node.set_label(name.with(TabName::said));
                        if let Some(path) = &path {
                            node.set_description(path.clone());
                        }
                        node.set_selected(active.get() == index.get());
                    })
                    .style(move |s| s.size_full()),
                Empty::new().style(move |s| {
                    let index = index.get();
                    s.absolute()
                        .margin_left(if index == 0 { 0.0 } else { -2.0 })
                        .width(
                            tab_width.get() as f32
                                + if index == 0 { 1.0 } else { 3.0 },
                        )
                        .height_full()
                        .pointer_events_none()
                        .border_color(
                            config
                                .get()
                                .color(LapceColor::LAPCE_TAB_ACTIVE_UNDERLINE),
                        )
                        .apply_if(drag_over_left.get().is_some(), move |s| {
                            let drag_over_left =
                                drag_over_left.get_untracked().unwrap();
                            if drag_over_left {
                                s.border_left(3.0)
                            } else {
                                s.border_right(3.0)
                            }
                        })
                        .apply_if(drag_over_left.get().is_none(), move |s| s.hide())
                }),
            ))
            .style(move |s| s.height_full().width(tab_width.get() as f32))
    };

    Stack::new()
        .children((
            Empty::new().style(move |s| {
                let is_macos = cfg!(target_os = "macos");
                s.min_width(75.0)
                    .width(75.0)
                    .apply_if(!is_macos, |s| s.hide())
            }),
            keyed_stack(
                move || {
                    let tabs = tabs.get();
                    for (i, (index, _)) in tabs.iter().enumerate() {
                        if index.get_untracked() != i {
                            index.set(i);
                        }
                    }
                    tabs
                },
                |(_, tab)| tab.window_tab_id,
                view_fn,
            )
            .accessible_role(Role::TabList)
            .style(|s| s.height_full()),
            Stack::new()
                .children(clickable_icon(
                    || LapceIcons::ADD,
                    move || {
                        window_data.run_window_command(
                            WindowCommand::NewWorkspaceTab {
                                workspace: LapceWorkspace::default(),
                                end: true,
                            },
                        );
                    },
                    || false,
                    || false,
                    || "New Workspace Tab",
                    config.read_only(),
                ))
                .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
                    let rect = e.new_box;
                    let current = add_icon_width.get_untracked();
                    if rect.width() != current {
                        add_icon_width.set(rect.width());
                    }
                })
                .style(|s| {
                    s.height_full()
                        .padding_left(10.0)
                        .padding_right(10.0)
                        .items_center()
                }),
            DragWindowArea::new()
                .children(Empty::new())
                .style(|s| s.height_full().flex_basis(0.0).flex_grow(1.0f32)),
            window_controls_view(
                window_command,
                false,
                num_window_tabs,
                window_maximized,
                config.read_only(),
            )
            .on_event_stop(
                floem::event::listener::LayoutChanged,
                move |_, e| {
                    let rect = e.new_box;
                    let width = rect.width();
                    if window_control_width.get_untracked() != width {
                        window_control_width.set(width);
                    }
                },
            ),
        ))
        .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
            let rect = e.new_box;
            let current = available_width.get_untracked();
            if rect.width() != current {
                available_width.set(rect.width());
            }
            window_tab_header_height.set(rect.height());
        })
        .style(move |s| {
            let config = config.get();
            s.border_bottom(1.0)
                .width_full()
                .height(37.0)
                .font_size(config.ui.font_size() as f32)
                .apply_if(!config.ui.font_family.is_empty(), |s| {
                    s.font_family(config.ui.font_family.clone())
                })
                .apply_if(tabs.with(|tabs| tabs.len() < 2), |s| s.hide())
                .color(config.color(LapceColor::EDITOR_FOREGROUND))
                .border_color(config.color(LapceColor::LAPCE_BORDER))
                .background(config.color(LapceColor::PANEL_BACKGROUND))
                .items_center()
        })
        .debug_name("Workspace Tab Header")
}

fn window(window_data: WindowData) -> impl View {
    let window_tabs = window_data.window_tabs.read_only();
    let active = window_data.active.read_only();
    let items = move || window_tabs.get();
    let key = |(_, window_tab): &(RwSignal<usize>, Rc<WindowTabData>)| {
        window_tab.window_tab_id
    };
    let active = move || active.get();
    let window_focus = RwSignal::new(false);
    let ime_enabled = window_data.ime_enabled;
    let window_maximized = window_data.common.window_maximized;

    Tab::new(
        move || Some(active()),
        items,
        key,
        |(_, window_tab_data)| window_tab(window_tab_data),
    )
    .window_title(move || {
        let active = active();
        let window_tabs = window_tabs.get();
        let workspace = window_tabs
            .get(active)
            .or_else(|| window_tabs.last())
            .and_then(|(_, window_tab)| window_tab.workspace.display());
        match workspace {
            Some(workspace) => format!("{workspace} - Lapce"),
            None => "Lapce".to_string(),
        }
    })
    .on_event_stop(listener::ImeEnabled, move |_, _| {
        ime_enabled.set(true);
    })
    .on_event_stop(listener::ImeDisabled, move |_, _| {
        ime_enabled.set(false);
    })
    .on_event_cont(listener::WindowGainedFocus, move |_, _| {
        window_focus.set(true);
    })
    .on_event_cont(listener::WindowMaximizeChanged, move |_, maximized| {
        window_maximized.set(*maximized);
    })
    .window_menu(move || {
        window_focus.track();
        let active = active();
        let window_tabs = window_tabs.get();
        let window_tab = window_tabs.get(active).or_else(|| window_tabs.last());
        if let Some((_, window_tab)) = window_tab {
            window_tab.common.keypress.track();
            let workbench_command = window_tab.common.workbench_command;
            let lapce_command = window_tab.common.lapce_command;
            let internal_command = window_tab.common.internal_command;
            let edit = move |command| {
                internal_command.send(InternalCommand::EditInFocus { command })
            };
            window_tab.common.keypress.with_untracked(|keys| {
                let keys = cfg!(target_os = "macos").then_some(keys);
                window_menu(lapce_command, workbench_command, edit, keys)
            })
        } else {
            Menu::new()
        }
    })
    .style(|s| {
        s.size_full()
            .text_center_edge(TextBoxEdge::Cap)
            .class(floem::views::scroll::ScrollClass, |s| {
                s.scrollbar_width(10.0)
            })
    })
    .debug_name("Window")
}

/// Starts floem's MCP server and prints how to reach it, on standard output only.
#[cfg(feature = "automation")]
fn start_automation() -> floem_mcp::McpServer {
    match floem_mcp::start(floem_mcp::Config::default()) {
        Ok(server) => {
            use std::io::Write;
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "LAPCE_AUTOMATION_URL={}", server.url());
            let _ = writeln!(out, "LAPCE_AUTOMATION_TOKEN={}", server.token());
            let _ = out.flush();
            server
        }
        Err(err) => {
            eprintln!("the automation server did not start: {err}");
            std::process::exit(1);
        }
    }
}

/// Applies `--offline` and `--disable-plugins` to this process.
pub(crate) fn set_start_flags(offline: bool, disable_plugins: bool) {
    if offline {
        lapce_proxy::set_offline();
    }
    if disable_plugins {
        lapce_proxy::plugin::wasi::set_plugins_disabled();
    }
}

/// Registers the fonts Lapce ships, so text renders the same whatever the system has.
pub(crate) fn register_vendored_fonts() {
    #[cfg(feature = "vendored-fonts")]
    {
        use floem::text::FONT_CONTEXT;

        const FONT_DEJAVU_SANS_REGULAR: &[u8] = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../extra/fonts/DejaVu/DejaVuSans.ttf"
        ));
        const FONT_DEJAVU_SANS_MONO_REGULAR: &[u8] = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../extra/fonts/DejaVu/DejaVuSansMono.ttf"
        ));

        let mut font_cx = FONT_CONTEXT.lock();
        font_cx
            .collection
            .register_fonts(FONT_DEJAVU_SANS_REGULAR.to_vec().into(), None);
        font_cx
            .collection
            .register_fonts(FONT_DEJAVU_SANS_MONO_REGULAR.to_vec().into(), None);
    }
}

/// What the console gets of the log in a Lapce that has no console.
const LOG_WITHOUT_CONSOLE: &str = "lapce_app::app=error,off";

/// Which process becomes the Lapce that was asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Start {
    /// This one, for whoever waits for its end.
    Here,
    /// This one, with its output in the logs folder. Nobody waits for it.
    HereToLogs,
    /// A child, and this one ends, so that a terminal has its prompt back.
    Child,
}

impl Start {
    fn new(waits: bool, by_launchd: bool) -> Start {
        match (waits, by_launchd) {
            (true, _) => Start::Here,
            (false, true) => Start::HereToLogs,
            (false, false) => Start::Child,
        }
    }
}

/// Whether launchd started this process, as it does for the Dock, Finder and `open`. The Dock binds
/// its icon to that process, and can give a child of it a second one.
fn is_started_by_launchd() -> bool {
    #[cfg(target_os = "macos")]
    // SAFETY: `getppid` has no conditions and cannot fail.
    return unsafe { libc::getppid() } == 1;
    #[cfg(not(target_os = "macos"))]
    false
}

/// An empty file of the logs folder for the standard output or error.
fn output_file(name: &str) -> Option<std::fs::File> {
    let path = Directory::logs_directory()?.join(name);
    let opened = std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .create(true)
        .read(true)
        .open(path);
    opened
        .inspect_err(|err| trace!(TraceLevel::ERROR, "no {name}: {err}"))
        .ok()
}

/// Sends what this process writes to its standard output and error to the logs folder.
#[cfg(target_os = "macos")]
fn write_output_to_logs() {
    use std::os::fd::AsRawFd;
    let outputs = [
        ("stdout.log", libc::STDOUT_FILENO),
        ("stderr.log", libc::STDERR_FILENO),
    ];
    for (name, output) in outputs {
        if let Some(file) = output_file(name)
            // SAFETY: `file` is open, and no one else owns the standard descriptors.
            && unsafe { libc::dup2(file.as_raw_fd(), output) } < 0
        {
            let err = std::io::Error::last_os_error();
            trace!(TraceLevel::ERROR, "{name} gets nothing: {err}");
        }
    }
}

pub fn launch() {
    let cli = Cli::parse();
    if let Some(dir) = &cli.profile_dir {
        Directory::set_profile_dir(dir.clone());
    }
    #[cfg(feature = "automation")]
    let notice = !cli.automation;
    #[cfg(not(feature = "automation"))]
    let notice = true;
    crash::install(Directory::logs_directory(), notice);
    crate::update::Running::note(cli.offline, cli.disable_plugins, &cli.plugin_path);
    set_start_flags(cli.offline, cli.disable_plugins);
    // The detached relaunch writes standard output to a log file, and the token must not land
    // in a file.
    #[cfg(feature = "automation")]
    let (wait, new) = (cli.wait || cli.automation, cli.new || cli.automation);
    #[cfg(not(feature = "automation"))]
    let (wait, new) = (cli.wait, cli.new);

    let start = Start::new(wait, is_started_by_launchd());
    if start == Start::HereToLogs {
        // SAFETY: no other thread is there yet to read the environment.
        unsafe { std::env::set_var("LAPCE_LOG", LOG_WITHOUT_CONSOLE) };
    }

    let (reload_handle, _guard) = logging::logging();
    #[cfg(target_os = "macos")]
    if start == Start::HereToLogs {
        write_output_to_logs();
    }
    trace!(TraceLevel::INFO, "Starting up Lapce..");

    register_vendored_fonts();

    // Under --automation Lapce keeps the environment it was started with, so a test's
    // environment holds and the login shell is never run.
    #[cfg(feature = "automation")]
    let keep_env = cli.automation;
    #[cfg(not(feature = "automation"))]
    let keep_env = false;
    let stdin = std::io::stdin();
    if !keep_env && !stdin.is_terminal() {
        trace!(TraceLevel::INFO, "Loading custom environment from shell");
        load_shell_env();
    }

    // small hack to unblock terminal if launched from it
    // launch it as a separate process that waits
    if start == Start::Child {
        let mut args = std::env::args().collect::<Vec<_>>();
        args.push("--wait".to_string());
        let mut cmd = std::process::Command::new(&args[0]);
        #[cfg(target_os = "windows")]
        cmd.creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW);

        let output = |name| output_file(name).map_or_else(Stdio::null, Stdio::from);

        if let Err(why) = cmd
            .args(&args[1..])
            .stderr(output("stderr.log"))
            .stdout(output("stdout.log"))
            .env("LAPCE_LOG", LOG_WITHOUT_CONSOLE)
            .start()
        {
            eprintln!("Failed to launch lapce: {why}");
            std::process::exit(1);
        };
        return;
    }

    crash::go_on_after_a_jobs_panic();

    #[cfg(any(feature = "test-support", feature = "automation"))]
    if crash::testing::panic_on_request() {
        return;
    }

    // If the cli is not requesting a new window, and we're not developing a plugin, we try to open
    // in the existing Lapce process
    if !new {
        match get_socket() {
            Ok(socket) => {
                if let Err(e) = try_open_in_existing_process(socket, &cli.paths) {
                    trace!(TraceLevel::ERROR, "failed to open path(s): {e}");
                };
                return;
            }
            Err(err) => {
                tracing::error!("{:?}", err);
            }
        }
    }

    if let Err(err) = lapce_proxy::register_lapce_path() {
        tracing::error!("{:?}", err);
    }
    let db = match LapceDb::new() {
        Ok(db) => Arc::new(db),
        Err(e) => {
            #[cfg(windows)]
            logging::error_modal("Error", &format!("Failed to create LapceDb: {e}"));

            trace!(TraceLevel::ERROR, "Failed to create LapceDb: {e}");
            std::process::exit(1);
        }
    };
    let plugin_paths = Arc::new(cli.plugin_path);

    let (tx, rx) = channel();
    let mut watcher = notify::recommended_watcher(ConfigWatcher::new(tx))
        .context("Failed to spawn file watcher")
        .unwrap();
    if let Some(path) = LapceConfig::settings_file() {
        if let Err(err) = watcher.watch(&path, notify::RecursiveMode::Recursive) {
            tracing::error!("{:?}", err);
        }
    }
    if let Some(path) = Directory::themes_directory() {
        if let Err(err) = watcher.watch(&path, notify::RecursiveMode::Recursive) {
            tracing::error!("{:?}", err);
        }
    }
    if let Some(path) = LapceConfig::keymaps_file() {
        if let Err(err) = watcher.watch(&path, notify::RecursiveMode::Recursive) {
            tracing::error!("{:?}", err);
        }
    }
    if let Some(path) = Directory::plugins_directory() {
        if let Err(err) = watcher.watch(&path, notify::RecursiveMode::Recursive) {
            tracing::error!("{:?}", err);
        }
    }

    #[cfg(feature = "automation")]
    let _automation = cli.automation.then(start_automation);

    let config = floem::AppConfig::default().app_id("dev.lapce.lapce");
    #[cfg(feature = "automation")]
    let config = config.activate(!cli.automation);
    let (app_data, app) = AppData::start(
        floem::Application::new_with_config(config),
        db.clone(),
        cli.paths,
        plugin_paths,
        reload_handle,
        watcher,
    );

    {
        let app_data = app_data.clone();
        let notification = ChannelSignal::new(rx);
        Effect::new(move |_| {
            if notification.get().is_some() {
                tracing::debug!("notification reload_config");
                app_data.reload_config();
            }
        });
    }

    {
        let cx = Scope::new();
        let app_data = app_data.clone();
        let send = cx.create_sender(move |updated| {
            if updated {
                trace!(
                    TraceLevel::INFO,
                    "grammar or query got updated, reset highlight configs"
                );
                reset_highlight_configs();
                for (_, window) in app_data.windows.get_untracked() {
                    for (_, tab) in window.window_tabs.get_untracked() {
                        for (_, doc) in tab.main_split.docs.get_untracked() {
                            doc.syntax.update(|syntax| {
                                *syntax = Syntax::from_language(syntax.language);
                            });
                            doc.parse_anew();
                        }
                    }
                }
            }
        });
        std::thread::Builder::new()
            .name("FindGrammar".to_owned())
            .spawn(move || {
                use self::grammars::*;
                let updated = match find_grammar_release() {
                    Ok(release) => {
                        let mut updated = false;
                        match fetch_grammars(&release) {
                            Err(e) => {
                                trace!(
                                    TraceLevel::ERROR,
                                    "failed to fetch grammars: {e}"
                                );
                            }
                            Ok(u) => updated |= u,
                        }
                        match fetch_queries(&release) {
                            Err(e) => {
                                trace!(
                                    TraceLevel::ERROR,
                                    "failed to fetch grammars: {e}"
                                );
                            }
                            Ok(u) => updated |= u,
                        }
                        updated
                    }
                    Err(e) => {
                        trace!(
                            TraceLevel::ERROR,
                            "failed to obtain release info: {e}"
                        );
                        false
                    }
                };
                send(updated);
            })
            .unwrap();
    }

    #[cfg(feature = "updater")]
    clean_up_after_an_update(app_data.windows);

    #[cfg(feature = "updater")]
    {
        let (tx, rx) = sync_channel(1);
        let notification = ChannelSignal::new(rx);
        let latest_release = app_data.latest_release;
        Effect::new(move |_| {
            if let Some(release) = notification.get() {
                latest_release.set(Arc::new(Some(release)));
            }
        });
        std::thread::Builder::new()
            .name("LapceUpdater".to_owned())
            .spawn(move || {
                loop {
                    if let Ok(release) = crate::update::get_latest_release() {
                        if let Err(err) = tx.send(release) {
                            tracing::error!("{:?}", err);
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_secs(60 * 60));
                }
            })
            .unwrap();
    }

    {
        let (tx, rx) = sync_channel(1);
        let notification = ChannelSignal::new(rx);
        let app_data = app_data.clone();
        Effect::new(move |_| {
            if let Some(CoreNotification::OpenPaths { paths }) = notification.get() {
                app_data.open_paths_of_another_start(paths);
            }
        });
        std::thread::Builder::new()
            .name("ListenLocalSocket".to_owned())
            .spawn(move || {
                if let Err(err) = listen_local_socket(tx) {
                    tracing::error!("{:?}", err);
                }
            })
            .unwrap();
    }

    app.run();
}

/// Deletes what updates have left once Lapce has a window, by which the new version works.
#[cfg(feature = "updater")]
fn clean_up_after_an_update(windows: RwSignal<im::HashMap<WindowId, WindowData>>) {
    Effect::new(move |cleaned: Option<bool>| {
        if cleaned == Some(true) {
            return true;
        }
        let has_window = windows.with(|windows| !windows.is_empty());
        if has_window {
            let clean_up = std::thread::Builder::new().name("CleanUp".to_owned());
            if let Err(err) = clean_up.spawn(crate::update::clean_up) {
                tracing::error!("What updates left stays: {err}");
            }
        }
        has_window
    });
}

/// Uses a login shell to load the correct shell environment for the current user.
pub fn load_shell_env() {
    use std::process::Command;

    use tracing::warn;

    #[cfg(not(windows))]
    let shell = match std::env::var("SHELL") {
        Ok(s) => s,
        Err(error) => {
            // Shell variable is not set, so we can't determine the correct shell executable.
            trace!(
                TraceLevel::ERROR,
                "Failed to obtain shell environment: {error}"
            );
            return;
        }
    };

    #[cfg(windows)]
    let shell = "powershell";

    let mut command = Command::new(shell);

    #[cfg(not(windows))]
    command.args(["--login", "-c", "printenv"]);

    #[cfg(windows)]
    command.args([
        "-Command",
        "Get-ChildItem env: | ForEach-Object { \"{0}={1}\" -f $_.Name, $_.Value }",
    ]);

    #[cfg(windows)]
    command.creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW);

    let env = match command.start_for_output() {
        Ok(output) => String::from_utf8(output.stdout).unwrap_or_default(),

        Err(error) => {
            trace!(
                TraceLevel::ERROR,
                "Failed to obtain shell environment: {error}"
            );
            return;
        }
    };

    env.split('\n')
        .filter_map(|line| line.split_once('='))
        .for_each(|(key, value)| unsafe {
            let value = value.trim_matches('\r');
            if let Ok(v) = std::env::var(key) {
                if v != value {
                    warn!("Overwriting '{key}', previous value: '{v}', new value '{value}'");
                }
            };
            std::env::set_var(key, value);
        })
}

pub fn get_socket() -> Result<interprocess::local_socket::LocalSocketStream> {
    let local_socket = Directory::local_socket()
        .ok_or_else(|| anyhow!("can't get local socket folder"))?;
    let socket =
        interprocess::local_socket::LocalSocketStream::connect(local_socket)?;
    Ok(socket)
}

pub fn try_open_in_existing_process(
    mut socket: interprocess::local_socket::LocalSocketStream,
    paths: &[PathObject],
) -> Result<()> {
    let msg: CoreMessage = RpcMessage::Notification(CoreNotification::OpenPaths {
        paths: paths.to_vec(),
    });
    lapce_rpc::stdio::write_msg(&mut socket, msg)?;

    let (tx, rx) = crossbeam_channel::bounded(1);
    std::thread::spawn(move || {
        let mut buf = [0; 100];
        let received = if let Ok(n) = socket.read(&mut buf) {
            &buf[..n] == b"received"
        } else {
            false
        };
        tx.send(received)
    });

    let received = rx.recv_timeout(std::time::Duration::from_millis(500))?;
    if !received {
        return Err(anyhow!("didn't receive response"));
    }

    Ok(())
}

fn listen_local_socket(tx: SyncSender<CoreNotification>) -> Result<()> {
    let local_socket = Directory::local_socket()
        .ok_or_else(|| anyhow!("can't get local socket folder"))?;
    if local_socket.exists() {
        if let Err(err) = std::fs::remove_file(&local_socket) {
            tracing::error!("{:?}", err);
        }
    }
    let socket =
        interprocess::local_socket::LocalSocketListener::bind(local_socket)?;

    for stream in socket.incoming().flatten() {
        let tx = tx.clone();
        std::thread::spawn(move || -> Result<()> {
            let mut reader = BufReader::new(stream);
            loop {
                let msg: Option<CoreMessage> =
                    lapce_rpc::stdio::read_msg(&mut reader)?;

                if let Some(RpcMessage::Notification(msg)) = msg {
                    tx.send(msg)?;
                } else {
                    trace!(TraceLevel::ERROR, "Unhandled message: {msg:?}");
                }

                let stream_ref = reader.get_mut();
                if let Err(err) = stream_ref.write_all(b"received") {
                    tracing::error!("{:?}", err);
                }
                if let Err(err) = stream_ref.flush() {
                    tracing::error!("{:?}", err);
                }
            }
        });
    }
    Ok(())
}

/// The entries of the window menu's Edit menu that edit what has the focus.
pub const EDIT_MENU: [(&str, EditCommand); 5] = [
    ("Cut", EditCommand::ClipboardCut),
    ("Copy", EditCommand::ClipboardCopy),
    ("Paste", EditCommand::ClipboardPaste),
    ("Undo", EditCommand::Undo),
    ("Redo", EditCommand::Redo),
];

/// The entries of macOS that hide and show apps, with the system's own keys and words.
pub(crate) fn hide_entries(
    mut menu: Submenu,
    keys: Option<&KeyPressData>,
) -> Submenu {
    // The bar takes their keys before the keymap sees them, and they can't be without.
    let is_taken = |key| keys.is_some_and(|keys| keys.is_taken(key));
    if !is_taken("Meta+h") {
        menu = menu.predefined(&PredefinedMenuItem::hide(None));
    }
    if !is_taken("Meta+Alt+h") {
        menu = menu.predefined(&PredefinedMenuItem::hide_others(None));
    }
    menu.predefined(&PredefinedMenuItem::show_all(None))
}

/// `keys` are for the menu bar of macOS alone, as other systems show no keys.
pub fn window_menu(
    lapce_command: Listener<LapceCommand>,
    workbench_command: Listener<LapceWorkbenchCommand>,
    edit: impl Fn(EditCommand) + Clone + 'static,
    keys: Option<&KeyPressData>,
) -> Menu {
    Menu::new()
        .submenu("Lapce", |s| {
            let mut menu = s
                .item("About Lapce", |i| {
                    i.action(move || {
                        workbench_command.send(LapceWorkbenchCommand::ShowAbout)
                    })
                })
                .separator()
                .submenu("Settings...", |s| {
                    s.item("Open Settings", |i| {
                        i.action(move || {
                            workbench_command
                                .send(LapceWorkbenchCommand::OpenSettings);
                        })
                    })
                    .item("Open Keyboard Shortcuts", |i| {
                        i.action(move || {
                            workbench_command
                                .send(LapceWorkbenchCommand::OpenKeyboardShortcuts);
                        })
                    })
                })
                .separator();
            if cfg!(target_os = "macos") {
                menu = hide_entries(menu, keys).separator();
            }
            menu.item("Quit Lapce", |i| {
                let item = i.action(move || {
                    workbench_command.send(LapceWorkbenchCommand::Quit);
                });
                match keys.and_then(|keys| keys.menu_key("quit")) {
                    Some(key) => item.accelerator(key),
                    None => item,
                }
            })
        })
        .separator()
        .submenu("File", |s| {
            s.item("New File", |i| {
                i.action(move || {
                    workbench_command.send(LapceWorkbenchCommand::NewFile);
                })
            })
            .separator()
            .item("Open", |i| {
                i.action(move || {
                    workbench_command.send(LapceWorkbenchCommand::OpenFile);
                })
            })
            .item("Open Folder", |i| {
                i.action(move || {
                    workbench_command.send(LapceWorkbenchCommand::OpenFolder);
                })
            })
            .separator()
            .item("Save", |i| {
                i.action(move || {
                    lapce_command.send(LapceCommand {
                        kind: CommandKind::Focus(FocusCommand::Save),
                        data: None,
                    });
                })
            })
            .item("Save All", |i| {
                i.action(move || {
                    workbench_command.send(LapceWorkbenchCommand::SaveAll);
                })
            })
            .separator()
            .item("Close Folder", |i| {
                i.action(move || {
                    workbench_command.send(LapceWorkbenchCommand::CloseFolder);
                })
            })
            .item("Close Window", |i| {
                i.action(move || {
                    workbench_command.send(LapceWorkbenchCommand::CloseWindow);
                })
            })
        })
        .submenu("Edit", |s| {
            EDIT_MENU
                .into_iter()
                .fold(s, |s, (name, command)| {
                    let s = if command == EditCommand::Undo {
                        s.separator()
                    } else {
                        s
                    };
                    let edit = edit.clone();
                    s.item(name, |i| i.action(move || edit(command.clone())))
                })
                .separator()
                .item("Find", |i| {
                    i.action(move || {
                        lapce_command.send(LapceCommand {
                            kind: CommandKind::Focus(FocusCommand::Search),
                            data: None,
                        });
                    })
                })
        })
}
fn tab_secondary_click(
    internal_command: Listener<InternalCommand>,
    editor_tab_id: EditorTabId,
    child: EditorTabChild,
) {
    let mut menu = Menu::new();
    let child_other = child.clone();
    let child_right = child.clone();
    let child_left = child.clone();
    menu = menu
        .item("Close", |i| {
            i.action(move || {
                internal_command.send(InternalCommand::EditorTabChildClose {
                    editor_tab_id,
                    child: child.clone(),
                });
            })
        })
        .item("Close Other Tabs", |i| {
            i.action(move || {
                internal_command.send(InternalCommand::EditorTabCloseByKind {
                    editor_tab_id,
                    child: child_other.clone(),
                    kind: TabCloseKind::CloseOther,
                });
            })
        })
        .item("Close All Tabs", |i| {
            i.action(move || {
                internal_command
                    .send(InternalCommand::EditorTabClose { editor_tab_id });
            })
        })
        .item("Close Tabs to the Right", |i| {
            i.action(move || {
                internal_command.send(InternalCommand::EditorTabCloseByKind {
                    editor_tab_id,
                    child: child_right.clone(),
                    kind: TabCloseKind::CloseToRight,
                });
            })
        })
        .item("Close Tabs to the Left", |i| {
            i.action(move || {
                internal_command.send(InternalCommand::EditorTabCloseByKind {
                    editor_tab_id,
                    child: child_left.clone(),
                    kind: TabCloseKind::CloseToLeft,
                });
            })
        });
    Window::current().show_context_menu(menu, None);
}

#[cfg(test)]
mod tests {
    use super::Start;

    #[test]
    fn launchd_and_who_waits_get_the_process_they_started() {
        for (waits, by_launchd, expected) in [
            (false, false, Start::Child),
            (false, true, Start::HereToLogs),
            (true, false, Start::Here),
            (true, true, Start::Here),
        ] {
            assert_eq!(Start::new(waits, by_launchd), expected);
        }
    }
}
