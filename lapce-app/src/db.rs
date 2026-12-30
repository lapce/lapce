use std::{
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, OnceLock},
};

use anyhow::{Result, anyhow};
use crossbeam_channel::{Sender, unbounded};
use floem::{peniko::kurbo::Vec2, reactive::SignalGet};
use lapce_core::directory::Directory;
use lapce_rpc::plugin::VoltID;
use parking_lot::Mutex;
use sha2::{Digest, Sha256};

use crate::{
    app::{AppData, AppInfo},
    doc::DocInfo,
    editor::unified::DiffView,
    panel::data::{PanelOrder, add_new_panels},
    unsaved_tabs::{Tabs, UnsavedTabs},
    window::{WindowData, WindowInfo},
    window_tab::WindowTabData,
    workspace::{LapceWorkspace, LapceWorkspaceType, WorkspaceInfo},
};

const APP: &str = "app";
const WINDOW: &str = "window";
const WORKSPACE_INFO: &str = "workspace_info";
const WORKSPACE_FILES: &str = "workspace_files";
const PANEL_ORDERS: &str = "panel_orders";
const DIFF_VIEW: &str = "diff_view";
const COMMENT_LIST: &str = "comment_list";
const CLOSED_GITHUB_NOTES: &str = "closed_github_notes";
const UNSAVED_TABS: &str = "unsaved_tabs";
const COMMENTS: &str = "comments";
const DISABLED_VOLTS: &str = "disabled_volts";
const RECENT_WORKSPACES: &str = "recent_workspaces";

pub enum SaveEvent {
    App(AppInfo),
    Workspace(LapceWorkspace, Box<WorkspaceInfo>),
    RecentWorkspace(LapceWorkspace),
    Doc(DocInfo),
    DisabledVolts(Vec<VoltID>),
    WorkspaceDisabledVolts(Arc<LapceWorkspace>, Vec<VoltID>),
    PanelOrder(PanelOrder),
    DiffView(DiffView),
    /// Whether the list of comments is open.
    CommentList(bool),
    /// The repository whose line about GitHub is closed for good.
    ClosedGithubNote(String),
    /// The unsaved tabs of the windows without a folder, and which list of them this is.
    UnsavedTabs(u64, UnsavedTabs),
    /// Answered once every event sent before it is written.
    #[cfg(feature = "test-support")]
    Written(Sender<()>),
}

static GLOBAL: OnceLock<Arc<LapceDb>> = OnceLock::new();

#[derive(Clone)]
pub struct LapceDb {
    folder: PathBuf,
    workspace_folder: PathBuf,
    save_tx: Sender<SaveEvent>,
    unsaved_tabs: Arc<Mutex<UnsavedTabsFile>>,
}

#[derive(Default)]
struct UnsavedTabsFile {
    /// Those that no window has taken. The file has the taken ones too, till it is written with
    /// what their window then has.
    waiting: UnsavedTabs,
    /// The number of the last list made, and of the last written.
    made: u64,
    written: u64,
}

impl LapceDb {
    /// Makes `db` the one [`LapceDb::global`] returns. Only the first call has an effect.
    pub fn set_global(db: Arc<LapceDb>) {
        let _ = GLOBAL.set(db);
    }

    /// The database set at launch.
    ///
    /// # Panics
    ///
    /// Before [`LapceDb::set_global`] has been called.
    pub fn global() -> Arc<LapceDb> {
        GLOBAL.get().expect("LapceDb is set at launch").clone()
    }

    pub fn new() -> Result<Self> {
        let folder = Directory::config_directory()
            .ok_or_else(|| anyhow!("can't get config directory"))?
            .join("db");
        let workspace_folder = folder.join("workspaces");
        if let Err(err) = std::fs::create_dir_all(&workspace_folder) {
            tracing::error!("{:?}", err);
        }

        let (save_tx, save_rx) = unbounded();

        let db = Self {
            save_tx,
            workspace_folder,
            folder,
            unsaved_tabs: Arc::default(),
        };
        let local_db = db.clone();
        std::thread::Builder::new()
            .name("SaveEventHandler".to_owned())
            .spawn(move || -> Result<()> {
                loop {
                    let event = save_rx.recv()?;
                    match event {
                        SaveEvent::App(info) => {
                            if let Err(err) = local_db.insert_app_info(info) {
                                tracing::error!("{:?}", err);
                            }
                        }
                        SaveEvent::Workspace(workspace, info) => {
                            if let Err(err) =
                                local_db.insert_workspace(&workspace, &info)
                            {
                                tracing::error!("{:?}", err);
                            }
                        }
                        SaveEvent::RecentWorkspace(workspace) => {
                            if let Err(err) =
                                local_db.insert_recent_workspace(workspace)
                            {
                                tracing::error!("{:?}", err);
                            }
                        }
                        SaveEvent::Doc(info) => {
                            if let Err(err) = local_db.insert_doc(&info) {
                                tracing::error!("{:?}", err);
                            }
                        }
                        SaveEvent::DisabledVolts(volts) => {
                            if let Err(err) = local_db.insert_disabled_volts(volts) {
                                tracing::error!("{:?}", err);
                            }
                        }
                        SaveEvent::WorkspaceDisabledVolts(workspace, volts) => {
                            if let Err(err) = local_db
                                .insert_workspace_disabled_volts(workspace, volts)
                            {
                                tracing::error!("{:?}", err);
                            }
                        }
                        #[cfg(feature = "test-support")]
                        SaveEvent::Written(reply) => {
                            let _ = reply.send(());
                        }
                        SaveEvent::DiffView(view) => {
                            if let Err(err) = local_db.insert_diff_view(view) {
                                tracing::error!("{:?}", err);
                            }
                        }
                        SaveEvent::CommentList(is_open) => {
                            if let Err(err) = local_db.insert_comment_list(is_open) {
                                tracing::error!("{:?}", err);
                            }
                        }
                        SaveEvent::ClosedGithubNote(key) => {
                            if let Err(err) = local_db.insert_closed_github_note(key)
                            {
                                tracing::error!("{:?}", err);
                            }
                        }
                        SaveEvent::UnsavedTabs(number, tabs) => {
                            if let Err(err) =
                                local_db.insert_unsaved_tabs(number, &tabs)
                            {
                                tracing::error!("{:?}", err);
                            }
                        }
                        SaveEvent::PanelOrder(order) => {
                            if let Err(err) = local_db.insert_panel_orders(&order) {
                                tracing::error!("{:?}", err);
                            }
                        }
                    }
                }
            })
            .unwrap();
        Ok(db)
    }

    pub fn comments_folder(&self) -> PathBuf {
        self.folder.join(COMMENTS)
    }

    pub fn get_disabled_volts(&self) -> Result<Vec<VoltID>> {
        let volts = std::fs::read_to_string(self.folder.join(DISABLED_VOLTS))?;
        let volts: Vec<VoltID> = serde_json::from_str(&volts)?;
        Ok(volts)
    }

    pub fn save_disabled_volts(&self, volts: Vec<VoltID>) {
        if let Err(err) = self.save_tx.send(SaveEvent::DisabledVolts(volts)) {
            tracing::error!("{:?}", err);
        }
    }

    pub fn save_workspace_disabled_volts(
        &self,
        workspace: Arc<LapceWorkspace>,
        volts: Vec<VoltID>,
    ) {
        if let Err(err) = self
            .save_tx
            .send(SaveEvent::WorkspaceDisabledVolts(workspace, volts))
        {
            tracing::error!("{:?}", err);
        }
    }

    pub fn insert_disabled_volts(&self, volts: Vec<VoltID>) -> Result<()> {
        let volts = serde_json::to_string_pretty(&volts)?;
        std::fs::write(self.folder.join(DISABLED_VOLTS), volts)?;
        Ok(())
    }

    pub fn insert_workspace_disabled_volts(
        &self,
        workspace: Arc<LapceWorkspace>,
        volts: Vec<VoltID>,
    ) -> Result<()> {
        let folder = self.session_folder(&workspace);
        if let Err(err) = std::fs::create_dir_all(&folder) {
            tracing::error!("{:?}", err);
        }

        let volts = serde_json::to_string_pretty(&volts)?;
        std::fs::write(folder.join(DISABLED_VOLTS), volts)?;
        Ok(())
    }

    /// Where what is kept of `workspace` is, which is one place for "folder/" and "folder".
    fn session_folder(&self, workspace: &LapceWorkspace) -> PathBuf {
        let path = workspace.path.as_ref();
        let plain = LapceWorkspace {
            path: path.map(|path| path.components().collect()),
            ..workspace.clone()
        };
        let [folder, before] = [&plain, workspace]
            .map(|of| self.workspace_folder.join(workspace_folder_name(of)));
        // An older Lapce kept it by the path as it was given.
        if folder != before
            && !folder.exists()
            && before.exists()
            && let Err(err) = std::fs::rename(&before, &folder)
        {
            tracing::error!("{:?}", err);
        }
        folder
    }

    pub fn get_workspace_disabled_volts(
        &self,
        workspace: &LapceWorkspace,
    ) -> Result<Vec<VoltID>> {
        let folder = self.session_folder(workspace);
        let volts = std::fs::read_to_string(folder.join(DISABLED_VOLTS))?;
        let volts: Vec<VoltID> = serde_json::from_str(&volts)?;
        Ok(volts)
    }

    pub fn recent_workspaces(&self) -> Result<Vec<LapceWorkspace>> {
        let workspaces =
            std::fs::read_to_string(self.folder.join(RECENT_WORKSPACES))?;
        let workspaces: Vec<LapceWorkspace> = serde_json::from_str(&workspaces)?;
        Ok(workspaces)
    }

    pub fn update_recent_workspace(&self, workspace: &LapceWorkspace) -> Result<()> {
        if workspace.path.is_none() {
            return Ok(());
        }
        self.save_tx
            .send(SaveEvent::RecentWorkspace(workspace.clone()))?;
        Ok(())
    }

    fn insert_recent_workspace(&self, workspace: LapceWorkspace) -> Result<()> {
        let mut workspaces = self.recent_workspaces().unwrap_or_default();

        let mut exits = false;
        for w in workspaces.iter_mut() {
            if w.path == workspace.path && w.kind == workspace.kind {
                w.last_open = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs();
                exits = true;
                break;
            }
        }
        if !exits {
            let mut workspace = workspace;
            workspace.last_open = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs();
            workspaces.push(workspace);
        }
        workspaces.sort_by_key(|w| -(w.last_open as i64));
        let workspaces = serde_json::to_string_pretty(&workspaces)?;
        std::fs::write(self.folder.join(RECENT_WORKSPACES), workspaces)?;

        Ok(())
    }

    pub fn save_window_tab(&self, data: Rc<WindowTabData>) -> Result<()> {
        let workspace = (*data.workspace).clone();
        let workspace_info = data.workspace_info();

        self.save_tx
            .send(SaveEvent::Workspace(workspace, Box::new(workspace_info)))?;
        // self.insert_unsaved_buffer(main_split)?;

        Ok(())
    }

    pub fn get_workspace_info(
        &self,
        workspace: &LapceWorkspace,
    ) -> Result<WorkspaceInfo> {
        let info = std::fs::read_to_string(
            self.session_folder(workspace).join(WORKSPACE_INFO),
        )?;
        let info: WorkspaceInfo = serde_json::from_str(&info)?;
        Ok(info)
    }

    fn insert_workspace(
        &self,
        workspace: &LapceWorkspace,
        info: &WorkspaceInfo,
    ) -> Result<()> {
        let folder = self.session_folder(workspace);
        if let Err(err) = std::fs::create_dir_all(&folder) {
            tracing::error!("{:?}", err);
        }
        let workspace_info = serde_json::to_string_pretty(info)?;
        std::fs::write(folder.join(WORKSPACE_INFO), workspace_info)?;
        Ok(())
    }

    /// Waits until everything saved so far is on disk.
    #[cfg(feature = "test-support")]
    pub(crate) fn wait_until_written(&self) {
        let (reply, written) = unbounded();
        if self.save_tx.send(SaveEvent::Written(reply)).is_ok() {
            let _ = written.recv();
        }
    }

    /// Reads the unsaved tabs that the last session left, as Lapce starts.
    pub fn read_unsaved_tabs(&self) {
        let path = self.folder.join(UNSAVED_TABS);
        let tabs = std::fs::read_to_string(path)
            .ok()
            .and_then(|tabs| serde_json::from_str(&tabs).ok());
        self.unsaved_tabs.lock().waiting = tabs.unwrap_or_default();
    }

    /// The unsaved tabs for a window without a folder on `machine`. The next such window gets
    /// none.
    pub fn take_unsaved_tabs(&self, machine: &LapceWorkspaceType) -> Tabs {
        self.unsaved_tabs.lock().waiting.take(machine)
    }

    /// Keeps the unsaved tabs of a window tab that ends for the next window without a folder.
    pub fn put_back_unsaved_tabs(&self, tab: &WindowTabData) {
        self.unsaved_tabs.lock().waiting.add_of(tab);
    }

    /// Whether an unsaved text of the file at `path` waits for a window without a folder.
    pub fn has_unsaved_text_of(
        &self,
        machine: &LapceWorkspaceType,
        path: &Path,
    ) -> bool {
        self.unsaved_tabs.lock().waiting.has_text_of(machine, path)
    }

    /// The unsaved tabs of all windows without a folder now, with a number to write them by.
    fn all_unsaved_tabs(&self, data: &AppData) -> (u64, UnsavedTabs) {
        let mut own = self.unsaved_tabs.lock();
        own.made += 1;
        (own.made, own.waiting.clone().with_all_of(data))
    }

    /// Writes the list in one step, unless a later one is there: they come from two threads.
    fn insert_unsaved_tabs(&self, number: u64, tabs: &UnsavedTabs) -> Result<()> {
        let mut own = self.unsaved_tabs.lock();
        if number < own.written {
            return Ok(());
        }
        let new = self
            .folder
            .join(format!("{UNSAVED_TABS}.{}", std::process::id()));
        std::fs::write(&new, serde_json::to_string_pretty(tabs)?)?;
        std::fs::rename(new, self.folder.join(UNSAVED_TABS))?;
        own.written = number;
        Ok(())
    }

    pub fn save_app(&self, data: &AppData) -> Result<()> {
        let (number, tabs) = self.all_unsaved_tabs(data);
        self.save_tx.send(SaveEvent::UnsavedTabs(number, tabs))?;
        let windows = data.windows.get_untracked();
        for (_, window) in &windows {
            if let Err(err) = self.save_window(window.clone()) {
                tracing::error!("{:?}", err);
            }
        }

        let info = AppInfo {
            windows: windows
                .iter()
                .map(|(_, window_data)| window_data.info())
                .collect(),
        };
        if info.windows.is_empty() {
            return Ok(());
        }

        self.save_tx.send(SaveEvent::App(info))?;

        Ok(())
    }

    pub fn insert_app_info(&self, info: AppInfo) -> Result<()> {
        let info = serde_json::to_string_pretty(&info)?;
        std::fs::write(self.folder.join(APP), info)?;
        Ok(())
    }

    pub fn insert_app(&self, data: AppData) -> Result<()> {
        let windows = data.windows.get_untracked();
        if windows.is_empty() {
            // insert_app is called after window is closed, so we don't want to store it
            return Ok(());
        }
        let (number, tabs) = self.all_unsaved_tabs(&data);
        if let Err(err) = self.insert_unsaved_tabs(number, &tabs) {
            tracing::error!("{:?}", err);
        }
        for (_, window) in &windows {
            if let Err(err) = self.insert_window(window.clone()) {
                tracing::error!("{:?}", err);
            }
        }
        let info = AppInfo {
            windows: windows
                .iter()
                .map(|(_, window_data)| window_data.info())
                .collect(),
        };
        self.insert_app_info(info)?;
        Ok(())
    }

    pub fn get_app(&self) -> Result<AppInfo> {
        let info = std::fs::read_to_string(self.folder.join(APP))?;
        let mut info: AppInfo = serde_json::from_str(&info)?;
        for window in info.windows.iter_mut() {
            if window.size.width < 10.0 {
                window.size.width = 800.0;
            }
            if window.size.height < 10.0 {
                window.size.height = 600.0;
            }
        }
        Ok(info)
    }

    pub fn get_window(&self) -> Result<WindowInfo> {
        let info = std::fs::read_to_string(self.folder.join(WINDOW))?;
        let mut info: WindowInfo = serde_json::from_str(&info)?;
        if info.size.width < 10.0 {
            info.size.width = 800.0;
        }
        if info.size.height < 10.0 {
            info.size.height = 600.0;
        }
        Ok(info)
    }

    pub fn save_window(&self, data: WindowData) -> Result<()> {
        for (_, window_tab) in data.window_tabs.get_untracked().into_iter() {
            if let Err(err) = self.save_window_tab(window_tab) {
                tracing::error!("{:?}", err);
            }
        }
        Ok(())
    }

    pub fn insert_window(&self, data: WindowData) -> Result<()> {
        for (_, window_tab) in data.window_tabs.get_untracked().into_iter() {
            if let Err(err) = self.insert_window_tab(window_tab) {
                tracing::error!("{:?}", err);
            }
        }
        let info = data.info();
        let info = serde_json::to_string_pretty(&info)?;
        std::fs::write(self.folder.join(WINDOW), info)?;
        Ok(())
    }

    pub fn insert_window_tab(&self, data: Rc<WindowTabData>) -> Result<()> {
        let workspace = (*data.workspace).clone();
        let workspace_info = data.workspace_info();

        self.insert_workspace(&workspace, &workspace_info)?;
        // self.insert_unsaved_buffer(main_split)?;

        Ok(())
    }

    pub fn get_panel_orders(&self) -> Result<PanelOrder> {
        let panel_orders = std::fs::read_to_string(self.folder.join(PANEL_ORDERS))?;
        let mut panel_orders: PanelOrder = serde_json::from_str(&panel_orders)?;

        add_new_panels(&mut panel_orders);

        Ok(panel_orders)
    }

    /// The view that was last chosen for differences in any window.
    pub fn get_diff_view(&self) -> DiffView {
        let view = std::fs::read_to_string(self.folder.join(DIFF_VIEW)).ok();
        view.and_then(|view| serde_json::from_str(&view).ok())
            .unwrap_or_default()
    }

    pub fn save_diff_view(&self, view: DiffView) {
        if let Err(err) = self.save_tx.send(SaveEvent::DiffView(view)) {
            tracing::error!("{:?}", err);
        }
    }

    fn insert_diff_view(&self, view: DiffView) -> Result<()> {
        let view = serde_json::to_string(&view)?;
        std::fs::write(self.folder.join(DIFF_VIEW), view)?;
        Ok(())
    }

    /// Whether the list of comments was left open in any window.
    pub fn is_comment_list_open(&self) -> bool {
        let is_open = std::fs::read_to_string(self.folder.join(COMMENT_LIST)).ok();
        is_open
            .and_then(|is_open| serde_json::from_str(&is_open).ok())
            .unwrap_or(true)
    }

    pub fn save_comment_list(&self, is_open: bool) {
        if let Err(err) = self.save_tx.send(SaveEvent::CommentList(is_open)) {
            tracing::error!("{:?}", err);
        }
    }

    fn insert_comment_list(&self, is_open: bool) -> Result<()> {
        let is_open = serde_json::to_string(&is_open)?;
        std::fs::write(self.folder.join(COMMENT_LIST), is_open)?;
        Ok(())
    }

    fn closed_github_notes(&self) -> Vec<String> {
        let closed = std::fs::read_to_string(self.folder.join(CLOSED_GITHUB_NOTES));
        let closed = closed
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok());
        closed.unwrap_or_default()
    }

    /// Whether the line about GitHub was closed for good for the repository that `key` is for.
    pub fn is_github_note_closed(&self, key: &str) -> bool {
        self.closed_github_notes()
            .iter()
            .any(|closed| closed == key)
    }

    pub fn close_github_note(&self, key: String) {
        if let Err(err) = self.save_tx.send(SaveEvent::ClosedGithubNote(key)) {
            tracing::error!("{:?}", err);
        }
    }

    fn insert_closed_github_note(&self, key: String) -> Result<()> {
        let mut closed = self.closed_github_notes();
        if !closed.contains(&key) {
            closed.push(key);
            let closed = serde_json::to_string(&closed)?;
            std::fs::write(self.folder.join(CLOSED_GITHUB_NOTES), closed)?;
        }
        Ok(())
    }

    pub fn save_panel_orders(&self, order: PanelOrder) {
        if let Err(err) = self.save_tx.send(SaveEvent::PanelOrder(order)) {
            tracing::error!("{:?}", err);
        }
    }

    fn insert_panel_orders(&self, order: &PanelOrder) -> Result<()> {
        let info = serde_json::to_string_pretty(order)?;
        std::fs::write(self.folder.join(PANEL_ORDERS), info)?;
        Ok(())
    }

    pub fn save_doc_position(
        &self,
        workspace: &LapceWorkspace,
        path: PathBuf,
        cursor_offset: usize,
        scroll_offset: Vec2,
        first_row: Option<(usize, f64)>,
    ) {
        let info = DocInfo {
            workspace: workspace.clone(),
            path,
            scroll_offset: (scroll_offset.x, scroll_offset.y),
            first_row,
            cursor_offset,
        };
        if let Err(err) = self.save_tx.send(SaveEvent::Doc(info)) {
            tracing::error!("{:?}", err);
        }
    }

    fn insert_doc(&self, info: &DocInfo) -> Result<()> {
        let folder = self.session_folder(&info.workspace).join(WORKSPACE_FILES);
        if let Err(err) = std::fs::create_dir_all(&folder) {
            tracing::error!("{:?}", err);
        }
        let contents = serde_json::to_string_pretty(info)?;
        std::fs::write(folder.join(doc_path_name(&info.path)), contents)?;
        Ok(())
    }

    pub fn get_doc_info(
        &self,
        workspace: &LapceWorkspace,
        path: &Path,
    ) -> Result<DocInfo> {
        let folder = self.session_folder(workspace).join(WORKSPACE_FILES);
        let info = std::fs::read_to_string(folder.join(doc_path_name(path)))?;
        let info: DocInfo = serde_json::from_str(&info)?;
        Ok(info)
    }
}

fn workspace_folder_name(workspace: &LapceWorkspace) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .append_key_only(&workspace.to_string())
        .finish()
}

fn doc_path_name(path: &Path) -> String {
    let mut hasher = Sha256::new();
    hasher.update(path.to_string_lossy().as_bytes());
    format!("{:x}", hasher.finalize())
}
