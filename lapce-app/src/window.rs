use std::{cell::Cell, path::PathBuf, rc::Rc, sync::Arc};

use floem::{
    Timer, ViewId,
    peniko::kurbo::{Point, Size},
    reactive::{
        Memo, RcRwSignal, ReadSignal, RwSignal, Scope, SignalGet, SignalUpdate,
        SignalWith,
    },
    window::WindowId,
};
use lapce_rpc::file::PathObject;
use serde::{Deserialize, Serialize};

use crate::{
    app::AppCommand,
    clean_up::AllCleanUps,
    command::{InternalCommand, WindowCommand},
    config::LapceConfig,
    db::LapceDb,
    focus_target::FocusTarget,
    id::WindowTabId,
    keypress::EventRef,
    listener::Listener,
    looking::InFront,
    pointer::DoneClick,
    review::{
        all_comments::AllComments, all_marks::AllMarks, folds::AllFolds,
        kept_work::AllKeptWork, sending::Sending,
    },
    typing::Typing,
    update::ReleaseInfo,
    window_tab::WindowTabData,
    workspace::LapceWorkspace,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TabsInfo {
    pub active_tab: usize,
    pub workspaces: Vec<LapceWorkspace>,
    /// By which name the unsaved texts of each are kept. Empty for new ones.
    #[serde(default)]
    pub unsaved: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowInfo {
    pub size: Size,
    pub pos: Point,
    pub maximised: bool,
    pub tabs: TabsInfo,
}

#[derive(Clone)]
pub struct WindowCommonData {
    pub window_command: Listener<WindowCommand>,
    pub window_scale: RwSignal<f64>,
    /// The window's size, in the window's own units, before the UI scale applies.
    pub size: RwSignal<Size>,
    /// Whether it is the window that the system sends keys to, as far as it told.
    pub is_in_front: RwSignal<bool>,
    /// The window's size in layout units: `size` divided by the UI scale.
    pub layout_size: Memo<Size>,
    pub num_window_tabs: Memo<usize>,
    pub window_maximized: RwSignal<bool>,
    pub window_tab_header_height: RwSignal<f64>,
    pub latest_release: ReadSignal<Arc<Option<ReleaseInfo>>>,
    /// Whether Lapce updates, in whichever window that was asked for.
    pub is_updating: ReadSignal<bool>,
    pub typing: Typing,
    pub ime_allowed: RwSignal<bool>,
    pub cursor_blink_timer: RwSignal<Option<Timer>>,
    // the value to be update by cursor blinking
    pub hide_cursor: RwSignal<bool>,
    pub app_view_id: RwSignal<ViewId>,
    /// The view that had floem's focus as the last update finished.
    pub last_focused: Rc<Cell<Option<ViewId>>>,
    /// One for all windows.
    pub done_click: DoneClick,
    pub extra_plugin_paths: Arc<Vec<PathBuf>>,
    /// One for all windows.
    pub comments: AllComments,
    /// One for all windows.
    pub marks: AllMarks,
    /// One for all windows.
    pub sending: Sending,
    /// One for all windows.
    pub clean_ups: AllCleanUps,
    pub folds: AllFolds,
    pub kept_work: AllKeptWork,
    /// One for all windows.
    pub work_in_front: RcRwSignal<Option<InFront>>,
}

impl WindowCommonData {
    /// Has the input method drop what it still shows, which is text now.
    pub fn flush_input_method(&self) {
        let window = self.app_view_id.get_untracked().window();
        window.set_ime_allowed(false);
        window.set_ime_allowed(true);
    }
}

/// `WindowData` is the application model for a top-level window.
///
/// A top-level window can be independently moved around and
/// resized using your window manager. Normally Lapce has only one
/// top-level window, but new ones can be created using the "New Window"
/// command.
///
/// Each window has its own collection of "window tabs" (again, there is
/// normally only one window tab), size, position etc.
#[derive(Clone)]
pub struct WindowData {
    pub window_id: WindowId,
    pub scope: Scope,
    /// The set of tabs within the window. These tabs are high-level
    /// constructs for workspaces, in particular they are not **editor tabs**.
    pub window_tabs: RwSignal<im::Vector<(RwSignal<usize>, Rc<WindowTabData>)>>,
    pub num_window_tabs: Memo<usize>,
    /// The index of the active window tab.
    pub active: RwSignal<usize>,
    pub app_command: Listener<AppCommand>,
    pub position: RwSignal<Point>,
    pub root_view_id: RwSignal<ViewId>,
    pub window_scale: RwSignal<f64>,
    pub config: RwSignal<Arc<LapceConfig>>,
    pub ime_enabled: RwSignal<bool>,
    pub common: Rc<WindowCommonData>,
}

impl WindowData {
    /// Closes the comments that are open in its tabs, which ends those without a text.
    pub fn close_comments(&self) {
        for (_, tab) in self.window_tabs.get_untracked() {
            tab.common.commented.close();
        }
    }

    /// Ends the proxies of the window's tabs, with their plugins, terminals and file watchers.
    pub fn shutdown_proxies(&self) {
        for (_, tab) in self.window_tabs.get_untracked() {
            tab.end();
        }
    }

    pub fn new(
        window_id: WindowId,
        app_view_id: RwSignal<ViewId>,
        info: WindowInfo,
        window_scale: RwSignal<f64>,
        latest_release: ReadSignal<Arc<Option<ReleaseInfo>>>,
        is_updating: ReadSignal<bool>,
        typing: Typing,
        done_click: DoneClick,
        extra_plugin_paths: Arc<Vec<PathBuf>>,
        app_command: Listener<AppCommand>,
        comments: AllComments,
        marks: AllMarks,
        sending: Sending,
        clean_ups: AllCleanUps,
        folds: AllFolds,
        kept_work: AllKeptWork,
        work_in_front: RcRwSignal<Option<InFront>>,
    ) -> Self {
        let cx = Scope::new();
        let config =
            LapceConfig::load(&LapceWorkspace::default(), &[], &extra_plugin_paths);
        let config = cx.create_rw_signal(Arc::new(config));
        let root_view_id = cx.create_rw_signal(ViewId::new());

        let window_tabs = cx.create_rw_signal(im::Vector::new());
        let num_window_tabs =
            cx.create_memo(move |_| window_tabs.with(|tabs| tabs.len()));
        let active = info.tabs.active_tab;
        let window_command = Listener::new_empty(cx);
        let ime_allowed = cx.create_rw_signal(false);
        let window_maximized = cx.create_rw_signal(false);
        let size = cx.create_rw_signal(Size::ZERO);
        let layout_size = cx.create_memo(move |_| {
            let scale = window_scale.get();
            let size = size.get();
            Size::new(size.width / scale, size.height / scale)
        });
        let window_tab_header_height = cx.create_rw_signal(0.0);
        let cursor_blink_timer = cx.create_rw_signal(None);
        let hide_cursor = cx.create_rw_signal(false);

        let common = Rc::new(WindowCommonData {
            window_command,
            window_scale,
            size,
            is_in_front: cx.create_rw_signal(true),
            layout_size,
            num_window_tabs,
            window_maximized,
            window_tab_header_height,
            latest_release,
            is_updating,
            typing,
            ime_allowed,
            cursor_blink_timer,
            hide_cursor,
            app_view_id,
            last_focused: Rc::default(),
            done_click,
            extra_plugin_paths,
            comments,
            marks,
            sending,
            clean_ups,
            folds,
            kept_work,
            work_in_front,
        });

        let mut names = info.tabs.unsaved.into_iter();
        for w in info.tabs.workspaces {
            let window_tab = Rc::new(WindowTabData::again(
                cx,
                Arc::new(w),
                common.clone(),
                names.next(),
            ));
            window_tabs.update(|window_tabs| {
                window_tabs.push_back((cx.create_rw_signal(0), window_tab));
            });
        }

        if window_tabs.with_untracked(|window_tabs| window_tabs.is_empty()) {
            let window_tab = Rc::new(WindowTabData::new(
                cx,
                Arc::new(LapceWorkspace::default()),
                common.clone(),
            ));
            window_tabs.update(|window_tabs| {
                window_tabs.push_back((cx.create_rw_signal(0), window_tab));
            });
        }

        let active = cx.create_rw_signal(active);
        let position = cx.create_rw_signal(info.pos);

        let window_data = Self {
            window_id,
            scope: cx,
            window_tabs,
            num_window_tabs,
            active,
            position,
            root_view_id,
            window_scale,
            app_command,
            config,
            ime_enabled: cx.create_rw_signal(false),
            common,
        };

        {
            let window_data = window_data.clone();
            window_data.common.window_command.listen(move |cmd| {
                window_data.run_window_command(cmd);
            });
        }

        {
            cx.create_effect(move |_| {
                let active = active.get();
                let tab = window_tabs
                    .with(|tabs| tabs.get(active).map(|(_, tab)| tab.clone()));
                if let Some(tab) = tab {
                    tab.common
                        .internal_command
                        .send(InternalCommand::ResetBlinkCursor);
                }
            })
        }

        cx.create_effect(move |before: Option<Option<Rc<WindowTabData>>>| {
            let active = active.get();
            let now = window_tabs.with(|tabs| {
                let (_, tab) = tabs.get(active).or_else(|| tabs.last())?;
                Some(tab.clone())
            });
            let before = before.flatten();
            let id = |tab: &Option<Rc<WindowTabData>>| {
                tab.as_ref().map(|tab| tab.window_tab_id)
            };
            if id(&before) != id(&now) {
                if let Some(before) = before {
                    before.is_in_front.set(false);
                }
                if let Some(now) = &now {
                    now.is_in_front.set(true);
                }
            }
            now
        });

        window_data
    }

    pub fn reload_config(&self) {
        let config = LapceConfig::load(
            &LapceWorkspace::default(),
            &[],
            &self.common.extra_plugin_paths,
        );
        self.config.set(Arc::new(config));
        let window_tabs = self.window_tabs.get_untracked();
        for (_, window_tab) in window_tabs {
            window_tab.reload_config();
        }
    }

    pub fn run_window_command(&self, cmd: WindowCommand) {
        match cmd {
            WindowCommand::SetWorkspace { workspace }
            | WindowCommand::NewWorkspaceTab { workspace, .. }
                if self.common.clean_ups.has(&workspace) =>
            {
                if let Some(tab) = self.active_window_tab() {
                    tab.say_is_cleaned_up(&workspace);
                }
            }
            WindowCommand::SetWorkspace { workspace } => {
                let db = LapceDb::global();
                db.update_recent_workspace(&workspace);

                if let Some(tab) = self.active_window_tab() {
                    tab.common.commented.close();
                }
                let active = self.active.get_untracked();
                self.window_tabs.with_untracked(|window_tabs| {
                    if !window_tabs.is_empty() {
                        let active = window_tabs.len().saturating_sub(1).min(active);
                        db.end_tab(&window_tabs[active].1);
                    }
                });

                let window_tab = Rc::new(WindowTabData::new(
                    self.scope,
                    Arc::new(workspace),
                    self.common.clone(),
                ));
                self.window_tabs.update(|window_tabs| {
                    if window_tabs.is_empty() {
                        window_tabs
                            .push_back((self.scope.create_rw_signal(0), window_tab));
                    } else {
                        let active = window_tabs.len().saturating_sub(1).min(active);
                        let (_, old_window_tab) = window_tabs.set(
                            active,
                            (self.scope.create_rw_signal(0), window_tab),
                        );
                        old_window_tab.end();
                    }
                })
            }
            WindowCommand::NewWorkspaceTab { workspace, end } => {
                let db = LapceDb::global();
                db.update_recent_workspace(&workspace);

                let window_tab = Rc::new(WindowTabData::new(
                    self.scope,
                    Arc::new(workspace),
                    self.common.clone(),
                ));
                let active = self.active.get_untracked();
                let active = self
                    .window_tabs
                    .try_update(|tabs| {
                        if end || tabs.is_empty() {
                            tabs.push_back((
                                self.scope.create_rw_signal(0),
                                window_tab,
                            ));
                            tabs.len() - 1
                        } else {
                            let index = tabs.len().min(active + 1);
                            tabs.insert(
                                index,
                                (self.scope.create_rw_signal(0), window_tab),
                            );
                            index
                        }
                    })
                    .unwrap();
                self.active.set(active);
            }
            WindowCommand::GoToWorkspace {
                workspace,
                in_new_window,
                message,
            } => {
                self.app_command.send(AppCommand::GoToWorkspace {
                    workspace,
                    from: (!in_new_window).then_some(self.window_id),
                    message,
                });
            }
            WindowCommand::CloseWorkspaceTab { index } => {
                let active = self.active.get_untracked();
                let index = index.unwrap_or(active);
                let tab = self.window_tabs.with_untracked(|tabs| {
                    let tab = tabs.get(index).filter(|_| tabs.len() > 1);
                    tab.map(|(_, tab)| tab.clone())
                });
                if let Some(tab) = tab {
                    tab.common.commented.close();
                }
                self.window_tabs.update(|window_tabs| {
                    if window_tabs.len() < 2 {
                        return;
                    }

                    if index < window_tabs.len() {
                        let (_, old_window_tab) = window_tabs.remove(index);
                        old_window_tab.end();
                        LapceDb::global().end_tab(&old_window_tab);
                    }
                });

                let tabs_len = self.window_tabs.with_untracked(|tabs| tabs.len());

                if active > index && active > 0 {
                    self.active.set(active - 1);
                } else if active >= tabs_len.saturating_sub(1) {
                    self.active.set(tabs_len.saturating_sub(1));
                }
            }
            WindowCommand::NextWorkspaceTab => {
                let active = self.active.get_untracked();
                let tabs_len = self.window_tabs.with_untracked(|tabs| tabs.len());
                if tabs_len > 1 {
                    let active = if active >= tabs_len - 1 {
                        0
                    } else {
                        active + 1
                    };
                    self.active.set(active);
                }
            }
            WindowCommand::PreviousWorkspaceTab => {
                let active = self.active.get_untracked();
                let tabs_len = self.window_tabs.with_untracked(|tabs| tabs.len());
                if tabs_len > 1 {
                    let active = if active == 0 {
                        tabs_len - 1
                    } else {
                        active - 1
                    };
                    self.active.set(active);
                }
            }
            WindowCommand::NewWindow => {
                self.app_command
                    .send(AppCommand::NewWindow { folder: None });
            }
            WindowCommand::CloseWindow => {
                self.app_command
                    .send(AppCommand::CloseWindow(self.window_id));
            }
            WindowCommand::Quit => {
                self.app_command.send(AppCommand::Quit);
                return;
            }
            WindowCommand::RestartToUpdate => {
                self.app_command.send(AppCommand::RestartToUpdate);
                return;
            }
        }
        self.app_command.send(AppCommand::SaveApp);
    }

    /// Sends an input method's event to the active window tab.
    pub fn ime(&self, event: &floem::event::ImeEvent) {
        let active = self.active.get_untracked();
        let window_tab = self.window_tabs.with_untracked(|window_tabs| {
            window_tabs
                .get(active)
                .or_else(|| window_tabs.last())
                .cloned()
        });
        if let Some((_, window_tab)) = window_tab {
            window_tab.ime(event);
        }
    }

    pub fn key_down<'a>(&self, event: impl Into<EventRef<'a>> + Copy) -> bool {
        let active = self.active.get_untracked();
        let window_tab = self.window_tabs.with_untracked(|window_tabs| {
            window_tabs
                .get(active)
                .or_else(|| window_tabs.last())
                .cloned()
        });
        if let Some((_, window_tab)) = window_tab {
            window_tab.key_down(event)
        } else {
            false
        }
    }

    pub fn info(&self) -> WindowInfo {
        let workspaces: Vec<LapceWorkspace> = self
            .window_tabs
            .get_untracked()
            .iter()
            .map(|(_, t)| (*t.workspace).clone())
            .collect();
        let db = LapceDb::global();
        let unsaved = self.window_tabs.with_untracked(|tabs| {
            let ids = tabs.iter().map(|(_, tab)| tab.window_tab_id);
            ids.map(|id| db.name_of_unsaved(id)).collect()
        });
        WindowInfo {
            size: self.common.size.get_untracked(),
            pos: self.position.get_untracked(),
            maximised: false,
            tabs: TabsInfo {
                active_tab: self.active.get_untracked(),
                workspaces,
                unsaved,
            },
        }
    }

    /// The view the active window tab sends keys to, tracked.
    pub fn focus_target_view(&self) -> Option<ViewId> {
        let window_tabs = self.window_tabs.get();
        let active = self.active.get().min(window_tabs.len().saturating_sub(1));
        window_tabs.get(active)?.1.focus_target_view()
    }

    /// The active window tab's [`WindowTabData::focus_state_target`], tracked.
    pub fn focus_state_target(&self) -> Option<FocusTarget> {
        let window_tabs = self.window_tabs.get();
        let active = self.active.get().min(window_tabs.len().saturating_sub(1));
        window_tabs.get(active)?.1.focus_state_target()
    }

    /// Opens each folder as a tab, and each file in the tab of the given folder that it is in, or
    /// else in the one that is in front now.
    pub fn open_paths(&self, paths: &[PathObject]) {
        let Some(front) = self.active_window_tab() else {
            return;
        };
        let (folders, files): (Vec<_>, Vec<_>) =
            paths.iter().partition(|path| path.is_dir);
        let tabs: Vec<_> = folders
            .into_iter()
            .filter_map(|folder| {
                let workspace = LapceWorkspace {
                    kind: front.workspace.kind.clone(),
                    path: Some(folder.path.clone()),
                    last_open: 0,
                };
                self.run_window_command(WindowCommand::NewWorkspaceTab {
                    workspace,
                    end: false,
                });
                Some((&folder.path, self.active_window_tab()?))
            })
            .collect();
        for file in files {
            let tab = tabs.iter().find(|(path, _)| file.path.starts_with(path));
            let tab = tab.map_or(&front, |(_, tab)| tab);
            tab.open_paths(std::slice::from_ref(file));
        }
    }

    pub fn active_window_tab(&self) -> Option<Rc<WindowTabData>> {
        let window_tabs = self.window_tabs.get_untracked();
        let active = self
            .active
            .get_untracked()
            .min(window_tabs.len().saturating_sub(1));
        window_tabs.get(active).map(|(_, tab)| tab.clone())
    }

    /// Whether the tab in front shows a question.
    pub fn is_asked(&self) -> bool {
        let tab = self.active_window_tab();
        tab.is_some_and(|tab| tab.alert_data.active.get_untracked())
    }

    pub fn move_tab(&self, tab: WindowTabId, to_index: usize) {
        let from_index = self.window_tabs.with_untracked(|tabs| {
            tabs.iter().position(|(_, t)| t.window_tab_id == tab)
        });
        let Some(from_index) = from_index else {
            return;
        };
        if from_index == to_index {
            return;
        }

        let to_index = if from_index < to_index {
            to_index - 1
        } else {
            to_index
        };
        self.window_tabs.update(|tabs| {
            let tab = tabs.remove(from_index);
            tabs.insert(to_index, tab);
        });
        self.active.set(to_index);
    }
}
