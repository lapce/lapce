use std::{
    collections::HashMap,
    path::PathBuf,
    process::Command,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU64, Ordering},
        mpsc::Sender,
    },
};

use floem::{
    reactive::Scope,
    receiver_signal::ChannelSignal,
    settle::{PendingGuard, PendingWork},
};
use lapce_proxy::dispatch::Dispatcher;
use lapce_rpc::{
    core::{CoreHandler, CoreNotification, CoreRpcHandler},
    plugin::VoltID,
    proxy::{PendingHook, ProxyRpcHandler, ProxyStatus},
    terminal::TermId,
};
use tracing::error;

use self::{remote::start_remote, ssh::SshRemote};
use crate::{
    terminal::event::TermEvent,
    workspace::{LapceWorkspace, LapceWorkspaceType},
};

mod remote;
mod ssh;
#[cfg(windows)]
mod wsl;

pub struct Proxy {
    pub tx: Sender<Notice>,
    pub term_tx: Sender<(TermId, TermEvent)>,
    /// Makes the token each notification holds until the UI has applied it.
    pub pending: PendingHook,
}

/// A notification from the proxy, pending until [`Notice::applied`] or until every copy of it
/// is dropped, such as when a newer one replaces it.
#[derive(Clone)]
pub struct Notice {
    pub rpc: CoreNotification,
    token: Arc<Mutex<Option<Box<dyn std::any::Any + Send>>>>,
}

impl Notice {
    /// Marks the notification as applied.
    pub fn applied(&self) {
        if let Ok(mut token) = self.token.lock() {
            token.take();
        }
    }
}

#[derive(Clone)]
pub struct ProxyData {
    pub proxy_rpc: ProxyRpcHandler,
    pub core_rpc: CoreRpcHandler,
    pub notification: ChannelSignal<Option<Notice>, std::sync::mpsc::RecvError>,
}

impl ProxyData {
    pub fn shutdown(&self) {
        self.proxy_rpc.shutdown();
        self.core_rpc.shutdown();
    }
}

/// Marks work as pending for a settle of this thread while its token lives, and no longer than
/// `cx`: nothing applies what comes after.
fn pending_in(cx: Scope) -> PendingHook {
    type Guards = Mutex<HashMap<u64, PendingGuard>>;

    struct Token {
        id: u64,
        guards: Weak<Guards>,
    }

    impl Drop for Token {
        fn drop(&mut self) {
            if let Some(guards) = self.guards.upgrade() {
                guards.lock().unwrap().remove(&self.id);
            }
        }
    }

    let held: Arc<Guards> = Arc::default();
    let guards = Arc::downgrade(&held);
    // Dropped with the scope.
    cx.create_rw_signal(held);
    let work = PendingWork::current();
    let next = AtomicU64::new(0);
    Arc::new(move |label| {
        let id = next.fetch_add(1, Ordering::Relaxed);
        if let Some(guards) = guards.upgrade() {
            guards.lock().unwrap().insert(id, work.guard(label));
        }
        let guards = guards.clone();
        Box::new(Token { id, guards })
    })
}

/// Starts the proxy of a window tab whose scope is `cx`.
pub fn new_proxy(
    cx: Scope,
    workspace: Arc<LapceWorkspace>,
    disabled_volts: Vec<VoltID>,
    extra_plugin_paths: Vec<PathBuf>,
    plugin_configurations: HashMap<String, HashMap<String, serde_json::Value>>,
    term_tx: Sender<(TermId, TermEvent)>,
) -> ProxyData {
    let proxy_rpc = ProxyRpcHandler::new();
    let core_rpc = CoreRpcHandler::new();
    // A settle waits for each request until its response handler has run, and for each
    // notification until it has been applied.
    let pending = pending_in(cx);
    proxy_rpc.set_pending_hook(pending.clone());

    {
        let core_rpc = core_rpc.clone();
        let proxy_rpc = proxy_rpc.clone();
        std::thread::Builder::new()
            .name("ProxyRpcHandler".to_owned())
            .spawn(move || {
                core_rpc.notification(CoreNotification::ProxyStatus {
                    status: ProxyStatus::Connecting,
                });
                proxy_rpc.initialize(
                    workspace.path.clone(),
                    disabled_volts,
                    extra_plugin_paths,
                    plugin_configurations,
                    1,
                    1,
                );

                match &workspace.kind {
                    LapceWorkspaceType::Local => {
                        let core_rpc = core_rpc.clone();
                        let proxy_rpc = proxy_rpc.clone();
                        let mut dispatcher = Dispatcher::new(core_rpc, proxy_rpc);
                        let proxy_rpc = dispatcher.proxy_rpc.clone();
                        proxy_rpc.mainloop(&mut dispatcher);
                    }
                    LapceWorkspaceType::RemoteSSH(remote) => {
                        if let Err(e) = start_remote(
                            SshRemote {
                                ssh: remote.clone(),
                            },
                            core_rpc.clone(),
                            proxy_rpc.clone(),
                        ) {
                            error!("Failed to start SSH remote: {e}");
                        }
                    }
                    #[cfg(windows)]
                    LapceWorkspaceType::RemoteWSL(remote) => {
                        if let Err(e) = start_remote(
                            wsl::WslRemote {
                                wsl: remote.clone(),
                            },
                            core_rpc.clone(),
                            proxy_rpc.clone(),
                        ) {
                            error!("Failed to start SSH remote: {e}");
                        }
                    }
                }
                core_rpc.notification(CoreNotification::ProxyStatus {
                    status: ProxyStatus::Disconnected,
                });
            })
            .unwrap();
    }

    let (tx, rx) = std::sync::mpsc::channel();
    {
        let core_rpc = core_rpc.clone();
        std::thread::Builder::new()
            .name("CoreRpcHandler".to_owned())
            .spawn(move || {
                let mut proxy = Proxy {
                    tx,
                    term_tx,
                    pending,
                };
                core_rpc.mainloop(&mut proxy);
                core_rpc.notification(CoreNotification::ProxyStatus {
                    status: ProxyStatus::Disconnected,
                });
            })
            .unwrap()
    };

    let notification = ChannelSignal::new(rx);

    ProxyData {
        proxy_rpc,
        core_rpc,
        notification,
    }
}

impl CoreHandler for Proxy {
    fn handle_notification(&mut self, rpc: lapce_rpc::core::CoreNotification) {
        if let CoreNotification::UpdateTerminal { term_id, content } = &rpc {
            let token = (self.pending)("terminal output".to_string());
            if let Err(err) = self
                .term_tx
                .send((*term_id, TermEvent::UpdateContent(content.to_vec(), token)))
            {
                tracing::error!("{:?}", err);
            }
            return;
        }
        let notice = Notice {
            rpc,
            token: Arc::new(Mutex::new(Some((self.pending)(
                "proxy notification".to_string(),
            )))),
        };
        if let Err(err) = self.tx.send(notice) {
            tracing::error!("{:?}", err);
        }
    }

    fn handle_request(
        &mut self,
        _id: lapce_rpc::RequestId,
        _rpc: lapce_rpc::core::CoreRequest,
    ) {
    }
}

pub fn new_command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(target_os = "windows")]
    use std::os::windows::process::CommandExt;
    #[cfg(target_os = "windows")]
    cmd.creation_flags(0x08000000);
    cmd
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        time::Duration,
    };

    use floem::{
        headless::{HeadlessHarness, TestRoot},
        reactive::Scope,
        views::Empty,
    };
    use lapce_rpc::{
        core::{CoreHandler, CoreNotification},
        proxy::ProxyStatus,
        terminal::TermId,
    };

    use super::{Proxy, pending_in};

    struct Token(Arc<AtomicUsize>);

    impl Drop for Token {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn what_a_proxy_has_pending_is_over_with_its_scope() {
        let mut harness = HeadlessHarness::new(TestRoot::new(), Empty::new());
        let mut settles = || harness.settle_within(Duration::ZERO).is_ok();
        let cx = Scope::new();
        let pending = pending_in(cx);
        let before = pending("before".to_string());
        drop(pending("done".to_string()));
        assert!(!settles(), "a token is there");
        cx.dispose();
        let after = pending("after".to_string());
        assert!(settles());
        drop((before, after));
    }

    #[test]
    fn a_notification_is_pending_until_applied_or_dropped() {
        let live = Arc::new(AtomicUsize::new(0));
        let made = live.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let (term_tx, _term_rx) = std::sync::mpsc::channel();
        let mut proxy = Proxy {
            tx,
            term_tx,
            pending: Arc::new(move |_label| {
                made.fetch_add(1, Ordering::SeqCst);
                Box::new(Token(made.clone()))
            }),
        };
        let status = || CoreNotification::ProxyStatus {
            status: ProxyStatus::Connected,
        };
        proxy.handle_notification(status());
        proxy.handle_notification(status());
        let received = live.load(Ordering::SeqCst);
        let applied = rx.recv().unwrap();
        let copy = applied.clone();
        applied.applied();
        let after_applied = live.load(Ordering::SeqCst);
        drop(rx.recv().unwrap());
        assert_eq!(
            (received, after_applied, live.load(Ordering::SeqCst)),
            (2, 1, 0),
            "pending notifications (both received, one applied, the other dropped)"
        );
        drop(copy);
    }

    #[test]
    fn terminal_output_is_pending_while_its_event_lives() {
        let live = Arc::new(AtomicUsize::new(0));
        let made = live.clone();
        let (tx, _rx) = std::sync::mpsc::channel();
        let (term_tx, term_rx) = std::sync::mpsc::channel();
        let mut proxy = Proxy {
            tx,
            term_tx,
            pending: Arc::new(move |_label| {
                made.fetch_add(1, Ordering::SeqCst);
                Box::new(Token(made.clone()))
            }),
        };
        proxy.handle_notification(CoreNotification::UpdateTerminal {
            term_id: TermId::next(),
            content: b"a".to_vec(),
        });
        let sent = live.load(Ordering::SeqCst);
        drop(term_rx.recv().unwrap());
        assert_eq!(
            (sent, live.load(Ordering::SeqCst)),
            (1, 0),
            "pending output (sent to the update loop, dropped there)"
        );
    }
}
