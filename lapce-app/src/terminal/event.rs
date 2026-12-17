use std::{
    any::Any,
    collections::HashMap,
    sync::{
        Arc,
        mpsc::{Receiver, Sender},
    },
    time::Instant,
};

use lapce_rpc::terminal::TermId;
use parking_lot::{Mutex, RwLock};

use super::raw::RawTerminal;

/// Marks work as pending while it lives, from the proxy's pending hook.
pub type PendingToken = Box<dyn Any + Send>;

/// The notifications for terminals to send back to main thread
pub enum TermNotification {
    SetTitle { term_id: TermId, title: String },
    RequestPaint(Unpainted),
}

/// Terminal output applied and not yet painted, pending until [`Unpainted::painted`] or until
/// it is dropped.
#[derive(Default)]
pub struct Unpainted(Mutex<Vec<PendingToken>>);

impl Unpainted {
    /// Marks the output as painted.
    pub fn painted(&self) {
        self.0.lock().clear();
    }
}

pub enum TermEvent {
    NewTerminal(Arc<RwLock<RawTerminal>>),
    UpdateContent(Vec<u8>, PendingToken),
    CloseTerminal,
}

pub fn terminal_update_process(
    receiver: Receiver<(TermId, TermEvent)>,
    term_notification_tx: Sender<TermNotification>,
) {
    let mut terminals = HashMap::new();
    let mut last_redraw = Instant::now();
    let mut last_event = None;
    let mut unpainted = Vec::new();
    let request_paint = |unpainted: &mut Vec<PendingToken>| {
        let tokens = Unpainted(Mutex::new(std::mem::take(unpainted)));
        if let Err(err) =
            term_notification_tx.send(TermNotification::RequestPaint(tokens))
        {
            tracing::error!("{:?}", err);
        }
    };
    loop {
        let (term_id, event) = if let Some((term_id, event)) = last_event.take() {
            (term_id, event)
        } else {
            // Output applied in a burst that ended without a paint, as when its terminal closed.
            if !unpainted.is_empty() {
                last_redraw = Instant::now();
                request_paint(&mut unpainted);
            }
            match receiver.recv() {
                Ok((term_id, event)) => (term_id, event),
                Err(_) => return,
            }
        };
        match event {
            TermEvent::CloseTerminal => {
                terminals.remove(&term_id);
            }
            TermEvent::NewTerminal(raw) => {
                terminals.insert(term_id, raw);
            }
            TermEvent::UpdateContent(content, token) => {
                if let Some(raw) = terminals.get(&term_id) {
                    {
                        raw.write().update_content(content);
                    }
                    unpainted.push(token);
                    last_event = receiver.try_recv().ok();
                    if last_event.is_none() || last_redraw.elapsed().as_millis() > 10
                    {
                        last_redraw = Instant::now();
                        request_paint(&mut unpainted);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc::{Sender, channel},
    };

    use lapce_rpc::{proxy::ProxyRpcHandler, terminal::TermId};
    use parking_lot::RwLock;

    use super::{
        PendingToken, TermEvent, TermNotification, terminal_update_process,
    };
    use crate::terminal::raw::RawTerminal;

    struct Token(Arc<AtomicUsize>);

    impl Drop for Token {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Makes tokens and counts the live ones.
    #[derive(Default)]
    struct Tokens(Arc<AtomicUsize>);

    impl Tokens {
        fn make(&self) -> PendingToken {
            self.0.fetch_add(1, Ordering::SeqCst);
            Box::new(Token(self.0.clone()))
        }

        fn live(&self) -> usize {
            self.0.load(Ordering::SeqCst)
        }
    }

    /// Runs the update loop over `events`, all queued before it starts, and returns the
    /// notifications it sent.
    fn run(
        events: impl FnOnce(&Sender<TermNotification>) -> Vec<(TermId, TermEvent)>,
    ) -> Vec<TermNotification> {
        let (tx, rx) = channel();
        let (notify, notified) = channel();
        for event in events(&notify) {
            tx.send(event).unwrap();
        }
        drop(tx);
        terminal_update_process(rx, notify);
        notified.try_iter().collect()
    }

    fn new_terminal(id: TermId, notify: &Sender<TermNotification>) -> TermEvent {
        TermEvent::NewTerminal(Arc::new(RwLock::new(RawTerminal::new(
            id,
            ProxyRpcHandler::new(),
            notify.clone(),
        ))))
    }

    fn paint_all(notifications: &[TermNotification]) {
        for notification in notifications {
            if let TermNotification::RequestPaint(unpainted) = notification {
                unpainted.painted();
            }
        }
    }

    #[test]
    fn output_is_pending_until_its_paint_has_been_requested() {
        let tokens = Tokens::default();
        let id = TermId::next();
        let notifications = run(|notify| {
            vec![
                (id, new_terminal(id, notify)),
                (id, TermEvent::UpdateContent(b"a".to_vec(), tokens.make())),
            ]
        });
        let before_paint = tokens.live();
        paint_all(&notifications);
        assert_eq!(
            (before_paint, tokens.live()),
            (1, 0),
            "pending output (once the loop has applied it, once the UI has painted)"
        );
    }

    #[test]
    fn a_burst_of_output_before_its_terminal_closes_stays_pending_until_painted() {
        let tokens = Tokens::default();
        let id = TermId::next();
        let notifications = run(|notify| {
            vec![
                (id, new_terminal(id, notify)),
                (id, TermEvent::UpdateContent(b"a".to_vec(), tokens.make())),
                (id, TermEvent::UpdateContent(b"b".to_vec(), tokens.make())),
                (id, TermEvent::UpdateContent(b"c".to_vec(), tokens.make())),
                (id, TermEvent::CloseTerminal),
            ]
        });
        let before_paint = tokens.live();
        paint_all(&notifications);
        assert_eq!(
            (before_paint, tokens.live()),
            (3, 0),
            "pending output (once the loop has applied it, once the UI has painted)"
        );
    }

    #[test]
    fn output_for_a_terminal_that_is_not_open_is_not_pending() {
        let tokens = Tokens::default();
        let notifications = run(|_| {
            vec![(
                TermId::next(),
                TermEvent::UpdateContent(b"a".to_vec(), tokens.make()),
            )]
        });
        assert_eq!(tokens.live(), 0, "pending output");
        assert!(notifications.is_empty(), "notifications sent");
    }
}
