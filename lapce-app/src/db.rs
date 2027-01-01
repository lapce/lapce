use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

use anyhow::{Result, anyhow};
use floem::{peniko::kurbo::Vec2, reactive::SignalGet};
use lapce_core::directory::Directory;
use lapce_rpc::plugin::VoltID;
use sha2::{Digest, Sha256};

use crate::{
    app::{AppData, AppInfo},
    doc::DocInfo,
    editor::unified::DiffView,
    id::WindowTabId,
    kept_texts::{KeptTexts, Place, new_name},
    main_split::SplitInfo,
    panel::data::{PanelOrder, add_new_panels},
    stored_files::StoredFiles,
    unsaved_tabs::{Tabs, Unsaved},
    window::WindowInfo,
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
const REVIEW_TREE: &str = "review_tree";
const CLOSED_GITHUB_NOTES: &str = "closed_github_notes";
const UNSAVED: &str = "unsaved";
/// The list of an older Lapce.
const UNSAVED_TABS: &str = "unsaved_tabs";
const COMMENTS: &str = "comments";
const DISABLED_VOLTS: &str = "disabled_volts";
const RECENT_WORKSPACES: &str = "recent_workspaces";

static GLOBAL: OnceLock<Arc<LapceDb>> = OnceLock::new();

#[derive(Clone)]
pub struct LapceDb {
    folder: PathBuf,
    workspace_folder: PathBuf,
    files: StoredFiles,
    unsaved: KeptTexts,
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

        let files = StoredFiles::new();
        Ok(Self {
            unsaved: KeptTexts::new(folder.join(UNSAVED), files.clone()),
            files,
            workspace_folder,
            folder,
        })
    }

    pub fn comments_folder(&self) -> PathBuf {
        self.folder.join(COMMENTS)
    }

    pub fn get_disabled_volts(&self) -> Result<Vec<VoltID>> {
        self.files.read(&self.folder.join(DISABLED_VOLTS))
    }

    pub fn save_disabled_volts(&self, volts: Vec<VoltID>) {
        let path = self.folder.join(DISABLED_VOLTS);
        self.files.put(path, volts);
    }

    pub fn save_workspace_disabled_volts(
        &self,
        workspace: Arc<LapceWorkspace>,
        volts: Vec<VoltID>,
    ) {
        let path = self.session_folder(&workspace).join(DISABLED_VOLTS);
        self.files.put(path, volts);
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
        self.files.read(&folder.join(DISABLED_VOLTS))
    }

    pub fn recent_workspaces(&self) -> Result<Vec<LapceWorkspace>> {
        self.files.read(&self.folder.join(RECENT_WORKSPACES))
    }

    pub fn update_recent_workspace(&self, workspace: &LapceWorkspace) {
        if workspace.path.is_none() {
            return;
        }
        let workspace = workspace.clone();
        let path = self.folder.join(RECENT_WORKSPACES);
        let mut workspaces: Vec<LapceWorkspace> =
            match self.files.read_or_begin(&path) {
                Ok(workspaces) => workspaces,
                Err(_) => return,
            };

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
        self.files.put(path, workspaces);
    }

    pub fn get_workspace_info(
        &self,
        workspace: &LapceWorkspace,
    ) -> Result<WorkspaceInfo> {
        let path = self.session_folder(workspace).join(WORKSPACE_INFO);
        self.files.read_or_put_aside(&path)
    }

    /// Has the thread that writes wait, or go on.
    #[cfg(feature = "test-support")]
    pub fn hold_writes(&self, is_held: bool) {
        self.files.hold(is_held);
    }

    /// Writes all that was saved so far.
    #[cfg(feature = "test-support")]
    pub fn write_all(&self) {
        if let Err(err) = self.files.write_all() {
            tracing::error!("{err:?}");
        }
    }

    /// Has every write fail, as on a full disk, or none any more.
    #[cfg(feature = "test-support")]
    pub fn fail_writes(&self, fails: bool) {
        self.files.fail_writes(fails);
    }

    /// Has what could not be kept be tried again after `again`.
    #[cfg(feature = "test-support")]
    pub fn try_again_after(&self, again: std::time::Duration) {
        self.files.try_again_after(again);
    }

    /// Begins with no window tab.
    pub fn begin(&self) {
        self.unsaved.begin();
    }

    /// Leaves to each tab of `windows`, which are opened soon, its own unsaved texts.
    pub fn await_windows(&self, windows: &[WindowInfo]) {
        let tabs = windows.iter().flat_map(|window| {
            let tabs = &window.tabs;
            let all = tabs.unsaved.iter().zip(&tabs.workspaces).enumerate();
            all.map(|(at, (name, workspace))| {
                let is_in_front = at == tabs.active_tab;
                (name.clone(), Place::from(workspace), is_in_front)
            })
        });
        self.unsaved.await_tabs(tabs.collect());
    }

    /// By which name the unsaved texts of an open tab are kept.
    pub fn name_of_unsaved(&self, id: WindowTabId) -> String {
        self.unsaved.name_of(id).unwrap_or_else(new_name)
    }

    /// What is not saved and no open tab of this Lapce has, with the folder that it is for.
    pub fn unsaved_of_closed_tabs(
        &self,
        machine: &LapceWorkspaceType,
    ) -> Vec<(Option<PathBuf>, Unsaved)> {
        self.unsaved.of_no_open_tab(machine)
    }

    /// The last session of `workspace` for the window tab `id`, which opens on it, with its `name` if
    /// it was awaited, and what to open
    /// with: the layout and the commit message, with what is not saved and no open tab has.
    pub fn open_tab(
        &self,
        id: WindowTabId,
        name: Option<String>,
        workspace: &LapceWorkspace,
    ) -> (Option<WorkspaceInfo>, SplitInfo, String) {
        let place = Place::from(workspace);
        let session_file = self.session_folder(workspace).join(WORKSPACE_INFO);
        let mut session = self.get_workspace_info(workspace).ok();
        // An older Lapce kept the texts of a folder in its session, and those of the windows
        // without one in a list.
        let of_session = session.as_mut().map(|session| Unsaved {
            tabs: session.split.take_unsaved(),
            commit_message: std::mem::take(&mut session.commit_message),
            written: time_of(&session_file),
        });
        let of_session = of_session.filter(|unsaved| !unsaved.is_empty());
        let list_file = self.folder.join(UNSAVED_TABS);
        let mut list: Vec<(LapceWorkspaceType, Tabs)> = match place.folder {
            None => self.files.read_or_put_aside(&list_file).unwrap_or_default(),
            Some(_) => Vec::new(),
        };
        let is_ours =
            |(machine, _): &(LapceWorkspaceType, Tabs)| *machine == place.machine;
        let of_list: Vec<_> = list.extract_if(.., |of| is_ours(of)).collect();
        let was_in_list = !of_list.is_empty();
        let was_in_session = of_session.is_some();

        let of_list = of_list.into_iter().map(|(_, tabs)| Unsaved {
            tabs,
            written: time_of(&list_file),
            ..Default::default()
        });
        let before = of_session.into_iter().chain(of_list).collect();
        let (all, kept) = self.unsaved.open(id, name, &place, before);
        match kept {
            Ok(files) => {
                if let Some(session) = session.as_ref().filter(|_| was_in_session) {
                    self.files.put_whole(session_file, session.clone(), &files);
                }
                if was_in_list && list.is_empty() {
                    self.files.remove(list_file, &files);
                } else if was_in_list {
                    self.files.put_whole(list_file, list, &files);
                }
            }
            Err(err) => tracing::error!("Can't keep the unsaved texts: {err:?}"),
        }
        let split = session.as_ref().filter(|_| place.folder.is_some());
        let mut split =
            split.map_or_else(SplitInfo::empty, |info| info.split.clone());
        let message = Unsaved::open_in(all, &mut split);
        (session, split, message)
    }

    /// Keeps what `tab` has: its layout in the session of its folder, and its unsaved texts, which
    /// are there before a session that had them goes.
    pub fn save_window_tab(&self, tab: &WindowTabData) -> Result<()> {
        let mut session = tab.workspace_info();
        let unsaved = Unsaved {
            tabs: session.split.take_unsaved(),
            commit_message: std::mem::take(&mut session.commit_message),
            written: 0,
        };
        let place = Place::from(&*tab.workspace);
        let files = self.unsaved.keep(tab.window_tab_id, &place, &[unsaved])?;
        let path = self.session_folder(&tab.workspace).join(WORKSPACE_INFO);
        self.files.put_whole(path, session, &files);
        Ok(())
    }

    /// Keeps what `tab` has that is not saved, in a while, and gives the bytes that are to be written.
    pub fn keep_unsaved_soon(&self, tab: &WindowTabData) -> usize {
        let place = Place::from(&*tab.workspace);
        self.unsaved
            .keep_soon(tab.window_tab_id, place, tab.unsaved())
    }

    /// Keeps what `tab` has, which ends, for the next one in its place.
    pub fn end_tab(&self, tab: &WindowTabData) {
        tab.common.kept_soon.end();
        tab.end_compositions();
        if let Err(err) = self.save_window_tab(tab) {
            tracing::error!("{err:?}");
        }
        self.unsaved.end(tab.window_tab_id);
    }

    pub fn save_app(&self, app: &AppData) -> Result<()> {
        let mut saved = Ok(());
        for tab in app.window_tabs() {
            let this = self.save_window_tab(&tab);
            saved = saved.and(this);
        }
        let windows = app.windows.get_untracked();
        let info = AppInfo {
            windows: windows.values().map(|window| window.info()).collect(),
        };
        if !info.windows.is_empty() {
            self.files.put(self.folder.join(APP), info);
        }
        saved
    }

    /// As [`Self::save_app`], and it is written when this returns, with all that was saved before.
    /// An error if a text could not be.
    pub fn save_app_now(&self, app: &AppData) -> Result<()> {
        let windows = app.windows.get_untracked();
        // As Lapce ends after its last window was closed, that one was stored before.
        let saved = match windows.is_empty() {
            true => Ok(()),
            false => self.save_app(app),
        };
        if let Some(window) = windows.values().last() {
            self.files.put(self.folder.join(WINDOW), window.info());
        }
        saved.and(self.files.write_all())
    }

    pub fn get_app(&self) -> Result<AppInfo> {
        let mut info: AppInfo = self.files.read(&self.folder.join(APP))?;
        for window in info.windows.iter_mut() {
            // An older Lapce gave them none.
            let tabs = window.tabs.workspaces.len();
            window.tabs.unsaved.resize_with(tabs, new_name);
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
        let mut info: WindowInfo = self.files.read(&self.folder.join(WINDOW))?;
        if info.size.width < 10.0 {
            info.size.width = 800.0;
        }
        if info.size.height < 10.0 {
            info.size.height = 600.0;
        }
        Ok(info)
    }

    pub fn get_panel_orders(&self) -> Result<PanelOrder> {
        let path = self.folder.join(PANEL_ORDERS);
        let mut panel_orders: PanelOrder = self.files.read(&path)?;

        add_new_panels(&mut panel_orders);

        Ok(panel_orders)
    }

    /// The view that was last chosen for differences in any window.
    pub fn get_diff_view(&self) -> DiffView {
        let view = self.files.read(&self.folder.join(DIFF_VIEW));
        view.unwrap_or_default()
    }

    pub fn save_diff_view(&self, view: DiffView) {
        self.files.put(self.folder.join(DIFF_VIEW), view);
    }

    /// Whether the list of comments was left open in any window.
    pub fn is_comment_list_open(&self) -> bool {
        let is_open = self.files.read(&self.folder.join(COMMENT_LIST));
        is_open.unwrap_or(true)
    }

    pub fn save_comment_list(&self, is_open: bool) {
        self.files.put(self.folder.join(COMMENT_LIST), is_open);
    }

    /// Whether the files of a review were left under their folders in any window.
    pub fn is_review_tree(&self) -> bool {
        let is_tree = self.files.read(&self.folder.join(REVIEW_TREE));
        is_tree.unwrap_or(true)
    }

    pub fn save_review_tree(&self, is_tree: bool) {
        self.files.put(self.folder.join(REVIEW_TREE), is_tree);
    }

    /// Whether the line about GitHub was closed for good for the repository that `key` is for.
    pub fn is_github_note_closed(&self, key: &str) -> bool {
        let path = self.folder.join(CLOSED_GITHUB_NOTES);
        let closed: Vec<String> = self.files.read(&path).unwrap_or_default();
        closed.iter().any(|closed| closed == key)
    }

    pub fn close_github_note(&self, key: String) {
        let path = self.folder.join(CLOSED_GITHUB_NOTES);
        let closed: Result<Vec<String>> = self.files.read_or_begin(&path);
        let Ok(mut closed) = closed else {
            return;
        };
        if !closed.contains(&key) {
            closed.push(key);
            self.files.put(path, closed);
        }
    }

    pub fn save_panel_orders(&self, order: PanelOrder) {
        self.files.put(self.folder.join(PANEL_ORDERS), order);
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
        let folder = self.session_folder(workspace).join(WORKSPACE_FILES);
        let path = folder.join(doc_path_name(&info.path));
        self.files.put(path, info);
    }

    pub fn get_doc_info(
        &self,
        workspace: &LapceWorkspace,
        path: &Path,
    ) -> Result<DocInfo> {
        let folder = self.session_folder(workspace).join(WORKSPACE_FILES);
        self.files.read(&folder.join(doc_path_name(path)))
    }
}

/// When a file was written, in milliseconds since 1970.
fn time_of(file: &Path) -> u64 {
    let time = std::fs::metadata(file).and_then(|file| file.modified());
    let since = time.map(|time| time.duration_since(std::time::UNIX_EPOCH));
    since.map_or(0, |since| since.map_or(0, |since| since.as_millis() as u64))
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
