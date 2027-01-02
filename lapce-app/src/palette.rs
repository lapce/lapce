use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    ffi::OsString,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{Receiver, Sender, TryRecvError, channel},
    },
    time::Instant,
};

use anyhow::Result;
use floem::{
    reactive::{
        Effect, ReadSignal, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith,
    },
    settle::{PendingGuard, PendingWork},
    ui_events::keyboard::Modifiers,
};
use floem_rope::Rope;
use im::Vector;
use itertools::Itertools;
use lapce_core::{
    buffer::rope_text::RopeText, command::FocusCommand, language::LapceLanguage,
    line_ending::LineEnding, mode::Mode, movement::Movement, selection::Selection,
    syntax::Syntax,
};
use lapce_rpc::{
    proxy::{PathRequest, ProxyResponse},
    source_control::ReviewBase,
};
use lsp_types::{DocumentSymbol, DocumentSymbolResponse};
use strum::{EnumMessage, IntoEnumIterator};
use tracing::error;

use self::{
    item::{PaletteItem, PaletteItemContent},
    kind::PaletteKind,
};
use crate::{
    command::{
        CommandExecuted, CommandKind, InternalCommand, LapceCommand,
        LapceWorkbenchCommand, WindowCommand,
    },
    db::LapceDb,
    debug::{RunDebugConfigs, RunDebugMode},
    editor::{
        EditorData,
        location::{EditorLocation, EditorPosition},
    },
    fuzzy::Letters,
    keypress::{KeyPressData, KeyPressFocus, condition::Condition},
    lsp::path_from_url,
    main_split::MainSplitData,
    review::{ReviewData, UNCOMMITTED, send_to::Terminal},
    source_control::SourceControlData,
    window_tab::{CommonData, Focus},
    workspace::{LapceWorkspace, LapceWorkspaceType, SshHost},
};

pub mod item;
pub mod kind;

/// The palette's status and a count of its runs, so a run reads its input afresh even when a
/// close and the run share one batch.
#[derive(Clone, Copy)]
struct PaletteRuns {
    count: RwSignal<u64>,
    status: RwSignal<PaletteStatus>,
}

impl PaletteRuns {
    fn start(&self) {
        self.count.update(|n| *n += 1);
        self.status.set(PaletteStatus::Started);
    }

    fn stop(&self) {
        self.status.set(PaletteStatus::Inactive);
    }
}

/// Calls `on_input` with the last input and the new one each time the palette's input text
/// changes while it is not inactive. The last input is `None` at the start of each run.
fn watch_input(
    cx: Scope,
    runs: PaletteRuns,
    text: impl Fn() -> String + 'static,
    on_input: impl Fn(Option<&str>, &str) + 'static,
) {
    cx.create_effect(move |last: Option<Option<(u64, String)>>| {
        // TODO(minor, perf): this could have perf issues if the user accidentally pasted a huge amount of text into the palette.
        let new_input = text();
        let run = runs.count.get();
        if runs.status.get_untracked() == PaletteStatus::Inactive {
            return None;
        }
        let last_input = last
            .flatten()
            .filter(|(last_run, _)| *last_run == run)
            .map(|(_, input)| input);
        if last_input.as_deref() != Some(new_input.as_str()) {
            on_input(last_input.as_deref(), &new_input);
        }
        Some((run, new_input))
    });
}

pub const DEFAULT_RUN_TOML: &str = include_str!("../../defaults/run.toml");

#[derive(Clone, PartialEq, Eq)]
pub enum PaletteStatus {
    Inactive,
    Started,
    Done,
}

#[derive(Clone, Debug)]
pub struct PaletteInput {
    pub input: String,
    pub kind: PaletteKind,
}

impl PaletteInput {
    /// Update the current input in the palette, and the kind of palette it is
    pub fn update_input(&mut self, input: String, kind: PaletteKind) {
        self.kind = kind.get_palette_kind(&input);
        self.input = self.kind.get_input(&input).to_string();
    }
}

/// A request to filter the palette's items for one run and input, answered with the items
/// that match.
pub(crate) struct FilterRequest {
    pub(crate) run_id: u64,
    pub(crate) input: String,
    pub(crate) items: im::Vector<PaletteItem>,
    reply: Box<dyn FnOnce(im::Vector<PaletteItem>) + Send>,
    /// A settle waits while it lives, that is until the answer is given or the request dropped.
    _pending: PendingGuard,
}

impl FilterRequest {
    pub(crate) fn answer(self, items: im::Vector<PaletteItem>) {
        (self.reply)(items);
    }
}

/// Waits for a request and returns the last of those waiting; the others are superseded.
fn receive_batch(receiver: &Receiver<FilterRequest>) -> Result<FilterRequest> {
    let mut request = receiver.recv()?;
    loop {
        match receiver.try_recv() {
            Ok(newer) => request = newer,
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => break,
        }
    }
    Ok(request)
}

/// What the palette's filtering reads and writes.
#[derive(Clone, Copy)]
struct PaletteFilter {
    run_id: ReadSignal<u64>,
    input: ReadSignal<PaletteInput>,
    items: ReadSignal<im::Vector<PaletteItem>>,
    preselect_index: RwSignal<Option<usize>>,
    index: RwSignal<usize>,
    lists: RwSignal<u64>,
}

impl PaletteFilter {
    /// Sends a request to `requests` when the items or the input change. Each answer arrives
    /// as an event and is applied if its run and input still match. A newer request disposes
    /// the previous one's scope, so only the latest request's answer is delivered. Returns the
    /// filtered items.
    fn start(
        self,
        cx: Scope,
        requests: Sender<FilterRequest>,
    ) -> ReadSignal<im::Vector<PaletteItem>> {
        let Self {
            run_id,
            input,
            items,
            preselect_index,
            index,
            lists,
        } = self;
        let (filtered_items, set_filtered_items) =
            cx.create_signal(im::Vector::<PaletteItem>::new());
        let last_run = Rc::new(Cell::new(None));
        let latest: Rc<Cell<Option<Scope>>> = Rc::new(Cell::new(None));
        let pending = PendingWork::current();
        let send = move |run: u64,
                         filter_input: String,
                         items: im::Vector<PaletteItem>,
                         preselect_index: Option<usize>,
                         // Its row can be another as more of the terminals are known.
                         keeps_terminal: bool| {
            if let Some(superseded) = latest.take() {
                superseded.dispose();
            }
            let scope = cx.create_child();
            latest.set(Some(scope));
            let applied_input = filter_input.clone();
            let shown_run = last_run.clone();
            let reply =
                scope.create_sender(move |new_items: im::Vector<PaletteItem>| {
                    if run_id.get_untracked() == run
                        && input.get_untracked().input == applied_input
                    {
                        let is_of_this_run =
                            shown_run.replace(Some(run)) == Some(run);
                        let selected = filtered_items.with_untracked(|items| {
                            items.get(index.get_untracked())?.terminal()
                        });
                        let selected =
                            selected.filter(|_| keeps_terminal && is_of_this_run);
                        let selected = selected.and_then(|selected| {
                            let is_it = |item: &PaletteItem| {
                                item.terminal() == Some(selected)
                            };
                            new_items.iter().position(is_it)
                        });
                        lists.update(|lists| *lists += 1);
                        set_filtered_items.set(new_items);
                        index.set(preselect_index.or(selected).unwrap_or(0));
                    }
                });
            if let Err(err) = requests.send(FilterRequest {
                run_id: run,
                input: filter_input,
                items,
                reply: Box::new(reply),
                _pending: pending.guard("palette filter"),
            }) {
                tracing::error!("{:?}", err);
            }
        };
        {
            let send = send.clone();
            // this effect only monitors items change
            cx.create_effect(move |_| {
                let items = items.get();
                let input = input.get_untracked();
                let run_id = run_id.get_untracked();
                let preselect_index =
                    preselect_index.try_update(|i| i.take()).unwrap();
                send(run_id, input.input, items, preselect_index, true);
            });
        }
        // this effect only monitors input change
        cx.create_effect(move |last_kind| {
            let input = input.get();
            let kind = input.kind;
            if last_kind != Some(kind) {
                return kind;
            }
            let items = items.get_untracked();
            let run_id = run_id.get_untracked();
            send(run_id, input.input, items, None, false);
            kind
        });
        filtered_items
    }
}

#[derive(Clone)]
pub struct PaletteData {
    run_id_counter: Arc<AtomicU64>,
    pub run_id: RwSignal<u64>,
    pub workspace: Arc<LapceWorkspace>,
    pub status: RwSignal<PaletteStatus>,
    runs: PaletteRuns,
    pub index: RwSignal<usize>,
    pub preselect_index: RwSignal<Option<usize>>,
    pub items: RwSignal<im::Vector<PaletteItem>>,
    pub filtered_items: ReadSignal<im::Vector<PaletteItem>>,
    /// How many lists `filtered_items` has held. Two lists can be of the same run and input.
    pub lists: ReadSignal<u64>,
    pub input: RwSignal<PaletteInput>,
    kind: RwSignal<PaletteKind>,
    pub input_editor: EditorData,
    pub preview_editor: EditorData,
    pub has_preview: RwSignal<bool>,
    pub keypress: ReadSignal<KeyPressData>,
    /// Listened on for which entry in the palette has been clicked
    pub clicked_index: RwSignal<Option<usize>>,
    pub executed_commands: Rc<RefCell<HashMap<String, Instant>>>,
    pub executed_run_configs: Rc<RefCell<HashMap<(RunDebugMode, String), Instant>>>,
    pub main_split: MainSplitData,
    pub references: RwSignal<Vec<EditorLocation>>,
    pub source_control: SourceControlData,
    review: ReviewData,
    pub common: Rc<CommonData>,
    left_diff_path: RwSignal<Option<PathBuf>>,
    file_chooser_directory: RwSignal<Option<PathBuf>>,
}

impl std::fmt::Debug for PaletteData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PaletteData").finish()
    }
}

impl PaletteData {
    pub fn new(
        cx: Scope,
        workspace: Arc<LapceWorkspace>,
        main_split: MainSplitData,
        keypress: ReadSignal<KeyPressData>,
        source_control: SourceControlData,
        review: ReviewData,
        common: Rc<CommonData>,
    ) -> Self {
        let status = cx.create_rw_signal(PaletteStatus::Inactive);
        let runs = PaletteRuns {
            count: cx.create_rw_signal(0u64),
            status,
        };
        let items = cx.create_rw_signal(im::Vector::new());
        let preselect_index = cx.create_rw_signal(None);
        let index = cx.create_rw_signal(0);
        let references = cx.create_rw_signal(Vec::new());
        let input = cx.create_rw_signal(PaletteInput {
            input: "".to_string(),
            kind: PaletteKind::File,
        });
        let kind = cx.create_rw_signal(PaletteKind::File);
        let input_editor = main_split.editors.make_local(cx, common.clone());
        let preview_editor = main_split.editors.make_local(cx, common.clone());
        let has_preview = cx.create_rw_signal(false);
        let run_id = cx.create_rw_signal(0);
        let run_id_counter = Arc::new(AtomicU64::new(0));

        let (requests, request_rx) = channel();
        {
            let run_id = run_id_counter.clone();
            std::thread::Builder::new()
                .name("PaletteUpdateProcess".to_owned())
                .spawn(move || {
                    Self::update_process(run_id, request_rx);
                })
                .unwrap();
        }
        let lists = cx.create_rw_signal(0);
        let filtered_items = PaletteFilter {
            run_id: run_id.read_only(),
            input: input.read_only(),
            items: items.read_only(),
            preselect_index,
            index,
            lists,
        }
        .start(cx, requests);

        let clicked_index = cx.create_rw_signal(Option::<usize>::None);
        let left_diff_path = cx.create_rw_signal(None);
        let cached_path = cx.create_rw_signal(None);

        let palette = Self {
            run_id_counter,
            main_split,
            run_id,
            workspace,
            status,
            runs,
            index,
            preselect_index,
            items,
            filtered_items,
            lists: lists.read_only(),
            input_editor,
            preview_editor,
            has_preview,
            input,
            kind,
            keypress,
            clicked_index,
            executed_commands: Rc::new(RefCell::new(HashMap::new())),
            executed_run_configs: Rc::new(RefCell::new(HashMap::new())),
            references,
            source_control,
            review,
            common,
            left_diff_path,
            file_chooser_directory: cached_path,
        };

        {
            let palette = palette.clone();
            let clicked_index = clicked_index.read_only();
            let index = index.write_only();
            cx.create_effect(move |_| {
                if let Some(clicked_index) = clicked_index.get() {
                    index.set(clicked_index);
                    palette.select();
                }
            });
        }

        {
            let palette = palette.clone();
            let doc = palette.input_editor.doc();
            let input = palette.input;
            let preset_kind = palette.kind.read_only();
            watch_input(
                cx,
                palette.runs,
                move || doc.buffer.with(|buffer| buffer.to_string()),
                move |last_input, new_input| {
                    let new_kind = input
                        .try_update(|input| {
                            let kind = input.kind;
                            input.update_input(
                                new_input.to_string(),
                                preset_kind.get_untracked(),
                            );
                            if last_input.is_none() || kind != input.kind {
                                Some(input.kind)
                            } else {
                                None
                            }
                        })
                        .unwrap();
                    if let Some(new_kind) = new_kind {
                        palette.run_inner(new_kind);
                    } else if input
                        .with_untracked(|i| i.kind == PaletteKind::WorkspaceSymbol)
                    {
                        palette.run_inner(PaletteKind::WorkspaceSymbol);
                    }
                },
            );
        }

        {
            let palette = palette.clone();
            cx.create_effect(move |_| {
                let _ = palette.index.get();
                palette.preview();
            });
        }

        {
            let palette = palette.clone();
            cx.create_effect(move |_| {
                let focus = palette.common.focus.get();
                if focus != Focus::Palette
                    && palette.status.get_untracked() != PaletteStatus::Inactive
                {
                    palette.cancel();
                }
            });
        }

        {
            let palette = palette.clone();
            // A proxy can say who is in front in its terminal once the palette is open.
            cx.create_effect(move |_| {
                palette.review.to_send();
                if palette.status.get_untracked() != PaletteStatus::Inactive
                    && palette.input.with_untracked(|it| it.kind)
                        == PaletteKind::SendTo
                {
                    palette.get_terminals();
                }
            });
        }

        palette
    }

    /// Start and focus the palette for the given kind.
    pub fn run(&self, kind: PaletteKind) {
        self.common.focus.set(Focus::Palette);
        self.runs.start();
        let symbol = kind.symbol();
        self.kind.set(kind);
        // Refresh the palette input with only the symbol prefix, losing old content.
        self.input_editor.doc().reload(Rope::from(symbol), true);
        self.input_editor.cursor().update(|cursor| {
            cursor.set_insert(Selection::caret(symbol.len(), cursor.affinity()))
        });
    }

    /// Get the placeholder text to use in the palette input field.
    pub fn placeholder_text(&self) -> Cow<'static, str> {
        Cow::Borrowed(match self.kind.get() {
            PaletteKind::SshHost => {
                "Type [user@]host or select a previously connected workspace below"
            }
            PaletteKind::DiffFiles => {
                if self.left_diff_path.with(Option::is_some) {
                    "Select right file"
                } else {
                    "Seleft left file"
                }
            }
            PaletteKind::SendTo => {
                let count = self.review.to_send().map_or(0, |of| of.count());
                return Cow::Owned(match count {
                    1 => "Send 1 comment to".to_string(),
                    count => format!("Send {count} comments to"),
                });
            }
            _ => "",
        })
    }

    /// Execute the internal behavior of the palette for the given kind. This ignores updating and
    /// focusing the palette input.
    fn run_inner(&self, kind: PaletteKind) {
        self.has_preview.set(false);

        let run_id = self.run_id_counter.fetch_add(1, Ordering::Relaxed) + 1;
        self.run_id.set(run_id);

        match kind {
            PaletteKind::PaletteHelp => self.get_palette_help(),
            PaletteKind::File | PaletteKind::DiffFiles => {
                self.get_files();
            }
            PaletteKind::FileChooser => {
                self.get_files_in_file_chooser_dir();
            }
            PaletteKind::HelpAndFile => self.get_palette_help_and_file(),
            PaletteKind::Line => {
                self.get_lines();
            }
            PaletteKind::Command => {
                self.get_commands();
            }
            PaletteKind::Workspace => {
                self.get_workspaces();
            }
            PaletteKind::Reference => {
                self.get_references();
            }
            PaletteKind::DocumentSymbol => {
                self.get_document_symbols();
            }
            PaletteKind::WorkspaceSymbol => {
                self.get_workspace_symbols();
            }
            PaletteKind::SshHost => {
                self.get_ssh_hosts();
            }
            #[cfg(windows)]
            PaletteKind::WslHost => {
                self.get_wsl_hosts();
            }
            PaletteKind::RunAndDebug => {
                self.get_run_configs();
            }
            PaletteKind::ColorTheme => {
                self.get_color_themes();
            }
            PaletteKind::IconTheme => {
                self.get_icon_themes();
            }
            PaletteKind::Language => {
                self.get_languages();
            }
            PaletteKind::LineEnding => {
                self.get_line_endings();
            }
            PaletteKind::SCMReferences => {
                self.get_scm_references();
            }
            PaletteKind::ReviewBase => self.get_review_bases(),
            PaletteKind::SendTo => self.get_terminals(),
            PaletteKind::TerminalProfile => self.get_terminal_profiles(),
        }
    }

    /// Initialize the palette with a list of the available palette kinds.
    fn get_palette_help(&self) {
        let items = self.get_palette_help_items();
        self.items.set(items);
    }

    fn get_files_in_file_chooser_dir(&self) {
        let input = self.file_chooser_directory.get_untracked();
        let items_set = self.items.write_only();
        let internal_command_sender = self.common.internal_command.clone();
        let file_chooser_directory_writer = self.file_chooser_directory.write_only();
        let send = self.common.scope.create_sender(move |result| match result {
            Ok(ProxyResponse::ReadDirResponse { items, dir }) => {
                let mut palette_items = Vec::new();
                let main_path = dir.path.clone();
                palette_items.push(PaletteItem {
                    content: PaletteItemContent::ConfirmFileChooserEntry {
                        full_path: main_path.clone(),
                    },
                    filter_text: main_path
                        .file_name()
                        .unwrap_or(&OsString::from("/"))
                        .to_str()
                        .unwrap()
                        .to_string(),
                    score: 0,
                    indices: vec![],
                });
                if let Some(parent) = main_path.parent() {
                    palette_items.push(PaletteItem {
                        content: PaletteItemContent::FileChooserEntry {
                            path: parent.to_path_buf(),
                            full_path: parent.to_path_buf(),
                            is_dir: true,
                        },
                        filter_text: "..".to_string(),
                        score: 0,
                        indices: vec![],
                    });
                }
                for item in items {
                    palette_items.push(PaletteItem {
                        content: PaletteItemContent::FileChooserEntry {
                            path: item.path.clone(),
                            full_path: item.path.clone(),
                            is_dir: item.is_dir,
                        },
                        filter_text: item
                            .path
                            .file_name()
                            .unwrap()
                            .to_str()
                            .unwrap()
                            .to_string(),
                        score: 0,
                        indices: vec![],
                    });
                }
                // let item_len = palette_items.len();
                items_set.set(palette_items.into());
            }
            _ => {
                internal_command_sender.send(InternalCommand::ShowAlert {
                    title: format!("Error loading files."),
                    msg: format!("Could not load file picker."),
                    is_warning: true,
                    buttons: Vec::new(),
                });
                file_chooser_directory_writer.set(None);
            }
        });
        let input = match input {
            None => PathRequest::Home,
            Some(path) => PathRequest::Path(path),
        };
        self.common.proxy.read_dir(input, send);
    }

    fn get_palette_help_items(&self) -> Vector<PaletteItem> {
        PaletteKind::iter()
            .filter_map(|kind| {
                // Don't include PaletteHelp as the user is already here.
                (kind != PaletteKind::PaletteHelp)
                    .then(|| {
                        let symbol = kind.symbol();

                        // Only include palette kinds accessible by typing a prefix into the
                        // palette.
                        (kind == PaletteKind::File || !symbol.is_empty())
                            .then_some(kind)
                    })
                    .flatten()
            })
            .filter_map(|kind| kind.command().map(|cmd| (kind, cmd)))
            .map(|(kind, cmd)| {
                let description = kind.symbol().to_string()
                    + " "
                    + cmd.get_message().unwrap_or("");

                PaletteItem {
                    content: PaletteItemContent::PaletteHelp { cmd },
                    filter_text: description,
                    score: 0,
                    indices: vec![],
                }
            })
            .collect()
    }

    fn get_palette_help_and_file(&self) {
        let help_items: Vector<PaletteItem> = self.get_palette_help_items();
        self.get_files_and_prepend(Some(help_items));
    }

    // get the files in the current workspace
    // and prepend items if prepend is some
    // e.g. help_and_file
    fn get_files_and_prepend(&self, prepend: Option<im::Vector<PaletteItem>>) {
        let workspace = self.workspace.clone();
        let set_items = self.items.write_only();
        let current_run_id = self.run_id.read_only();
        let run_id = current_run_id.get_untracked();
        let send = self.common.scope.create_sender(move |items: Vec<PathBuf>| {
            if current_run_id.get_untracked() != run_id {
                return;
            }
            let items = items
                .into_iter()
                .map(|full_path| {
                    // Strip the workspace prefix off the path, to avoid clutter
                    let path = if let Some(workspace_path) = workspace.path.as_ref()
                    {
                        full_path
                            .strip_prefix(workspace_path)
                            .unwrap_or(&full_path)
                            .to_path_buf()
                    } else {
                        full_path.clone()
                    };
                    let filter_text = path.to_string_lossy().into_owned();
                    PaletteItem {
                        content: PaletteItemContent::File { path, full_path },
                        filter_text,
                        score: 0,
                        indices: Vec::new(),
                    }
                })
                .collect::<im::Vector<_>>();
            let mut new_items = im::Vector::new();
            if let Some(prepend) = prepend {
                new_items.append(prepend);
            }
            new_items.append(items);
            set_items.set(new_items);
        });
        self.common.proxy.get_files(move |result| {
            if let Ok(ProxyResponse::GetFilesResponse { items }) = result {
                send(items);
            }
        });
    }

    /// Initialize the palette with the files in the current workspace.
    fn get_files(&self) {
        self.get_files_and_prepend(None);
    }

    /// Initialize the palette with the lines in the current document.
    fn get_lines(&self) {
        let editor = self.main_split.active_editor.get_untracked();
        let doc = match editor {
            Some(editor) => editor.file_doc(),
            None => {
                return;
            }
        };

        let buffer = doc.buffer.get_untracked();
        let last_line_number = buffer.last_line() + 1;
        let last_line_number_len = last_line_number.to_string().len();
        let items = buffer
            .text()
            .lines(0..buffer.len())
            .enumerate()
            .map(|(i, l)| {
                let line_number = i + 1;
                let text = format!(
                    "{}{} {}",
                    line_number,
                    vec![" "; last_line_number_len - line_number.to_string().len()]
                        .join(""),
                    l
                );
                PaletteItem {
                    content: PaletteItemContent::Line {
                        line: i,
                        content: text.clone(),
                    },
                    filter_text: text,
                    score: 0,
                    indices: vec![],
                }
            })
            .collect();
        self.items.set(items);
    }

    fn get_commands(&self) {
        const EXCLUDED_ITEMS: &[&str] = &["palette.command"];

        let items = self.keypress.with_untracked(|keypress| {
            // Get all the commands we've executed, and sort them by how recently they were
            // executed. Ignore commands without descriptions.
            let mut items: im::Vector<PaletteItem> = self
                .executed_commands
                .borrow()
                .iter()
                .sorted_by_key(|(_, i)| *i)
                .rev()
                .filter_map(|(key, _)| {
                    keypress.commands.get(key).and_then(|c| {
                        c.kind.desc().as_ref().map(|m| PaletteItem {
                            content: PaletteItemContent::Command { cmd: c.clone() },
                            filter_text: m.to_string(),
                            score: 0,
                            indices: vec![],
                        })
                    })
                })
                .collect();
            // Add all the rest of the commands, ignoring palette commands (because we're in it)
            // and commands that are sorted earlier due to being executed.
            items.extend(keypress.commands.iter().filter_map(|(_, c)| {
                if EXCLUDED_ITEMS.contains(&c.kind.str()) {
                    return None;
                }

                if self.executed_commands.borrow().contains_key(c.kind.str()) {
                    return None;
                }

                c.kind.desc().as_ref().map(|m| PaletteItem {
                    content: PaletteItemContent::Command { cmd: c.clone() },
                    filter_text: m.to_string(),
                    score: 0,
                    indices: vec![],
                })
            }));

            items
        });

        self.items.set(items);
    }

    /// Initialize the palette with all the available workspaces, local and remote.
    fn get_workspaces(&self) {
        let db = LapceDb::global();
        let workspaces = db.recent_workspaces().unwrap_or_default();

        let items = workspaces
            .into_iter()
            .filter_map(|w| {
                let text = w.path.as_ref()?.to_str()?.to_string();
                let filter_text = match &w.kind {
                    LapceWorkspaceType::Local => text,
                    LapceWorkspaceType::RemoteSSH(remote) => {
                        format!("[{remote}] {text}")
                    }
                    #[cfg(windows)]
                    LapceWorkspaceType::RemoteWSL(remote) => {
                        format!("[{remote}] {text}")
                    }
                };
                Some(PaletteItem {
                    content: PaletteItemContent::Workspace { workspace: w },
                    filter_text,
                    score: 0,
                    indices: vec![],
                })
            })
            .collect();

        self.items.set(items);
    }

    /// Initialize the list of references in the file, from the current editor location.
    fn get_references(&self) {
        let items = self
            .references
            .get_untracked()
            .into_iter()
            .map(|l| {
                let full_path = l.path.clone();
                let mut path = l.path.clone();
                if let Some(workspace_path) = self.workspace.path.as_ref() {
                    path = path
                        .strip_prefix(workspace_path)
                        .unwrap_or(&full_path)
                        .to_path_buf();
                }
                let filter_text = path.to_str().unwrap_or("").to_string();
                PaletteItem {
                    content: PaletteItemContent::Reference { path, location: l },
                    filter_text,
                    score: 0,
                    indices: vec![],
                }
            })
            .collect();

        self.items.set(items);
    }

    fn get_document_symbols(&self) {
        let editor = self.main_split.active_editor.get_untracked();
        let doc = match editor {
            Some(editor) => editor.file_doc(),
            None => {
                self.items.update(|items| items.clear());
                return;
            }
        };
        let path = doc
            .content
            .with_untracked(|content| content.path().cloned());
        let path = match path {
            Some(path) => path,
            None => {
                self.items.update(|items| items.clear());
                return;
            }
        };

        let set_items = self.items.write_only();
        let send = self.common.scope.create_sender(move |result| {
            if let Ok(ProxyResponse::GetDocumentSymbols { resp }) = result {
                let items = Self::format_document_symbol_resp(resp);
                set_items.set(items);
            } else {
                set_items.update(|items| items.clear());
            }
        });

        self.common.proxy.get_document_symbols(path, move |result| {
            send(result);
        });
    }

    fn format_document_symbol_resp(
        resp: DocumentSymbolResponse,
    ) -> im::Vector<PaletteItem> {
        match resp {
            DocumentSymbolResponse::Flat(symbols) => symbols
                .iter()
                .map(|s| {
                    let name = s.name.replace('\n', "↵");
                    let mut filter_text = name.clone();
                    if let Some(container_name) = s.container_name.as_ref() {
                        filter_text += container_name;
                    }
                    PaletteItem {
                        content: PaletteItemContent::DocumentSymbol {
                            kind: s.kind,
                            name,
                            range: s.location.range,
                            container_name: s.container_name.clone(),
                        },
                        filter_text,
                        score: 0,
                        indices: Vec::new(),
                    }
                })
                .collect(),
            DocumentSymbolResponse::Nested(symbols) => {
                let mut items = im::Vector::new();
                for s in symbols {
                    Self::format_document_symbol(&mut items, None, s)
                }
                items
            }
        }
    }

    fn format_document_symbol(
        items: &mut im::Vector<PaletteItem>,
        parent: Option<String>,
        s: DocumentSymbol,
    ) {
        let name = s.name.replace('\n', "↵");
        items.push_back(PaletteItem {
            content: PaletteItemContent::DocumentSymbol {
                kind: s.kind,
                name: name.clone(),
                range: s.range,
                container_name: parent,
            },
            filter_text: name.clone(),
            score: 0,
            indices: Vec::new(),
        });
        if let Some(children) = s.children {
            let parent = Some(name);
            for child in children {
                Self::format_document_symbol(items, parent.clone(), child);
            }
        }
    }

    fn get_workspace_symbols(&self) {
        let input = self.input.get_untracked().input;

        let set_items = self.items.write_only();
        let send = self.common.scope.create_sender(move |result| {
            if let Ok(ProxyResponse::GetWorkspaceSymbols { symbols }) = result {
                let items: im::Vector<PaletteItem> = symbols
                    .iter()
                    .map(|s| {
                        // TODO: Should we be using filter text?
                        let mut filter_text = s.name.clone();
                        if let Some(container_name) = s.container_name.as_ref() {
                            filter_text += container_name;
                        }
                        PaletteItem {
                            content: PaletteItemContent::WorkspaceSymbol {
                                kind: s.kind,
                                name: s.name.clone(),
                                location: EditorLocation {
                                    path: path_from_url(&s.location.uri),
                                    position: Some(EditorPosition::Position(
                                        s.location.range.start,
                                    )),
                                    scroll_offset: None,
                                    ignore_unconfirmed: false,
                                    same_editor_tab: false,
                                },
                                container_name: s.container_name.clone(),
                            },
                            filter_text,
                            score: 0,
                            indices: Vec::new(),
                        }
                    })
                    .collect();
                set_items.set(items);
            } else {
                set_items.update(|items| items.clear());
            }
        });

        self.common
            .proxy
            .get_workspace_symbols(input, move |result| {
                send(result);
            });
    }

    fn get_ssh_hosts(&self) {
        let db = LapceDb::global();
        let workspaces = db.recent_workspaces().unwrap_or_default();
        let mut hosts = HashSet::new();
        for workspace in workspaces.iter() {
            if let LapceWorkspaceType::RemoteSSH(host) = &workspace.kind
                && host.validate().is_ok()
            {
                hosts.insert(host.clone());
            }
        }

        let items = hosts
            .iter()
            .map(|host| PaletteItem {
                content: PaletteItemContent::SshHost { host: host.clone() },
                filter_text: host.to_string(),
                score: 0,
                indices: vec![],
            })
            .collect();
        self.items.set(items);
    }

    #[cfg(windows)]
    fn get_wsl_hosts(&self) {
        use std::{os::windows::process::CommandExt, process};

        use lapce_core::process::Start as _;

        let cmd = process::Command::new("wsl")
            .creation_flags(0x08000000) // CREATE_NO_WINDOW
            .arg("-l")
            .arg("-v")
            .stdout(process::Stdio::piped())
            .start_for_output();

        let distros = if let Ok(proc) = cmd {
            let distros = String::from_utf16(bytemuck::cast_slice(&proc.stdout))
                .unwrap_or_default()
                .lines()
                .skip(1)
                .filter_map(|line| {
                    let line = line.trim_start();
                    // let default = line.starts_with('*');
                    let name = line
                        .trim_start_matches('*')
                        .trim_start()
                        .split(' ')
                        .next()?;
                    Some(name.to_string())
                })
                .collect();

            distros
        } else {
            vec![]
        };

        let db = LapceDb::global();
        let workspaces = db.recent_workspaces().unwrap_or_default();
        let mut hosts = HashSet::new();
        for distro in distros {
            hosts.insert(distro);
        }

        for workspace in workspaces.iter() {
            if let LapceWorkspaceType::RemoteWSL(host) = &workspace.kind {
                hosts.insert(host.host.clone());
            }
        }

        let items = hosts
            .iter()
            .map(|host| PaletteItem {
                content: PaletteItemContent::WslHost {
                    host: crate::workspace::WslHost { host: host.clone() },
                },
                filter_text: host.to_string(),
                score: 0,
                indices: vec![],
            })
            .collect();
        self.items.set(items);
    }

    fn set_run_configs(&self, content: String) {
        let configs: Option<RunDebugConfigs> = toml::from_str(&content).ok();
        if configs.is_none() {
            if let Some(path) = self.workspace.path.as_ref() {
                let path = path.join(".lapce").join("run.toml");
                self.common
                    .internal_command
                    .send(InternalCommand::OpenFile { path });
            }
        }

        let executed_run_configs = self.executed_run_configs.borrow();
        let mut items = Vec::new();
        if let Some(configs) = configs.as_ref() {
            for config in &configs.configs {
                items.push((
                    executed_run_configs
                        .get(&(RunDebugMode::Run, config.name.clone())),
                    PaletteItem {
                        content: PaletteItemContent::RunAndDebug {
                            mode: RunDebugMode::Run,
                            config: config.clone(),
                        },
                        filter_text: format!(
                            "Run {} {} {}",
                            config.name,
                            config.program,
                            config.args.clone().unwrap_or_default().join(" ")
                        ),
                        score: 0,
                        indices: vec![],
                    },
                ));
                if config.ty.is_some() {
                    items.push((
                        executed_run_configs
                            .get(&(RunDebugMode::Debug, config.name.clone())),
                        PaletteItem {
                            content: PaletteItemContent::RunAndDebug {
                                mode: RunDebugMode::Debug,
                                config: config.clone(),
                            },
                            filter_text: format!(
                                "Debug {} {} {}",
                                config.name,
                                config.program,
                                config.args.clone().unwrap_or_default().join(" ")
                            ),
                            score: 0,
                            indices: vec![],
                        },
                    ));
                }
            }
        }

        items.sort_by_key(|(executed, _item)| std::cmp::Reverse(executed.copied()));
        self.items
            .set(items.into_iter().map(|(_, item)| item).collect());
    }

    fn get_run_configs(&self) {
        if let Some(workspace) = self.common.workspace.path.as_deref() {
            let run_toml = workspace.join(".lapce").join("run.toml");
            let (doc, new_doc) = self.main_split.get_doc(run_toml.clone(), None);
            let palette = self.clone();
            let run_id = self.run_id.get_untracked();
            doc.clone().when_loaded(self.common.scope, move || {
                let content = doc.buffer.with_untracked(|b| b.to_string());
                let is_reviewing = palette.common.is_reviewing_untracked();
                if new_doc && content.is_empty() && !is_reviewing {
                    doc.reload(Rope::from(DEFAULT_RUN_TOML), false);
                }
                if palette.run_id.get_untracked() == run_id {
                    palette.set_run_configs(content);
                }
            });
        }
    }

    fn get_color_themes(&self) {
        let config = self.common.config.get_untracked();
        let items = config
            .color_theme_list()
            .iter()
            .map(|name| PaletteItem {
                content: PaletteItemContent::ColorTheme { name: name.clone() },
                filter_text: name.clone(),
                score: 0,
                indices: Vec::new(),
            })
            .collect();
        self.preselect_matching(
            &items,
            &self.common.config.get_untracked().color_theme.name,
        );
        self.items.set(items);
    }

    fn get_icon_themes(&self) {
        let config = self.common.config.get_untracked();
        let items = config
            .icon_theme_list()
            .iter()
            .map(|name| PaletteItem {
                content: PaletteItemContent::IconTheme { name: name.clone() },
                filter_text: name.clone(),
                score: 0,
                indices: Vec::new(),
            })
            .collect();
        self.preselect_matching(
            &items,
            &self.common.config.get_untracked().icon_theme.name,
        );
        self.items.set(items);
    }

    fn get_languages(&self) {
        let langs = LapceLanguage::languages();
        let items = langs
            .iter()
            .map(|lang| PaletteItem {
                content: PaletteItemContent::Language {
                    name: lang.to_string(),
                },
                filter_text: lang.to_string(),
                score: 0,
                indices: Vec::new(),
            })
            .collect();
        if let Some(editor) = self.main_split.active_editor.get_untracked() {
            let doc = editor.file_doc();
            let language =
                doc.syntax().with_untracked(|syntax| syntax.language.name());
            self.preselect_matching(&items, language);
        }
        self.items.set(items);
    }

    fn get_line_endings(&self) {
        let items = [LineEnding::Lf, LineEnding::CrLf]
            .iter()
            .map(|l| PaletteItem {
                content: PaletteItemContent::LineEnding { kind: *l },
                filter_text: l.as_str().to_string(),
                score: 0,
                indices: Vec::new(),
            })
            .collect();
        if let Some(editor) = self.main_split.active_editor.get_untracked() {
            let doc = editor.file_doc();
            let line_ending = doc.line_ending();
            self.preselect_matching(&items, line_ending.as_str());
        }
        self.items.set(items);
    }

    fn get_scm_references(&self) {
        let branches = self.source_control.branches.get_untracked();
        let tags = self.source_control.tags.get_untracked();
        let mut items: im::Vector<PaletteItem> = im::Vector::new();
        for refs in branches.into_iter() {
            items.push_back(PaletteItem {
                content: PaletteItemContent::SCMReference {
                    name: refs.to_owned(),
                },
                filter_text: refs.to_owned(),
                score: 0,
                indices: Vec::new(),
            });
        }
        for refs in tags.into_iter() {
            items.push_back(PaletteItem {
                content: PaletteItemContent::SCMReference {
                    name: refs.to_owned(),
                },
                filter_text: refs.to_owned(),
                score: 0,
                indices: Vec::new(),
            });
        }
        self.items.set(items);
    }

    fn get_terminals(&self) {
        let to_send = Effect::untrack(|| self.review.to_send());
        let terminals = to_send.map(|of| of.terminals());
        let item = |terminal: Terminal| PaletteItem {
            filter_text: format!("{} {}", terminal.name(), terminal.hint()),
            content: PaletteItemContent::SendTo { terminal },
            score: 0,
            indices: Vec::new(),
        };
        self.items
            .set(terminals.into_iter().flatten().map(item).collect());
    }

    fn get_review_bases(&self) {
        let item = |base, name: &str, kind| PaletteItem {
            content: PaletteItemContent::ReviewBase {
                base,
                kind,
                automatic: None,
            },
            filter_text: name.to_string(),
            score: 0,
            indices: Vec::new(),
        };
        let head = ReviewBase::Named(UNCOMMITTED.to_string());
        let first = [
            item(ReviewBase::Automatic, "Automatic", None),
            item(head, "Uncommitted changes", None),
        ];
        let choice = self.review.choice_untracked();
        let palette = self.clone();
        let run_id = self.run_id.get_untracked();
        let send = self.common.scope.create_sender(move |result| {
            if palette.run_id.get_untracked() != run_id
                || palette.status.get_untracked() == PaletteStatus::Inactive
            {
                return;
            }
            let (references, on) = match result {
                Ok(ProxyResponse::GitReferences {
                    references,
                    automatic,
                }) => (references, automatic),
                _ => (Vec::new(), None),
            };
            let mut first = first.clone();
            if let PaletteItemContent::ReviewBase { automatic, .. } =
                &mut first[0].content
            {
                *automatic = on;
            }
            let references = references.into_iter().map(|reference| {
                let base = ReviewBase::Named(reference.name);
                item(base, &reference.short, Some(reference.kind))
            });
            let items: im::Vector<_> =
                first.into_iter().chain(references).collect();
            // Of what is left once something is typed the first is the best.
            if palette.input.with_untracked(|input| input.input.is_empty()) {
                let is_choice = |item: &PaletteItem| {
                    matches!(&item.content, PaletteItemContent::ReviewBase { base, .. }
                        if *base == choice)
                };
                palette.preselect_index.set(items.iter().position(is_choice));
            }
            palette.items.set(items);
        });
        self.common.proxy.git_references(send);
    }

    fn get_terminal_profiles(&self) {
        let profiles = self.common.config.get().terminal.profiles.clone();
        let mut items: im::Vector<PaletteItem> = im::Vector::new();

        for (name, profile) in profiles.into_iter() {
            let uri = match lsp_types::Url::parse(&format!(
                "file://{}",
                profile.workdir.unwrap_or_default().display()
            )) {
                Ok(v) => Some(v),
                Err(e) => {
                    error!("Failed to parse uri: {e}");
                    None
                }
            };

            items.push_back(PaletteItem {
                content: PaletteItemContent::TerminalProfile {
                    name: name.to_owned(),
                    profile: lapce_rpc::terminal::TerminalProfile {
                        name: name.to_owned(),
                        command: profile.command,
                        arguments: profile.arguments,
                        workdir: uri,
                        environment: profile.environment,
                    },
                },
                filter_text: name.to_owned(),
                score: 0,
                indices: Vec::new(),
            });
        }

        self.items.set(items);
    }

    fn preselect_matching(&self, items: &im::Vector<PaletteItem>, matching: &str) {
        let Some((idx, _)) = items
            .iter()
            .find_position(|item| item.filter_text == matching)
        else {
            return;
        };

        self.preselect_index.set(Some(idx));
    }

    fn select(&self) {
        let index = self.index.get_untracked();
        let items = self.filtered_items.get_untracked();
        if items.get(index).is_some_and(PaletteItem::is_out) {
            return;
        }
        if items.get(index).is_some_and(|item| !self.is_enabled(item)) {
            self.common
                .internal_command
                .send(InternalCommand::RefuseEdit);
            return;
        }
        if self.common.focus.get_untracked() == Focus::Palette {
            self.common.focus.set(Focus::Workbench);
        }
        self.close();
        if let Some(item) = items.get(index) {
            match &item.content {
                PaletteItemContent::PaletteHelp { cmd } => {
                    let cmd = LapceCommand {
                        kind: CommandKind::Workbench(cmd.clone()),
                        data: None,
                    };

                    self.common.lapce_command.send(cmd);
                }
                PaletteItemContent::File { full_path, .. } => {
                    if self.kind.get_untracked() == PaletteKind::DiffFiles {
                        if let Some(left_path) =
                            self.left_diff_path.try_update(Option::take).flatten()
                        {
                            self.common.internal_command.send(
                                InternalCommand::OpenDiffFiles {
                                    left_path,
                                    right_path: full_path.clone(),
                                },
                            );
                        } else {
                            self.left_diff_path.set(Some(full_path.clone()));
                            self.run(PaletteKind::DiffFiles);
                        }
                    } else {
                        self.common.internal_command.send(
                            InternalCommand::OpenFile {
                                path: full_path.clone(),
                            },
                        );
                    }
                }
                PaletteItemContent::FileChooserEntry {
                    full_path, is_dir, ..
                } => {
                    if *is_dir {
                        self.file_chooser_directory.set(Some(full_path.clone()));
                        self.run(PaletteKind::FileChooser);
                    } else {
                        self.common.internal_command.send(
                            InternalCommand::OpenFile {
                                path: full_path.clone(),
                            },
                        );
                    }
                }
                PaletteItemContent::ConfirmFileChooserEntry {
                    full_path, ..
                } => {
                    let kind = self.workspace.kind.clone();
                    let workspace = LapceWorkspace {
                        kind,
                        path: Some(full_path.clone()),
                        last_open: std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap()
                            .as_secs(),
                    };
                    self.common
                        .window_common
                        .window_command
                        .send(WindowCommand::SetWorkspace { workspace });
                }
                PaletteItemContent::Line { line, .. } => {
                    let editor = self.main_split.active_editor.get_untracked();
                    let Some(editor) = editor else {
                        return;
                    };
                    let path = editor
                        .file_doc()
                        .content
                        .with_untracked(|content| content.path().cloned());
                    // The old side of a difference has none.
                    let Some(path) = path else {
                        let position = EditorPosition::Line(*line);
                        editor.go_to_position(position, None, None);
                        return;
                    };
                    self.common.internal_command.send(
                        InternalCommand::JumpToLocation {
                            location: EditorLocation {
                                path,
                                position: Some(EditorPosition::Line(*line)),
                                scroll_offset: None,
                                ignore_unconfirmed: false,
                                same_editor_tab: false,
                            },
                        },
                    );
                }
                PaletteItemContent::Command { cmd } => {
                    self.common.lapce_command.send(cmd.clone());
                }
                PaletteItemContent::Workspace { workspace } => {
                    if let LapceWorkspaceType::RemoteSSH(host) = &workspace.kind
                        && let Err(err) = host.validate()
                    {
                        self.common.internal_command.send(
                            InternalCommand::ShowAlert {
                                title: "Invalid SSH host".to_string(),
                                msg: err.to_string(),
                                buttons: Vec::new(),
                            },
                        );
                        return;
                    }
                    self.common.window_common.window_command.send(
                        WindowCommand::SetWorkspace {
                            workspace: workspace.clone(),
                        },
                    );
                }
                PaletteItemContent::Reference { location, .. } => {
                    self.common.internal_command.send(
                        InternalCommand::JumpToLocation {
                            location: location.clone(),
                        },
                    );
                }
                PaletteItemContent::SshHost { host } => {
                    if let Err(err) = host.validate() {
                        self.common.internal_command.send(
                            InternalCommand::ShowAlert {
                                title: "Invalid SSH host".to_string(),
                                msg: err.to_string(),
                                buttons: Vec::new(),
                            },
                        );
                        return;
                    }
                    self.common.window_common.window_command.send(
                        WindowCommand::SetWorkspace {
                            workspace: LapceWorkspace {
                                kind: LapceWorkspaceType::RemoteSSH(host.clone()),
                                path: None,
                                last_open: 0,
                            },
                        },
                    );
                }
                #[cfg(windows)]
                PaletteItemContent::WslHost { host } => {
                    self.common.window_common.window_command.send(
                        WindowCommand::SetWorkspace {
                            workspace: LapceWorkspace {
                                kind: LapceWorkspaceType::RemoteWSL(host.clone()),
                                path: None,
                                last_open: 0,
                            },
                        },
                    );
                }
                PaletteItemContent::DocumentSymbol { range, .. } => {
                    let editor = self.main_split.active_editor.get_untracked();
                    let doc = match editor {
                        Some(editor) => editor.file_doc(),
                        None => {
                            return;
                        }
                    };
                    let path = doc
                        .content
                        .with_untracked(|content| content.path().cloned());
                    let path = match path {
                        Some(path) => path,
                        None => return,
                    };
                    self.common.internal_command.send(
                        InternalCommand::JumpToLocation {
                            location: EditorLocation {
                                path,
                                position: Some(EditorPosition::Position(
                                    range.start,
                                )),
                                scroll_offset: None,
                                ignore_unconfirmed: false,
                                same_editor_tab: false,
                            },
                        },
                    );
                }
                PaletteItemContent::WorkspaceSymbol { location, .. } => {
                    self.common.internal_command.send(
                        InternalCommand::JumpToLocation {
                            location: location.clone(),
                        },
                    );
                }
                PaletteItemContent::RunAndDebug { mode, config } => {
                    self.common.internal_command.send(
                        InternalCommand::RunAndDebug {
                            mode: *mode,
                            config: config.clone(),
                        },
                    );
                }
                PaletteItemContent::ColorTheme { name } => self
                    .common
                    .internal_command
                    .send(InternalCommand::SetColorTheme {
                        name: name.clone(),
                        save: true,
                    }),
                PaletteItemContent::IconTheme { name } => self
                    .common
                    .internal_command
                    .send(InternalCommand::SetIconTheme {
                        name: name.clone(),
                        save: true,
                    }),
                PaletteItemContent::Language { name } => {
                    let editor = self.main_split.active_editor.get_untracked();
                    let doc = match editor {
                        Some(editor) => editor.file_doc(),
                        None => {
                            return;
                        }
                    };
                    if name.is_empty() || name.to_lowercase().eq("plain text") {
                        doc.set_syntax(Syntax::plaintext())
                    } else {
                        let lang = match LapceLanguage::from_name(name) {
                            Some(v) => v,
                            None => return,
                        };
                        doc.set_language(lang);
                    }
                    doc.parse_anew();
                }
                PaletteItemContent::LineEnding { kind } => {
                    if self.common.is_reviewing_untracked() {
                        let internal_command = self.common.internal_command;
                        internal_command.send(InternalCommand::RefuseEdit);
                        return;
                    }
                    let Some(editor) = self.main_split.active_editor.get_untracked()
                    else {
                        return;
                    };
                    let doc = editor.file_doc();

                    doc.buffer.update(|buffer| {
                        buffer.set_line_ending(*kind);
                    });
                }
                PaletteItemContent::SCMReference { name } => {
                    self.common
                        .lapce_command
                        .send(crate::command::LapceCommand {
                        kind: CommandKind::Workbench(
                            crate::command::LapceWorkbenchCommand::CheckoutReference,
                        ),
                        data: Some(serde_json::json!(name.to_owned())),
                    });
                }
                PaletteItemContent::SendTo { terminal } => {
                    self.review.send_to(terminal);
                }
                PaletteItemContent::ReviewBase { base, .. } => self
                    .common
                    .internal_command
                    .send(InternalCommand::SetReviewBase { base: base.clone() }),
                PaletteItemContent::TerminalProfile { name: _, profile } => self
                    .common
                    .internal_command
                    .send(InternalCommand::NewTerminal {
                        profile: Some(profile.to_owned()),
                    }),
            }
        } else if self.kind.get_untracked() == PaletteKind::SshHost {
            let input = self.input.with_untracked(|input| input.input.clone());
            match SshHost::parse(&input) {
                Ok(ssh) => {
                    self.common.window_common.window_command.send(
                        WindowCommand::SetWorkspace {
                            workspace: LapceWorkspace {
                                kind: LapceWorkspaceType::RemoteSSH(ssh),
                                path: None,
                                last_open: 0,
                            },
                        },
                    );
                }
                Err(err) => {
                    self.common
                        .internal_command
                        .send(InternalCommand::ShowAlert {
                            title: "Invalid SSH host".to_string(),
                            msg: err.to_string(),
                            buttons: Vec::new(),
                        });
                }
            }
        }
    }

    /// Update the preview for the currently active palette item, if it has one.
    fn preview(&self) {
        if self.status.get_untracked() == PaletteStatus::Inactive {
            return;
        }

        let index = self.index.get_untracked();
        let items = self.filtered_items.get_untracked();
        if let Some(item) = items.get(index) {
            match &item.content {
                PaletteItemContent::PaletteHelp { .. } => {}
                PaletteItemContent::File { .. } => {}
                PaletteItemContent::FileChooserEntry { .. } => {}
                PaletteItemContent::ConfirmFileChooserEntry { .. } => {}
                PaletteItemContent::Line { line, .. } => {
                    self.has_preview.set(true);
                    let editor = self.main_split.active_editor.get_untracked();
                    let doc = match editor {
                        Some(editor) => editor.file_doc(),
                        None => {
                            return;
                        }
                    };
                    let path = doc
                        .content
                        .with_untracked(|content| content.path().cloned());
                    self.preview_editor.update_doc(doc);
                    // The old side of a difference has none.
                    let Some(path) = path else {
                        let position = EditorPosition::Line(*line);
                        self.preview_editor.go_to_position(position, None, None);
                        return;
                    };
                    self.preview_editor.go_to_location(
                        EditorLocation {
                            path,
                            position: Some(EditorPosition::Line(*line)),
                            scroll_offset: None,
                            ignore_unconfirmed: false,
                            same_editor_tab: false,
                        },
                        None,
                    );
                }
                PaletteItemContent::Command { .. } => {}
                PaletteItemContent::Workspace { .. } => {}
                PaletteItemContent::RunAndDebug { .. } => {}
                PaletteItemContent::SshHost { .. } => {}
                #[cfg(windows)]
                PaletteItemContent::WslHost { .. } => {}
                PaletteItemContent::Language { .. } => {}
                PaletteItemContent::LineEnding { .. } => {}
                PaletteItemContent::Reference { location, .. } => {
                    self.has_preview.set(true);
                    let (doc, _) =
                        self.main_split.get_doc(location.path.clone(), None);
                    self.preview_editor.update_doc(doc);
                    self.preview_editor.go_to_location(location.clone(), None);
                }
                PaletteItemContent::DocumentSymbol { range, .. } => {
                    self.has_preview.set(true);
                    let editor = self.main_split.active_editor.get_untracked();
                    let doc = match editor {
                        Some(editor) => editor.file_doc(),
                        None => {
                            return;
                        }
                    };
                    let path = doc
                        .content
                        .with_untracked(|content| content.path().cloned());
                    let path = match path {
                        Some(path) => path,
                        None => return,
                    };
                    self.preview_editor.update_doc(doc);
                    self.preview_editor.go_to_location(
                        EditorLocation {
                            path,
                            position: Some(EditorPosition::Position(range.start)),
                            scroll_offset: None,
                            ignore_unconfirmed: false,
                            same_editor_tab: false,
                        },
                        None,
                    );
                }
                PaletteItemContent::WorkspaceSymbol { location, .. } => {
                    self.has_preview.set(true);
                    let (doc, _) =
                        self.main_split.get_doc(location.path.clone(), None);
                    self.preview_editor.update_doc(doc);
                    self.preview_editor.go_to_location(location.clone(), None);
                }
                PaletteItemContent::ColorTheme { name } => self
                    .common
                    .internal_command
                    .send(InternalCommand::SetColorTheme {
                        name: name.clone(),
                        save: false,
                    }),
                PaletteItemContent::IconTheme { name } => self
                    .common
                    .internal_command
                    .send(InternalCommand::SetIconTheme {
                        name: name.clone(),
                        save: false,
                    }),
                PaletteItemContent::SCMReference { .. } => {}
                PaletteItemContent::ReviewBase { .. }
                | PaletteItemContent::SendTo { .. } => {}
                PaletteItemContent::TerminalProfile { .. } => {}
            }
        }
    }

    /// Cancel the palette, doing cleanup specific to the palette kind.
    fn cancel(&self) {
        if let PaletteKind::ColorTheme | PaletteKind::IconTheme =
            self.kind.get_untracked()
        {
            // TODO(minor): We don't really need to reload the *entire config* here!
            self.common
                .internal_command
                .send(InternalCommand::ReloadConfig);
        }

        self.left_diff_path.set(None);
        self.close();
    }

    /// Close the palette. floem returns focus to what had it before the palette.
    fn close(&self) {
        self.runs.stop();
        self.has_preview.set(false);
        self.items.update(|items| items.clear());
        self.input_editor.doc().reload(Rope::from(""), true);
        self.input_editor.cursor().update(|cursor| {
            cursor.set_insert(Selection::caret(0, cursor.affinity()))
        });
    }

    /// Move to the next entry in the palette list, wrapping around if needed.
    fn next(&self) {
        self.go_on(Movement::Down);
    }

    /// Whether `item` can be chosen. A new file has no use while review is on.
    pub fn is_enabled(&self, item: &PaletteItem) -> bool {
        let is_new_file = matches!(
            &item.content,
            PaletteItemContent::Command {
                cmd: LapceCommand {
                    kind: CommandKind::Workbench(LapceWorkbenchCommand::NewFile),
                    ..
                }
            }
        );
        !item.is_out() && (!is_new_file || !self.common.is_reviewing())
    }

    /// Goes on in the list till there is one that is not out.
    fn go_on(&self, movement: Movement) {
        let first = self.index.get_untracked();
        let index = self.filtered_items.with_untracked(|items| {
            let mut index = first;
            for _ in 0..items.len() {
                index = movement.update_index(index, items.len(), 1, true);
                if items.get(index).is_some_and(|item| !item.is_out()) {
                    return index;
                }
            }
            first
        });
        self.index.set(index);
    }

    /// Move to the previous entry in the palette list, wrapping around if needed.
    fn previous(&self) {
        self.go_on(Movement::Up);
    }

    fn next_page(&self) {
        // TODO: implement
    }

    fn previous_page(&self) {
        // TODO: implement
    }

    fn run_focus_command(&self, cmd: &FocusCommand) -> CommandExecuted {
        match cmd {
            FocusCommand::ModalClose => {
                self.cancel();
            }
            FocusCommand::ListNext => {
                self.next();
            }
            FocusCommand::ListNextPage => {
                self.next_page();
            }
            FocusCommand::ListPrevious => {
                self.previous();
            }
            FocusCommand::ListPreviousPage => {
                self.previous_page();
            }
            FocusCommand::ListSelect => {
                self.select();
            }
            _ => return CommandExecuted::No,
        }
        CommandExecuted::Yes
    }

    fn filter_items(
        run_id: Arc<AtomicU64>,
        current_run_id: u64,
        input: &str,
        items: im::Vector<PaletteItem>,
        matcher: &mut nucleo::Matcher,
    ) -> Option<im::Vector<PaletteItem>> {
        if input.is_empty() {
            return Some(items);
        }

        let pattern = nucleo::pattern::Pattern::parse(
            input,
            nucleo::pattern::CaseMatching::Ignore,
            nucleo::pattern::Normalization::Smart,
        );

        // NOTE: We collect into a Vec to sort as we are hitting a worst-case behavior in
        // `im::Vector` that can lead to a stack overflow!
        let mut filtered_items = Vec::new();
        let mut indices = Vec::new();
        let mut letters = Letters::default();
        for i in &items {
            // If the run id has ever changed, then we'll just bail out of this filtering to avoid
            // wasting effort. This would happen, for example, on the user continuing to type.
            if run_id.load(std::sync::atomic::Ordering::Acquire) != current_run_id {
                return None;
            }

            indices.clear();
            if let Some(score) =
                pattern.indices(letters.of(&i.filter_text), matcher, &mut indices)
            {
                let mut item = i.clone();
                item.score = score;
                item.indices = letters.places(&indices);
                filtered_items.push(item);
            }
        }

        filtered_items.sort_by(|a, b| {
            // What cannot be chosen is last, whatever is typed.
            let order = a.is_out().cmp(&b.is_out());
            let order = order.then(b.score.cmp(&a.score));
            match order {
                std::cmp::Ordering::Equal => a.filter_text.cmp(&b.filter_text),
                _ => order,
            }
        });

        if run_id.load(std::sync::atomic::Ordering::Acquire) != current_run_id {
            return None;
        }
        Some(filtered_items.into())
    }

    fn update_process(run_id: Arc<AtomicU64>, receiver: Receiver<FilterRequest>) {
        let mut matcher =
            nucleo::Matcher::new(nucleo::Config::DEFAULT.match_paths());
        while let Ok(request) = receive_batch(&receiver) {
            if let Some(filtered_items) = Self::filter_items(
                run_id.clone(),
                request.run_id,
                &request.input,
                request.items.clone(),
                &mut matcher,
            ) {
                request.answer(filtered_items);
            }
        }
    }
}

impl KeyPressFocus for PaletteData {
    fn get_mode(&self) -> lapce_core::mode::Mode {
        Mode::Insert
    }

    fn check_condition(
        &self,
        condition: crate::keypress::condition::Condition,
    ) -> bool {
        matches!(
            condition,
            Condition::ListFocus | Condition::PaletteFocus | Condition::ModalFocus
        )
    }

    fn run_command(
        &self,
        command: &crate::command::LapceCommand,
        count: Option<usize>,
        mods: Modifiers,
    ) -> CommandExecuted {
        match &command.kind {
            CommandKind::Workbench(_) => {}
            CommandKind::Scroll(_) => {}
            CommandKind::Focus(cmd) => {
                self.run_focus_command(cmd);
            }
            CommandKind::Edit(_)
            | CommandKind::Move(_)
            | CommandKind::MultiSelection(_) => {
                self.input_editor.run_command(command, count, mods);
            }
            CommandKind::MotionMode(_) => {}
        }
        CommandExecuted::Yes
    }

    fn receive_char(&self, c: &str) {
        self.input_editor.receive_char(c);
    }

    fn ime_preedit(&self, text: &str, cursor: Option<(usize, usize)>) {
        self.input_editor.ime_preedit(text, cursor);
    }

    fn ime_commit(&self, text: &str) {
        self.input_editor.ime_commit(text);
    }
}

#[cfg(test)]
mod tests {
    use std::{
        cell::RefCell,
        rc::Rc,
        sync::mpsc::{Receiver, channel},
        time::Duration,
    };

    use floem::{
        headless::{HeadlessHarness, TestRoot},
        reactive::{Effect, ReadSignal, RwSignal, Scope, SignalGet, SignalUpdate},
        settle::PendingWork,
        views::Empty,
    };
    use lapce_rpc::terminal::{InFront, ProgramKind, TermId, TerminalProgram};

    use super::{
        FilterRequest, PaletteFilter, PaletteInput, PaletteRuns, PaletteStatus,
        item::{PaletteItem, PaletteItemContent},
        kind::PaletteKind,
        receive_batch, watch_input,
    };
    use crate::review::send_to::Terminal;

    fn item(name: &str) -> PaletteItem {
        PaletteItem {
            content: PaletteItemContent::File {
                path: name.into(),
                full_path: name.into(),
            },
            filter_text: name.to_string(),
            score: 0,
            indices: Vec::new(),
        }
    }

    fn items(names: &[&str]) -> im::Vector<PaletteItem> {
        names.iter().map(|name| item(name)).collect()
    }

    #[test]
    fn the_places_of_the_letters_found_are_those_in_the_text() {
        let mut matcher = nucleo::Matcher::new(nucleo::Config::DEFAULT);
        for (name, input, found) in [
            ("abc", "bc", vec!["b", "c"]),
            ("\u{f6}\u{4e2d}a.rs", "ars", vec!["a", "r", "s"]),
            ("\u{4e2d}\u{6587}", "\u{6587}", vec!["\u{6587}"]),
            // Drawn as one, and none of its letters but the first is beyond ASCII.
            ("e\u{301}ab", "ab", vec!["a", "b"]),
            ("\u{1f468}\u{200d}\u{1f469}ab", "b", vec!["b"]),
        ] {
            let items = super::PaletteData::filter_items(
                Default::default(),
                0,
                input,
                items(&[name]),
                &mut matcher,
            );
            let items = items.unwrap();
            let letters: Vec<_> = items[0]
                .indices
                .iter()
                .map(|&at| name.get(at..at + 1).or(name.get(at..at + 3)))
                .collect();
            let found: Vec<_> = found.into_iter().map(Some).collect();
            assert_eq!(letters, found, "{input:?} in {name:?}");
        }
    }

    #[test]
    fn a_terminal_that_cannot_be_chosen_is_last_though_it_fits_better() {
        let terminal = |title: &str, kind| {
            let program = TerminalProgram {
                process: 1,
                started: 1,
                name: title.into(),
                kind,
                folder: None,
                branch: None,
            };
            let terminal = Terminal {
                term_id: TermId::next(),
                title: title.into(),
                in_front: InFront::Program(program),
                takes_pastes: true,
                is_in_this_tab: true,
                other_machine: None,
            };
            let content = PaletteItemContent::SendTo { terminal };
            let of = item(title);
            PaletteItem { content, ..of }
        };
        let shell = terminal("fish", ProgramKind::Shell);
        let agent = terminal("fix this house", ProgramKind::TakesText);
        let filtered = super::PaletteData::filter_items(
            Default::default(),
            0,
            "fish",
            [shell, agent].into_iter().collect(),
            &mut nucleo::Matcher::new(nucleo::Config::DEFAULT),
        );
        let filtered = filtered.unwrap();
        let names = filtered.iter().map(|of| of.filter_text.as_str());
        assert_eq!(names.collect::<Vec<_>>(), ["fix this house", "fish"]);
        assert!(filtered[0].score < filtered[1].score);
    }

    #[test]
    fn the_filter_side_answers_the_newest_of_the_waiting_requests() {
        let (sender, receiver) = channel();
        for input in ["a", "ab", "abc"] {
            sender
                .send(FilterRequest {
                    run_id: 1,
                    input: input.to_string(),
                    items: items(&[input]),
                    reply: Box::new(|_| {}),
                    _pending: PendingWork::current().guard("a test's request"),
                })
                .unwrap();
        }

        let request = receive_batch(&receiver).unwrap();

        assert_eq!(request.input, "abc");
        assert!(
            receiver.try_recv().is_err(),
            "the older requests were left waiting"
        );
    }

    /// The palette's filtering with the test as its filter side: the test takes each request
    /// and answers it when it chooses.
    struct Filter {
        harness: HeadlessHarness,
        run_id: RwSignal<u64>,
        input: RwSignal<PaletteInput>,
        items: RwSignal<im::Vector<PaletteItem>>,
        preselect_index: RwSignal<Option<usize>>,
        index: RwSignal<usize>,
        filtered: ReadSignal<im::Vector<PaletteItem>>,
        /// Every value the filtered items took.
        shown: Rc<RefCell<Vec<im::Vector<PaletteItem>>>>,
        requests: Receiver<FilterRequest>,
    }

    impl Filter {
        fn new() -> Self {
            let harness = HeadlessHarness::new(TestRoot::new(), Empty::new());
            let cx = Scope::new();
            let run_id = cx.create_rw_signal(0);
            let input = cx.create_rw_signal(PaletteInput {
                input: String::new(),
                kind: PaletteKind::File,
            });
            let items = cx.create_rw_signal(im::Vector::new());
            let preselect_index = cx.create_rw_signal(None);
            let index = cx.create_rw_signal(0);
            let (requests, request_rx) = channel();
            let filtered = PaletteFilter {
                run_id: run_id.read_only(),
                input: input.read_only(),
                items: items.read_only(),
                preselect_index,
                index,
                lists: cx.create_rw_signal(0),
            }
            .start(cx, requests);
            let shown = Rc::new(RefCell::new(Vec::new()));
            Effect::new({
                let shown = shown.clone();
                move |_| shown.borrow_mut().push(filtered.get())
            });
            shown.borrow_mut().clear();
            assert_eq!(
                request_rx.try_iter().count(),
                1,
                "the request made when the filtering starts"
            );
            Self {
                harness,
                run_id,
                input,
                items,
                preselect_index,
                index,
                filtered,
                shown,
                requests: request_rx,
            }
        }

        fn set_input(&self, text: &str) {
            self.input.update(|input| input.input = text.to_string());
        }

        /// The one request sent since the last call.
        fn request(&self) -> FilterRequest {
            let mut sent: Vec<_> = self.requests.try_iter().collect();
            assert_eq!(sent.len(), 1, "one request was sent");
            sent.pop().unwrap()
        }

        /// Delivers the answers already given.
        fn settle(&mut self) {
            self.harness.settle().unwrap();
        }

        /// Answers `request`, settles, and checks the filtered items are `expected`.
        fn answer_and_show(
            &mut self,
            request: FilterRequest,
            answer: &[&str],
            expected: &[&str],
        ) {
            request.answer(items(answer));
            self.settle();
            assert_eq!(self.filtered.get_untracked(), items(expected));
        }
    }

    #[test]
    fn a_settle_waits_for_a_request_until_its_answer_shows_or_it_is_dropped() {
        let mut filter = Filter::new();
        filter.items.set(items(&["one"]));
        let request = filter.request();
        let error = filter
            .harness
            .settle_within(Duration::ZERO)
            .expect_err("settled with a request unanswered");
        assert!(error.to_string().contains("palette filter"), "{error}");
        filter.answer_and_show(request, &["one"], &["one"]);

        filter.items.set(items(&["two"]));
        drop(filter.request());
        filter.settle();
    }

    #[test]
    fn answers_in_order_show_each_inputs_items_and_selection() {
        let mut filter = Filter::new();
        filter.items.set(items(&["apple", "banana", "cherry"]));
        let request = filter.request();
        assert_eq!((request.run_id, request.input.as_str()), (0, ""));
        filter.answer_and_show(
            request,
            &["apple", "banana", "cherry"],
            &["apple", "banana", "cherry"],
        );
        assert_eq!(filter.index.get_untracked(), 0);

        filter.index.set(2);
        filter.set_input("an");
        let request = filter.request();
        assert_eq!(request.input, "an");
        filter.answer_and_show(request, &["banana"], &["banana"]);
        assert_eq!(
            filter.index.get_untracked(),
            0,
            "a new answer selects the first"
        );

        filter.preselect_index.set(Some(1));
        filter.items.set(items(&["banana", "mango", "orange"]));
        filter.answer_and_show(
            filter.request(),
            &["banana", "mango"],
            &["banana", "mango"],
        );
        assert_eq!(filter.index.get_untracked(), 1, "the preselected index");
    }

    #[test]
    fn an_answer_for_an_older_run_or_an_input_that_moved_on_changes_nothing() {
        let mut filter = Filter::new();
        filter.items.set(items(&["old"]));
        let older_run = filter.request();
        filter.run_id.set(1);
        filter.items.set(items(&["new"]));
        let newer_run = filter.request();
        older_run.answer(items(&["old"]));
        filter.answer_and_show(newer_run, &["new"], &["new"]);

        filter.set_input("a");
        let older_input = filter.request();
        filter.set_input("ab");
        let newer_input = filter.request();
        older_input.answer(items(&["a"]));
        filter.answer_and_show(newer_input, &["ab"], &["ab"]);

        filter.items.set(items(&["before the next run"]));
        let before_next_run = filter.request();
        filter.run_id.set(2);
        before_next_run.answer(items(&["before the next run"]));
        filter.settle();
        filter.items.set(items(&["next run"]));
        filter.answer_and_show(filter.request(), &["next run"], &["next run"]);

        assert_eq!(
            *filter.shown.borrow(),
            [items(&["new"]), items(&["ab"]), items(&["next run"])],
            "only the current run's and input's answers were shown"
        );
    }

    #[test]
    fn a_close_and_a_run_in_one_batch_reach_the_input_handler_as_a_fresh_run() {
        let cx = Scope::new();
        let runs = PaletteRuns {
            count: cx.create_rw_signal(0u64),
            status: cx.create_rw_signal(PaletteStatus::Inactive),
        };
        let text = cx.create_rw_signal(String::new());
        let seen = Rc::new(RefCell::new(Vec::new()));
        watch_input(cx, runs, move || text.get(), {
            let seen = seen.clone();
            move |last, new| {
                seen.borrow_mut()
                    .push((last.map(str::to_string), new.to_string()))
            }
        });
        let run = || {
            runs.start();
            text.set(String::new());
        };
        Effect::batch(run);
        Effect::batch(|| {
            runs.stop();
            text.set(String::new());
            run();
        });
        assert_eq!(
            *seen.borrow(),
            [(None, String::new()), (None, String::new())]
        );
    }

    #[test]
    fn answers_to_superseded_requests_change_nothing() {
        let mut filter = Filter::new();
        let superseded: Vec<_> = ["one", "two", "three"]
            .iter()
            .map(|name| {
                filter.items.set(items(&[name]));
                filter.request()
            })
            .collect();
        filter.items.set(items(&["last"]));
        let last = filter.request();
        last.answer(items(&["last"]));
        for request in superseded {
            request.answer(items(&["superseded"]));
        }
        filter.settle();
        assert_eq!(*filter.shown.borrow(), [items(&["last"])]);
    }
}
