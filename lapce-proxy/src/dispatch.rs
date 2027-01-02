use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    io::{self, Write as _},
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

use alacritty_terminal::{event::WindowSize, event_loop::Msg};
use anyhow::{Context, Result, anyhow, bail};
use crossbeam_channel::Sender;
use floem_rope::{Rope, find::is_multiline_regex};
use git2::{
    DiffFindOptions, DiffOptions, ErrorClass, ErrorCode::NotFound, FileMode, Index,
    IndexEntry, IndexEntryExtendedFlag, IndexEntryFlag, IndexTime, Oid, Repository,
    RepositoryOpenFlags, Status, build::CheckoutBuilder,
};
use grep_matcher::{LineTerminator, Matcher};
use grep_regex::RegexMatcherBuilder;
use grep_searcher::{SearcherBuilder, sinks::UTF8};
use indexmap::IndexMap;
use lapce_rpc::{
    RequestId, RpcError,
    buffer::BufferId,
    core::{CoreNotification, CoreRpcHandler, FileChanged},
    disk::{DiskStamp, Overwrite},
    file::{FileNodeItem, path_after_rename},
    file_line::FileLine,
    proxy::{
        ProxyHandler, ProxyNotification, ProxyRequest, ProxyResponse,
        ProxyRpcHandler, SearchMatch,
    },
    source_control::{DiffInfo, FileDiff, HEAD, INDEX, OldText, ReviewError},
    style::{LineStyle, SemanticStyles},
    terminal::{InFront, PasteAnswer, TermId},
};
use lsp_types::{
    CancelParams, MessageType, NumberOrString, Position, Range, ShowMessageParams,
    TextDocumentItem, Url,
    notification::{Cancel, Notification},
};
use parking_lot::Mutex;

use crate::{
    all_work::{TellsAllWork, WorkAsked},
    buffer::{Buffer, Saved, get_mod_time},
    clean_up::{self, CleansUp, WalksWorktrees},
    disk,
    github::{self, AsksGithub},
    new_worktree,
    plugin::{PluginCatalogRpcHandler, catalog::PluginCatalog},
    quiet_paths::when_quiet,
    review::{self, Reviews, review_texts},
    terminal::{Terminal, TerminalSender},
    watcher::{FileWatcher, Notify, WatchToken},
};

const OPEN_FILE_EVENT_TOKEN: WatchToken = WatchToken(1);
const WORKSPACE_EVENT_TOKEN: WatchToken = WatchToken(2);
const GIT_EVENT_TOKEN: WatchToken = WatchToken(3);

pub struct Dispatcher {
    walks: WalksWorktrees,
    cleans_up: CleansUp,
    workspace: Option<PathBuf>,
    pub proxy_rpc: ProxyRpcHandler,
    core_rpc: CoreRpcHandler,
    catalog_rpc: PluginCatalogRpcHandler,
    buffers: HashMap<PathBuf, Buffer>,
    /// For an open file outside the workspace that is gone, the folder that is watched for it.
    awaited_in: HashMap<PathBuf, PathBuf>,
    /// The new paths of renamed open files by their old ones. The app goes on with an old one until
    /// it has the answer to the rename.
    renamed: HashMap<PathBuf, PathBuf>,
    terminals: HashMap<TermId, TerminalSender>,
    file_watcher: FileWatcher,
    /// The state of git that the app was told last.
    last_diff: Arc<Mutex<DiffInfo>>,
    reviews: Arc<Reviews>,
    all_work: Arc<TellsAllWork>,
    github: Arc<AsksGithub>,
    window_id: usize,
    tab_id: usize,
}

impl ProxyHandler for Dispatcher {
    fn handle_notification(&mut self, rpc: ProxyNotification) {
        use ProxyNotification::*;
        match rpc {
            Initialize {
                workspace,
                disabled_volts,
                extra_plugin_paths,
                plugin_configurations,
                window_id,
                tab_id,
            } => {
                self.window_id = window_id;
                self.tab_id = tab_id;
                self.workspace = workspace;
                self.file_watcher.notify(FileWatchNotifier::new(
                    self.workspace.clone(),
                    self.core_rpc.clone(),
                    self.proxy_rpc.clone(),
                    self.last_diff.clone(),
                    self.reviews.clone(),
                    self.all_work.clone(),
                    self.github.clone(),
                ));
                self.report_git_changes();
                if let Some(workspace) = self.workspace.as_ref() {
                    watch_workspace(&mut self.file_watcher, workspace);
                    let on_bases = self.tells_of_bases(workspace);
                    self.github.opened(workspace, &self.core_rpc, on_bases);
                }

                let plugin_rpc = self.catalog_rpc.clone();
                let workspace = self.workspace.clone();
                thread::spawn(move || {
                    let mut plugin = PluginCatalog::new(
                        workspace,
                        disabled_volts,
                        extra_plugin_paths,
                        plugin_configurations,
                        plugin_rpc.clone(),
                    );
                    plugin_rpc.mainloop(&mut plugin);
                });
                self.core_rpc.notification(CoreNotification::ProxyStatus {
                    status: lapce_rpc::proxy::ProxyStatus::Connected,
                });

                // send home directory for initinal filepicker dir
                let dirs = directories::UserDirs::new();

                if let Some(dirs) = dirs {
                    self.core_rpc.home_dir(dirs.home_dir().into());
                }
            }
            OpenPaths { paths } => {
                self.core_rpc
                    .notification(CoreNotification::OpenPaths { paths });
            }
            OpenFileChanged { path } => {
                // It can be a folder, that came or went with what is in it.
                let open: Vec<_> = self
                    .buffers
                    .keys()
                    .filter(|open| open.starts_with(&path))
                    .cloned()
                    .collect();
                for path in open {
                    self.open_file_reported(path);
                }
            }
            Completion {
                request_id,
                path,
                input,
                position,
            } => {
                self.catalog_rpc
                    .completion(request_id, &path, input, position);
            }
            SignatureHelp {
                request_id,
                path,
                position,
            } => {
                self.catalog_rpc.signature_help(request_id, &path, position);
            }
            Shutdown {} => {
                self.catalog_rpc.shutdown();
                for (_, sender) in self.terminals.iter() {
                    sender.send(Msg::Shutdown);
                }
                self.proxy_rpc.shutdown();
            }
            TookDiskText { path } => {
                let path = self.current_path(path);
                if let Some(buffer) = self.buffers.get(&path) {
                    self.catalog_rpc
                        .did_save_text_document(&path, buffer.rope.clone());
                }
            }
            TextComesFrom { path, on_disk } => {
                let path = self.current_path(path);
                if let Some(buffer) = self.buffers.get_mut(&path) {
                    buffer.text_from = on_disk;
                }
            }
            Update { path, delta, rev } => {
                let path = self.current_path(path);
                let Some(buffer) = self.buffers.get_mut(&path) else {
                    tracing::error!("An edit of {path:?}, which is not open");
                    return;
                };
                let old_text = buffer.rope.clone();
                buffer.update(&delta, rev);
                self.catalog_rpc.did_change_text_document(
                    &path,
                    rev,
                    delta,
                    old_text,
                    buffer.rope.clone(),
                );
            }
            UpdatePluginConfigs { configs } => {
                if let Err(err) = self.catalog_rpc.update_plugin_configs(configs) {
                    tracing::error!("{:?}", err);
                }
            }
            NewTerminal { term_id, profile } => {
                let mut terminal = match Terminal::new(term_id, profile, 50, 10) {
                    Ok(terminal) => terminal,
                    Err(e) => {
                        self.core_rpc.terminal_launch_failed(term_id, e.to_string());
                        return;
                    }
                };

                #[allow(unused)]
                let mut child_id = None;

                #[cfg(target_os = "windows")]
                {
                    child_id = terminal.pty.child_watcher().pid().map(|x| x.get());
                }
                #[cfg(not(target_os = "windows"))]
                {
                    child_id = Some(terminal.pty.child().id());
                }

                self.core_rpc.terminal_process_id(term_id, child_id);
                let tx = terminal.tx.clone();
                let poller = terminal.poller.clone();
                let sender = TerminalSender::new(tx, poller);
                self.terminals.insert(term_id, sender);
                let rpc = self.core_rpc.clone();
                thread::spawn(move || {
                    terminal.run(rpc);
                });
            }
            TerminalWrite { term_id, content } => {
                if let Some(tx) = self.terminals.get(&term_id) {
                    tx.send(Msg::Input(content.into_bytes().into()));
                }
            }
            TerminalResize {
                term_id,
                width,
                height,
            } => {
                if let Some(tx) = self.terminals.get(&term_id) {
                    let size = WindowSize {
                        num_lines: height as u16,
                        num_cols: width as u16,
                        cell_width: 1,
                        cell_height: 1,
                    };

                    tx.send(Msg::Resize(size));
                }
            }
            TerminalClose { term_id } => {
                if let Some(tx) = self.terminals.remove(&term_id) {
                    tx.send(Msg::Shutdown);
                }
            }
            DapStart {
                config,
                breakpoints,
            } => {
                if let Err(err) = self.catalog_rpc.dap_start(config, breakpoints) {
                    tracing::error!("{:?}", err);
                }
            }
            DapProcessId {
                dap_id,
                process_id,
                term_id,
            } => {
                if let Err(err) =
                    self.catalog_rpc.dap_process_id(dap_id, process_id, term_id)
                {
                    tracing::error!("{:?}", err);
                }
            }
            DapContinue { dap_id, thread_id } => {
                if let Err(err) = self.catalog_rpc.dap_continue(dap_id, thread_id) {
                    tracing::error!("{:?}", err);
                }
            }
            DapPause { dap_id, thread_id } => {
                if let Err(err) = self.catalog_rpc.dap_pause(dap_id, thread_id) {
                    tracing::error!("{:?}", err);
                }
            }
            DapStepOver { dap_id, thread_id } => {
                if let Err(err) = self.catalog_rpc.dap_step_over(dap_id, thread_id) {
                    tracing::error!("{:?}", err);
                }
            }
            DapStepInto { dap_id, thread_id } => {
                if let Err(err) = self.catalog_rpc.dap_step_into(dap_id, thread_id) {
                    tracing::error!("{:?}", err);
                }
            }
            DapStepOut { dap_id, thread_id } => {
                if let Err(err) = self.catalog_rpc.dap_step_out(dap_id, thread_id) {
                    tracing::error!("{:?}", err);
                }
            }
            DapStop { dap_id } => {
                if let Err(err) = self.catalog_rpc.dap_stop(dap_id) {
                    tracing::error!("{:?}", err);
                }
            }
            DapDisconnect { dap_id } => {
                if let Err(err) = self.catalog_rpc.dap_disconnect(dap_id) {
                    tracing::error!("{:?}", err);
                }
            }
            DapRestart {
                dap_id,
                breakpoints,
            } => {
                if let Err(err) = self.catalog_rpc.dap_restart(dap_id, breakpoints) {
                    tracing::error!("{:?}", err);
                }
            }
            DapSetBreakpoints {
                dap_id,
                path,
                breakpoints,
            } => {
                if let Err(err) =
                    self.catalog_rpc
                        .dap_set_breakpoints(dap_id, path, breakpoints)
                {
                    tracing::error!("{:?}", err);
                }
            }
            InstallVolt { volt } => {
                let catalog_rpc = self.catalog_rpc.clone();
                if let Err(err) = catalog_rpc.install_volt(volt) {
                    tracing::error!("{:?}", err);
                }
            }
            ReloadVolt { volt } => {
                if let Err(err) = self.catalog_rpc.reload_volt(volt) {
                    tracing::error!("{:?}", err);
                }
            }
            RemoveVolt { volt } => {
                if let Err(err) = self.catalog_rpc.remove_volt(volt) {
                    tracing::error!("{:?}", err);
                }
            }
            DisableVolt { volt } => {
                if let Err(err) = self.catalog_rpc.stop_volt(volt) {
                    tracing::error!("{:?}", err);
                }
            }
            EnableVolt { volt } => {
                if let Err(err) = self.catalog_rpc.enable_volt(volt) {
                    tracing::error!("{:?}", err);
                }
            }
            GitCheckout { reference } => {
                if let Some(workspace) = self.workspace.as_ref() {
                    match git_checkout(workspace, &reference) {
                        Ok(()) => self.report_git_changes(),
                        Err(e) => self.show_git_error("Git Checkout failure", &e),
                    }
                }
            }
            GitDiscardFilesChanges { files } => {
                if let Some(workspace) = self.workspace.as_ref() {
                    if let Err(e) = git_discard_files_changes(
                        workspace,
                        files.iter().map(AsRef::as_ref),
                    ) {
                        self.show_git_error("Git Discard failure", &e);
                    }
                    self.report_git_changes();
                }
            }
            GitDiscardRename { old, new } => {
                if let Some(workspace) = self.workspace.as_ref() {
                    let discarded = git_discard_rename(workspace, &old, &new)
                        .with_context(|| {
                            format!("Can't bring {} back", old.display())
                        });
                    if let Err(e) = discarded {
                        self.show_git_error("Git Discard failure", &e);
                    }
                    self.report_git_changes();
                }
            }
            Review { base } => {
                self.reviews.want(base);
                self.look_at_the_review();
            }
            CommentedFiles { paths } => {
                self.reviews.tell_texts_of(paths);
                self.look_at_the_review();
            }
            ListWork { bases } => match &self.workspace {
                Some(workspace) => {
                    self.all_work.want(bases, workspace, &self.core_rpc);
                }
                None if bases.is_some() => {
                    self.core_rpc.notification(CoreNotification::AllWork {
                        all: Err(ReviewError::NoRepository),
                        now: review::seconds_since_1970(),
                    });
                }
                None => {}
            },
            AskGithub {} => {
                if let Some(workspace) = &self.workspace {
                    let on_bases = self.tells_of_bases(workspace);
                    self.github.ask(workspace, &self.core_rpc, on_bases);
                }
            }
            LookSeldom { is_seldom } => self.all_work.look_seldom(is_seldom),
            AppHas { app } => self.cleans_up.has(app),
            WalkWorktrees { folders, within } => {
                self.walks.want(folders, within, &self.core_rpc);
            }
            GitInit {} => {
                if let Some(workspace) = self.workspace.as_ref() {
                    match git_init(workspace) {
                        Ok(()) => (),
                        Err(e) => self.show_git_error("Git Init failure", &e),
                    }
                }
            }
            LspCancel { id } => {
                self.catalog_rpc.send_notification(
                    None,
                    Cancel::METHOD,
                    CancelParams {
                        id: NumberOrString::Number(id),
                    },
                    None,
                    None,
                    false,
                );
            }
        }
    }

    fn handle_request(&mut self, id: RequestId, rpc: ProxyRequest) {
        use ProxyRequest::*;
        match rpc {
            NewBuffer { buffer_id, path } => {
                self.renamed.remove(&path);
                // Before it is read, so that no change after that goes unheard.
                self.watch_open_file(&path);
                let buffer = Buffer::new(buffer_id, path.clone());
                let content = buffer.rope.to_string();
                let read_only = buffer.read_only;
                let text_from = buffer.text_from.clone();
                self.tell_opened(&buffer);
                let on_disk = path.exists();
                if on_disk
                    && !self.file_watcher.is_watching(&path, OPEN_FILE_EVENT_TOKEN)
                {
                    self.watch_open_file(&path);
                }
                self.buffers.insert(path, buffer);
                self.respond_rpc(
                    id,
                    Ok(ProxyResponse::NewBufferResponse {
                        content,
                        read_only,
                        on_disk,
                        text_from: Some(text_from),
                    }),
                );
            }
            BufferHead { path, version } => {
                let result = if let Some(workspace) = self.workspace.as_ref() {
                    let content = old_text(workspace, &path, &version);
                    Ok(ProxyResponse::BufferHeadResponse { version, content })
                } else {
                    tracing::error!("{}: no workspace set", path.display());
                    Err(RpcError {
                        code: 0,
                        message: "no workspace set".to_string(),
                    })
                };
                self.respond_rpc(id, result);
            }
            ReviewTexts { old, new } => {
                let workspace = self.workspace.clone().unwrap_or_default();
                let proxy_rpc = self.proxy_rpc.clone();
                thread::spawn(move || {
                    let old =
                        old.as_ref().map(|(path, of)| (path.as_path(), of.as_str()));
                    let new = new.as_ref().map(|(path, of)| (path.as_path(), *of));
                    let texts = review_texts(&workspace, old, new);
                    let texts = texts.map_err(|err| RpcError {
                        code: 0,
                        message: git_message(&err),
                    });
                    proxy_rpc.handle_response(
                        id,
                        texts.map(|texts| ProxyResponse::ReviewTextsResponse {
                            texts,
                        }),
                    );
                });
            }
            GlobalSearch {
                pattern,
                case_sensitive,
                whole_word,
                is_regex,
            } => {
                static WORKER_ID: AtomicU64 = AtomicU64::new(0);
                let our_id = WORKER_ID.fetch_add(1, Ordering::SeqCst) + 1;

                let workspace = self.workspace.clone();
                let buffers = self
                    .buffers
                    .iter()
                    .map(|p| p.0)
                    .cloned()
                    .collect::<Vec<PathBuf>>();
                let proxy_rpc = self.proxy_rpc.clone();

                // Perform the search on another thread to avoid blocking the proxy thread
                thread::spawn(move || {
                    proxy_rpc.handle_response(
                        id,
                        search_in_path(
                            our_id,
                            &WORKER_ID,
                            workspace
                                .iter()
                                .flat_map(|w| ignore::Walk::new(w).flatten())
                                .chain(
                                    buffers.iter().flat_map(|p| {
                                        ignore::Walk::new(p).flatten()
                                    }),
                                )
                                .map(|p| p.into_path()),
                            &pattern,
                            case_sensitive,
                            whole_word,
                            is_regex,
                        ),
                    );
                });
            }
            CompletionResolve {
                plugin_id,
                completion_item,
            } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.completion_resolve(
                    plugin_id,
                    *completion_item,
                    move |result| {
                        let result = result.map(|item| {
                            ProxyResponse::CompletionResolveResponse {
                                item: Box::new(item),
                            }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GetHover {
                request_id,
                path,
                position,
            } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.hover(&path, position, move |_, result| {
                    let result = result.map(|hover| ProxyResponse::HoverResponse {
                        request_id,
                        hover,
                    });
                    proxy_rpc.handle_response(id, result);
                });
            }
            GetSignature { .. } => {}
            GetReferences { path, position } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.get_references(
                    &path,
                    position,
                    move |_, result| {
                        let result = result.map(|references| {
                            ProxyResponse::GetReferencesResponse { references }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GitCommit { message, diffs } => {
                let commit = self
                    .workspace
                    .as_ref()
                    .ok_or_else(|| anyhow!("No folder is open"))
                    .and_then(|workspace| git_commit(workspace, &message, diffs));
                let result = match commit {
                    Ok(()) => {
                        self.report_git_changes();
                        Ok(ProxyResponse::Success {})
                    }
                    Err(e) => {
                        self.show_git_error("Git Commit failure", &e);
                        Err(RpcError {
                            code: 0,
                            message: e.to_string(),
                        })
                    }
                };
                self.respond_rpc(id, result);
            }
            GitReferences {} => {
                let workspace = self.workspace.clone();
                let reviews = self.reviews.clone();
                let proxy_rpc = self.proxy_rpc.clone();
                // It waits for a review that is at work.
                thread::spawn(move || {
                    let found = workspace.as_deref().map(|workspace| {
                        let references = review::references(workspace)?;
                        let automatic = reviews.automatic(workspace);
                        let automatic = automatic
                            .inspect_err(|err| tracing::debug!("{err:?}"))
                            .ok();
                        Ok((references, automatic))
                    });
                    let result = found.unwrap_or_else(|| Ok(Default::default()));
                    proxy_rpc.handle_response(
                        id,
                        result
                            .map(|(references, automatic)| {
                                ProxyResponse::GitReferences {
                                    references,
                                    automatic,
                                }
                            })
                            .map_err(|err: anyhow::Error| RpcError {
                                code: 0,
                                message: git_message(&err),
                            }),
                    );
                });
            }
            PlaceWorktree { of, folder } => {
                self.answer_beside(id, move |workspace| {
                    let place = new_worktree::place(workspace, &of, &folder)?;
                    Ok(ProxyResponse::PlaceWorktree { place })
                });
            }
            OpenPullRequests { repository, after } => {
                self.answer_beside(id, move |_| {
                    let answer = github::open_ones(&repository, after.as_deref());
                    Ok(ProxyResponse::OpenPullRequests { answer })
                });
            }
            WorkFiles { id: of, has_files } => {
                let proxy_rpc = self.proxy_rpc.clone();
                let answer = move |work: Result<_>| {
                    let answer = work.map(|work| ProxyResponse::WorkFiles { work });
                    let answer = answer.map_err(|err| RpcError {
                        code: 0,
                        message: git_message(&err),
                    });
                    proxy_rpc.handle_response(id, answer);
                };
                match &self.workspace {
                    Some(workspace) => self.all_work.files_of(
                        WorkAsked {
                            id: of,
                            has_files,
                            answer: Box::new(answer),
                        },
                        workspace,
                        &self.core_rpc,
                    ),
                    None => answer(Err(anyhow!("There is no folder"))),
                }
            }
            WhatCanGo { of } => {
                let at_github = self.github.bases().clone();
                self.answer_beside(id, move |workspace| {
                    let at_github = at_github.now_or_kept(workspace);
                    let can_go = clean_up::what_can_go(workspace, &of, at_github)?;
                    Ok(ProxyResponse::WhatCanGo { can_go })
                });
            }
            CleanUp { of, to_go } => {
                let cleans_up = self.cleans_up.clone();
                let at_github = self.github.bases().clone();
                let (core_rpc, proxy_rpc) =
                    (self.core_rpc.clone(), self.proxy_rpc.clone());
                let has_news = self.has_news_of_work();
                let answer = move |line| {
                    let line = ProxyResponse::CleanUp { line };
                    proxy_rpc.handle_response(id, Ok(line));
                };
                let failed = self.proxy_rpc.clone();
                let workspace = self.workspace.clone();
                thread::spawn(move || {
                    let workspace =
                        workspace.ok_or_else(|| anyhow!("There is no folder"));
                    let done = workspace.and_then(|workspace| {
                        let at_github = at_github.now_or_kept(&workspace);
                        cleans_up.delete(
                            &workspace, at_github, &core_rpc, &of, &to_go, answer,
                        )
                    });
                    has_news();
                    if let Err(err) = done {
                        let message = git_message(&err);
                        let err = RpcError { code: 0, message };
                        failed.handle_response(id, Err(err));
                    }
                });
            }
            UndoCleanUp { number } => {
                let cleans_up = self.cleans_up.clone();
                let core_rpc = self.core_rpc.clone();
                let has_news = self.has_news_of_work();
                self.answer_beside(id, move |workspace| {
                    let line = cleans_up.undo(workspace, &core_rpc, number);
                    has_news();
                    Ok(ProxyResponse::CleanUp { line: line? })
                });
            }
            CloseCleanUp { number } => {
                let cleans_up = self.cleans_up.clone();
                let core_rpc = self.core_rpc.clone();
                self.answer_beside(id, move |workspace| {
                    let line = cleans_up.close(workspace, &core_rpc, number)?;
                    Ok(ProxyResponse::CleanUp { line })
                });
            }
            CleanUps {} => {
                let cleans_up = self.cleans_up.clone();
                let core_rpc = self.core_rpc.clone();
                let has_news = self.has_news_of_work();
                self.answer_beside(id, move |workspace| {
                    let open = cleans_up.start(workspace, &core_rpc, has_news)?;
                    Ok(ProxyResponse::CleanUps { open })
                });
            }
            IsBeingCleanedUp { folder } => {
                self.answer_beside(id, move |_| {
                    let is_it = clean_up::is_being_cleaned_up(&folder);
                    Ok(ProxyResponse::IsBeingCleanedUp { is_it })
                });
            }
            MakeWorktree { of, new } => {
                let (all_work, github) =
                    (self.all_work.clone(), self.github.clone());
                self.answer_beside(id, move |workspace| {
                    let made = new_worktree::make(workspace, &of, &new);
                    all_work.has_news();
                    github.has_news();
                    Ok(ProxyResponse::MakeWorktree { made })
                });
            }
            TerminalInFront { term_id } => {
                let answer = self.terminals.get(&term_id).map(|it| it.in_front());
                let proxy_rpc = self.proxy_rpc.clone();
                thread::spawn(move || {
                    let in_front = answer.map_or(InFront::NotKnown, |it| it.wait());
                    let in_front = with_branch(in_front);
                    let answer = ProxyResponse::TerminalInFront { in_front };
                    proxy_rpc.handle_response(id, Ok(answer));
                });
            }
            TerminalPaste {
                term_id,
                program,
                text,
            } => {
                let terminal = self.terminals.get(&term_id);
                let answer = terminal.map(|it| it.paste(program, &text));
                let proxy_rpc = self.proxy_rpc.clone();
                thread::spawn(move || {
                    let answer = match answer {
                        None => Ok(PasteAnswer::NotWritten(InFront::NotKnown)),
                        Some(answer) => answer.map(|it| match it.wait() {
                            PasteAnswer::NotWritten(in_front) => {
                                PasteAnswer::NotWritten(with_branch(in_front))
                            }
                            written => written,
                        }),
                    };
                    let answer = answer
                        .map(|answer| ProxyResponse::TerminalPaste { answer })
                        .map_err(|err| RpcError {
                            code: 0,
                            message: err.to_string(),
                        });
                    proxy_rpc.handle_response(id, answer);
                });
            }
            GitGetRemoteFileUrl { file, version } => {
                if let Some(workspace) = self.workspace.as_ref() {
                    match git_get_remote_file_url(workspace, &file, &version) {
                        Ok(s) => self.proxy_rpc.handle_response(
                            id,
                            Ok(ProxyResponse::GitGetRemoteFileUrl { file_url: s }),
                        ),
                        Err(e) => {
                            self.show_git_error("Git Remote failure", &e);
                            self.respond_rpc(
                                id,
                                Err(RpcError {
                                    code: 0,
                                    message: e.to_string(),
                                }),
                            );
                        }
                    }
                }
            }
            GetDefinition {
                request_id,
                path,
                position,
            } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.get_definition(
                    &path,
                    position,
                    move |_, result| {
                        let result = result.map(|definition| {
                            ProxyResponse::GetDefinitionResponse {
                                request_id,
                                definition,
                            }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GetTypeDefinition {
                request_id,
                path,
                position,
            } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.get_type_definition(
                    &path,
                    position,
                    move |_, result| {
                        let result = result.map(|definition| {
                            ProxyResponse::GetTypeDefinition {
                                request_id,
                                definition,
                            }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            ShowCallHierarchy { path, position } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.show_call_hierarchy(
                    &path,
                    position,
                    move |_, result| {
                        let result = result.map(|items| {
                            ProxyResponse::ShowCallHierarchyResponse { items }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            CallHierarchyIncoming {
                path,
                call_hierarchy_item,
            } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.call_hierarchy_incoming(
                    &path,
                    call_hierarchy_item,
                    move |_, result| {
                        let result = result.map(|items| {
                            ProxyResponse::CallHierarchyIncomingResponse { items }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GetInlayHints { path } => {
                let proxy_rpc = self.proxy_rpc.clone();
                let Some(buffer) = self.buffers.get(&path) else {
                    return self.respond_rpc(id, Err(not_open(&path)));
                };
                let range = Range {
                    start: Position::new(0, 0),
                    end: buffer.offset_to_position(buffer.len()),
                };
                self.catalog_rpc
                    .get_inlay_hints(&path, range, move |_, result| {
                        let result = result
                            .map(|hints| ProxyResponse::GetInlayHints { hints });
                        proxy_rpc.handle_response(id, result);
                    });
            }
            GetInlineCompletions {
                path,
                position,
                trigger_kind,
            } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.get_inline_completions(
                    &path,
                    position,
                    trigger_kind,
                    move |_, result| {
                        let result = result.map(|completions| {
                            ProxyResponse::GetInlineCompletions { completions }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GetSemanticTokens { path } => {
                let Some(buffer) = self.buffers.get(&path) else {
                    return self.respond_rpc(id, Err(not_open(&path)));
                };
                let text = buffer.rope.clone();
                let rev = buffer.rev;
                let len = buffer.len();
                let local_path = path.clone();
                let proxy_rpc = self.proxy_rpc.clone();
                let catalog_rpc = self.catalog_rpc.clone();

                let handle_tokens =
                    move |result: Result<Vec<LineStyle>, RpcError>| match result {
                        Ok(styles) => {
                            proxy_rpc.handle_response(
                                id,
                                Ok(ProxyResponse::GetSemanticTokens {
                                    styles: SemanticStyles {
                                        rev,
                                        path: local_path,
                                        styles,
                                        len,
                                    },
                                }),
                            );
                        }
                        Err(e) => {
                            proxy_rpc.handle_response(id, Err(e));
                        }
                    };

                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.get_semantic_tokens(
                    &path,
                    move |plugin_id, result| match result {
                        Ok(result) => {
                            catalog_rpc.format_semantic_tokens(
                                plugin_id,
                                result,
                                text,
                                Box::new(handle_tokens),
                            );
                        }
                        Err(e) => {
                            proxy_rpc.handle_response(id, Err(e));
                        }
                    },
                );
            }
            GetCodeActions {
                path,
                position,
                diagnostics,
            } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.get_code_actions(
                    &path,
                    position,
                    diagnostics,
                    move |plugin_id, result| {
                        let result = result.map(|resp| {
                            ProxyResponse::GetCodeActionsResponse { plugin_id, resp }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GetDocumentSymbols { path } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc
                    .get_document_symbols(&path, move |_, result| {
                        let result = result
                            .map(|resp| ProxyResponse::GetDocumentSymbols { resp });
                        proxy_rpc.handle_response(id, result);
                    });
            }
            GetWorkspaceSymbols { query } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc
                    .get_workspace_symbols(query, move |_, result| {
                        let result = result.map(|symbols| {
                            ProxyResponse::GetWorkspaceSymbols { symbols }
                        });
                        proxy_rpc.handle_response(id, result);
                    });
            }
            GetDocumentFormatting { path } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc
                    .get_document_formatting(&path, move |_, result| {
                        let result = result.map(|edits| {
                            ProxyResponse::GetDocumentFormatting { edits }
                        });
                        proxy_rpc.handle_response(id, result);
                    });
            }
            PrepareRename { path, position } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.prepare_rename(
                    &path,
                    position,
                    move |_, result| {
                        let result =
                            result.map(|resp| ProxyResponse::PrepareRename { resp });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            Rename {
                path,
                position,
                new_name,
            } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.rename(
                    &path,
                    position,
                    new_name,
                    move |_, result| {
                        let result =
                            result.map(|edit| ProxyResponse::Rename { edit });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GetFiles { .. } => {
                let workspace = self.workspace.clone();
                let proxy_rpc = self.proxy_rpc.clone();
                thread::spawn(move || {
                    let result = if let Some(workspace) = workspace {
                        let git_folder =
                            ignore::overrides::OverrideBuilder::new(&workspace)
                                .add("!.git/")
                                .map(|git_folder| git_folder.build());

                        let walker = match git_folder {
                            Ok(Ok(git_folder)) => {
                                ignore::WalkBuilder::new(&workspace)
                                    .hidden(false)
                                    .parents(false)
                                    .require_git(false)
                                    .overrides(git_folder)
                                    .build()
                            }
                            _ => ignore::WalkBuilder::new(&workspace)
                                .parents(false)
                                .require_git(false)
                                .build(),
                        };

                        let mut items = Vec::new();
                        for path in walker.flatten() {
                            if let Some(file_type) = path.file_type() {
                                if file_type.is_file() {
                                    items.push(path.into_path());
                                }
                            }
                        }
                        Ok(ProxyResponse::GetFilesResponse { items })
                    } else {
                        Ok(ProxyResponse::GetFilesResponse { items: Vec::new() })
                    };
                    proxy_rpc.handle_response(id, result);
                });
            }
            GetOpenFilesContent {} => {
                let items = self
                    .buffers
                    .iter()
                    .filter_map(|(path, buffer)| {
                        Some(TextDocumentItem {
                            uri: Url::from_file_path(path).ok()?,
                            language_id: buffer.language_id.to_string(),
                            version: buffer.rev as i32,
                            text: buffer.get_document(),
                        })
                    })
                    .collect();
                let resp = ProxyResponse::GetOpenFilesContentResponse { items };
                self.proxy_rpc.handle_response(id, Ok(resp));
            }
            ReadDir { path } => {
                let proxy_rpc = self.proxy_rpc.clone();
                thread::spawn(move || {
                    let path = match path {
                        lapce_rpc::proxy::PathRequest::Home => {
                            std::env::home_dir().unwrap_or(PathBuf::from("/"))
                        }
                        lapce_rpc::proxy::PathRequest::Path(path_buf) => path_buf,
                    };
                    let result = fs::read_dir(&path)
                        .map(|entries| {
                            let mut items = entries
                                .into_iter()
                                .filter_map(|entry| {
                                    entry
                                        .map(|e| FileNodeItem {
                                            path: e.path(),
                                            is_dir: e.path().is_dir(),
                                            open: false,
                                            read: false,
                                            children: HashMap::new(),
                                            children_open_count: 0,
                                        })
                                        .ok()
                                })
                                .collect::<Vec<FileNodeItem>>();

                            items.sort();

                            ProxyResponse::ReadDirResponse {
                                items,
                                dir: FileNodeItem {
                                    path: path.clone(),
                                    is_dir: path.is_dir(),
                                    read: false,
                                    open: false,
                                    children: HashMap::new(),
                                    children_open_count: 0,
                                },
                            }
                        })
                        .map_err(|e| RpcError {
                            code: 0,
                            message: format!(
                                "Error reading directory {:?}: {}",
                                &path,
                                e.to_string()
                            ),
                        });
                    proxy_rpc.handle_response(id, result);
                });
            }
            Save {
                rev,
                path,
                create_parents,
                autosave,
                over,
            } => {
                let path = self.current_path(path);
                let Some(buffer) = self.buffers.get_mut(&path) else {
                    return self.respond_rpc(id, Err(not_open(&path)));
                };
                let is_new = !path.exists();
                // The report of the deletion can still be on its way.
                if autosave && is_new && buffer.mod_time.is_some() {
                    let error = RpcError {
                        code: RpcError::FILE_DELETED,
                        message: format!("{} was deleted", path.display()),
                    };
                    self.open_file_reported(path);
                    return self.respond_rpc(id, Err(error));
                }
                let result = buffer.save(rev, create_parents, &over);
                let on_disk = Some(buffer.text_from.clone());
                let written = matches!(result, Ok(Saved::Written));
                if written {
                    self.catalog_rpc
                        .did_save_text_document(&path, buffer.rope.clone());
                }
                let result = match result {
                    Ok(Saved::Written) => {
                        Ok(ProxyResponse::SaveResponse { on_disk })
                    }
                    Ok(Saved::Refused(on_disk)) => {
                        Ok(ProxyResponse::SaveRefused { on_disk })
                    }
                    // Only an app that names what it writes over knows the answers of its own.
                    Ok(Saved::Broken(message)) if over != Overwrite::Anything => {
                        Ok(ProxyResponse::SaveBroken { message, on_disk })
                    }
                    Ok(Saved::Broken(message)) => Err(RpcError { code: 0, message }),
                    Err(err) => Err(RpcError {
                        code: 0,
                        message: err.to_string(),
                    }),
                };
                if is_new && written {
                    self.watch_open_file(&path);
                }
                if written && !self.in_workspace(&path) {
                    self.report_git_changes();
                }
                self.respond_rpc(id, result);
            }
            CheckSave { path, over } => {
                let path = self.current_path(path);
                let result = match self.buffers.get_mut(&path) {
                    Some(buffer) => match buffer.check_save(&over) {
                        Ok(None) => Ok(ProxyResponse::Success {}),
                        Ok(Some(on_disk)) => {
                            Ok(ProxyResponse::SaveRefused { on_disk })
                        }
                        Err(err) => Err(RpcError {
                            code: 0,
                            message: err.to_string(),
                        }),
                    },
                    None => Err(not_open(&path)),
                };
                self.respond_rpc(id, result);
            }
            ReadDiskText { path } => {
                let path = self.current_path(path);
                let result = disk::read(&path)
                    .map_err(|err| err.to_string())
                    .and_then(|read| {
                        let content = String::from_utf8(read.bytes)
                            .map_err(|_| "it is not UTF-8 text".to_string())?;
                        Ok(ProxyResponse::DiskText {
                            content,
                            on_disk: read.stamp,
                        })
                    })
                    .map_err(|message| RpcError { code: 0, message });
                self.respond_rpc(id, result);
            }
            SaveBufferAs {
                buffer_id,
                path,
                rev,
                content,
                create_parents,
            } => {
                let mut buffer = Buffer::new(buffer_id, path.clone());
                buffer.rope = Rope::from(content);
                buffer.rev = rev;
                // The person has chosen the file, and the dialog has asked about one that is there.
                let result = buffer.save(rev, create_parents, &Overwrite::Anything);
                let result = match result {
                    Ok(Saved::Written) => {
                        let on_disk = Some(buffer.text_from.clone());
                        self.open_buffer(buffer);
                        self.report_git_changes();
                        Ok(ProxyResponse::SaveResponse { on_disk })
                    }
                    Ok(Saved::Refused(_)) => Err("the file has changed".to_string()),
                    Ok(Saved::Broken(message)) => Err(message),
                    Err(err) => Err(err.to_string()),
                }
                .map_err(|message| RpcError { code: 0, message });
                self.respond_rpc(id, result);
            }
            CreateFile { path } => {
                let result = path
                    .parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|()| {
                        std::fs::OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(path)
                    })
                    .map(|_| ProxyResponse::Success {})
                    .map_err(|e| RpcError {
                        code: 0,
                        message: e.to_string(),
                    });
                self.respond_rpc(id, result);
            }
            CreateDirectory { path } => {
                let result = std::fs::create_dir_all(path)
                    .map(|_| ProxyResponse::Success {})
                    .map_err(|e| RpcError {
                        code: 0,
                        message: e.to_string(),
                    });
                self.respond_rpc(id, result);
            }
            TrashPath { path } => {
                let result = trash::delete(path)
                    .map(|_| {
                        self.report_git_changes();
                        ProxyResponse::Success {}
                    })
                    .map_err(|e| RpcError {
                        code: 0,
                        message: e.to_string(),
                    });
                self.respond_rpc(id, result);
            }
            DuplicatePath {
                existing_path,
                new_path,
            } => {
                // We first check if the destination already exists, because copy can overwrite it
                // and that's not the default behavior we want for when a user duplicates a document.
                let result = if new_path.exists() {
                    Err(RpcError {
                        code: 0,
                        message: format!("{new_path:?} already exists"),
                    })
                } else {
                    if let Some(parent) = new_path.parent() {
                        if let Err(error) = std::fs::create_dir_all(parent) {
                            let result = Err(RpcError {
                                code: 0,
                                message: error.to_string(),
                            });
                            self.respond_rpc(id, result);
                            return;
                        }
                    }
                    std::fs::copy(existing_path, new_path)
                        .map(|_| ProxyResponse::Success {})
                        .map_err(|e| RpcError {
                            code: 0,
                            message: e.to_string(),
                        })
                };
                self.respond_rpc(id, result);
            }
            RenamePath { from, to } => {
                // We first check if the destination already exists, because rename can overwrite it
                // and that's not the default behavior we want for when a user renames a document.
                let result = if to.exists() {
                    Err(format!("{} already exists", to.display()))
                } else {
                    Ok(())
                };

                let result = result.and_then(|_| {
                    if let Some(parent) = to.parent() {
                        fs::create_dir_all(parent).map_err(|e| {
                            if let io::ErrorKind::AlreadyExists = e.kind() {
                                format!(
                                    "{} has a parent that is not a directory",
                                    to.display()
                                )
                            } else {
                                e.to_string()
                            }
                        })
                    } else {
                        Ok(())
                    }
                });

                let result = result.and_then(|_| {
                    self.rename(&from, &to).map_err(|e| e.to_string())
                });

                let mut renamed = Vec::new();
                let result = result
                    .map(|_| {
                        renamed = self.path_renamed(&from, &to);
                        ProxyResponse::CreatePathResponse { path: to }
                    })
                    .map_err(|message| RpcError { code: 0, message });

                self.respond_rpc(id, result);
                // Another program's change can have come just before the rename. The app knows the
                // new names only once it has the answer.
                for path in renamed {
                    self.open_file_reported(path);
                }
            }
            TestCreateAtPath { path } => {
                // This performs a best effort test to see if an attempt to create an item at
                // `path` or rename an item to `path` will succeed.
                // Currently the only conditions that are tested are that `path` doesn't already
                // exist and that `path` doesn't have a parent that exists and is not a directory.
                let result = if path.exists() {
                    Err(format!("{} already exists", path.display()))
                } else {
                    Ok(path)
                };

                let result = result
                    .and_then(|path| {
                        let parent_is_dir = path
                            .ancestors()
                            .skip(1)
                            .find(|parent| parent.exists())
                            .is_none_or(|parent| parent.is_dir());

                        if parent_is_dir {
                            Ok(ProxyResponse::Success {})
                        } else {
                            Err(format!(
                                "{} has a parent that is not a directory",
                                path.display()
                            ))
                        }
                    })
                    .map_err(|message| RpcError { code: 0, message });

                self.respond_rpc(id, result);
            }
            GetSelectionRange { positions, path } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.get_selection_range(
                    path.as_path(),
                    positions,
                    move |_, result| {
                        let result = result.map(|ranges| {
                            ProxyResponse::GetSelectionRange { ranges }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            CodeActionResolve {
                action_item,
                plugin_id,
            } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.action_resolve(
                    *action_item,
                    plugin_id,
                    move |result| {
                        let result = result.map(|item| {
                            ProxyResponse::CodeActionResolveResponse {
                                item: Box::new(item),
                            }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            DapVariable { dap_id, reference } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc
                    .dap_variable(dap_id, reference, move |result| {
                        proxy_rpc.handle_response(
                            id,
                            result.map(|resp| ProxyResponse::DapVariableResponse {
                                variables: resp,
                            }),
                        );
                    });
            }
            DapGetScopes { dap_id, frame_id } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc
                    .dap_get_scopes(dap_id, frame_id, move |result| {
                        proxy_rpc.handle_response(
                            id,
                            result.map(|resp| ProxyResponse::DapGetScopesResponse {
                                scopes: resp,
                            }),
                        );
                    });
            }
            GetCodeLens { path } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc
                    .get_code_lens(&path, move |plugin_id, result| {
                        let result = result.map(|resp| {
                            ProxyResponse::GetCodeLensResponse { plugin_id, resp }
                        });
                        proxy_rpc.handle_response(id, result);
                    });
            }
            LspFoldingRange { path } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.get_lsp_folding_range(
                    &path,
                    move |plugin_id, result| {
                        let result = result.map(|resp| {
                            ProxyResponse::LspFoldingRangeResponse {
                                plugin_id,
                                resp,
                            }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GetCodeLensResolve { code_lens, path } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.get_code_lens_resolve(
                    &path,
                    &code_lens,
                    move |plugin_id, result| {
                        let result = result.map(|resp| {
                            ProxyResponse::GetCodeLensResolveResponse {
                                plugin_id,
                                resp,
                            }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GotoImplementation { path, position } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.go_to_implementation(
                    &path,
                    position,
                    move |plugin_id, result| {
                        let result = result.map(|resp| {
                            ProxyResponse::GotoImplementationResponse {
                                plugin_id,
                                resp,
                            }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            ReferencesResolve { items } => {
                let items: Vec<FileLine> = items
                    .into_iter()
                    .filter_map(|location| {
                        let Ok(path) = location.uri.to_file_path() else {
                            tracing::error!(
                                "get file path fail: {:?}",
                                location.uri
                            );
                            return None;
                        };
                        let buffer = self.get_buffer_or_insert(path.clone());
                        let line_num = location.range.start.line as usize;
                        // The file can be shorter than the server knows, or gone.
                        let last = buffer.line_of_offset(buffer.len());
                        let content = if line_num <= last {
                            buffer.line_to_cow(line_num).to_string()
                        } else {
                            String::new()
                        };
                        Some(FileLine {
                            path,
                            position: location.range.start,
                            content,
                        })
                    })
                    .collect();
                let resp = ProxyResponse::ReferencesResolveResponse { items };
                self.proxy_rpc.handle_response(id, Ok(resp));
            }
            GetDocumentHighlights { path, position } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.get_document_highlights(
                    &path,
                    position,
                    move |_, result| {
                        let result = result.map(|highlights| {
                            ProxyResponse::GetDocumentHighlights { highlights }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
        }
    }
}

impl Dispatcher {
    pub fn new(core_rpc: CoreRpcHandler, proxy_rpc: ProxyRpcHandler) -> Self {
        #[cfg(windows)]
        crate::git_opens::share_with_git();
        let plugin_rpc =
            PluginCatalogRpcHandler::new(core_rpc.clone(), proxy_rpc.clone());

        let file_watcher = FileWatcher::new();
        let github = Arc::new(AsksGithub::default());

        Self {
            workspace: None,
            proxy_rpc,
            core_rpc,
            catalog_rpc: plugin_rpc,
            buffers: HashMap::new(),
            awaited_in: HashMap::new(),
            renamed: HashMap::new(),
            terminals: HashMap::new(),
            file_watcher,
            last_diff: Default::default(),
            reviews: Arc::new(Reviews::new(github.bases().clone())),
            all_work: Arc::new(TellsAllWork::new(github.bases().clone())),
            walks: WalksWorktrees::default(),
            cleans_up: CleansUp::default(),
            github,
            window_id: 1,
            tab_id: 1,
        }
    }

    /// Shows in the app what git refused, in git's words.
    fn show_git_error(&self, title: &str, error: &anyhow::Error) {
        let words: Vec<_> = error
            .chain()
            .map(|cause| match cause.downcast_ref::<git2::Error>() {
                // It would add its class and code, which say nothing to a reader.
                Some(error) => error.message().to_string(),
                None => cause.to_string(),
            })
            .collect();
        self.core_rpc.show_message(
            title.to_owned(),
            ShowMessageParams {
                typ: MessageType::ERROR,
                message: words.join(": "),
            },
        );
    }

    /// Tells the app of git's state, which no watch does for what is outside the workspace.
    fn report_git_changes(&self) {
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        let core_rpc = self.core_rpc.clone();
        let last_diff = self.last_diff.clone();
        let reviews = self.reviews.clone();
        let (all_work, github) = (self.all_work.clone(), self.github.clone());
        thread::spawn(move || {
            report_git_changes(&workspace, &core_rpc, &last_diff);
            all_work.has_news();
            github.has_news();
            reviews.look(&workspace, &core_rpc);
        });
    }

    /// Has all look again whose answers go by what GitHub says the branches stand on.
    fn tells_of_bases(&self, workspace: &Path) -> impl Fn() + Send + 'static {
        let (all_work, reviews) = (self.all_work.clone(), self.reviews.clone());
        let core_rpc = self.core_rpc.clone();
        let workspace = workspace.to_path_buf();
        move || {
            all_work.has_news();
            let (reviews, core_rpc) = (reviews.clone(), core_rpc.clone());
            let workspace = workspace.clone();
            thread::spawn(move || reviews.look(&workspace, &core_rpc));
        }
    }

    fn look_at_the_review(&self) {
        if let Some(workspace) = self.workspace.clone() {
            let core_rpc = self.core_rpc.clone();
            let reviews = self.reviews.clone();
            thread::spawn(move || reviews.look(&workspace, &core_rpc));
        }
    }

    /// Tells the app what has become of an open file, once a report of it, or of a folder it is in,
    /// has come.
    fn open_file_reported(&mut self, path: PathBuf) {
        let Some((deleted, mod_time)) = self
            .buffers
            .get(&path)
            .map(|buffer| (buffer.deleted, buffer.mod_time))
        else {
            return;
        };
        let is_file = path.is_file();
        let is_watched = self.file_watcher.is_watching(&path, OPEN_FILE_EVENT_TOKEN);
        // inotify watches the file and not its name, so a new file of that name is not heard.
        let by_name = cfg!(any(target_os = "macos", windows));
        if deleted
            || mod_time.is_none()
            || !is_watched
            || !is_file
            || !(by_name || self.in_workspace(&path))
        {
            self.watch_open_file(&path);
        }
        let Some(buffer) = self.buffers.get_mut(&path) else {
            return;
        };
        if is_file {
            let mod_time = get_mod_time(&path);
            if !deleted && mod_time == buffer.mod_time {
                return;
            }
            match disk::read(&path) {
                Ok(read) => {
                    buffer.mod_time = read.mod_time;
                    buffer.deleted = false;
                    let content = match String::from_utf8(read.bytes) {
                        Ok(content) => FileChanged::Change(content),
                        Err(_) => FileChanged::Unreadable,
                    };
                    self.core_rpc.open_file_changed(path, content, read.stamp);
                }
                Err(err) => {
                    tracing::error!(
                        "Failed to re-read file after change notification: {err}"
                    );
                }
            }
        } else if buffer.mod_time.is_some() && !deleted {
            buffer.deleted = true;
            self.core_rpc.open_file_changed(
                path,
                FileChanged::Delete,
                DiskStamp::NoFile,
            );
        }
    }

    fn tell_opened(&self, buffer: &Buffer) {
        self.catalog_rpc.did_open_document(
            &buffer.path,
            buffer.language_id.to_string(),
            buffer.rev as i32,
            buffer.rope.to_string(),
        );
    }

    /// Goes on with `buffer` as the file at its path, in place of one that was there before.
    fn open_buffer(&mut self, buffer: Buffer) {
        let path = buffer.path.clone();
        self.renamed.remove(&path);
        if let Some(dropped) = self.buffers.remove(&path) {
            let language_id = dropped.language_id.to_string();
            self.catalog_rpc.did_close_document(&path, language_id);
        }
        self.tell_opened(&buffer);
        self.buffers.insert(path.clone(), buffer);
        self.watch_open_file(&path);
    }

    /// Renames a file, or a folder that open files can be in.
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        let open: Vec<_> = self
            .buffers
            .keys()
            .filter(|path| path.starts_with(from))
            .cloned()
            .collect();
        // The watch of an open file holds the folder it is in, and Windows renames no folder above
        // one that is held. The watch's own thread lets go of it a little later.
        for path in &open {
            self.unwatch_open_file(path);
        }
        let mut result = fs::rename(from, to);
        let mut tries = if cfg!(windows) && !open.is_empty() {
            20
        } else {
            0
        };
        while tries > 0
            && matches!(&result, Err(e) if e.kind() == io::ErrorKind::PermissionDenied)
        {
            thread::sleep(Duration::from_millis(50));
            result = fs::rename(from, to);
            tries -= 1;
        }
        if result.is_err() {
            for path in open {
                self.watch_open_file(&path);
                self.open_file_reported(path);
            }
        }
        result
    }

    /// Goes on with the open files at or in `from` under their new paths, and returns those.
    fn path_renamed(&mut self, from: &Path, to: &Path) -> Vec<PathBuf> {
        let moved: Vec<_> = self
            .buffers
            .keys()
            .filter_map(|path| {
                Some((path.clone(), path_after_rename(path, from, to)?))
            })
            .collect();
        let mut renamed = Vec::new();
        for (old, new) in moved {
            let Some(mut buffer) = self.buffers.remove(&old) else {
                continue;
            };
            let language_id = buffer.language_id.to_string();
            self.catalog_rpc.did_close_document(&old, language_id);
            buffer.set_path(new.clone());
            self.open_buffer(buffer);
            self.renamed.insert(old, new.clone());
            renamed.push(new);
        }
        renamed
    }

    /// The path that the open file at `path` has now.
    fn current_path(&self, mut path: PathBuf) -> PathBuf {
        while let Some(new) = self.renamed.get(&path) {
            path.clone_from(new);
        }
        path
    }

    fn in_workspace(&self, path: &Path) -> bool {
        self.workspace.as_ref().is_some_and(|w| path.starts_with(w))
    }

    /// Watches an open file, or watches it again once it has come or gone. For one that is gone
    /// the nearest folder above it is watched, unless the workspace is, which it is in.
    fn watch_open_file(&mut self, path: &Path) {
        self.unwatch_open_file(path);
        if path.exists() {
            self.file_watcher.watch(path, false, OPEN_FILE_EVENT_TOKEN);
            return;
        }
        if self.in_workspace(path) {
            return;
        }
        if let Some(folder) = folder_to_await_in(path) {
            self.file_watcher
                .watch(folder, false, OPEN_FILE_EVENT_TOKEN);
            self.awaited_in
                .insert(path.to_path_buf(), folder.to_path_buf());
        }
        // It can have come before the folder was watched.
        if path.exists() {
            let path = path.to_path_buf();
            self.proxy_rpc
                .notification(ProxyNotification::OpenFileChanged { path });
        }
    }

    fn unwatch_open_file(&mut self, path: &Path) {
        self.file_watcher.unwatch(path, OPEN_FILE_EVENT_TOKEN);
        if let Some(folder) = self.awaited_in.remove(path) {
            self.file_watcher.unwatch(&folder, OPEN_FILE_EVENT_TOKEN);
        }
    }

    /// What to call once branches or worktrees were made or deleted.
    fn has_news_of_work(&self) -> impl Fn() + Send + use<> {
        let (all_work, github) = (self.all_work.clone(), self.github.clone());
        move || {
            all_work.has_news();
            github.has_news();
        }
    }

    /// Answers from a thread of its own, for what can take a while.
    fn answer_beside(
        &self,
        id: RequestId,
        answer: impl FnOnce(&Path) -> Result<ProxyResponse> + Send + 'static,
    ) {
        let workspace = self.workspace.clone();
        let proxy_rpc = self.proxy_rpc.clone();
        thread::spawn(move || {
            let workspace = workspace.ok_or_else(|| anyhow!("There is no folder"));
            let result = workspace.and_then(|workspace| answer(&workspace));
            let result = result.map_err(|err| RpcError {
                code: 0,
                message: git_message(&err),
            });
            proxy_rpc.handle_response(id, result);
        });
    }

    fn respond_rpc(&self, id: RequestId, result: Result<ProxyResponse, RpcError>) {
        self.proxy_rpc.handle_response(id, result);
    }

    fn get_buffer_or_insert(&mut self, path: PathBuf) -> &mut Buffer {
        self.buffers
            .entry(path.clone())
            .or_insert(Buffer::new(BufferId::next(), path))
    }
}

/// The nearest folder above `path` that is there. On macOS a watched folder reports all that is
/// below it, so none right under the root is taken, except the file's own.
fn folder_to_await_in(path: &Path) -> Option<&Path> {
    let folder = path.ancestors().skip(1).find(|folder| folder.is_dir())?;
    let is_own = path.parent() == Some(folder);
    let depth = folder
        .components()
        .filter(|part| matches!(part, Component::Normal(_)))
        .count();
    (is_own || depth > 1).then_some(folder)
}

fn not_open(path: &Path) -> RpcError {
    RpcError {
        code: 0,
        message: format!("{} is not open", path.display()),
    }
}

/// What the app is told of once it has been quiet for a while.
enum Change {
    /// What git says can be another.
    Git,
    /// The explorer has to read its folders again.
    Explorer,
    /// The copy that a save makes and removes, and whether it has just been made. The explorer
    /// hears of one that stays.
    Copy(PathBuf, bool),
}

struct FileWatchNotifier {
    core_rpc: CoreRpcHandler,
    changed_files: Sender<PathBuf>,
    workspace: Option<PathBuf>,
    /// The folder of the workspace's repository, with no link in it.
    repository: Option<PathBuf>,
    /// The folders that git keeps for the workspace: its own, and the one with its branches.
    git_folders: Vec<PathBuf>,
    workspace_fs_change_handler: Arc<Mutex<Option<Sender<Change>>>>,
    /// The copies of saves that have outlived them, so the explorer can show them.
    copies_that_stay: Arc<Mutex<HashSet<PathBuf>>>,
    last_diff: Arc<Mutex<DiffInfo>>,
    reviews: Arc<Reviews>,
    all_work: Arc<TellsAllWork>,
    github: Arc<AsksGithub>,
}

impl Notify for FileWatchNotifier {
    fn notify(&self, events: Vec<(WatchToken, notify::Event)>) {
        self.handle_fs_events(events);
    }
}

impl FileWatchNotifier {
    fn new(
        workspace: Option<PathBuf>,
        core_rpc: CoreRpcHandler,
        proxy_rpc: ProxyRpcHandler,
        last_diff: Arc<Mutex<DiffInfo>>,
        reviews: Arc<Reviews>,
        all_work: Arc<TellsAllWork>,
        github: Arc<AsksGithub>,
    ) -> Self {
        let found = workspace
            .as_deref()
            .and_then(|workspace| WorkspaceRepository::open(workspace).ok());
        let repository = found.as_ref().map(|found| without_links(&found.root));
        let git_folders = found.map_or_else(Vec::new, |found| {
            let (own, common) = git_folders(&found.repo);
            vec![own, common]
        });
        Self {
            workspace,
            repository,
            git_folders,
            core_rpc,
            changed_files: when_quiet(move |path| {
                proxy_rpc.notification(ProxyNotification::OpenFileChanged { path });
            }),
            workspace_fs_change_handler: Arc::new(Mutex::new(None)),
            copies_that_stay: Default::default(),
            last_diff,
            reviews,
            all_work,
            github,
        }
    }

    fn handle_fs_events(&self, events: Vec<(WatchToken, notify::Event)>) {
        for (token, event) in events {
            match token {
                OPEN_FILE_EVENT_TOKEN => self.handle_open_file_fs_event(event),
                WORKSPACE_EVENT_TOKEN => self.handle_workspace_fs_event(event),
                GIT_EVENT_TOKEN => {
                    if self.is_news_of_git(&event) {
                        self.tell_soon(vec![Change::Git]);
                    }
                }
                _ => {}
            }
        }
    }

    fn handle_open_file_fs_event(&self, event: notify::Event) {
        let kind = event.kind;
        if kind.is_create() || kind.is_modify() || kind.is_remove() {
            for path in event.paths {
                let is_in = |folder: &Option<PathBuf>, path: &Path| {
                    folder.as_ref().is_some_and(|f| path.starts_with(f))
                };
                if !is_in(&self.workspace, &path)
                    && is_in(&self.repository, &without_links(&path))
                {
                    self.tell_soon(vec![Change::Git]);
                }
                self.open_file_reported(path);
            }
        }
    }

    /// Passes on that a file which can be open has changed, or a folder that can hold one.
    fn open_file_reported(&self, path: PathBuf) {
        if let Err(err) = self.changed_files.send(path) {
            tracing::error!("{:?}", err);
        }
    }

    fn handle_workspace_fs_event(&self, event: notify::Event) {
        let explorer_change = match &event.kind {
            notify::EventKind::Create(_)
            | notify::EventKind::Remove(_)
            | notify::EventKind::Modify(notify::event::ModifyKind::Name(_)) => true,
            notify::EventKind::Modify(_) => false,
            _ => return,
        };
        if explorer_change {
            // A folder that is moved says nothing of the files in it.
            for path in &event.paths {
                self.open_file_reported(path.clone());
            }
        }

        let is_copies =
            !event.paths.is_empty() && event.paths.iter().all(|p| disk::is_copy(p));
        let mut changes = Vec::new();
        if self.is_news_of_git(&event) {
            changes.push(Change::Git);
        }
        if explorer_change && is_copies {
            let is_made = event.kind.is_create();
            let of = |path| Change::Copy(path, is_made);
            changes.extend(event.paths.into_iter().map(of));
        } else if explorer_change {
            changes.push(Change::Explorer);
        }
        if !changes.is_empty() {
            self.tell_soon(changes);
        }
    }

    /// Whether git can say something else after `event`, in its folder or out of it.
    fn is_news_of_git(&self, event: &notify::Event) -> bool {
        use notify::{EventKind, event::ModifyKind};
        let is_written = matches!(event.kind, EventKind::Modify(ref kind)
            if !matches!(kind, ModifyKind::Name(_)));
        event.paths.is_empty()
            || event.paths.iter().any(|path| {
                let known = self
                    .git_folders
                    .iter()
                    .find_map(|folder| path.strip_prefix(folder).ok());
                let Some(inside) = known.or_else(|| {
                    let mut parts = path.components();
                    parts
                        .any(|part| part.as_os_str() == ".git")
                        .then(|| parts.as_path())
                }) else {
                    return true;
                };
                // Windows tells of a folder too when something in it is new, and that can be late.
                is_news_in_git_folder(inside) && !(is_written && path.is_dir())
            })
    }

    /// Tells the app of `changes` once no more has come for a while.
    fn tell_soon(&self, changes: Vec<Change>) {
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        let send = |sender: &Sender<Change>| {
            for change in changes {
                if let Err(err) = sender.send(change) {
                    tracing::error!("{:?}", err);
                }
            }
        };

        let mut handler = self.workspace_fs_change_handler.lock();
        if let Some(sender) = handler.as_mut() {
            send(sender);
            return;
        }
        let (sender, receiver) = crossbeam_channel::unbounded();
        send(&sender);

        let local_handler = self.workspace_fs_change_handler.clone();
        let core_rpc = self.core_rpc.clone();
        let last_diff = self.last_diff.clone();
        let reviews = self.reviews.clone();
        let (all_work, github) = (self.all_work.clone(), self.github.clone());
        let copies_that_stay = self.copies_that_stay.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(500));

            {
                local_handler.lock().take();
            }

            let mut git_change = false;
            let mut explorer_change = false;
            let mut copies = HashMap::new();
            for change in receiver {
                match change {
                    Change::Git => git_change = true,
                    Change::Explorer => explorer_change = true,
                    Change::Copy(path, is_made) => {
                        copies.entry(path).or_insert(is_made);
                    }
                }
            }
            // One that has come and gone since was never seen. macOS tells of a removal together
            // with the creation, however long ago that was.
            let mut stay = copies_that_stay.lock();
            for (path, is_made) in copies {
                let was_there = stay.remove(&path) || !is_made;
                let is_there = path.exists();
                explorer_change |= was_there || is_there;
                if is_there {
                    stay.insert(path);
                }
            }
            drop(stay);
            if explorer_change {
                core_rpc.workspace_file_change();
            }
            if git_change {
                report_git_changes(&workspace, &core_rpc, &last_diff);
                all_work.has_news();
                github.has_news();
                reviews.look(&workspace, &core_rpc);
            }
        });
        *handler = Some(sender);
    }
}

#[derive(Clone, Debug)]
pub struct DiffHunk {
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    pub header: String,
}

/// Where the links in `path` lead, as far as it is there.
fn without_links(path: &Path) -> PathBuf {
    path.ancestors()
        .find_map(|above| {
            let rest = path.strip_prefix(above).ok()?;
            let above = above.canonicalize().ok()?;
            // Joined with nothing, the path of a file would end in a slash.
            Some(above.join(rest).components().collect())
        })
        .unwrap_or_else(|| path.to_path_buf())
}

/// Whether git can say something else once `path` in its folder is another: not for its objects,
/// logs and lock files.
fn is_news_in_git_folder(path: &Path) -> bool {
    if path
        .extension()
        .is_some_and(|extension| extension == "lock")
    {
        return false;
    }
    let mut above = None;
    for part in path.iter().filter_map(|part| part.to_str()) {
        // The folders in these two have names from outside git.
        let is_gits = !matches!(above, Some("modules" | "worktrees"));
        match part {
            "refs" | "info" | "rebase-merge" | "rebase-apply" if is_gits => {
                return true;
            }
            "objects" | "logs" if is_gits => return false,
            _ => above = Some(part),
        }
    }
    above.is_none_or(|name| {
        name.ends_with("HEAD") || matches!(name, "index" | "packed-refs" | "config")
    })
}

/// The folder of `repo` itself and the one with its branches, which a worktree has elsewhere.
fn git_folders(repo: &Repository) -> (PathBuf, PathBuf) {
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.into());
    (real(repo.path()), real(repo.commondir()))
}

/// The folders where git has its commits, its branches, what is staged and what it ignores, each with
/// whether what is below it counts too, but for those the workspace's own watch covers.
fn git_folders_outside(workspace: &Path) -> Vec<(PathBuf, bool)> {
    let Ok(WorkspaceRepository { repo, .. }) = WorkspaceRepository::open(workspace)
    else {
        return Vec::new();
    };
    let workspace = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.into());
    let (own, common) = git_folders(&repo);
    let mut folders = vec![
        (common.join("refs"), true),
        (common.join("info"), false),
        (own.clone(), false),
    ];
    if common != own {
        folders.push((common, false));
    }
    folders.retain(|(folder, _)| !folder.starts_with(&workspace));
    folders
}

fn watch_workspace(watcher: &mut FileWatcher, workspace: &Path) {
    watcher.watch(workspace, true, WORKSPACE_EVENT_TOKEN);
    for (path, recursive) in git_folders_outside(workspace) {
        watcher.watch(&path, recursive, GIT_EVENT_TOKEN);
    }
}

/// Tells the app of git's state if it is another than the app was told last.
fn report_git_changes(
    workspace: &Path,
    core_rpc: &CoreRpcHandler,
    last_diff: &Mutex<DiffInfo>,
) {
    // Taken before the look at git, so that the last to look is the last to tell.
    let mut last_diff = last_diff.lock();
    if let Some(diff) = git_diff_new(workspace)
        && diff != *last_diff
    {
        core_rpc.diff_info(diff.clone());
        *last_diff = diff;
    }
}

fn git_init(workspace_path: &Path) -> Result<()> {
    if Repository::discover(workspace_path).is_err() {
        Repository::init(workspace_path)?;
    };
    Ok(())
}

/// How many pairs of a new and a deleted file are compared for a rename. Each is compared with each,
/// and this runs after every save.
pub(crate) const COMPARED_AT_MOST: usize = 200 * 200;

/// The repository a workspace is in, with the paths its files have for Lapce.
pub(crate) struct WorkspaceRepository {
    pub(crate) repo: Repository,
    workspace: PathBuf,
    /// The workspace's own path in the repository, where it is in the repository's folder.
    inside: Option<PathBuf>,
    /// The repository's folder, by the workspace's own path to it where that has it.
    root: PathBuf,
}

impl WorkspaceRepository {
    pub(crate) fn open(workspace: &Path) -> Result<Self> {
        // `Repository::discover` forgets the folder of a `.git` file that names another.
        let repo = Repository::open_ext(
            workspace,
            RepositoryOpenFlags::CROSS_FS,
            &[] as &[&Path],
        )?;
        let root = repo
            .workdir()
            .ok_or_else(|| anyhow!("The repository has no working folder"))?;
        // git follows links on its way to the folder. Some volumes on Windows, as RAM disks, know
        // no canonical path.
        let real =
            |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let real_root = real(root);
        let inside = real(workspace)
            .strip_prefix(&real_root)
            .ok()
            .map(Path::to_path_buf);
        let root = inside
            .as_ref()
            .and_then(|inside| {
                workspace.ancestors().nth(inside.components().count())
            })
            .filter(|above| real(above) == real_root)
            .map_or_else(|| root.components().collect(), Path::to_path_buf);
        Ok(Self {
            workspace: workspace.to_path_buf(),
            inside,
            root,
            repo,
        })
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The path of the file that git knows as `path`.
    pub(crate) fn path_of(&self, path: &Path) -> PathBuf {
        self.inside
            .as_ref()
            .and_then(|inside| path.strip_prefix(inside).ok())
            .map_or_else(|| self.root.join(path), |path| self.workspace.join(path))
            // git's own separator is a slash on Windows too.
            .components()
            .collect()
    }

    /// The file at `path` for a message: as git knows it, if it does.
    fn name_of(&self, path: &Path) -> String {
        let in_git = self.path_in_git(path);
        in_git.as_deref().unwrap_or(path).display().to_string()
    }

    /// What git knows the file at `path` as.
    fn path_in_git(&self, path: &Path) -> Result<PathBuf> {
        if let Some(inside) = &self.inside
            && let Ok(path) = path.strip_prefix(&self.workspace)
        {
            return Ok(inside.join(path));
        }
        Ok(path.strip_prefix(&self.root)?.to_path_buf())
    }

    /// git's index. As for git itself, a file that a sparse checkout leaves out and that is on disk
    /// after all is one like any other in it.
    pub(crate) fn index(&self) -> Result<Index> {
        let mut index = self.repo.index()?;
        let config = self.repo.config()?;
        let is_set = |name| config.get_bool(name).unwrap_or(false);
        if !is_set("core.sparseCheckout")
            || is_set("sparse.expectFilesOutsideOfPatterns")
        {
            return Ok(index);
        }
        let mut there = Vec::new();
        // Of thousands of files, most are in a few folders that are not there.
        let mut missing: Option<PathBuf> = None;
        for mut entry in index.iter() {
            let skipped = IndexEntryExtendedFlag::SKIP_WORKTREE.bits();
            if entry.flags_extended & skipped == 0 {
                continue;
            }
            let Some(path) = path_from_bytes(&entry.path) else {
                continue;
            };
            if missing
                .as_ref()
                .is_some_and(|folder| path.starts_with(folder))
            {
                continue;
            }
            let is_there =
                |path: &Path| self.root.join(path).symlink_metadata().is_ok();
            if is_there(path) {
                entry.flags_extended &= !skipped;
                there.push(entry);
            } else {
                missing = path
                    .ancestors()
                    .take_while(|path| !is_there(path))
                    .last()
                    .map(Path::to_path_buf);
            }
        }
        for entry in there {
            index.add(&entry)?;
        }
        Ok(index)
    }
}

fn path_from_bytes(path: &[u8]) -> Option<&Path> {
    #[cfg(unix)]
    let path = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(path);
    #[cfg(not(unix))]
    let path = std::str::from_utf8(path).ok()?;
    Some(Path::new(path))
}

/// Whether git takes the file at `path` for unchanged, whatever is on disk: a sparse checkout leaves
/// it out, or it was marked by `git update-index`.
pub(crate) fn is_taken_as_unchanged(index: &Index, path: &Path) -> bool {
    index.get_path(path, 0).is_some_and(|entry| {
        entry.flags & IndexEntryFlag::VALID.bits() != 0
            || entry.flags_extended & IndexEntryExtendedFlag::SKIP_WORKTREE.bits()
                != 0
    })
}

/// The commit that `git commit --only` makes of the files of `diffs`: what is staged of others stays
/// staged. A merge and a picked commit, where git refuses that, go in with all that is staged.
fn git_commit(
    workspace_path: &Path,
    message: &str,
    diffs: Vec<FileDiff>,
) -> Result<()> {
    let files = WorkspaceRepository::open(workspace_path)?;
    let repo = &files.repo;
    let signature = repo.signature().map_err(|e| match e.code() {
        NotFound => anyhow!(
            "No user.name and/or user.email configured for this git repository."
        ),
        _ => anyhow!("Error while creating commit's signature: {}", e.message()),
    })?;
    let mut parents = match repo.head() {
        Ok(head) => vec![head.peel_to_commit()?],
        Err(e) if e.code() == git2::ErrorCode::UnbornBranch => vec![],
        Err(e) => return Err(e.into()),
    };
    let merged = commits_in(repo, "MERGE_HEAD")?;
    if repo.path().join("MERGE_AUTOSTASH").exists() {
        bail!(
            "This merge has put changes aside (--autostash). Finish it with git commit in a terminal."
        );
    }
    let picked = commits_in(repo, "CHERRY_PICK_HEAD")?;
    let is_whole = !merged.is_empty() || !picked.is_empty();
    let author = picked.first().map(|picked| picked.author().to_owned());
    let head = parents.first().map(|head| head.tree()).transpose()?;
    parents.extend(merged);

    let mut index = files.index()?;
    // The list can be older than what is left out.
    let is_left_out = |index: &Index, path: &Path| {
        let path = files.path_in_git(path);
        path.is_ok_and(|path| is_taken_as_unchanged(index, &path))
    };
    // Removals first: another file can be at the old path of a renamed one, and where git ignores
    // case the two names of one can be the same to it.
    for diff in &diffs {
        if let FileDiff::Deleted(old) | FileDiff::Renamed { old, .. } = diff
            && !is_left_out(&index, old)
        {
            files
                .path_in_git(old)
                .and_then(|old| Ok(index.remove_path(&old)?))
                .with_context(|| files.name_of(old))?;
        }
    }
    for diff in &diffs {
        match diff {
            FileDiff::Modified(new)
            | FileDiff::Added(new)
            | FileDiff::Renamed { new, .. }
                if !is_left_out(&index, new) =>
            {
                files
                    .path_in_git(new)
                    .and_then(|new| Ok(index.add_path(&new)?))
                    .with_context(|| files.name_of(new))?
            }
            _ => {}
        }
    }
    let tree = if is_whole {
        index.write_tree()?
    } else {
        let mut committed = Index::new()?;
        if let Some(head) = head {
            committed.read_tree(&head)?;
        }
        let ticked = diffs
            .iter()
            .flat_map(|diff| match diff {
                FileDiff::Renamed { old, new, .. } => vec![old, new],
                FileDiff::Modified(path)
                | FileDiff::Added(path)
                | FileDiff::Deleted(path) => vec![path],
            })
            .map(|path| files.path_in_git(path))
            .collect::<Result<Vec<_>>>()?;
        for path in &ticked {
            committed.remove_path(path)?;
        }
        for entry in ticked.iter().filter_map(|path| index.get_path(path, 0)) {
            committed.add(&entry)?;
        }
        committed.write_tree_to(repo)?
    };
    let tree = repo.find_tree(tree)?;

    // The index goes first, as another program can hold it.
    let index_file = index.path().context("The index has no file")?.to_path_buf();
    let before = match fs::read(&index_file) {
        Ok(before) => Some(before),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    index.write()?;
    let parents = parents.iter().collect::<Vec<_>>();
    let commit = repo.commit(
        Some("HEAD"),
        author.as_ref().unwrap_or(&signature),
        &signature,
        message,
        &tree,
        &parents,
    );
    if let Err(e) = commit {
        let put_back = match before {
            Some(before) => put_index_back(&index_file, &before),
            None => fs::remove_file(&index_file),
        };
        if let Err(e) = put_back {
            tracing::error!("Failed to put git's index back: {e}");
        }
        return Err(e.into());
    }
    end_what_was_committed(repo);
    Ok(())
}

/// The commits that git has noted in its file `name`, or none without the file.
fn commits_in<'a>(
    repo: &'a Repository,
    name: &str,
) -> Result<Vec<git2::Commit<'a>>> {
    match fs::read_to_string(repo.path().join(name)) {
        Ok(ids) => ids
            .lines()
            .map(|id| Ok(repo.find_commit(Oid::from_str(id)?)?))
            .collect(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e.into()),
    }
}

/// By way of git's own lock, as other programs read and write the index.
fn put_index_back(index: &Path, content: &[u8]) -> io::Result<()> {
    let lock = index.with_added_extension("lock");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock)?;
    let written = file.write_all(content);
    drop(file);
    written
        .and_then(|_| fs::rename(&lock, index))
        // With the lock left behind git would refuse everything.
        .inspect_err(|_| drop(fs::remove_file(&lock)))
}

/// Removes the files by which git knows of a merge, a picked or a reverted commit, as git does after
/// a commit. `Repository::cleanup_state` would end a rebase and a bisection too.
fn end_what_was_committed(repo: &Repository) {
    for name in [
        "MERGE_HEAD",
        "MERGE_MODE",
        "MERGE_MSG",
        "SQUASH_MSG",
        "AUTO_MERGE",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
    ] {
        if let Err(e) = fs::remove_file(repo.path().join(name))
            && e.kind() != io::ErrorKind::NotFound
        {
            tracing::error!("Failed to remove {name}: {e}");
        }
    }
}

fn git_checkout(workspace_path: &Path, reference: &str) -> Result<()> {
    let WorkspaceRepository { repo, .. } =
        WorkspaceRepository::open(workspace_path)?;
    let checkout = || {
        let (object, found) = repo.revparse_ext(reference)?;
        repo.checkout_tree(&object, None)?;
        match found.as_ref().map(|found| found.name()).transpose()? {
            Some(name) => repo.set_head(name)?,
            None => repo.set_head_detached(object.id())?,
        }
        Ok::<_, anyhow::Error>(())
    };
    checkout().with_context(|| reference.to_string())
}

/// Takes an empty folder from the place of the file at `path`, and fails for anything there but a
/// file, or a link if it was one, and for what is in the place of a folder it was in. A forced
/// checkout deletes all of that, or writes to it.
fn make_way_for(repo: &Repository, path: &Path, is_link: bool) -> Result<()> {
    let root = repo.workdir().context("The repository has no files")?;
    let found = |path: &Path| root.join(path).symlink_metadata();
    let folders = path.ancestors().skip(1);
    for folder in folders.filter(|folder| !folder.as_os_str().is_empty()) {
        if found(folder).is_ok_and(|found| !found.is_dir()) {
            bail!("{} is in the way", folder.display());
        }
    }
    match found(path) {
        Ok(found) if found.is_dir() => {
            fs::remove_dir(root.join(path)).context("A folder is in the way")
        }
        // The checkout would write through a link, to the file that it names.
        Ok(found) if !found.is_file() && !(is_link && found.is_symlink()) => {
            Err(anyhow!("A link or a special file is in the way"))
        }
        _ => Ok(()),
    }
}

fn git_discard_files_changes<'a>(
    workspace_path: &Path,
    files: impl Iterator<Item = &'a Path>,
) -> Result<()> {
    let repository = WorkspaceRepository::open(workspace_path)?;
    let repo = &repository.repo;
    let mut index = repository.index()?;
    for path in files {
        let mut discard = || {
            let path = repository.path_in_git(path)?;
            let staged_stays = "The change is staged, and a discard leaves that";
            let Some(entry) = index.get_path(&path, 0) else {
                if repo.status_file(&path).is_ok_and(|s| s.is_index_deleted()) {
                    bail!(staged_stays);
                }
                bail!("Not in git's index, so there is nothing to restore it from");
            };
            let is_left_out = is_taken_as_unchanged(&index, &path);
            if !is_left_out {
                if entry.mode != u32::from(FileMode::Commit) {
                    let is_link = entry.mode == u32::from(FileMode::Link);
                    make_way_for(repo, &path, is_link)?;
                }
                // A checkout with no path takes every file.
                let mut checkout = CheckoutBuilder::new();
                checkout
                    .update_only(false)
                    .force()
                    .disable_pathspec_match(true)
                    .path(&path);
                repo.checkout_index(Some(&mut index), Some(&mut checkout))?;
            }
            // libgit2 passes over a name it can't read, without an error.
            let changed =
                Status::WT_MODIFIED | Status::WT_DELETED | Status::WT_TYPECHANGE;
            let staged = Status::INDEX_NEW
                | Status::INDEX_MODIFIED
                | Status::INDEX_TYPECHANGE;
            let status = repo.status_file(&path)?;
            if status.intersects(changed) && !is_left_out {
                bail!("The file is still changed");
            }
            if status.intersects(staged) {
                bail!(staged_stays);
            }
            Ok(())
        };
        discard().with_context(|| repository.name_of(path))?;
    }
    Ok(())
}

/// Brings the file at `old` back, which was renamed to `new`, and takes `new` out of the index.
/// A file that is at `old` stays as it is.
fn git_discard_rename(workspace_path: &Path, old: &Path, new: &Path) -> Result<()> {
    let files = WorkspaceRepository::open(workspace_path)?;
    let (old_in_git, new_in_git) =
        (files.path_in_git(old)?, files.path_in_git(new)?);
    let mut index = files.index()?;
    // Before the look for `old`, which is the same entry where the case alone has changed and git
    // ignores it.
    if index.get_path(&new_in_git, 0).is_some() {
        index.remove_path(&new_in_git)?;
    }
    if index.get_path(&old_in_git, 0).is_none() {
        let head = files.repo.head()?.peel_to_tree()?;
        let entry = head.get_path(&old_in_git)?;
        index.add(&index_entry(&old_in_git, entry.id(), entry.filemode()))?;
    }
    index.write()?;
    if is_taken_as_unchanged(&index, &old_in_git) {
        return Ok(());
    }
    match old.symlink_metadata() {
        // The folder `new` was in, if it was renamed into one of its own old name.
        Ok(found) if found.is_dir() => fs::remove_dir(old)?,
        Ok(_) => return Ok(()),
        Err(_) => {}
    }
    let mut checkout = CheckoutBuilder::new();
    checkout
        .recreate_missing(true)
        .disable_pathspec_match(true)
        .path(&old_in_git);
    files
        .repo
        .checkout_index(Some(&mut index), Some(&mut checkout))?;
    old.symlink_metadata()?;
    Ok(())
}

/// An entry that says nothing of the file on disk, so git reads that.
pub(crate) fn index_entry(path: &Path, id: Oid, mode: i32) -> IndexEntry {
    // git's paths have slashes on Windows too.
    let names: Vec<_> = path
        .components()
        .map(|name| name.as_os_str().as_encoded_bytes())
        .collect();
    IndexEntry {
        ctime: IndexTime::new(0, 0),
        mtime: IndexTime::new(0, 0),
        dev: 0,
        ino: 0,
        mode: mode as u32,
        uid: 0,
        gid: 0,
        file_size: 0,
        id,
        flags: 0,
        flags_extended: 0,
        path: names.join(&b'/'),
    }
}

fn git_delta_format(
    files: &WorkspaceRepository,
    delta: &git2::DiffDelta,
) -> Option<(git2::Delta, git2::Oid, PathBuf)> {
    match delta.status() {
        git2::Delta::Added | git2::Delta::Untracked => Some((
            git2::Delta::Added,
            delta.new_file().id(),
            delta.new_file().path().map(|p| files.path_of(p))?,
        )),
        git2::Delta::Deleted => Some((
            git2::Delta::Deleted,
            delta.old_file().id(),
            delta.old_file().path().map(|p| files.path_of(p))?,
        )),
        git2::Delta::Modified => Some((
            git2::Delta::Modified,
            delta.new_file().id(),
            delta.new_file().path().map(|p| files.path_of(p))?,
        )),
        _ => None,
    }
}

/// The old and the new path of each staged rename that git finds among `paths` by what the texts
/// have in common.
fn similar_files<'a>(
    repo: &Repository,
    head: Option<&git2::Tree>,
    paths: impl Iterator<Item = &'a Path>,
) -> Result<Vec<(PathBuf, PathBuf)>, git2::Error> {
    let mut options = DiffOptions::new();
    options.disable_pathspec_match(true);
    for path in paths {
        options.pathspec(path);
    }
    let mut diff = repo.diff_tree_to_index(head, None, Some(&mut options))?;
    diff.find_similar(Some(DiffFindOptions::new().renames(true)))?;
    let renamed = diff
        .deltas()
        .filter(|delta| delta.status() == git2::Delta::Renamed);
    Ok(renamed
        .filter_map(|delta| {
            let (old, new) = (delta.old_file().path()?, delta.new_file().path()?);
            Some((old.to_path_buf(), new.to_path_buf()))
        })
        .collect())
}

/// The program with the branch of its folder.
fn with_branch(mut in_front: InFront) -> InFront {
    if let InFront::Program(program) = &mut in_front {
        let repo = program.folder.as_ref();
        let repo = repo.and_then(|folder| Repository::discover(folder).ok());
        program.branch = repo.and_then(|repo| {
            // A branch with no commit yet has no head, but a name.
            let head = repo.find_reference("HEAD").ok()?;
            let name = head.symbolic_target().ok()??;
            Some(name.strip_prefix("refs/heads/")?.to_string())
        });
    }
    in_front
}

fn git_diff_new(workspace_path: &Path) -> Option<DiffInfo> {
    let files = WorkspaceRepository::open(workspace_path).ok()?;
    let repo = &files.repo;
    let name = match repo.head() {
        Ok(head) => head.shorthand().ok()?.to_string(),
        _ => "(No branch)".to_owned(),
    };

    let mut branches = Vec::new();
    for branch in repo.branches(None).ok()? {
        branches.push(branch.ok()?.0.name().ok()??.to_string());
    }

    let mut tags = Vec::new();
    if let Ok(git_tags) = repo.tag_names(None) {
        for tag in git_tags.into_iter().flatten() {
            let Some(tag) = tag else {
                continue;
            };
            tags.push(tag.to_owned());
        }
    }

    let index = files.index().ok()?;
    let mut deltas = Vec::new();
    let mut diff_options = DiffOptions::new();
    let diff = repo
        .diff_index_to_workdir(
            Some(&index),
            Some(
                diff_options
                    .include_untracked(true)
                    .recurse_untracked_dirs(true),
            ),
        )
        .ok()?;
    for delta in diff.deltas() {
        let path = delta.old_file().path();
        if path.is_some_and(|path| is_taken_as_unchanged(&index, path)) {
            continue;
        }
        if let Some(delta) = git_delta_format(&files, &delta) {
            deltas.push(delta);
        }
    }

    // Whatever is staged of one that is gone from the disk, it is deleted.
    let gone: HashMap<PathBuf, usize> = deltas
        .iter()
        .enumerate()
        .filter(|(_, (kind, ..))| *kind == git2::Delta::Deleted)
        .map(|(i, (_, _, path))| (path.clone(), i))
        .collect();
    let unstaged = deltas.len();
    // Those that no commit has, so nothing is renamed from them.
    let mut never_committed = HashSet::new();

    let commit = repo.head().and_then(|head| head.peel_to_commit()).ok();
    let head = commit.as_ref().and_then(|commit| commit.tree().ok());
    // The new and the deleted ones in it, by git's names.
    let (mut added, mut deleted) = (Vec::new(), Vec::new());
    if let Ok(staged_diff) =
        repo.diff_tree_to_index(head.as_ref(), Some(&index), None)
    {
        for delta in staged_diff.deltas() {
            let path = delta.new_file().path().map(|path| files.path_of(path));
            if let Some(i) = path.and_then(|path| gone.get(&path)) {
                if delta.status() == git2::Delta::Added {
                    never_committed.insert(*i);
                }
                continue;
            }
            let of_its_kind = match delta.status() {
                git2::Delta::Added => Some(&mut added),
                git2::Delta::Deleted => Some(&mut deleted),
                _ => None,
            };
            if let (Some(paths), Some(path)) = (of_its_kind, delta.new_file().path())
            {
                paths.push((deltas.len(), path.to_path_buf()));
            }
            deltas.extend(git_delta_format(&files, &delta));
        }
    }

    // Those with the same text first, of which there can be thousands.
    let mut deleted_by_id: HashMap<Oid, VecDeque<usize>> = HashMap::new();
    for (i, (kind, id, _)) in deltas.iter().enumerate() {
        if *kind == git2::Delta::Deleted && !never_committed.contains(&i) {
            deleted_by_id.entry(*id).or_default().push_back(i);
        }
    }
    // Each with whether it is edited too.
    let mut renames = Vec::new();
    let mut renamed_deltas = HashSet::new();
    for (added_index, (kind, id, new)) in deltas.iter().enumerate() {
        if *kind != git2::Delta::Added {
            continue;
        }
        let Some(same) = deleted_by_id.get_mut(id) else {
            continue;
        };
        // One that is in the index and gone from the disk is both, with one path.
        let Some(at) = same.iter().position(|i| deltas[*i].2 != *new) else {
            continue;
        };
        if let Some(deleted_index) = same.remove(at) {
            renames.push(((deltas[deleted_index].2.clone(), new.clone()), false));
            renamed_deltas.extend([added_index, deleted_index]);
        }
    }

    added.retain(|(i, _)| !renamed_deltas.contains(i));
    deleted.retain(|(i, _)| !renamed_deltas.contains(i));
    if !added.is_empty()
        && !deleted.is_empty()
        && added.len() * deleted.len() <= COMPARED_AT_MOST
    {
        let paths = || added.iter().chain(&deleted).map(|(_, path)| path.as_path());
        // It fails where git lacks an old text, as in a partial clone.
        let pairs = similar_files(repo, head.as_ref(), paths()).unwrap_or_default();
        let index_of = |all: &[(usize, PathBuf)], path: &Path| {
            all.iter().find(|(_, p)| p == path).map(|(i, _)| *i)
        };
        for (old, new) in pairs {
            if let Some(old) = index_of(&deleted, &old)
                && let Some(new) = index_of(&added, &new)
            {
                renames.push(((deltas[old].2.clone(), deltas[new].2.clone()), true));
                renamed_deltas.extend([old, new]);
            }
        }
    }

    let mut file_diffs = Vec::new();
    for ((old, new), mut edited) in renames {
        for (i, delta) in deltas.iter().enumerate() {
            if delta.0 == git2::Delta::Modified && delta.2 == new {
                edited = true;
                renamed_deltas.insert(i);
            }
        }
        file_diffs.push(FileDiff::Renamed { old, new, edited });
    }
    let staged: HashSet<_> =
        deltas[unstaged..].iter().map(|(_, _, path)| path).collect();
    for (i, delta) in deltas.iter().enumerate() {
        // One that is edited after it was staged is what it was staged as.
        let is_listed = i < unstaged
            && delta.0 == git2::Delta::Modified
            && staged.contains(&delta.2);
        if is_listed || renamed_deltas.contains(&i) {
            continue;
        }
        let diff = match delta.0 {
            git2::Delta::Added => FileDiff::Added(delta.2.clone()),
            git2::Delta::Deleted => FileDiff::Deleted(delta.2.clone()),
            git2::Delta::Modified => FileDiff::Modified(delta.2.clone()),
            _ => continue,
        };
        file_diffs.push(diff);
    }
    file_diffs.sort_by_key(|diff| diff.path().clone());
    Some(DiffInfo {
        head: name,
        commit: commit.map(|commit| commit.id().to_string()),
        branches,
        tags,
        diffs: file_diffs,
    })
}

/// The commit that the app names `version`: [`HEAD`], or the id of one.
fn commit_of<'a>(repo: &'a Repository, version: &str) -> Result<git2::Commit<'a>> {
    Ok(match version {
        HEAD => repo.head()?.peel_to_commit()?,
        id => repo.find_commit(Oid::from_str(id)?)?,
    })
}

fn old_text(workspace: &Path, path: &Path, version: &str) -> OldText {
    match file_of_commit(workspace, path, version) {
        Ok((_, text)) => OldText::Text(text),
        Err(err) if has_no_head(&err) => {
            tracing::debug!("{}: {err}", path.display());
            OldText::Absent
        }
        Err(err) => {
            tracing::error!("{}: {err}", path.display());
            OldText::Unreadable(git_message(&err))
        }
    }
}

/// What `err` says, without the class and the code that git's own adds.
pub(crate) fn git_message(err: &anyhow::Error) -> String {
    match err.downcast_ref::<git2::Error>() {
        Some(err) => err.message().to_string(),
        None => err.to_string(),
    }
}

/// The repository, and what it calls the text of the file at `path` in the commit `version`, or in
/// the index for [`INDEX`].
pub(crate) fn id_in_version(
    workspace_path: &Path,
    path: &Path,
    version: &str,
) -> Result<(WorkspaceRepository, Oid)> {
    let files = WorkspaceRepository::open(workspace_path)?;
    let repo = &files.repo;
    let path = files.path_in_git(path)?;
    let id = if version == INDEX {
        let entry = repo.index()?.get_path(&path, 0).ok_or_else(|| {
            let message = "it is not in the index";
            git2::Error::new(NotFound, ErrorClass::Index, message)
        })?;
        entry.id
    } else {
        let tree = commit_of(repo, version)?.tree()?;
        let tree_entry = tree.get_path(&path)?;
        if tree_entry.kind() != Some(git2::ObjectType::Blob) {
            let message = "it is a folder in that commit";
            let err = git2::Error::new(NotFound, ErrorClass::Tree, message);
            return Err(err.into());
        }
        tree_entry.id()
    };
    Ok((files, id))
}

/// The id and the text of the file at `path` in the commit `version`, or in the index for
/// [`INDEX`].
fn file_of_commit(
    workspace_path: &Path,
    path: &Path,
    version: &str,
) -> Result<(String, String)> {
    let (files, id) = id_in_version(workspace_path, path, version)?;
    let blob = files.repo.find_blob(id)?;
    let id = blob.id().to_string();
    let content = std::str::from_utf8(blob.content())
        .with_context(|| "it is not in UTF-8")?
        .to_string();
    Ok((id, content))
}

/// Whether `err` of [`id_in_version`] says only that no commit has the file: git does not know it,
/// nothing is committed yet, or there is no repository.
pub(crate) fn has_no_head(err: &anyhow::Error) -> bool {
    if err.is::<std::path::StripPrefixError>() {
        return true;
    }
    err.downcast_ref::<git2::Error>().is_some_and(|err| {
        match (err.code(), err.class()) {
            // A file of the commit whose content is lost.
            (NotFound, ErrorClass::Odb) => false,
            (NotFound | git2::ErrorCode::UnbornBranch, _) => true,
            _ => false,
        }
    })
}

/// The remote of `branch`, or if it has none "origin", or the only one there is.
fn remote_of<'a>(
    repo: &'a Repository,
    branch: &str,
) -> Result<git2::Remote<'a>, git2::Error> {
    let own = repo.branch_upstream_remote(branch).and_then(|name| {
        repo.find_remote(name.as_str().map_err(|_| {
            git2::Error::from_str("the name of the remote is not in UTF-8")
        })?)
    });
    own.or_else(|err| {
        if let Ok(origin) = repo.find_remote("origin") {
            return Ok(origin);
        }
        let names = repo.remotes()?;
        match names.iter().flatten().flatten().collect::<Vec<_>>()[..] {
            [only] => repo.find_remote(only),
            _ => Err(err),
        }
    })
}

fn git_get_remote_file_url(
    workspace_path: &Path,
    file: &Path,
    version: &str,
) -> Result<String> {
    let files = WorkspaceRepository::open(workspace_path)?;
    let repo = &files.repo;
    let head = repo.head()?;
    let target_remote = remote_of(repo, head.name()?)?;

    // Grab URL part of remote
    let remote = target_remote
        .url()
        .map_err(|e| anyhow!("Failed to convert remote to str: {e}"))?;

    let remote_url = match Url::parse(remote) {
        Ok(url) => url,
        Err(_) => {
            // Parse URL as ssh
            Url::parse(&format!("ssh://{}", remote.replacen(':', "/", 1)))?
        }
    };

    // Get host part
    let host = remote_url
        .host_str()
        .ok_or(anyhow!("Couldn't find remote host"))?;
    // Get namespace (e.g. organisation/project in case of GitHub, org/team/team/team/../project on GitLab)
    let namespace = if let Some(stripped) = remote_url.path().strip_suffix(".git") {
        stripped
    } else {
        remote_url.path()
    };

    let commit = commit_of(repo, version)?.id();

    let file_path = files.path_in_git(file)?;
    let names: Option<Vec<_>> = file_path
        .components()
        .map(|name| name.as_os_str().to_str())
        .collect();
    let file_path = names
        .ok_or(anyhow!("Couldn't convert file path to str"))?
        .join("/");

    let url = format!("https://{host}{namespace}/blob/{commit}/{file_path}",);

    Ok(url)
}

fn search_in_path(
    id: u64,
    current_id: &AtomicU64,
    paths: impl Iterator<Item = PathBuf>,
    pattern: &str,
    case_sensitive: bool,
    whole_word: bool,
    is_regex: bool,
) -> Result<ProxyResponse, RpcError> {
    let mut matches = IndexMap::new();
    let build = |without_break: bool| {
        let mut matcher = RegexMatcherBuilder::new();
        matcher.case_insensitive(!case_sensitive).word(whole_word);
        if without_break {
            matcher.crlf(true).multi_line(true);
        }
        if is_regex {
            matcher.build(pattern)
        } else {
            matcher.build_literals(&[&regex::escape(pattern)])
        }
    };
    let names_a_break = is_regex && is_multiline_regex(pattern);
    let matcher = match names_a_break {
        true => build(false),
        // Refused for a pattern that has a break in another way.
        false => build(true).or_else(|_| build(false)),
    };
    let matcher = matcher.map_err(|_| RpcError {
        code: 0,
        message: "can't build matcher".to_string(),
    })?;
    let mut searcher = SearcherBuilder::new()
        .line_terminator(match names_a_break {
            true => LineTerminator::default(),
            false => LineTerminator::crlf(),
        })
        .build();

    for path in paths {
        if current_id.load(Ordering::SeqCst) != id {
            return Err(RpcError {
                code: 0,
                message: "expired search job".to_string(),
            });
        }

        if path.is_file() {
            let mut line_matches = Vec::new();
            if let Err(err) = searcher.search_path(
                &matcher,
                path.clone(),
                UTF8(|lnum, line| {
                    if current_id.load(Ordering::SeqCst) != id {
                        return Ok(false);
                    }

                    let content = line.strip_suffix('\n').unwrap_or(line);
                    let content = match names_a_break {
                        true => content,
                        false => content.strip_suffix('\r').unwrap_or(content),
                    };
                    let Some(found) = matcher.find(content.as_bytes())? else {
                        return Ok(true);
                    };
                    // A regex can go by bytes.
                    let is_edge = |at: &usize| line.is_char_boundary(*at);
                    let start = (0..=found.start()).rev().find(is_edge);
                    let end = (found.end()..=line.len()).find(is_edge);
                    let mut mymatch = start.unwrap_or(0)..end.unwrap_or(line.len());
                    let line = if line.len() > 200 {
                        // Shorten the line to avoid sending over absurdly long-lines
                        // (such as in minified javascript)
                        let left_keep = line[..mymatch.start]
                            .chars()
                            .rev()
                            .take(100)
                            .map(|c| c.len_utf8())
                            .sum::<usize>();
                        let right_keep = line[mymatch.end..]
                            .chars()
                            .take(100)
                            .map(|c| c.len_utf8())
                            .sum::<usize>();
                        let display_range =
                            mymatch.start - left_keep..mymatch.end + right_keep;
                        let shown = line[display_range].to_string();
                        mymatch = left_keep..left_keep + mymatch.len();
                        shown
                    } else {
                        line.to_string()
                    };
                    line_matches.push(SearchMatch {
                        line: lnum as usize,
                        start: mymatch.start,
                        end: mymatch.end,
                        line_content: line,
                    });
                    Ok(true)
                }),
            ) {
                {
                    tracing::error!("{:?}", err);
                }
            }
            if !line_matches.is_empty() {
                matches.insert(path.clone(), line_matches);
            }
        }
    }

    Ok(ProxyResponse::GlobalSearchResponse { matches })
}

/// The settings of who runs the tests are not to count.
#[cfg(test)]
pub(crate) fn leave_out_settings_of_the_user() {
    static ALONE: std::sync::Once = std::sync::Once::new();
    ALONE.call_once(|| {
        use git2::ConfigLevel::{Global, ProgramData, System, XDG};
        for level in [ProgramData, System, XDG, Global] {
            // SAFETY: a test comes here before it opens a repository, which reads them.
            unsafe { git2::opts::set_search_path(level, "") }.unwrap();
        }
    });
}

/// A git for tests. Git's upkeep would go on writing into the repository after a commit has ended.
#[cfg(test)]
pub(crate) fn git_without_upkeep() -> std::process::Command {
    let mut command = std::process::Command::new("git");
    command
        .args(["-c", "maintenance.auto=false"])
        .args(["-c", "gc.auto=0"]);
    command
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::{Path, PathBuf},
        sync::{Arc, mpsc},
        thread,
        time::Duration,
    };

    use floem_rope::{Rope, RopeDelta};
    use lapce_core::process::Start as _;
    use lapce_rpc::{
        RpcError,
        buffer::BufferId,
        core::{CoreNotification, CoreRpc, CoreRpcHandler, FileChanged},
        disk::Overwrite,
        file::PathObject,
        proxy::{
            PathRequest, ProxyHandler, ProxyNotification, ProxyRequest,
            ProxyResponse, ProxyRpcHandler,
        },
        source_control::{
            DiffInfo, FileDiff, FileDiffKind, INDEX, OldText, ReviewBase,
            ReviewError,
        },
        terminal::{
            InFront, PasteAnswer, ProgramKind, TermId, TerminalProfile,
            TerminalProgram,
        },
    };
    use lsp_types::{InlineCompletionTriggerKind, Location, Position, Range, Url};
    use parking_lot::Mutex;

    use super::{
        Dispatcher, FileWatchNotifier, FileWatcher, GIT_EVENT_TOKEN, Notify,
        OPEN_FILE_EVENT_TOKEN, Reviews, WORKSPACE_EVENT_TOKEN, WatchToken,
        file_of_commit, folder_to_await_in, git_commit, git_diff_new,
        git_discard_files_changes, git_discard_rename, git_folders_outside,
        git_get_remote_file_url, git_without_upkeep, has_no_head,
        leave_out_settings_of_the_user, old_text, watch_workspace, with_branch,
    };

    fn file_get_head(
        workspace: &Path,
        path: &Path,
    ) -> anyhow::Result<(String, String)> {
        file_of_commit(workspace, path, "head")
    }

    /// Runs a proxy that has no plugin and no workspace.
    fn proxy() -> ProxyRpcHandler {
        let proxy_rpc = ProxyRpcHandler::new();
        let mut dispatcher =
            Dispatcher::new(CoreRpcHandler::new(), proxy_rpc.clone());
        let rpc = proxy_rpc.clone();
        thread::spawn(move || rpc.mainloop(&mut dispatcher));
        proxy_rpc
    }

    fn answer(
        proxy: &ProxyRpcHandler,
        request: ProxyRequest,
    ) -> Option<Result<ProxyResponse, RpcError>> {
        let (sender, receiver) = mpsc::channel();
        proxy.request_async(request, move |result| {
            let _ = sender.send(result);
        });
        receiver.recv_timeout(Duration::from_secs(10)).ok()
    }

    fn assert_answers(proxy: &ProxyRpcHandler, after: &str) {
        let answer = answer(proxy, ProxyRequest::GetOpenFilesContent {});
        assert!(
            matches!(
                answer,
                Some(Ok(ProxyResponse::GetOpenFilesContentResponse { .. }))
            ),
            "the proxy answers after {after}"
        );
    }

    #[test]
    fn a_request_of_a_file_that_is_not_open_leaves_the_proxy_running() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("not/there.txt");
        let position = Position::new(3, 3);
        let location = Location::new(
            Url::from_file_path(&path).unwrap(),
            Range::new(position, position),
        );
        use ProxyRequest::*;
        let p = || path.clone();
        let mut requests = vec![
            BufferHead {
                path: p(),
                version: "head".into(),
            },
            GetHover {
                request_id: 1,
                path: p(),
                position,
            },
            GetSelectionRange {
                path: p(),
                positions: vec![position],
            },
            GitCommit {
                message: String::new(),
                diffs: vec![FileDiff::Added(p())],
            },
            GitReferences {},
            GitGetRemoteFileUrl {
                file: p(),
                version: "head".into(),
            },
            GetReferences {
                path: p(),
                position,
            },
            GotoImplementation {
                path: p(),
                position,
            },
            GetDefinition {
                request_id: 1,
                path: p(),
                position,
            },
            ShowCallHierarchy {
                path: p(),
                position,
            },
            GetTypeDefinition {
                request_id: 1,
                path: p(),
                position,
            },
            GetInlayHints { path: p() },
            GetInlineCompletions {
                path: p(),
                position,
                trigger_kind: InlineCompletionTriggerKind::Invoked,
            },
            GetSemanticTokens { path: p() },
            LspFoldingRange { path: p() },
            PrepareRename {
                path: p(),
                position,
            },
            Rename {
                path: p(),
                position,
                new_name: "new".to_string(),
            },
            GetCodeActions {
                path: p(),
                position,
                diagnostics: Vec::new(),
            },
            GetCodeLens { path: p() },
            GetDocumentSymbols { path: p() },
            GetDocumentFormatting { path: p() },
            ReadDir {
                path: PathRequest::Path(p()),
            },
            Save {
                rev: 1,
                path: p(),
                create_parents: true,
                autosave: false,
                over: Overwrite::Nothing,
            },
            Save {
                rev: 1,
                path: p(),
                create_parents: true,
                autosave: true,
                over: Overwrite::Nothing,
            },
            CreateFile {
                path: Path::new("").to_path_buf(),
            },
            DuplicatePath {
                existing_path: p(),
                new_path: p(),
            },
            RenamePath {
                from: p(),
                to: p().with_extension("new"),
            },
            TestCreateAtPath { path: p() },
            GetDocumentHighlights {
                path: p(),
                position,
            },
            ReferencesResolve {
                items: vec![location],
            },
            SaveBufferAs {
                buffer_id: BufferId::next(),
                path: p(),
                rev: 1,
                content: "text".to_string(),
                create_parents: false,
            },
        ];
        // The macOS trash is the Finder's, which a test must not ask.
        if cfg!(not(target_os = "macos")) {
            requests.push(TrashPath { path: p() });
        }
        for request in requests {
            let name = format!("{request:?}");
            let proxy = proxy();
            proxy.request_async(request, |_| {});
            assert_answers(&proxy, &name);
            proxy.shutdown();
        }
    }

    /// A request can be on its way while the file is renamed.
    #[test]
    fn requests_by_the_old_name_of_a_renamed_file_reach_it() {
        let folder = tempfile::tempdir().unwrap();
        let (old, new) = (folder.path().join("a.txt"), folder.path().join("z.txt"));
        std::fs::write(&old, "alpha\n").unwrap();
        let proxy = proxy();
        let ask = |request| answer(&proxy, request).expect("an answer").unwrap();
        ask(ProxyRequest::NewBuffer {
            buffer_id: BufferId::next(),
            path: old.clone(),
        });
        ask(ProxyRequest::RenamePath {
            from: old.clone(),
            to: new.clone(),
        });
        std::fs::write(&new, "theirs\n").unwrap();
        let save = || ProxyRequest::Save {
            rev: 1,
            path: old.clone(),
            create_parents: true,
            autosave: false,
            over: Overwrite::Nothing,
        };
        assert!(matches!(ask(save()), ProxyResponse::SaveRefused { .. }));
        let check = ProxyRequest::CheckSave {
            path: old.clone(),
            over: Overwrite::Nothing,
        };
        assert!(matches!(ask(check), ProxyResponse::SaveRefused { .. }));
        let read = ask(ProxyRequest::ReadDiskText { path: old.clone() });
        let ProxyResponse::DiskText { content, on_disk } = read else {
            panic!("{read:?}");
        };
        assert_eq!(content, "theirs\n");
        proxy.notification(ProxyNotification::TextComesFrom {
            path: old.clone(),
            on_disk,
        });
        assert!(matches!(ask(save()), ProxyResponse::SaveResponse { .. }));
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "alpha\n");
    }

    /// Each save makes one and removes it, and the explorer reads its folders again when it is told.
    #[test]
    fn the_explorer_hears_of_a_copy_only_if_it_stays_or_was_there() {
        use notify::{
            Event, EventKind,
            event::{CreateKind, RemoveKind},
        };
        let folder = tempfile::tempdir().unwrap();
        let copy = folder.path().join("a.txt.lapce-copy");
        let made = || Event::new(EventKind::Create(CreateKind::File));
        let removed = || Event::new(EventKind::Remove(RemoveKind::File));
        let hears = |events: Vec<Event>| {
            let core_rpc = CoreRpcHandler::new();
            let notifier = FileWatchNotifier::new(
                Some(folder.path().to_path_buf()),
                core_rpc.clone(),
                ProxyRpcHandler::new(),
                Default::default(),
                Default::default(),
                Default::default(),
                Default::default(),
            );
            for event in events {
                notifier.handle_workspace_fs_event(event.add_path(copy.clone()));
            }
            let end = std::time::Instant::now() + Duration::from_millis(1500);
            while let Ok(rpc) = core_rpc.rx().recv_deadline(end) {
                if let CoreRpc::Notification(rpc) = rpc
                    && matches!(*rpc, CoreNotification::WorkspaceFileChange)
                {
                    return true;
                }
            }
            false
        };
        assert!(!hears(vec![made(), removed()]), "it came and went");
        assert!(hears(vec![removed()]), "it was there before");
        std::fs::write(&copy, "alpha").unwrap();
        assert!(hears(vec![made()]), "it stays");
    }

    #[test]
    fn a_file_that_is_gone_is_awaited_in_no_folder_right_under_the_root() {
        let folder = tempfile::tempdir().unwrap();
        let awaited = |path: &str| {
            let path = folder.path().join(path);
            let found = folder_to_await_in(&path).map(Path::to_path_buf);
            (found, folder.path().to_path_buf())
        };
        let (found, there) = awaited("a.txt");
        assert_eq!(found, Some(there));
        let (found, there) = awaited("not/there/a.txt");
        assert_eq!(found, Some(there));
        let root = folder.path().ancestors().last().unwrap();
        let far = root.join("lapce-not-there/deep/a.txt");
        assert_eq!(folder_to_await_in(&far), None);
        assert_eq!(folder_to_await_in(&root.join("a.txt")), Some(root));
    }

    #[test]
    fn an_open_file_not_yet_on_disk_is_watched_once_it_appears() {
        let workspace = tempfile::tempdir().unwrap();
        let workspace = workspace.path().canonicalize().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let outside = outside.path().canonicalize().unwrap();

        let core_rpc = CoreRpcHandler::new();
        let proxy_rpc = ProxyRpcHandler::new();
        let mut dispatcher = Dispatcher::new(core_rpc, proxy_rpc);
        dispatcher.workspace = Some(workspace.clone());

        let inside = workspace.join("new.txt");
        dispatcher.handle_request(
            1,
            ProxyRequest::NewBuffer {
                buffer_id: BufferId::next(),
                path: inside.clone(),
            },
        );
        assert!(
            !dispatcher
                .file_watcher
                .is_watching(&inside, OPEN_FILE_EVENT_TOKEN)
        );
        fs::write(&inside, "a\n").unwrap();
        dispatcher.open_file_reported(inside.clone());
        assert!(
            dispatcher
                .file_watcher
                .is_watching(&inside, OPEN_FILE_EVENT_TOKEN)
        );

        let external = outside.join("sub/new.txt");
        dispatcher.handle_request(
            2,
            ProxyRequest::NewBuffer {
                buffer_id: BufferId::next(),
                path: external.clone(),
            },
        );
        assert!(dispatcher.awaited_in.contains_key(&external));
        assert!(
            !dispatcher
                .file_watcher
                .is_watching(&external, OPEN_FILE_EVENT_TOKEN)
        );
        fs::create_dir_all(external.parent().unwrap()).unwrap();
        fs::write(&external, "a\n").unwrap();
        dispatcher.open_file_reported(external.clone());
        assert!(!dispatcher.awaited_in.contains_key(&external));
        assert!(
            dispatcher
                .file_watcher
                .is_watching(&external, OPEN_FILE_EVENT_TOKEN)
        );
    }

    #[test]
    fn an_open_file_not_yet_on_disk_is_followed_after_it_appears() {
        let workspace = tempfile::tempdir().unwrap();
        let workspace = workspace.path().canonicalize().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let outside = outside.path().canonicalize().unwrap();

        let core_rpc = CoreRpcHandler::new();
        let proxy_rpc = ProxyRpcHandler::new();
        let mut dispatcher = Dispatcher::new(core_rpc.clone(), proxy_rpc.clone());
        dispatcher.workspace = Some(workspace.clone());
        dispatcher.file_watcher.notify(FileWatchNotifier::new(
            Some(workspace.clone()),
            core_rpc.clone(),
            proxy_rpc.clone(),
            Default::default(),
            Default::default(),
            Default::default(),
            Default::default(),
        ));
        watch_workspace(&mut dispatcher.file_watcher, &workspace);
        let rpc = proxy_rpc.clone();
        let handle = thread::spawn(move || rpc.mainloop(&mut dispatcher));

        let wait_for = |expected_path: &Path, expected: &str| {
            let end = std::time::Instant::now() + Duration::from_secs(20);
            loop {
                match core_rpc.rx().recv_deadline(end) {
                    Ok(CoreRpc::Notification(rpc)) => {
                        if let CoreNotification::OpenFileChanged {
                            path,
                            content: FileChanged::Change(text),
                            ..
                        } = *rpc
                            && path == expected_path
                            && text == expected
                        {
                            return;
                        }
                    }
                    Ok(_) => {}
                    Err(_) => {
                        panic!("no change to {expected:?} for {expected_path:?}")
                    }
                }
            }
        };
        let wait_deleted = |expected_path: &Path| {
            let end = std::time::Instant::now() + Duration::from_secs(20);
            loop {
                match core_rpc.rx().recv_deadline(end) {
                    Ok(CoreRpc::Notification(rpc)) => {
                        if let CoreNotification::OpenFileChanged {
                            path,
                            content: FileChanged::Delete,
                            ..
                        } = *rpc
                            && path == expected_path
                        {
                            return;
                        }
                    }
                    Ok(_) => {}
                    Err(_) => {
                        panic!("no deletion reported for {expected_path:?}")
                    }
                }
            }
        };

        // 1. File inside the open workspace that does not exist yet on disk.
        let inside = workspace.join("new.txt");
        let opened = answer(
            &proxy_rpc,
            ProxyRequest::NewBuffer {
                buffer_id: BufferId::next(),
                path: inside.clone(),
            },
        );
        assert!(matches!(
            opened,
            Some(Ok(ProxyResponse::NewBufferResponse { on_disk: false, .. }))
        ));

        fs::write(&inside, "a\n").unwrap();
        wait_for(&inside, "a\n");
        fs::write(&inside, "b\n").unwrap();
        wait_for(&inside, "b\n");
        fs::remove_file(&inside).unwrap();
        wait_deleted(&inside);
        fs::write(&inside, "c\n").unwrap();
        wait_for(&inside, "c\n");
        fs::write(&inside, "d\n").unwrap();
        wait_for(&inside, "d\n");

        // 2. File outside the workspace whose parent folder does not exist yet.
        let external = outside.join("sub/new.txt");
        let opened = answer(
            &proxy_rpc,
            ProxyRequest::NewBuffer {
                buffer_id: BufferId::next(),
                path: external.clone(),
            },
        );
        assert!(matches!(
            opened,
            Some(Ok(ProxyResponse::NewBufferResponse { on_disk: false, .. }))
        ));

        fs::create_dir_all(external.parent().unwrap()).unwrap();
        fs::write(&external, "a\n").unwrap();
        wait_for(&external, "a\n");
        fs::write(&external, "b\n").unwrap();
        wait_for(&external, "b\n");

        proxy_rpc.shutdown();
        handle.join().unwrap();
    }

    #[test]
    fn a_save_of_a_file_that_is_not_open_is_an_error() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        let proxy = proxy();
        for request in [
            ProxyRequest::Save {
                rev: 1,
                path: path.clone(),
                create_parents: true,
                autosave: false,
                over: Overwrite::Nothing,
            },
            ProxyRequest::GetInlayHints { path: path.clone() },
            ProxyRequest::GetSemanticTokens { path: path.clone() },
        ] {
            let name = format!("{request:?}");
            assert!(matches!(answer(&proxy, request), Some(Err(_))), "{name}");
        }
        assert!(!path.exists());
        proxy.shutdown();
    }

    #[test]
    fn a_notification_of_a_file_that_is_not_open_leaves_the_proxy_running() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("not/there.txt");
        let position = Position::new(3, 3);
        use ProxyNotification::*;
        for notification in [
            OpenFileChanged { path: path.clone() },
            OpenPaths {
                paths: vec![PathObject::from_path(path.clone(), false)],
            },
            Completion {
                request_id: 1,
                path: path.clone(),
                input: String::new(),
                position,
            },
            SignatureHelp {
                request_id: 1,
                path: path.clone(),
                position,
            },
            Update {
                path: path.clone(),
                delta: RopeDelta::simple_edit(
                    floem_rope::Interval::new(0, 0),
                    Rope::from("a"),
                    0,
                ),
                rev: 1,
            },
            GitDiscardFilesChanges {
                files: vec![path.clone()],
            },
        ] {
            let name = format!("{notification:?}");
            let proxy = proxy();
            proxy.notification(notification);
            assert_answers(&proxy, &name);
            proxy.shutdown();
        }
    }

    /// A repository with one commit of `files`, each with its name as its text.
    fn repository(files: &[&str]) -> (tempfile::TempDir, git2::Repository) {
        leave_out_settings_of_the_user();
        let folder = tempfile::tempdir().unwrap();
        let repo = git2::Repository::init(folder.path()).unwrap();
        let mut config = repo.config().unwrap();
        config.set_bool("core.autocrlf", false).unwrap();
        config.set_str("user.name", "Fixture").unwrap();
        config
            .set_str("user.email", "fixture@example.invalid")
            .unwrap();
        let mut index = repo.index().unwrap();
        for name in files {
            let path = folder.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, name).unwrap();
            index.add_path(Path::new(name)).unwrap();
        }
        index.write().unwrap();
        let tree = index.write_tree().unwrap();
        let signature =
            git2::Signature::now("Test", "test@example.invalid").unwrap();
        repo.commit(
            Some("HEAD"),
            &signature,
            &signature,
            "Files",
            &repo.find_tree(tree).unwrap(),
            &[],
        )
        .unwrap();
        (folder, repo)
    }

    #[test]
    fn discarding_a_file_leaves_those_its_name_would_match_as_a_pattern() {
        let mut names = vec![["[id].txt", "i.txt"], ["[id]/a.txt", "i/a.txt"]];
        if cfg!(unix) {
            names.extend([
                ["*.txt", "a.txt"],
                ["*/a.txt", "b/a.txt"],
                ["?.txt", "a.txt"],
                ["a\\b.txt", "ab.txt"],
                ["!a.txt", "b.txt"],
                ["#a.txt", "b.txt"],
                ["a.txt ", "a.txt"],
            ]);
        }
        let mut wrong = Vec::new();
        for [name, other] in names {
            let (folder, _repo) = repository(&[name, other]);
            for file in [name, other] {
                fs::write(folder.path().join(file), "changed").unwrap();
            }
            let path = folder.path().join(name);
            let discarded = git_discard_files_changes(
                folder.path(),
                [path.as_path()].into_iter(),
            );
            // libgit2 does not find a path with a backslash in it.
            let is_found = !name.contains('\\');
            assert_eq!(discarded.is_ok(), is_found, "{name}: {discarded:?}");
            let text = |file| fs::read_to_string(folder.path().join(file)).unwrap();
            if is_found && text(name) != name {
                wrong.push(format!("{name} keeps its changes"));
            }
            if text(other) != "changed" {
                wrong.push(format!("{name} takes the changes of {other} with it"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Repositories with a.txt and sub/a.txt committed, by what is opened of them: the folder
    /// to open, the repository's folder as it is told from there, and what holds them.
    fn opened() -> Vec<(&'static str, PathBuf, PathBuf, Vec<tempfile::TempDir>)> {
        let files = ["a.txt", "sub/a.txt"];
        let mut opened = Vec::new();

        let (folder, _) = repository(&files);
        let root = folder.path().to_path_buf();
        opened.push(("the root", root.clone(), root, vec![folder]));

        let (folder, _) = repository(&files);
        let root = folder.path().to_path_buf();
        opened.push(("a folder", root.join("sub"), root, vec![folder]));

        let (folder, repo) = repository(&files);
        let beside = tempfile::tempdir().unwrap();
        let tree = beside.path().join("tree");
        repo.worktree("tree", &tree, None).unwrap();
        opened.push((
            "a folder of a worktree",
            tree.join("sub"),
            tree,
            vec![folder, beside],
        ));

        // As in a submodule, .git is a file that names the folder.
        let (folder, _) = repository(&files);
        let beside = tempfile::tempdir().unwrap();
        let git = beside.path().join("git");
        let root = folder.path().to_path_buf();
        fs::rename(root.join(".git"), &git).unwrap();
        fs::write(root.join(".git"), format!("gitdir: {}\n", git.display()))
            .unwrap();
        opened.push((
            "a folder with .git elsewhere",
            root.join("sub"),
            root,
            vec![folder, beside],
        ));

        #[cfg(unix)]
        {
            let (folder, _) = repository(&files);
            let beside = tempfile::tempdir().unwrap();
            let link = beside.path().join("link");
            std::os::unix::fs::symlink(folder.path(), &link).unwrap();
            opened.push((
                "a folder in a link to the root",
                link.join("sub"),
                link,
                vec![folder, beside],
            ));

            let (folder, _) = repository(&files);
            let beside = tempfile::tempdir().unwrap();
            let link = beside.path().join("sub");
            std::os::unix::fs::symlink(folder.path().join("sub"), &link).unwrap();
            let root = folder.path().canonicalize().unwrap();
            opened.push(("a link to a folder", link, root, vec![folder, beside]));
        }
        opened
    }

    /// The path that `folder`, opened, has for the repository's `file`.
    fn told(folder: &Path, root: &Path, file: &str) -> PathBuf {
        match file.strip_prefix("sub/") {
            Some(file) if folder.ends_with("sub") => folder.join(file),
            _ => root.join(file),
        }
    }

    #[test]
    fn changes_go_by_their_own_paths_whatever_is_opened_of_the_repository() {
        for (what, folder, root, _held) in opened() {
            fs::write(root.join("a.txt"), "changed").unwrap();
            fs::write(root.join("new.txt"), "new").unwrap();
            fs::remove_file(root.join("sub/a.txt")).unwrap();
            fs::write(root.join("sub/new.txt"), "new").unwrap();
            let told = |file| told(&folder, &root, file);
            let mut wanted = vec![
                FileDiff::Modified(told("a.txt")),
                FileDiff::Added(told("new.txt")),
                FileDiff::Deleted(told("sub/a.txt")),
                FileDiff::Added(told("sub/new.txt")),
            ];
            wanted.sort_by_key(|diff| diff.path().clone());
            assert_eq!(git_diff_new(&folder).unwrap().diffs, wanted, "{what}");
        }
    }

    #[test]
    fn the_head_of_a_file_is_its_own_whatever_is_opened_of_the_repository() {
        for (what, folder, root, _held) in opened() {
            for file in ["a.txt", "sub/a.txt"] {
                let head = file_get_head(&folder, &told(&folder, &root, file));
                let text = head.map(|(_, text)| text).map_err(|e| e.to_string());
                assert_eq!(text.as_deref(), Ok(file), "{what}");
            }
        }
    }

    #[test]
    fn a_discard_reaches_the_file_whatever_is_opened_of_the_repository() {
        for (what, folder, root, _held) in opened() {
            for file in ["a.txt", "sub/a.txt"] {
                fs::write(root.join("a.txt"), "changed").unwrap();
                fs::write(root.join("sub/a.txt"), "changed").unwrap();
                let path = told(&folder, &root, file);
                git_discard_files_changes(&folder, [path.as_path()].into_iter())
                    .unwrap();
                let texts = ["a.txt", "sub/a.txt"]
                    .map(|file| fs::read_to_string(root.join(file)).unwrap());
                let wanted = ["a.txt", "sub/a.txt"]
                    .map(|f| if f == file { f } else { "changed" });
                assert_eq!(texts, wanted, "{what}, {file}");
            }
        }
    }

    #[test]
    fn a_commit_takes_the_files_whatever_is_opened_of_the_repository() {
        for (what, folder, root, _held) in opened() {
            let repo = git2::Repository::open(&root).unwrap();
            let mut config = repo.config().unwrap();
            config.set_str("user.name", "Test").unwrap();
            config
                .set_str("user.email", "test@example.invalid")
                .unwrap();
            fs::write(root.join("a.txt"), "changed").unwrap();
            fs::remove_file(root.join("sub/a.txt")).unwrap();
            fs::write(root.join("sub/new.txt"), "new").unwrap();
            let diffs = git_diff_new(&folder).unwrap().diffs;
            git_commit(&folder, "Changes", diffs).unwrap();
            let tree = repo.head().unwrap().peel_to_tree().unwrap();
            let has = |file: &str| tree.get_path(Path::new(file)).is_ok();
            assert!(has("a.txt") && has("sub/new.txt"), "{what}");
            assert!(!has("sub/a.txt") && !has("sub/sub"), "{what}");
            assert_eq!(git_diff_new(&folder).unwrap().diffs, [], "{what}");
        }
    }

    #[test]
    fn the_remote_url_has_its_commit_whatever_branch_is_checked_out() {
        let (folder, repo) = repository(&["a.txt"]);
        let first = repo.head().unwrap().peel_to_commit().unwrap().id();
        let file = folder.path().join("a.txt");
        fs::write(&file, "second").unwrap();
        let diffs = vec![FileDiff::Modified(file.clone())];
        git_commit(folder.path(), "second", diffs).unwrap();
        let of = |version: &str| {
            let url = git_get_remote_file_url(folder.path(), &file, version);
            url.map_err(|err| err.to_string())
        };
        let add = |name: &str| {
            let url = format!("https://example.invalid/{name}/a.git");
            repo.remote(name, &url).unwrap();
        };
        let first = first.to_string();
        let link = |name: &str| {
            Ok(format!(
                "https://example.invalid/{name}/a/blob/{first}/a.txt"
            ))
        };
        assert!(of(&first).is_err(), "no remote");
        add("alice");
        assert_eq!(of(&first), link("alice"), "the only one");
        add("bob");
        assert!(of(&first).is_err(), "either of two");
        add("origin");
        assert_eq!(of(&first), link("origin"));
        let branch = repo.head().unwrap().shorthand().unwrap().to_string();
        let mut config = repo.config().unwrap();
        config
            .set_str(&format!("branch.{branch}.remote"), "bob")
            .unwrap();
        assert_eq!(of(&first), link("bob"), "the branch's own");
        repo.set_head_detached(repo.head().unwrap().target().unwrap())
            .unwrap();
        assert_eq!(of(&first), link("origin"), "no branch");
    }

    #[test]
    fn the_remote_url_of_a_file_has_its_path_in_the_repository() {
        let (folder, repo) = repository(&["sub/a.txt"]);
        let branch = repo.head().unwrap().shorthand().unwrap().to_string();
        repo.remote("origin", "https://example.invalid/someone/project.git")
            .unwrap();
        let mut config = repo.config().unwrap();
        config
            .set_str(&format!("branch.{branch}.remote"), "origin")
            .unwrap();
        let sub = folder.path().join("sub");
        let url = git_get_remote_file_url(&sub, &sub.join("a.txt"), "head").unwrap();
        let commit = repo.head().unwrap().peel_to_commit().unwrap().id();
        assert_eq!(
            url,
            format!(
                "https://example.invalid/someone/project/blob/{commit}/sub/a.txt"
            )
        );
    }

    #[test]
    fn a_new_file_staged_and_then_deleted_is_not_renamed_to_itself() {
        let (folder, repo) = repository(&["kept.txt"]);
        let new = folder.path().join("new.txt");
        fs::write(&new, "new").unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("new.txt")).unwrap();
        index.write().unwrap();
        fs::remove_file(&new).unwrap();
        let diffs = git_diff_new(folder.path()).unwrap().diffs;
        assert!(
            diffs
                .iter()
                .all(|diff| diff.kind() != FileDiffKind::Renamed),
            "{diffs:?}"
        );
    }

    /// Renames `old` to `new` on the disk and stages `new`, and the loss of `old` if `both`.
    fn rename(repo: &git2::Repository, old: &str, new: &str, both: bool) {
        let root = repo.workdir().unwrap();
        fs::rename(root.join(old), root.join(new)).unwrap();
        let mut index = repo.index().unwrap();
        // Where git ignores case, a removal after it would take `new` for `old`.
        if both {
            index.remove_path(Path::new(old)).unwrap();
        }
        index.add_path(Path::new(new)).unwrap();
        index.write().unwrap();
    }

    #[test]
    fn a_discarded_rename_leaves_the_repository_as_committed() {
        let mut names = vec!["old.txt", "sub/old.txt", "[id].txt"];
        if cfg!(unix) {
            names.push("*.txt");
        }
        for old in names {
            for both in [true, false] {
                let (folder, repo) = repository(&[old, "i.txt", "d.txt"]);
                let root = folder.path();
                rename(&repo, old, "new.txt", both);
                let _ = fs::remove_dir(root.join("sub"));
                let (old_path, new_path) = (root.join(old), root.join("new.txt"));
                assert_eq!(
                    git_diff_new(root).unwrap().diffs,
                    [FileDiff::Renamed {
                        old: old_path.clone(),
                        new: new_path.clone(),
                        edited: false,
                    }],
                    "{old}, {both}"
                );
                fs::write(root.join("d.txt"), "changed").unwrap();
                fs::remove_file(root.join("i.txt")).unwrap();
                fs::remove_file(&new_path).unwrap();
                git_discard_rename(root, &old_path, &new_path).unwrap();
                assert_eq!(fs::read_to_string(&old_path).unwrap(), old);
                assert_eq!(
                    git_diff_new(root).unwrap().diffs,
                    [
                        FileDiff::Modified(root.join("d.txt")),
                        FileDiff::Deleted(root.join("i.txt")),
                    ],
                    "{old}, {both}"
                );
            }
        }
    }

    #[test]
    fn a_file_renamed_and_edited_is_one_change() {
        let text = "one line of the text\n".repeat(20);
        let edited = format!("{text}and another\n");
        for (what, both, staged_text, on_disk) in [
            ("edited after it", true, &text, &edited),
            (
                "edited after it, the old file's loss not staged",
                false,
                &text,
                &edited,
            ),
            ("staged with its edit", true, &edited, &edited),
            ("edited again", true, &edited, &text),
        ] {
            let (folder, repo) = repository(&["old.txt"]);
            let root = folder.path();
            let (old, new) = (root.join("old.txt"), root.join("new.txt"));
            fs::write(&old, &text).unwrap();
            let diffs = vec![FileDiff::Modified(old.clone())];
            git_commit(root, "Text", diffs).unwrap();
            repo.index().unwrap().read(true).unwrap();
            fs::write(&old, staged_text).unwrap();
            rename(&repo, "old.txt", "new.txt", both);
            fs::write(&new, on_disk).unwrap();
            assert_eq!(
                git_diff_new(root).unwrap().diffs,
                [FileDiff::Renamed {
                    old,
                    new,
                    edited: true
                }],
                "{what}"
            );
        }
    }

    /// A repository with `count` files of 20 lines in `old`, moved to `new` and staged there, those
    /// that `edited` picks with another line.
    fn moved_folder(
        count: usize,
        edited: impl Fn(usize) -> bool,
    ) -> (tempfile::TempDir, git2::Repository) {
        let (folder, repo) = repository(&["kept.txt"]);
        let root = folder.path();
        let text = |i: usize| format!("a line of file {i}\n").repeat(20);
        fs::create_dir(root.join("old")).unwrap();
        let mut diffs = Vec::new();
        for i in 0..count {
            let path = root.join(format!("old/{i}.txt"));
            fs::write(&path, text(i)).unwrap();
            diffs.push(FileDiff::Added(path));
        }
        git_commit(root, "Files", diffs).unwrap();
        fs::rename(root.join("old"), root.join("new")).unwrap();
        for i in (0..count).filter(|i| edited(*i)) {
            let path = root.join(format!("new/{i}.txt"));
            fs::write(path, text(i) + "and another\n").unwrap();
        }
        let mut index = repo.index().unwrap();
        index.read(true).unwrap();
        index.remove_dir(Path::new("old"), 0).unwrap();
        for i in 0..count {
            index.add_path(Path::new(&format!("new/{i}.txt"))).unwrap();
        }
        index.write().unwrap();
        drop(index);
        (folder, repo)
    }

    #[test]
    fn an_edited_file_is_found_in_a_large_folder_that_was_moved() {
        // libgit2 gives up at 1,000 old files a new one.
        let (folder, _repo) = moved_folder(1_100, |i| i == 999);
        let diffs = git_diff_new(folder.path()).unwrap().diffs;
        assert_eq!(diffs.len(), 1_100);
        for diff in diffs {
            let name = diff.path().file_name().unwrap().to_owned();
            assert_eq!(
                diff,
                FileDiff::Renamed {
                    old: folder.path().join("old").join(&name),
                    new: folder.path().join("new").join(&name),
                    edited: name == "999.txt",
                }
            );
        }
    }

    #[test]
    fn too_many_new_and_deleted_files_are_not_compared() {
        let (folder, _repo) = moved_folder(250, |_| true);
        let diffs = git_diff_new(folder.path()).unwrap().diffs;
        assert_eq!(diffs.len(), 500);
    }

    #[test]
    fn two_new_files_are_not_both_the_one_that_was_renamed() {
        let (folder, repo) = repository(&["old.txt"]);
        let root = folder.path();
        fs::copy(root.join("old.txt"), root.join("copy.txt")).unwrap();
        rename(&repo, "old.txt", "new.txt", true);
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("copy.txt")).unwrap();
        index.write().unwrap();
        assert_eq!(
            git_diff_new(root).unwrap().diffs,
            [
                FileDiff::Renamed {
                    old: root.join("old.txt"),
                    new: root.join("copy.txt"),
                    edited: false,
                },
                FileDiff::Added(root.join("new.txt")),
            ]
        );
    }

    #[test]
    fn staged_changes_stay_listed_where_git_lacks_an_old_text() {
        let (folder, repo) = repository(&["old.txt", "staged.txt"]);
        let root = folder.path();
        let blob = repo.index().unwrap().get_path(Path::new("old.txt"), 0);
        let id = blob.unwrap().id.to_string();
        fs::write(root.join("old.txt"), "old.txt and more").unwrap();
        fs::write(root.join("staged.txt"), "staged").unwrap();
        rename(&repo, "old.txt", "new.txt", true);
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("staged.txt")).unwrap();
        index.write().unwrap();
        let object = repo.path().join("objects").join(&id[..2]).join(&id[2..]);
        fs::rename(object, root.join("kept")).unwrap();
        fs::remove_file(root.join("kept")).unwrap();
        assert_eq!(
            git_diff_new(root).unwrap().diffs,
            [
                FileDiff::Added(root.join("new.txt")),
                FileDiff::Deleted(root.join("old.txt")),
                FileDiff::Modified(root.join("staged.txt")),
            ]
        );
    }

    #[test]
    fn a_new_file_unlike_the_deleted_one_is_not_that_renamed() {
        let (folder, repo) = repository(&["old.txt"]);
        let root = folder.path();
        fs::write(root.join("old.txt"), "another text altogether\n".repeat(9))
            .unwrap();
        rename(&repo, "old.txt", "new.txt", true);
        assert_eq!(
            git_diff_new(root).unwrap().diffs,
            [
                FileDiff::Added(root.join("new.txt")),
                FileDiff::Deleted(root.join("old.txt")),
            ]
        );
    }

    #[test]
    fn a_discarded_rename_leaves_a_file_at_the_old_path_alone() {
        for both in [true, false] {
            let (folder, repo) = repository(&["old.txt"]);
            let root = folder.path();
            rename(&repo, "old.txt", "new.txt", both);
            let (old, new) = (root.join("old.txt"), root.join("new.txt"));
            fs::write(&old, "another").unwrap();
            fs::remove_file(&new).unwrap();
            git_discard_rename(root, &old, &new).unwrap();
            assert_eq!(fs::read_to_string(&old).unwrap(), "another");
            assert_eq!(
                git_diff_new(root).unwrap().diffs,
                [FileDiff::Modified(old)],
                "{both}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_discarded_rename_gives_the_file_its_mode_back() {
        use std::os::unix::fs::PermissionsExt;
        let (folder, repo) = repository(&["kept.txt"]);
        let root = folder.path();
        let old = root.join("run.sh");
        fs::write(&old, "run").unwrap();
        fs::set_permissions(&old, fs::Permissions::from_mode(0o755)).unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("run.sh")).unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let signature =
            git2::Signature::now("Test", "test@example.invalid").unwrap();
        let head = repo.head().unwrap().peel_to_commit().unwrap();
        repo.commit(Some("HEAD"), &signature, &signature, "Run", &tree, &[&head])
            .unwrap();
        rename(&repo, "run.sh", "new.sh", true);
        fs::remove_file(root.join("new.sh")).unwrap();
        git_discard_rename(root, &old, &root.join("new.sh")).unwrap();
        assert_eq!(old.metadata().unwrap().permissions().mode() & 0o111, 0o111);
        assert_eq!(git_diff_new(root).unwrap().diffs, []);
    }

    fn name_a_committer(repo: &git2::Repository) {
        let mut config = repo.config().unwrap();
        config.set_str("user.name", "Test").unwrap();
        config
            .set_str("user.email", "test@example.invalid")
            .unwrap();
    }

    /// The files of the last commit.
    fn committed(repo: &git2::Repository) -> Vec<String> {
        let mut index = git2::Index::new().unwrap();
        let tree = repo.head().unwrap().peel_to_tree().unwrap();
        index.read_tree(&tree).unwrap();
        index
            .iter()
            .map(|entry| String::from_utf8(entry.path).unwrap())
            .collect()
    }

    #[test]
    fn a_commit_of_a_rename_and_of_a_new_file_at_the_old_path_has_both() {
        for (old, new) in [("a.txt", "b.txt"), ("b.txt", "a.txt")] {
            let (folder, repo) = repository(&[old]);
            let root = folder.path();
            name_a_committer(&repo);
            rename(&repo, old, new, true);
            fs::write(root.join(old), "another").unwrap();
            let diffs = git_diff_new(root).unwrap().diffs;
            git_commit(root, "Both", diffs).unwrap();
            assert_eq!(committed(&repo), ["a.txt", "b.txt"], "{old} to {new}");
            assert_eq!(git_diff_new(root).unwrap().diffs, []);
        }
    }

    /// Runs the git of this machine, with `index` as its index if one is given.
    #[track_caller]
    fn git(root: &Path, args: &[&str], index: Option<&Path>) -> String {
        let output = output_of_git(root, args, index);
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    fn output_of_git(
        root: &Path,
        args: &[&str],
        index: Option<&Path>,
    ) -> std::process::Output {
        let mut command = git_without_upkeep();
        command
            // `git status` would write what it finds in the index.
            .arg("--no-optional-locks")
            .args(args)
            .current_dir(root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", root.join("no-such-file"));
        if let Some(index) = index {
            command.env("GIT_INDEX_FILE", index);
        }
        command.start_for_output().unwrap()
    }

    /// The changes that `git status` lists.
    #[track_caller]
    fn status(root: &Path) -> Vec<FileDiff> {
        let args = ["status", "--porcelain", "-z", "-uall", "--no-renames"];
        let status = git(root, &args, None);
        let mut diffs: Vec<_> = status
            .split_terminator('\0')
            .map(|line| {
                let (kind, path) = line.split_at(3);
                let path = root.join(path);
                match kind {
                    "?? " | "A  " => FileDiff::Added(path),
                    " D " | "D  " | "AD " | "MD " => FileDiff::Deleted(path),
                    "AM " => FileDiff::Added(path),
                    " M " | "M  " | "MM " => FileDiff::Modified(path),
                    _ => panic!("{line}"),
                }
            })
            .collect();
        diffs.sort_by_key(|diff| diff.path().clone());
        diffs
    }

    /// The tree of a commit by git of all that has changed.
    #[track_caller]
    fn tree_by_git(root: &Path, repo: &git2::Repository) -> String {
        let held = tempfile::tempdir().unwrap();
        let index = held.path().join("index");
        fs::copy(repo.path().join("index"), &index).unwrap();
        git(root, &["add", "-A", "--sparse"], Some(&index));
        git(root, &["write-tree"], Some(&index)).trim().to_string()
    }

    /// One with d/x, d/y, e/y and e/z, of which git has checked out the folder e alone.
    fn sparse_repository() -> (tempfile::TempDir, git2::Repository) {
        let (folder, repo) = repository(&["d/x", "d/y", "e/y", "e/z"]);
        name_a_committer(&repo);
        git(folder.path(), &["sparse-checkout", "set", "e"], None);
        assert!(!folder.path().join("d").exists());
        (folder, repo)
    }

    fn write(root: &Path, name: &str, text: &str) {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn a_sparse_checkout_has_the_changes_that_git_has() {
        type Change = fn(&Path);
        let changes: [(&str, Change); 12] = [
            ("nothing", |_| {}),
            ("an edit", |root| write(root, "e/y", "edited")),
            ("a deleted file", |root| {
                fs::remove_file(root.join("e/y")).unwrap();
            }),
            ("a new file with a text that is left out", |root| {
                write(root, "e/new", "d/x");
            }),
            ("a file left out that is there, edited", |root| {
                write(root, "d/x", "edited");
            }),
            ("one that is there, after one that is not", |root| {
                write(root, "d/y", "edited");
            }),
            ("a file left out that is there, as committed", |root| {
                write(root, "d/x", "d/x");
            }),
            ("a file left out that is there, and not to be", |root| {
                let key = "sparse.expectFilesOutsideOfPatterns";
                git(root, &["config", key, "true"], None);
                write(root, "d/x", "edited");
            }),
            ("a file in the place of the folder left out", |root| {
                write(root, "d", "a file");
            }),
            ("a folder in the place of a file left out", |root| {
                write(root, "d/x/new", "new");
            }),
            ("a staged change of a file left out", |root| {
                write(root, "d/x", "staged");
                git(root, &["add", "--sparse", "d/x"], None);
                git(root, &["sparse-checkout", "reapply"], None);
                assert!(!root.join("d/x").exists());
            }),
            ("sparse no more, by the setting alone", |root| {
                let args = ["config", "--worktree", "core.sparseCheckout", "false"];
                git(root, &args, None);
                write(root, "d/x", "edited");
            }),
        ];
        for (what, change) in changes {
            let (folder, repo) = sparse_repository();
            let root = folder.path();
            change(root);
            assert_as_git(root, &repo, what);
        }
    }

    #[test]
    fn a_sparse_worktree_has_the_changes_that_git_has() {
        let (_folder, repo) = repository(&["d/x", "d/y", "e/y"]);
        name_a_committer(&repo);
        let beside = tempfile::tempdir().unwrap();
        let root = beside.path().join("tree");
        let worktree = repo.worktree("tree", &root, None).unwrap();
        git(&root, &["sparse-checkout", "set", "e"], None);
        write(&root, "d/x", "edited");
        write(&root, "e/y", "edited");
        let repo = git2::Repository::open_from_worktree(&worktree).unwrap();
        assert_as_git(&root, &repo, "a worktree");
    }

    #[test]
    fn a_file_marked_as_unchanged_is_no_change() {
        for mark in ["--assume-unchanged", "--skip-worktree"] {
            let (folder, repo) = repository(&["a", "b", "c"]);
            let root = folder.path();
            name_a_committer(&repo);
            git(root, &["update-index", mark, "a", "b"], None);
            fs::remove_file(root.join("a")).unwrap();
            write(root, "b", "edited");
            write(root, "c", "edited");
            assert_as_git(root, &repo, mark);

            let tree = tree_by_git(root, &repo);
            let old = vec![
                FileDiff::Deleted(root.join("a")),
                FileDiff::Modified(root.join("b")),
            ];
            git_commit(root, "By an old list", old).unwrap();
            let commit = repo.head().unwrap().peel_to_commit().unwrap();
            assert_eq!(commit.tree_id().to_string(), tree, "{mark}");
        }
    }

    /// The list, a commit of it, and a commit of all files by a list of before.
    #[track_caller]
    fn assert_as_git(root: &Path, repo: &git2::Repository, what: &str) {
        let diffs = git_diff_new(root).unwrap().diffs;
        assert_eq!(diffs, status(root), "{what}");
        let tree = tree_by_git(root, repo);
        git_commit(root, "All of it", diffs).unwrap();
        let commit = repo.head().unwrap().peel_to_commit().unwrap();
        assert_eq!(commit.tree_id().to_string(), tree, "{what}");
        assert_eq!(git_diff_new(root).unwrap().diffs, [], "{what}");
        assert_eq!(status(root), [], "{what}");
    }

    #[test]
    fn a_file_that_is_staged_and_edited_again_is_listed_once() {
        let (folder, repo) = repository(&["a", "b"]);
        let root = folder.path();
        // Of another length, as git goes by that and the time.
        for text in ["staged", "edited again"] {
            write(root, "a", text);
            write(root, "new", text);
            if text == "staged" {
                git(root, &["add", "."], None);
            }
        }
        assert_as_git(root, &repo, "an old and a new one");
    }

    #[test]
    fn a_staged_file_that_is_gone_from_the_disk_is_deleted_and_nothing_else() {
        type Change = fn(&Path);
        let changes: [(&str, Change); 4] = [
            ("an edited one", |root| {
                write(root, "a", "staged");
                git(root, &["add", "."], None);
                fs::remove_file(root.join("a")).unwrap();
            }),
            ("a new one", |root| {
                write(root, "new", "staged");
                git(root, &["add", "."], None);
                fs::remove_file(root.join("new")).unwrap();
            }),
            ("a new one, with another of its text", |root| {
                write(root, "new", "staged");
                write(root, "other", "staged");
                git(root, &["add", "."], None);
                fs::remove_file(root.join("new")).unwrap();
            }),
            ("a renamed one", |root| {
                git(root, &["mv", "a", "new"], None);
                fs::remove_file(root.join("new")).unwrap();
            }),
        ];
        for (what, change) in changes {
            let (folder, repo) = repository(&["a", "b"]);
            let root = folder.path();
            write(root, "b", "edited");
            change(root);
            assert_as_git(root, &repo, what);
        }
    }

    #[test]
    fn a_commit_by_an_old_list_keeps_what_is_left_out() {
        let kinds: [fn(PathBuf, PathBuf) -> FileDiff; 3] = [
            |path, _| FileDiff::Deleted(path),
            |path, _| FileDiff::Modified(path),
            |old, new| FileDiff::Renamed {
                old,
                new,
                edited: false,
            },
        ];
        for kind in kinds {
            let (folder, repo) = sparse_repository();
            let root = folder.path();
            write(root, "e/new", "d/x");
            let old = kind(root.join("d/x"), root.join("e/new"));
            let is_renamed = matches!(old, FileDiff::Renamed { .. });
            git_commit(root, "By an old list", vec![old.clone()]).unwrap();
            let mut files = vec!["d/x", "d/y", "e/y", "e/z"];
            if is_renamed {
                files.insert(2, "e/new");
            }
            assert_eq!(committed(&repo), files, "{old:?}");
            assert_eq!(git_diff_new(root).unwrap().diffs, status(root), "{old:?}");
            let marks = git(root, &["ls-files", "-t", "d"], None);
            assert_eq!(marks, "S d/x\nS d/y\n", "{old:?}");
        }
    }

    #[test]
    fn a_discard_by_an_old_list_leaves_out_what_is_left_out() {
        let (folder, _repo) = sparse_repository();
        let root = folder.path();
        let (left_out, edited) = (root.join("d/x"), root.join("e/y"));
        write(root, "e/y", "edited");
        let files = [left_out.as_path(), edited.as_path()];
        git_discard_files_changes(root, files.into_iter()).unwrap();
        assert_eq!(fs::read_to_string(&edited).unwrap(), "e/y");
        assert!(!root.join("d").exists());

        write(root, "e/new", "d/x");
        git(root, &["add", "e/new"], None);
        git_discard_rename(root, &left_out, &root.join("e/new")).unwrap();
        assert!(!root.join("d").exists());
        assert_eq!(status(root), [FileDiff::Added(root.join("e/new"))]);

        // There after all, so it is as any other.
        write(root, "d/x", "edited");
        git_discard_files_changes(root, [left_out.as_path()].into_iter()).unwrap();
        assert_eq!(fs::read_to_string(&left_out).unwrap(), "d/x");
    }

    #[test]
    fn a_commit_with_an_index_that_cannot_be_read_is_not_made() {
        let (folder, repo) = sparse_repository();
        let root = folder.path();
        write(root, "e/y", "edited");
        let diffs = git_diff_new(root).unwrap().diffs;
        git(
            root,
            &["sparse-checkout", "set", "--sparse-index", "e"],
            None,
        );
        assert!(git(root, &["ls-files", "--sparse"], None).contains("d/\n"));
        let before = repo.head().unwrap().target();
        let commit = ProxyRequest::GitCommit {
            message: "With a sparse index".to_string(),
            diffs,
        };
        let told = messages_after(root, |proxy| proxy.handle_request(1, commit));
        assert_told(&told, "Git Commit failure: ", "sdir");
        assert_eq!(repo.head().unwrap().target(), before);
    }

    /// One of a.txt, b.txt and c.txt, after `change`.
    fn changed_by(change: fn(&Path)) -> (tempfile::TempDir, git2::Repository) {
        let (folder, repo) = repository(&["a.txt", "b.txt", "c.txt"]);
        change(folder.path());
        (folder, repo)
    }

    /// What a commit leaves: its files and number of parents, git's index, `git status` with what
    /// goes on there, and the files that git keeps while it does.
    fn left(root: &Path) -> [String; 5] {
        let parents = ["log", "-1", "--format=%P"];
        let parents = git(root, &parents, None).split_whitespace().count();
        [
            git(root, &["ls-tree", "-r", "HEAD"], None),
            parents.to_string(),
            git(root, &["ls-files", "--stage"], None),
            git(root, &["status", "--untracked-files=all"], None),
            ["MERGE_MSG", "SQUASH_MSG", "AUTO_MERGE"]
                .into_iter()
                .filter(|name| root.join(".git").join(name).exists())
                .collect(),
        ]
    }

    /// As `git commit --only` has them.
    #[test]
    fn a_commit_has_the_ticked_files_alone() {
        use FileDiff::*;
        type Case = (
            &'static str,
            fn(&Path),
            fn(&Path) -> Vec<FileDiff>,
            &'static [&'static str],
        );
        let cases: [Case; 13] = [
            (
                "another one is staged",
                |root| {
                    write(root, "a.txt", "staged");
                    write(root, "new.txt", "staged");
                    git(root, &["add", "."], None);
                    write(root, "b.txt", "edited");
                },
                |root| vec![Modified(root.join("b.txt"))],
                &["b.txt"],
            ),
            (
                "another one is staged and edited again",
                |root| {
                    write(root, "a.txt", "staged");
                    git(root, &["add", "."], None);
                    write(root, "a.txt", "edited again");
                    write(root, "b.txt", "edited");
                },
                |root| vec![Modified(root.join("b.txt"))],
                &["b.txt"],
            ),
            (
                "it is staged and edited again",
                |root| {
                    write(root, "a.txt", "staged");
                    git(root, &["add", "."], None);
                    write(root, "a.txt", "edited again");
                },
                |root| vec![Modified(root.join("a.txt"))],
                &["a.txt"],
            ),
            (
                "another one is removed by git rm",
                |root| {
                    git(root, &["rm", "a.txt"], None);
                    write(root, "b.txt", "edited");
                },
                |root| vec![Modified(root.join("b.txt"))],
                &["b.txt"],
            ),
            (
                "it is removed by git rm",
                |root| {
                    git(root, &["rm", "a.txt"], None);
                    write(root, "b.txt", "staged");
                    git(root, &["add", "."], None);
                },
                |root| vec![Deleted(root.join("a.txt"))],
                &["a.txt"],
            ),
            (
                "it is deleted on disk",
                |root| {
                    fs::remove_file(root.join("a.txt")).unwrap();
                    git(root, &["rm", "b.txt"], None);
                },
                |root| vec![Deleted(root.join("a.txt"))],
                &["a.txt"],
            ),
            (
                "a rename",
                |root| {
                    git(root, &["mv", "a.txt", "new.txt"], None);
                    git(root, &["rm", "b.txt"], None);
                },
                |root| {
                    vec![Renamed {
                        old: root.join("a.txt"),
                        new: root.join("new.txt"),
                        edited: false,
                    }]
                },
                &["a.txt", "new.txt"],
            ),
            (
                "the old side of a rename",
                |root| drop(git(root, &["mv", "a.txt", "new.txt"], None)),
                |root| vec![Deleted(root.join("a.txt"))],
                &["a.txt"],
            ),
            (
                "the new side of a rename",
                |root| drop(git(root, &["mv", "a.txt", "new.txt"], None)),
                |root| vec![Added(root.join("new.txt"))],
                &["new.txt"],
            ),
            (
                "a new file",
                |root| {
                    write(root, "sub/new.txt", "new");
                    write(root, "other.txt", "new");
                    git(root, &["add", "."], None);
                },
                |root| vec![Added(root.join("sub/new.txt"))],
                &["sub/new.txt"],
            ),
            (
                "a file in a folder at the place of a file",
                |root| {
                    git(root, &["rm", "a.txt"], None);
                    write(root, "a.txt/in", "new");
                    write(root, "b.txt", "staged");
                    git(root, &["add", "."], None);
                },
                |root| vec![Added(root.join("a.txt/in"))],
                &["a.txt/in"],
            ),
            (
                "the first commit",
                |root| drop(git(root, &["update-ref", "-d", "HEAD"], None)),
                |root| vec![Added(root.join("a.txt"))],
                &["a.txt"],
            ),
            (
                "while a commit is reverted",
                |root| {
                    git(root, &["update-ref", "REVERT_HEAD", "HEAD"], None);
                    git(root, &["update-ref", "AUTO_MERGE", "HEAD^{tree}"], None);
                    write(root, ".git/MERGE_MSG", "words");
                    write(root, ".git/SQUASH_MSG", "words");
                    write(root, "a.txt", "staged");
                    git(root, &["add", "."], None);
                    write(root, "b.txt", "edited");
                },
                |root| vec![Modified(root.join("b.txt"))],
                &["b.txt"],
            ),
        ];
        for (what, change, ticked, paths) in cases {
            let args = ["commit", "--message=The ticked", "--only", "--"];
            let (by_git, _repo) = changed_by(change);
            git(by_git.path(), &[&args, paths].concat(), None);
            let (folder, _repo) = changed_by(change);
            let root = folder.path();
            git_commit(root, "The ticked", ticked(root)).unwrap();
            assert_eq!(left(root), left(by_git.path()), "{what}");
        }
    }

    #[test]
    fn a_new_file_that_git_does_not_know_is_committed_alone() {
        let (folder, repo) = changed_by(|root| {
            write(root, "a.txt", "staged");
            git(root, &["add", "."], None);
            write(root, "new.txt", "new");
            write(root, "other.txt", "new");
        });
        let root = folder.path();
        let ticked = vec![FileDiff::Added(root.join("new.txt"))];
        git_commit(root, "The ticked", ticked).unwrap();
        assert_eq!(committed(&repo), ["a.txt", "b.txt", "c.txt", "new.txt"]);
        let status = git(root, &["status", "--porcelain"], None);
        assert_eq!(status, "M  a.txt\n?? other.txt\n");
    }

    /// Where the disk cannot tell that a file is a program, only git's index has it.
    #[test]
    fn a_commit_has_a_file_as_the_program_it_is_staged_as() {
        let (folder, _repo) = changed_by(|root| {
            git(root, &["config", "core.fileMode", "false"], None);
            write(root, "a.txt", "edited");
            let args = ["update-index", "--chmod=+x", "a.txt", "b.txt"];
            git(root, &args, None);
        });
        let root = folder.path();
        let ticked = vec![FileDiff::Modified(root.join("a.txt"))];
        git_commit(root, "The ticked", ticked).unwrap();
        let modes = git(root, &["ls-tree", "HEAD"], None);
        let modes: Vec<_> = modes.lines().map(|line| &line[..6]).collect();
        assert_eq!(modes, ["100755", "100644", "100644"]);
        let status = git(root, &["status", "--porcelain"], None);
        assert_eq!(status, "M  b.txt\n");
    }

    /// git itself refuses to commit a part of these.
    #[test]
    fn a_merge_and_a_picked_commit_are_committed_whole() {
        fn begun(root: &Path, args: &[&str]) {
            git(root, &["checkout", "-q", "-b", "other"], None);
            write(root, "a.txt", "other");
            write(root, "new.txt", "other");
            git(root, &["add", "."], None);
            commit_of_another(root);
            git(root, &["checkout", "-q", "-"], None);
            git(root, args, None);
            write(root, "b.txt", "edited");
            write(root, "c.txt", "edited");
        }
        fn merge(root: &Path) {
            begun(root, &["merge", "-q", "--no-ff", "--no-commit", "other"]);
        }
        fn pick(root: &Path) {
            begun(root, &["cherry-pick", "--no-commit", "other"]);
            git(root, &["update-ref", "CHERRY_PICK_HEAD", "other"], None);
        }
        let kinds: [(&str, fn(&Path)); 2] = [("merge", merge), ("pick", pick)];
        for (what, change) in kinds {
            let (by_git, _repo) = changed_by(change);
            git(by_git.path(), &["add", "b.txt"], None);
            git(by_git.path(), &["commit", "-q", "-m", "The ticked"], None);
            let (folder, repo) = changed_by(change);
            let root = folder.path();
            let ticked = vec![FileDiff::Modified(root.join("b.txt"))];
            git_commit(root, "The ticked", ticked).unwrap();
            assert_eq!(left(root), left(by_git.path()), "{what}");
            assert_eq!(repo.state(), git2::RepositoryState::Clean, "{what}");
            let is_picked = what == "pick";
            assert_eq!(signed(root).contains("Another"), is_picked, "{what}");
            // The time of this commit is that of a merge's author.
            if is_picked {
                assert_eq!(signed(root), signed(by_git.path()));
            }
        }
    }

    fn commit_of_another(root: &Path) {
        let author = "--author=Another <another@example.invalid>";
        let date = "--date=2001-02-03T04:05:06+0700";
        git(
            root,
            &["commit", "-q", "-a", "-m", "other", author, date],
            None,
        );
    }

    /// The author of the last commit, with the time, and its committer.
    fn signed(root: &Path) -> String {
        git(root, &["log", "-1", "--format=%an %ae %ad, %cn %ce"], None)
    }

    /// Git's own commit brings the changes back that `--autostash` has put aside.
    #[test]
    fn a_merge_that_has_put_changes_aside_is_left_to_git() {
        for squash in [&[][..], &["--squash"]] {
            let (folder, repo) = changed_by(|root| {
                git(root, &["checkout", "-q", "-b", "other"], None);
                write(root, "a.txt", "other");
                git(root, &["commit", "-q", "-a", "-m", "other"], None);
                git(root, &["checkout", "-q", "-"], None);
                write(root, "a.txt", "ours");
                git(root, &["commit", "-q", "-a", "-m", "ours"], None);
                write(root, "c.txt", "edited");
            });
            let root = folder.path();
            let merge = [&["merge", "--autostash"], squash, &["other"]].concat();
            assert!(!output_of_git(root, &merge, None).status.success());
            assert_eq!(fs::read_to_string(root.join("c.txt")).unwrap(), "c.txt");
            write(root, "a.txt", "both");
            let index = || fs::read(repo.path().join("index")).unwrap();
            let head = || repo.head().unwrap().target();
            let before = (index(), head(), repo.state());
            let ticked = vec![FileDiff::Modified(root.join("a.txt"))];
            let commit = git_commit(root, "The ticked", ticked);
            assert_eq!(
                commit.map_err(|e| e.to_string()),
                Err("This merge has put changes aside (--autostash). Finish it \
                     with git commit in a terminal."
                    .to_string()),
                "{squash:?}"
            );
            assert!(before == (index(), head(), repo.state()), "{squash:?}");
            git(root, &["commit", "-q", "-a", "-m", "by git"], None);
            let edited = fs::read_to_string(root.join("c.txt")).unwrap();
            assert_eq!(edited, "edited", "{squash:?}");
        }
    }

    #[test]
    fn a_commit_that_fails_leaves_the_index_as_it_was() {
        let fails: [(&str, fn(&Path)); 3] = [
            ("nobody to sign it", |root| {
                git(root, &["config", "--unset", "user.name"], None);
            }),
            ("the branch is locked", |root| {
                let branch = git(root, &["symbolic-ref", "HEAD"], None);
                write(&root.join(".git"), &format!("{}.lock", branch.trim()), "");
            }),
            ("the branch is locked before the first commit", |root| {
                git(root, &["update-ref", "-d", "HEAD"], None);
                fs::remove_file(root.join(".git/index")).unwrap();
                let branch = git(root, &["symbolic-ref", "HEAD"], None);
                write(&root.join(".git"), &format!("{}.lock", branch.trim()), "");
            }),
        ];
        for (what, fail) in fails {
            let (folder, repo) = changed_by(|root| {
                write(root, "a.txt", "staged");
                git(root, &["add", "."], None);
                write(root, "b.txt", "edited");
            });
            let root = folder.path();
            fail(root);
            let index = || fs::read(root.join(".git/index")).ok();
            let head = || repo.head().ok().and_then(|head| head.target());
            let before = (index(), head());
            let ticked = vec![FileDiff::Modified(root.join("b.txt"))];
            git_commit(root, "The ticked", ticked).unwrap_err();
            assert!(before == (index(), head()), "{what}");
            assert!(!root.join(".git/index.lock").exists(), "{what}");
        }
    }

    /// A repository where git ignores case, as on macOS and Windows, with Old.txt now old.txt.
    fn renamed_in_case_only() -> (tempfile::TempDir, git2::Repository) {
        let (folder, repo) = repository(&["Old.txt", "kept.txt"]);
        let mut config = repo.config().unwrap();
        config.set_bool("core.ignorecase", true).unwrap();
        let repo = git2::Repository::open(folder.path()).unwrap();
        name_a_committer(&repo);
        rename(&repo, "Old.txt", "old.txt", true);
        (folder, repo)
    }

    #[test]
    fn a_commit_of_a_rename_in_case_only_keeps_the_file() {
        let (folder, repo) = renamed_in_case_only();
        let diffs = git_diff_new(folder.path()).unwrap().diffs;
        git_commit(folder.path(), "Case", diffs).unwrap();
        let mut committed = committed(&repo);
        committed.sort();
        assert_eq!(committed, ["kept.txt", "old.txt"]);
        assert_eq!(git_diff_new(folder.path()).unwrap().diffs, []);
    }

    #[test]
    fn a_discarded_rename_in_case_only_brings_the_file_back() {
        let (folder, _repo) = renamed_in_case_only();
        let root = folder.path();
        let (old, new) = (root.join("Old.txt"), root.join("old.txt"));
        fs::remove_file(&new).unwrap();
        git_discard_rename(root, &old, &new).unwrap();
        assert_eq!(fs::read_to_string(&old).unwrap(), "Old.txt");
        assert_eq!(git_diff_new(root).unwrap().diffs, []);
    }

    #[test]
    fn a_discarded_rename_into_a_folder_of_the_old_name_brings_the_file_back() {
        for other in [false, true] {
            let (folder, repo) = repository(&["a"]);
            let root = folder.path();
            fs::rename(root.join("a"), root.join("b")).unwrap();
            fs::create_dir(root.join("a")).unwrap();
            fs::rename(root.join("b"), root.join("a/b")).unwrap();
            let mut index = repo.index().unwrap();
            index.remove_path(Path::new("a")).unwrap();
            index.add_path(Path::new("a/b")).unwrap();
            index.write().unwrap();
            fs::remove_file(root.join("a/b")).unwrap();
            if other {
                fs::write(root.join("a/other"), "other").unwrap();
            }
            let discarded =
                git_discard_rename(root, &root.join("a"), &root.join("a/b"));
            // A folder with another file in it stays, and that is told.
            assert_eq!(discarded.is_err(), other, "{discarded:?}");
            assert_eq!(root.join("a").is_file(), !other);
            assert_eq!(root.join("a/other").is_file(), other);
        }
    }

    /// What Lapce is told of `notification`, sent to the proxy with `folder` open.
    fn messages(folder: &Path, notification: ProxyNotification) -> Vec<String> {
        messages_after(folder, |proxy| proxy.handle_notification(notification))
    }

    fn messages_after(
        folder: &Path,
        f: impl FnOnce(&mut Dispatcher),
    ) -> Vec<String> {
        let core_rpc = CoreRpcHandler::new();
        let mut dispatcher =
            Dispatcher::new(core_rpc.clone(), ProxyRpcHandler::new());
        dispatcher.workspace = Some(folder.to_path_buf());
        f(&mut dispatcher);
        core_rpc
            .rx()
            .try_iter()
            .filter_map(|rpc| match rpc {
                CoreRpc::Notification(rpc) => match *rpc {
                    CoreNotification::ShowMessage { title, message } => {
                        Some(format!("{title}: {}", message.message))
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    /// Keeps git from writing the index, as another git at work does.
    fn lock_the_index(repo: &git2::Repository) {
        fs::write(repo.path().join("index.lock"), "").unwrap();
    }

    fn assert_told(told: &[String], start: &str, words: &str) {
        assert!(!told.iter().any(|t| t.contains("class=")), "{told:?}");
        assert!(
            matches!(told, [one] if one.starts_with(start) && one.contains(words)),
            "{start:?} .. {words:?} in {told:?}"
        );
    }

    #[test]
    fn a_discard_that_git_refuses_is_told() {
        let (folder, repo) = repository(&["sub/a.txt"]);
        let path = folder.path().join("sub/a.txt");
        fs::write(&path, "changed").unwrap();
        lock_the_index(&repo);
        let files = vec![path];
        let told = messages(
            folder.path(),
            ProxyNotification::GitDiscardFilesChanges { files },
        );
        assert_told(&told, "Git Discard failure: sub", "lock");
    }

    #[test]
    fn a_discard_that_leaves_a_staged_change_is_told() {
        for (then, on_disk) in [
            (None, Some("staged")),
            (Some("changed again"), Some("staged")),
        ] {
            let (folder, repo) = repository(&["a.txt"]);
            let path = folder.path().join("a.txt");
            fs::write(&path, "staged").unwrap();
            let mut index = repo.index().unwrap();
            index.add_path(Path::new("a.txt")).unwrap();
            index.write().unwrap();
            if let Some(then) = then {
                fs::write(&path, then).unwrap();
            }
            let files = vec![path.clone()];
            let told = messages(
                folder.path(),
                ProxyNotification::GitDiscardFilesChanges { files },
            );
            assert_told(&told, "Git Discard failure: a.txt: ", "staged");
            assert_eq!(fs::read_to_string(&path).ok().as_deref(), on_disk);
        }
    }

    #[test]
    fn a_discard_that_fails_still_reports_the_changes() {
        let (folder, repo) = repository(&["a.txt"]);
        let path = folder.path().join("a.txt");
        fs::write(&path, "staged").unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("a.txt")).unwrap();
        index.write().unwrap();
        fs::write(&path, "changed again").unwrap();
        let core_rpc = CoreRpcHandler::new();
        let mut dispatcher =
            Dispatcher::new(core_rpc.clone(), ProxyRpcHandler::new());
        dispatcher.workspace = Some(folder.path().to_path_buf());
        let files = vec![path];
        dispatcher.handle_notification(ProxyNotification::GitDiscardFilesChanges {
            files,
        });
        let reported = std::iter::from_fn(|| {
            core_rpc.rx().recv_timeout(Duration::from_secs(10)).ok()
        })
        .any(|rpc| {
            matches!(rpc, CoreRpc::Notification(rpc)
                if matches!(*rpc, CoreNotification::DiffInfo { .. }))
        });
        assert!(reported);
    }

    #[test]
    fn a_discard_of_a_staged_deletion_is_told_to_do_nothing() {
        let (folder, repo) = repository(&["a.txt"]);
        let path = folder.path().join("a.txt");
        fs::remove_file(&path).unwrap();
        let mut index = repo.index().unwrap();
        index.remove_path(Path::new("a.txt")).unwrap();
        index.write().unwrap();
        let files = vec![path];
        let told = messages(
            folder.path(),
            ProxyNotification::GitDiscardFilesChanges { files },
        );
        assert_told(&told, "Git Discard failure: a.txt: ", "staged");
    }

    #[cfg(unix)]
    #[test]
    fn a_discard_that_leaves_the_change_is_told() {
        let (folder, _repo) = repository(&["a\\b.txt"]);
        let path = folder.path().join("a\\b.txt");
        fs::write(&path, "changed").unwrap();
        let files = vec![path];
        let told = messages(
            folder.path(),
            ProxyNotification::GitDiscardFilesChanges { files },
        );
        assert_told(&told, "Git Discard failure: a\\b.txt: ", "still changed");
    }

    #[cfg(unix)]
    #[test]
    fn a_discarded_rename_that_does_not_bring_the_file_back_is_told() {
        let (folder, repo) = repository(&["a\\b.txt"]);
        let root = folder.path();
        rename(&repo, "a\\b.txt", "new.txt", true);
        let (old, new) = (root.join("a\\b.txt"), root.join("new.txt"));
        fs::remove_file(&new).unwrap();
        let told = messages(root, ProxyNotification::GitDiscardRename { old, new });
        assert_told(&told, "Git Discard failure: Can't bring ", "b.txt back");
    }

    #[test]
    fn a_discard_leaves_what_is_in_the_place_of_a_deleted_file() {
        for (file, other, named) in
            [("a", "a/in/new.txt", "a: "), ("a/b/c.txt", "a", "a is")]
        {
            let (folder, _repo) = repository(&[file]);
            let path = folder.path().join(file);
            let top = folder.path().join("a");
            if top.is_dir() {
                fs::remove_dir_all(&top).unwrap();
            } else {
                fs::remove_file(&top).unwrap();
            }
            let other = folder.path().join(other);
            fs::create_dir_all(other.parent().unwrap()).unwrap();
            fs::write(&other, "new").unwrap();
            let files = vec![path];
            let told = messages(
                folder.path(),
                ProxyNotification::GitDiscardFilesChanges { files },
            );
            assert_eq!(fs::read_to_string(&other).ok().as_deref(), Some("new"));
            assert_told(&told, "Git Discard failure: ", named);
            assert_told(&told, "Git Discard failure: ", "in the way");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_discard_writes_nothing_through_a_link_and_brings_a_changed_link_back() {
        use std::os::unix::fs::symlink;
        let elsewhere = tempfile::tempdir().unwrap();
        let other = elsewhere.path().join("other.txt");
        fs::write(&other, "other").unwrap();
        let (folder, repo) = repository(&["a.txt", "b.txt"]);
        let discard = |name: &str| {
            let files = vec![folder.path().join(name)];
            messages(
                folder.path(),
                ProxyNotification::GitDiscardFilesChanges { files },
            )
        };

        let a = folder.path().join("a.txt");
        fs::remove_file(&a).unwrap();
        symlink(&other, &a).unwrap();
        let told = discard("a.txt");
        assert_eq!(fs::read_to_string(&other).unwrap(), "other");
        assert_eq!(fs::read_link(&a).unwrap(), other);
        assert_told(&told, "Git Discard failure: a.txt: ", "in the way");

        let link = folder.path().join("link");
        symlink("b.txt", &link).unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("link")).unwrap();
        index.write().unwrap();
        for with_a_file in [false, true] {
            fs::remove_file(&link).unwrap();
            if with_a_file {
                fs::write(&link, "a file").unwrap();
            } else {
                symlink(&other, &link).unwrap();
            }
            discard("link");
            assert_eq!(fs::read_link(&link).unwrap(), Path::new("b.txt"));
            assert_eq!(fs::read_to_string(&other).unwrap(), "other");
        }
    }

    #[test]
    fn a_discard_takes_an_empty_folder_from_the_place_of_a_deleted_file() {
        let (folder, _repo) = repository(&["a"]);
        let path = folder.path().join("a");
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        git_discard_files_changes(folder.path(), [path.as_path()].into_iter())
            .unwrap();
        assert!(path.is_file());
    }

    #[test]
    fn a_discard_of_a_submodule_says_that_it_is_still_changed() {
        let (folder, repo) = repository(&["a.txt"]);
        let path = folder.path().join("sub");
        let sub = git2::Repository::init(&path).unwrap();
        let signature =
            git2::Signature::now("Test", "test@example.invalid").unwrap();
        let commit = || {
            let tree = sub.index().unwrap().write_tree().unwrap();
            let tree = sub.find_tree(tree).unwrap();
            let head = sub.head().ok().map(|head| head.peel_to_commit().unwrap());
            let parents: Vec<_> = head.iter().collect();
            sub.commit(Some("HEAD"), &signature, &signature, "Sub", &tree, &parents)
                .unwrap();
        };
        commit();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("sub")).unwrap();
        index.write().unwrap();
        commit();
        let files = vec![path];
        let told = messages(
            folder.path(),
            ProxyNotification::GitDiscardFilesChanges { files },
        );
        assert_told(&told, "Git Discard failure: sub: ", "still changed");
    }

    #[test]
    fn a_discard_that_works_is_not_told() {
        let (folder, _repo) = repository(&["a.txt", "b.txt", "c.txt"]);
        let files = ["a.txt", "b.txt"].map(|f| folder.path().join(f)).to_vec();
        fs::write(&files[0], "changed").unwrap();
        fs::write(folder.path().join("c.txt"), "changed").unwrap();
        fs::remove_file(&files[1]).unwrap();
        let told = messages(
            folder.path(),
            ProxyNotification::GitDiscardFilesChanges { files },
        );
        assert_eq!(told, [""; 0]);
    }

    #[test]
    fn a_checkout_that_git_refuses_is_told() {
        let (folder, repo) = repository(&["a.txt"]);
        let base = repo.head().unwrap().peel_to_commit().unwrap();
        let first = repo.head().unwrap().shorthand().unwrap().to_string();
        repo.branch("other", &base, false).unwrap();
        fs::write(folder.path().join("a.txt"), "committed").unwrap();
        let mut config = repo.config().unwrap();
        config.set_str("user.name", "Test").unwrap();
        config
            .set_str("user.email", "test@example.invalid")
            .unwrap();
        let diffs = git_diff_new(folder.path()).unwrap().diffs;
        git_commit(folder.path(), "Change", diffs).unwrap();
        fs::write(folder.path().join("a.txt"), "mine").unwrap();
        let checkout = |reference: &str| {
            let reference = reference.to_string();
            messages(folder.path(), ProxyNotification::GitCheckout { reference })
        };
        assert_told(
            &checkout("other"),
            "Git Checkout failure: other: ",
            "conflict",
        );
        assert_told(&checkout("none"), "Git Checkout failure: none: ", "none");
        assert_eq!(repo.head().unwrap().shorthand().unwrap(), first);
        let text = fs::read_to_string(folder.path().join("a.txt")).unwrap();
        assert_eq!(text, "mine");

        // One that is no branch, and has no name of its own.
        let commit = repo.head().unwrap().peel_to_commit().unwrap().id();
        assert_eq!(checkout(&commit.to_string()), [""; 0]);
        assert!(repo.head_detached().unwrap());
    }

    #[test]
    fn a_commit_of_a_file_that_git_refuses_names_it() {
        let (folder, _repo) = repository(&["a.txt"]);
        let commit = ProxyRequest::GitCommit {
            message: "Gone".to_string(),
            diffs: vec![FileDiff::Modified(folder.path().join("gone.txt"))],
        };
        let told =
            messages_after(folder.path(), |proxy| proxy.handle_request(1, commit));
        assert_told(&told, "Git Commit failure: gone.txt: ", "gone.txt");
    }

    #[test]
    fn git_is_told_to_be_missing() {
        let folder = tempfile::tempdir().unwrap();
        let reference = "main".to_string();
        let told =
            messages(folder.path(), ProxyNotification::GitCheckout { reference });
        assert_told(&told, "Git Checkout failure: ", "repository");
    }

    #[test]
    fn an_open_file_outside_the_repository_brings_no_look_at_git() {
        let elsewhere = tempfile::tempdir().unwrap();
        for (what, folder, root, _held) in opened() {
            let looks = |paths: &[PathBuf]| {
                let notifier = FileWatchNotifier::new(
                    Some(folder.clone()),
                    CoreRpcHandler::new(),
                    ProxyRpcHandler::new(),
                    Default::default(),
                    Default::default(),
                    Default::default(),
                    Default::default(),
                );
                let kind = notify::EventKind::Modify(notify::event::ModifyKind::Any);
                let mut event = notify::Event::new(kind);
                event.paths = paths.to_vec();
                notifier.notify(vec![(OPEN_FILE_EVENT_TOKEN, event)]);
                notifier.workspace_fs_change_handler.lock().is_some()
            };
            fs::write(elsewhere.path().join("log"), "").unwrap();
            for name in ["log", "gone"] {
                assert!(!looks(&[elsewhere.path().join(name)]), "{what}: {name}");
            }
            if what == "the root" {
                continue;
            }
            fs::write(root.join("above.txt"), "").unwrap();
            for name in ["above.txt", "gone.txt", "gone/gone.txt"] {
                let path = root.join(name);
                assert!(looks(&[path.canonicalize().unwrap_or(path)]), "{what}");
                assert!(looks(&[root.join(name)]), "{what}: {name}");
            }
        }
    }

    #[test]
    fn the_folders_of_git_are_watched_where_the_workspaces_watch_ends() {
        for (what, folder, root, _held) in opened() {
            let real = |path: PathBuf| path.canonicalize().unwrap();
            let repo = git2::Repository::open(&root).unwrap();
            let watched = git_folders_outside(&folder);
            let is_inside = what == "the root";
            for (path, below) in [
                (repo.path().to_path_buf(), false),
                (repo.commondir().to_path_buf(), false),
                (repo.commondir().join("refs"), true),
                (repo.commondir().join("info"), false),
            ] {
                let is_watched = watched.contains(&(real(path), below));
                assert_eq!(is_watched, !is_inside, "{what}: {watched:?}");
            }
            let root = real(root);
            assert!(watched.iter().all(|(path, _)| *path != root), "{what}");
        }
    }

    /// Whether the looks at git end after a change of HEAD, with Lapce's own watches of `folder`.
    fn at_rest(folder: &Path, seconds: u64) -> bool {
        let core_rpc = CoreRpcHandler::new();
        let last_diff = Arc::new(Mutex::new(DiffInfo::default()));
        let mut watcher = FileWatcher::new();
        watcher.notify(FileWatchNotifier::new(
            Some(folder.to_path_buf()),
            core_rpc.clone(),
            ProxyRpcHandler::new(),
            last_diff.clone(),
            Default::default(),
            Default::default(),
            Default::default(),
        ));
        watch_workspace(&mut watcher, folder);
        let looked_within = |time| {
            let end = std::time::Instant::now() + time;
            while let Ok(rpc) = core_rpc.rx().recv_deadline(end) {
                if let CoreRpc::Notification(rpc) = rpc
                    && matches!(*rpc, CoreNotification::DiffInfo { .. })
                {
                    // It tells only of what is new, so all is made new for the next look.
                    *last_diff.lock() = DiffInfo::default();
                    return true;
                }
            }
            false
        };
        let repo = git2::Repository::discover(folder).unwrap();
        thread::sleep(Duration::from_millis(300));
        fs::write(repo.path().join("HEAD"), "ref: refs/heads/other\n").unwrap();
        assert!(looked_within(Duration::from_secs(20)), "HEAD changed");
        let end = std::time::Instant::now() + Duration::from_secs(seconds);
        while std::time::Instant::now() < end {
            if !looked_within(Duration::from_secs(2)) {
                return true;
            }
        }
        false
    }

    /// The review goes by the same news as the list of what is not committed.
    #[test]
    fn a_review_follows_the_disk_and_git_from_before_there_is_a_repository() {
        leave_out_settings_of_the_user();
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().canonicalize().unwrap();
        let core_rpc = CoreRpcHandler::new();
        let reviews = Arc::new(Reviews::default());
        let mut watcher = FileWatcher::new();
        watcher.notify(FileWatchNotifier::new(
            Some(folder.clone()),
            core_rpc.clone(),
            ProxyRpcHandler::new(),
            Default::default(),
            reviews.clone(),
            Default::default(),
            Default::default(),
        ));
        watch_workspace(&mut watcher, &folder);
        reviews.want(Some(ReviewBase::Automatic));
        reviews.look(&folder, &core_rpc);
        let mut listed = Vec::new();
        let mut reviewed = Err(ReviewError::Git("not told".into()));
        let mut wait_until = |what: &str, is_so: &dyn Fn(&[_], &_) -> bool| {
            let end = std::time::Instant::now() + Duration::from_secs(20);
            while !is_so(&listed, &reviewed) {
                let Ok(rpc) = core_rpc.rx().recv_deadline(end) else {
                    panic!("{what}: {listed:?}, {reviewed:?}");
                };
                let CoreRpc::Notification(rpc) = rpc else {
                    continue;
                };
                match *rpc {
                    CoreNotification::DiffInfo { diff } => listed = diff.diffs,
                    CoreNotification::Review { base, review, .. } => {
                        assert_eq!(base, ReviewBase::Automatic);
                        let files = review.map(|review| review.files);
                        reviewed = files.map(|files| {
                            files.into_iter().map(|file| file.diff).collect()
                        });
                    }
                    _ => {}
                }
            }
        };
        type Reviewed = Result<Vec<FileDiff>, ReviewError>;
        wait_until("no repository", &|_, reviewed: &Reviewed| {
            *reviewed == Err(ReviewError::NoRepository)
        });

        let file = folder.join("a.txt");
        fs::write(&file, "first\n").unwrap();
        let repo = git2::Repository::init(&folder).unwrap();
        repo.config().unwrap().set_str("user.name", "Test").unwrap();
        let mail = "test@example.invalid";
        repo.config().unwrap().set_str("user.email", mail).unwrap();
        let added = [FileDiff::Added(file.clone())];
        wait_until("there is one", &|listed, reviewed: &Reviewed| {
            *listed == added && reviewed.as_deref() == Ok(&added)
        });

        git_commit(&folder, "first", added.to_vec()).unwrap();
        let head = repo.head().unwrap().peel_to_commit().unwrap();
        repo.branch("work", &head, false).unwrap();
        repo.set_head("refs/heads/work").unwrap();
        fs::write(&file, "second\n").unwrap();
        let modified = [FileDiff::Modified(file.clone())];
        wait_until("it is changed", &|listed, reviewed: &Reviewed| {
            *listed == modified && reviewed.as_deref() == Ok(&modified)
        });
        git_commit(&folder, "second", modified.to_vec()).unwrap();
        wait_until("it is committed", &|listed, _| listed.is_empty());
        fs::write(folder.join("b.txt"), "").unwrap();
        let both = [modified[0].clone(), FileDiff::Added(folder.join("b.txt"))];
        wait_until("and stays in the review", &|listed, reviewed: &Reviewed| {
            *listed == both[1..] && reviewed.as_deref() == Ok(&both)
        });
    }

    #[test]
    fn a_terminal_that_does_not_start_is_told_of_and_the_proxy_goes_on() {
        let core_rpc = CoreRpcHandler::new();
        let mut dispatcher =
            Dispatcher::new(core_rpc.clone(), ProxyRpcHandler::new());
        for _ in 0..2 {
            let id = TermId::next();
            let profile = TerminalProfile {
                name: "test".to_string(),
                command: Some("no-such-program".to_string()),
                arguments: None,
                workdir: None,
                environment: None,
            };
            dispatcher.handle_notification(ProxyNotification::NewTerminal {
                term_id: id,
                profile,
            });
            match core_rpc.rx().recv().unwrap() {
                CoreRpc::Notification(heard) => match *heard {
                    CoreNotification::TerminalLaunchFailed { term_id, error } => {
                        assert_eq!(term_id, id);
                        assert!(!error.is_empty());
                    }
                    other => panic!("{other:?}"),
                },
                _ => panic!("no notification"),
            }
        }
        assert!(dispatcher.terminals.is_empty());
    }

    #[test]
    fn all_work_follows_the_disk_and_git_while_the_app_asks() {
        leave_out_settings_of_the_user();
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().canonicalize().unwrap();
        let core_rpc = CoreRpcHandler::new();
        let mut dispatcher =
            Dispatcher::new(core_rpc.clone(), ProxyRpcHandler::new());
        dispatcher.workspace = Some(folder.clone());
        dispatcher.file_watcher.notify(FileWatchNotifier::new(
            Some(folder.clone()),
            core_rpc.clone(),
            ProxyRpcHandler::new(),
            Default::default(),
            Default::default(),
            dispatcher.all_work.clone(),
            Default::default(),
        ));
        watch_workspace(&mut dispatcher.file_watcher, &folder);
        dispatcher.handle_notification(ProxyNotification::ListWork {
            bases: Some(Vec::new()),
        });
        let wait_until = |what: &str, is_so: &dyn Fn(&CoreNotification) -> bool| {
            let end = std::time::Instant::now() + Duration::from_secs(20);
            loop {
                match core_rpc.rx().recv_deadline(end) {
                    Ok(CoreRpc::Notification(rpc)) if is_so(&rpc) => return,
                    Ok(_) => {}
                    Err(_) => panic!("{what}: it is not told"),
                }
            }
        };
        wait_until("no repository", &|rpc| {
            matches!(rpc, CoreNotification::AllWork { all: Err(_), .. })
        });
        let has = |rpc: &CoreNotification, name: &str, added| {
            let list = match rpc {
                CoreNotification::AllWork { all: Ok(all), .. } => &all.list,
                CoreNotification::WorkChanged { changed, .. } => changed,
                _ => return false,
            };
            list.iter().any(|work| {
                work.short == name
                    && work.lines.is_some_and(|lines| lines.added == added)
            })
        };
        let file = folder.join("a.txt");
        fs::write(&file, "first\n").unwrap();
        let mut options = git2::RepositoryInitOptions::new();
        options.initial_head("main");
        let repo = git2::Repository::init_opts(&folder, &options).unwrap();
        repo.config().unwrap().set_str("user.name", "Test").unwrap();
        let mail = "test@example.invalid";
        repo.config().unwrap().set_str("user.email", mail).unwrap();
        wait_until("there is one", &|rpc| has(rpc, "main", 1));
        git_commit(&folder, "first", vec![FileDiff::Added(file.clone())]).unwrap();
        let head = repo.head().unwrap().peel_to_commit().unwrap();
        repo.branch("work", &head, false).unwrap();
        repo.set_head("refs/heads/work").unwrap();
        fs::write(&file, "first\nsecond\n").unwrap();
        wait_until("it is changed", &|rpc| has(rpc, "work", 1));
        git_commit(&folder, "second", vec![FileDiff::Modified(file.clone())])
            .unwrap();
        fs::write(&file, "first\nsecond\nthird\n").unwrap();
        wait_until("and again", &|rpc| has(rpc, "work", 2));
    }

    #[test]
    fn a_review_is_told_as_github_says_another_base() {
        let repo = crate::piece_of_work::tests::Repo::with_stack();
        let core_rpc = CoreRpcHandler::new();
        let dispatcher = Dispatcher::new(core_rpc.clone(), ProxyRpcHandler::new());
        let base = lapce_rpc::source_control::ReviewBase::Automatic;
        dispatcher.reviews.want(Some(base));
        let wait_until = |is_known: bool| {
            let end = std::time::Instant::now() + Duration::from_secs(20);
            loop {
                match core_rpc.rx().recv_deadline(end) {
                    Ok(CoreRpc::Notification(rpc)) => match *rpc {
                        CoreNotification::Review {
                            review: Ok(review), ..
                        } if review.content.is_some() == is_known => return,
                        _ => {}
                    },
                    Ok(_) => {}
                    Err(_) => panic!("it is not told: {is_known}"),
                }
            }
        };
        dispatcher.reviews.look(&repo.root, &core_rpc);
        wait_until(true);
        let on_bases = dispatcher.tells_of_bases(&repo.root);
        let low = crate::github::Base {
            name: "low".to_string(),
            remotes: vec!["origin".to_string()],
            commit: String::new(),
        };
        let bases = [("refs/heads/high".to_string(), low)].into();
        dispatcher.github.bases().put(Arc::new(bases));
        on_bases();
        wait_until(false);
    }

    #[test]
    fn a_look_at_git_brings_no_other() {
        for (what, folder, _, _held) in opened() {
            assert!(at_rest(&folder, 20), "{what}: it looks again and again");
        }
    }

    #[test]
    fn only_what_says_something_new_of_git_brings_a_look() {
        use notify::{Event, EventKind, event::*};
        let data = EventKind::Modify(ModifyKind::Any);
        let made = EventKind::Create(CreateKind::Any);
        let renamed = EventKind::Modify(ModifyKind::Name(RenameMode::To));
        for (what, folder, root, _held) in opened() {
            let repo = git2::Repository::open(&root).unwrap();
            let is_inside = what == "the root";
            let token = if is_inside {
                WORKSPACE_EVENT_TOKEN
            } else {
                GIT_EVENT_TOKEN
            };
            let looks = |path: &Path, kind| {
                let notifier = FileWatchNotifier::new(
                    Some(folder.clone()),
                    CoreRpcHandler::new(),
                    ProxyRpcHandler::new(),
                    Default::default(),
                    Default::default(),
                    Default::default(),
                    Default::default(),
                );
                let event = Event::new(kind).add_path(path.to_path_buf());
                notifier.notify(vec![(token, event)]);
                notifier.workspace_fs_change_handler.lock().is_some()
            };
            // The events of the workspace's own watch name the path it was opened by.
            let named = |path: &Path| {
                let path = path.canonicalize().unwrap();
                match path.strip_prefix(root.canonicalize().unwrap()) {
                    Ok(rest) if is_inside => root.join(rest),
                    _ => path,
                }
            };
            let (own, common) = (named(repo.path()), named(repo.commondir()));
            for (git, name) in [
                (&own, "HEAD"),
                (&own, "index"),
                (&own, "MERGE_HEAD"),
                (&own, "rebase-merge/done"),
                (&common, "packed-refs"),
                (&common, "config"),
                (&common, "info/exclude"),
                (&common, "refs/heads/objects/new"),
                (&common, "modules/logs/HEAD"),
            ] {
                assert!(looks(&git.join(name), data), "{what}: {name}");
            }
            assert!(looks(&common.join("refs/heads"), renamed), "{what}");
            for (git, name) in [
                (&common, "objects"),
                (&common, "objects/ab"),
                (&common, "objects/pack/index"),
                (&common, "refs"),
                (&common, "refs/heads"),
                (&common, "logs/refs/heads/main"),
                (&common, "refs/heads/main.lock"),
                (&own, ""),
                (&own, "logs/HEAD"),
                (&own, "index.lock"),
                (&own, "COMMIT_EDITMSG"),
            ] {
                assert!(!looks(&git.join(name), data), "{what}: {name}");
                if !is_inside && !name.starts_with("refs/heads") && !name.is_empty()
                {
                    let is_told = looks(&git.join(name), made);
                    assert_eq!(is_told, name == "refs", "{what}: {name}");
                }
            }
        }
    }

    /// The explorer can show the folder of git.
    #[test]
    fn the_explorer_hears_of_a_new_file_of_git_that_brings_no_look() {
        let (folder, _repo) = repository(&["a.txt"]);
        let core_rpc = CoreRpcHandler::new();
        let notifier = FileWatchNotifier::new(
            Some(folder.path().to_path_buf()),
            core_rpc.clone(),
            ProxyRpcHandler::new(),
            Default::default(),
            Default::default(),
            Default::default(),
            Default::default(),
        );
        let kind = notify::EventKind::Create(notify::event::CreateKind::Any);
        let path = folder.path().join(".git/objects/ab");
        let event = notify::Event::new(kind).add_path(path);
        notifier.notify(vec![(WORKSPACE_EVENT_TOKEN, event)]);
        let mut told = Vec::new();
        while let Ok(CoreRpc::Notification(rpc)) =
            core_rpc.rx().recv_timeout(Duration::from_secs(2))
        {
            told.push(*rpc);
        }
        let is_file_change =
            |rpc: &_| matches!(rpc, CoreNotification::WorkspaceFileChange);
        assert!(
            matches!(&told[..], [rpc] if is_file_change(rpc)),
            "{told:?}"
        );
    }

    #[test]
    fn a_file_without_a_commit_is_told_from_one_whose_commit_cannot_be_read() {
        let (folder, repo) = repository(&["a.txt"]);
        let has_none = |folder: &Path, file: &Path| {
            has_no_head(&file_get_head(folder, file).unwrap_err())
        };
        let new = folder.path().join("new.txt");
        fs::write(&new, "").unwrap();
        assert!(has_none(folder.path(), &new), "git does not know it");

        let other = tempfile::tempdir().unwrap();
        let outside = other.path().join("b.txt");
        assert!(has_none(folder.path(), &outside), "outside the repository");
        assert!(has_none(other.path(), &outside), "no repository");
        git2::Repository::init(other.path()).unwrap();
        assert!(has_none(other.path(), &outside), "nothing is committed");

        let file = folder.path().join("a.txt");
        let tree = repo.head().unwrap().peel_to_tree().unwrap();
        let id = tree.get_name("a.txt").unwrap().id().to_string();
        fs::remove_file(repo.path().join("objects").join(&id[..2]).join(&id[2..]))
            .unwrap();
        assert!(!has_none(folder.path(), &file), "its content is lost");
        fs::write(repo.path().join("HEAD"), "?").unwrap();
        assert!(!has_none(folder.path(), &file), "HEAD cannot be read");
    }

    #[test]
    fn the_old_text_is_that_of_its_commit_or_says_why_there_is_none() {
        let (folder, repo) = repository(&["a.txt", "sub/b.txt"]);
        let file = folder.path().join("a.txt");
        let first = repo.head().unwrap().peel_to_commit().unwrap().id();
        fs::write(&file, "second").unwrap();
        let latin = folder.path().join("latin.txt");
        fs::write(&latin, [b'a', 0xe9]).unwrap();
        let diffs = [
            FileDiff::Modified(file.clone()),
            FileDiff::Added(latin.clone()),
        ];
        git_commit(folder.path(), "second", diffs.into()).unwrap();
        let of = |path: &Path, version: &str| old_text(folder.path(), path, version);
        let first = first.to_string();
        assert_eq!(of(&file, "head"), OldText::Text("second".into()));
        assert_eq!(of(&file, &first), OldText::Text("a.txt".into()));
        for name in ["new.txt", "sub", "a.txt/c"] {
            let path = folder.path().join(name);
            assert_eq!(of(&path, &first), OldText::Absent, "{name}");
        }
        let gone = "1234567890123456789012345678901234567890";
        for version in [gone, "no id"] {
            let told = of(&file, version);
            assert!(matches!(told, OldText::Unreadable(_)), "{told:?}");
        }
        let why = OldText::Unreadable("it is not in UTF-8".into());
        assert_eq!(of(&latin, "head"), why);

        fs::write(&file, "staged").unwrap();
        git(folder.path(), &["add", "a.txt"], None);
        fs::write(&file, "on disk").unwrap();
        fs::write(folder.path().join("new.txt"), "").unwrap();
        assert_eq!(of(&file, INDEX), OldText::Text("staged".into()));
        assert_eq!(of(&file, "head"), OldText::Text("second".into()));
        assert_eq!(of(&latin, INDEX), why);
        for name in ["new.txt", "sub"] {
            let path = folder.path().join(name);
            assert_eq!(of(&path, INDEX), OldText::Absent, "{name}");
        }
    }

    #[test]
    fn a_look_at_git_writes_nothing_in_its_folder() {
        struct Heard(mpsc::Sender<notify::Event>);
        impl Notify for Heard {
            fn notify(&self, events: Vec<(WatchToken, notify::Event)>) {
                for (_, event) in events {
                    let _ = self.0.send(event);
                }
            }
        }
        let (folder, repo) = repository(&["a.txt", "b.txt"]);
        // The index holds a time for b.txt that no longer fits, which `git status` writes anew.
        fs::write(folder.path().join("b.txt"), "b.txt").unwrap();
        fs::write(folder.path().join("a.txt"), "changed").unwrap();
        thread::sleep(Duration::from_millis(300));
        let (sender, heard) = mpsc::channel();
        let mut watcher = FileWatcher::new();
        watcher.notify(Heard(sender));
        watcher.watch(repo.path(), true, WatchToken(1));
        // What was written before can be told of late, so not the first look has to be silent.
        let mut told = Vec::new();
        let is_silent = (0..5).any(|look| {
            git_diff_new(folder.path()).unwrap();
            file_get_head(folder.path(), &folder.path().join("a.txt")).unwrap();
            let before = told.len();
            while let Ok(event) = heard.recv_timeout(Duration::from_secs(1)) {
                told.push((look, event));
            }
            told.len() == before
        });
        assert!(is_silent, "each look is told of: {told:#?}");
        fs::write(repo.path().join("written"), "").unwrap();
        assert!(heard.recv_timeout(Duration::from_secs(10)).is_ok());
    }

    /// Each line on which `pattern` is found, with where and what is shown of it.
    fn found_in(
        text: &str,
        pattern: &str,
        whole_word: bool,
        is_regex: bool,
    ) -> Vec<(usize, String)> {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a.txt");
        fs::write(&file, text).unwrap();
        let answer = super::search_in_path(
            1,
            &std::sync::atomic::AtomicU64::new(1),
            [file.clone()].into_iter(),
            pattern,
            true,
            whole_word,
            is_regex,
        );
        let Ok(lapce_rpc::proxy::ProxyResponse::GlobalSearchResponse { matches }) =
            answer
        else {
            panic!("{pattern:?}: no answer");
        };
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let found = matches.into_iter().flat_map(|(_, found)| found);
        found
            .map(|found| {
                let line = lines[found.line - 1];
                (found.line, line[found.start..found.end].to_string())
            })
            .collect()
    }

    #[test]
    fn a_match_in_a_long_line_is_told_of_by_its_place_in_what_is_shown() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a.txt");
        let (before, after) = ("\u{4e2d}a".repeat(200), " \u{f6}".repeat(200));
        for text in [
            format!("{before}needle{after}"),
            format!("needle{after}"),
            format!("{before}needle"),
            "\u{f6} needle".to_string(),
        ] {
            fs::write(&file, &text).unwrap();
            let answer = super::search_in_path(
                1,
                &std::sync::atomic::AtomicU64::new(1),
                [file.clone()].into_iter(),
                "needle",
                true,
                false,
                false,
            );
            let Ok(lapce_rpc::proxy::ProxyResponse::GlobalSearchResponse {
                matches,
            }) = answer
            else {
                panic!("no answer");
            };
            let found = &matches[&file][0];
            assert_eq!(
                found.line_content.get(found.start..found.end),
                Some("needle"),
                "{found:?}"
            );
        }
    }

    #[test]
    fn a_search_of_the_files_ends_with_any_pattern() {
        let long = format!("{}é{}", "中".repeat(90), "文".repeat(90));
        let text = format!("a café b\ncafés\nx中文\n\nfoo\n{long}\nend");
        for whole in [false, true] {
            for pattern in [
                "x*",
                "a|",
                "|a",
                "foo$",
                "^",
                "$",
                "^$",
                "é$",
                "[^a]",
                "\\b",
                "\\s",
                "é",
                "\\W",
                "(?m)$",
                "中*",
                "\\n",
                "(?s).",
                "(?-u:.)",
                "(?-u:\\xc3)",
            ] {
                found_in(&text, pattern, whole, true);
            }
        }
        let found =
            |pattern, whole, is_regex| found_in(&text, pattern, whole, is_regex);
        assert_eq!(found("café", true, false), [(1, "café".to_string())]);
        assert_eq!(found("foo$", false, true), [(5, "foo".to_string())]);
        assert_eq!(found("é", false, false).len(), 3);
    }

    #[test]
    fn a_line_of_a_file_is_searched_without_its_break() {
        for text in ["foo\na foo\n", "foo\r\na foo\r\n"] {
            let found = |pattern| found_in(text, pattern, false, true);
            let both = [1, 2].map(|line| (line, "foo".to_string()));
            assert_eq!(found("foo$"), both, "{text:?}");
            assert_eq!(found("\\s"), [(2, " ".to_string())], "{text:?}");
            assert_eq!(found("[^ao]$"), [], "{text:?}");
        }
    }

    #[test]
    fn a_search_of_the_files_finds_what_each_line_alone_has() {
        let lines = ["", "foo", "a foo;", "\tb ", " ", "café {", "}", "foo"];
        for (end, last) in [("\n", ""), ("\n", "\n"), ("\r\n", ""), ("\r\n", "\r\n")]
        {
            let text = lines.join(end) + last;
            for pattern in [
                "foo",
                "foo$",
                "^foo",
                "^foo$",
                "^$",
                "^",
                "$",
                "x*",
                ";$",
                "\\s",
                "\\s$",
                "^\\s*$",
                "\\s+",
                "\\S$",
                "[^a]$",
                "[^o]",
                "\\W$",
                "\\{\\s*$",
                ".",
                "(?s).$",
                "\\bfoo\\b",
                "\\Bo",
                "\\x{e9}",
                "o|$",
            ] {
                let regex = regex::Regex::new(pattern).unwrap();
                let expected: Vec<_> = (1..)
                    .zip(lines)
                    .filter_map(|(n, line)| {
                        Some((n, regex.find(line)?.as_str().to_string()))
                    })
                    .collect();
                let found = found_in(&text, pattern, false, true);
                assert_eq!(found, expected, "{pattern:?} in {text:?}");
            }
        }
    }

    #[test]
    fn the_program_in_a_terminal_has_the_branch_of_its_folder() {
        let folder = tempfile::tempdir().unwrap();
        let below = folder.path().join("a/b");
        fs::create_dir_all(&below).unwrap();
        let of = |folder: Option<&Path>| {
            let program = TerminalProgram {
                process: 1,
                started: 1,
                name: "agent".into(),
                kind: ProgramKind::TakesText,
                folder: folder.map(Path::to_path_buf),
                branch: None,
            };
            match with_branch(InFront::Program(program)) {
                InFront::Program(program) => program.branch,
                InFront::NotKnown => panic!("the program is lost"),
            }
        };
        assert_eq!(of(None), None);
        assert_eq!(of(Some(&below)), None, "without a repository");

        let repo = git2::Repository::init(folder.path()).unwrap();
        repo.set_head("refs/heads/fix/one").unwrap();
        let branch = Some("fix/one".to_string());
        assert_eq!(of(Some(&below)), branch, "without a commit");

        let signature =
            git2::Signature::now("Test", "test@example.invalid").unwrap();
        let tree = repo.index().unwrap().write_tree().unwrap();
        let tree = repo.find_tree(tree).unwrap();
        let commit = repo
            .commit(Some("HEAD"), &signature, &signature, "One", &tree, &[])
            .unwrap();
        assert_eq!(of(Some(&below)), branch, "with a commit");

        repo.set_head_detached(commit).unwrap();
        assert_eq!(of(Some(&below)), None, "with a commit checked out");
        assert_eq!(of(Some(&folder.path().join("gone"))), None);
    }

    #[test]
    fn a_terminal_that_is_not_there_has_no_program_and_takes_no_paste() {
        let proxy = proxy();
        let term_id = TermId::next();
        let ask = |request| answer(&proxy, request).expect("an answer").unwrap();
        assert!(matches!(
            ask(ProxyRequest::TerminalInFront { term_id }),
            ProxyResponse::TerminalInFront {
                in_front: InFront::NotKnown
            }
        ));
        let program = TerminalProgram {
            process: 1,
            started: 1,
            name: "agent".into(),
            kind: ProgramKind::TakesText,
            folder: None,
            branch: None,
        };
        let text = "a".to_string();
        assert!(matches!(
            ask(ProxyRequest::TerminalPaste {
                term_id,
                program,
                text
            }),
            ProxyResponse::TerminalPaste {
                answer: PasteAnswer::NotWritten(InFront::NotKnown)
            }
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_terminal_tells_its_program_and_takes_a_paste_for_that_alone() {
        let folder = tempfile::tempdir().unwrap();
        let repo = git2::Repository::init(folder.path()).unwrap();
        repo.set_head("refs/heads/one").unwrap();
        let proxy = proxy();
        let term_id = TermId::next();
        let script = "stty -icanon; touch ready; exec head -c 13 > got";
        proxy.new_terminal(
            term_id,
            lapce_rpc::terminal::TerminalProfile {
                name: "test".into(),
                command: Some("/bin/sh".into()),
                arguments: Some(vec!["-c".into(), script.into()]),
                workdir: Some(Url::from_file_path(folder.path()).unwrap()),
                environment: None,
            },
        );
        let ask = |request| answer(&proxy, request).expect("an answer");
        let mut head = None;
        for _ in 0..1000 {
            let answer = ask(ProxyRequest::TerminalInFront { term_id });
            if let Ok(ProxyResponse::TerminalInFront {
                in_front: InFront::Program(program),
            }) = answer
                && program.name == "head"
            {
                head = Some(program);
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let head = head.expect("the program comes");
        assert_eq!(head.branch.as_deref(), Some("one"));

        let paste = |program: &TerminalProgram, text: &str| {
            ask(ProxyRequest::TerminalPaste {
                term_id,
                program: program.clone(),
                text: text.into(),
            })
        };
        assert!(paste(&head, "a\n").is_err(), "a text with a line break");
        let other = TerminalProgram {
            name: "tail".into(),
            ..head.clone()
        };
        match paste(&other, "a") {
            Ok(ProxyResponse::TerminalPaste {
                answer: PasteAnswer::NotWritten(InFront::Program(program)),
            }) => assert_eq!(program, head),
            answer => panic!("a paste for another program: {answer:?}"),
        }
        assert!(matches!(
            paste(&head, "a"),
            Ok(ProxyResponse::TerminalPaste {
                answer: PasteAnswer::Written
            })
        ));
        let got = folder.path().join("got");
        for _ in 0..1000 {
            if fs::read(&got).unwrap().len() == 13 {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(fs::read(&got).unwrap(), b"\x1b[200~a\x1b[201~");
    }
}
