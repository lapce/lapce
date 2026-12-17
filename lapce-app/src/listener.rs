use std::{
    cell::RefCell,
    collections::VecDeque,
    rc::{Rc, Weak},
};

use floem::reactive::{Effect, RwSignal, Scope, SignalGet, Trigger};

/// A listener that receives 'events' from the outside and runs its handlers on each.
///
/// Every value sent reaches every handler that exists when it is sent, once and in send order,
/// including values sent in one `Effect::batch` or one effect run. Handlers run in an effect:
/// inside a run, after it ends; inside a batch and outside any run, `send` flushes, so they run
/// before it returns, along with the other effects queued so far; outside both, before `send`
/// returns. A handler added later runs once with the last value sent before it, then gets every
/// later value.
///
/// A plain signal holding the last value is not a listener: sends that share a batch or a run
/// reach its readers as the last one alone.
///
/// Copied/Cloned listeners refer to the same listener.
#[derive(Debug)]
pub struct Listener<T: 'static> {
    cx: Scope,
    state: RwSignal<Rc<RefCell<State<T>>>>,
    sent: Trigger,
}

#[derive(Debug)]
struct State<T> {
    /// Values not yet run by every live handler, and always the last one sent, by send number.
    values: VecDeque<(u64, T)>,
    next: u64,
    /// For each handler, whether it is alive and the send number it runs next.
    handlers: Vec<(Weak<()>, Rc<RefCell<u64>>)>,
}

impl<T> State<T> {
    /// Drops the values every live handler has run, keeping the last one sent.
    fn prune(&mut self) {
        self.handlers.retain(|(alive, _)| alive.strong_count() > 0);
        let run_by_all = self
            .handlers
            .iter()
            .map(|(_, next)| *next.borrow())
            .min()
            .unwrap_or(u64::MAX);
        while self.values.len() > 1
            && self.values.front().is_some_and(|(n, _)| *n < run_by_all)
        {
            self.values.pop_front();
        }
    }
}

impl<T: Clone + 'static> Listener<T> {
    pub fn new(cx: Scope, on_val: impl Fn(T) + 'static) -> Listener<T> {
        let listener = Self::new_empty(cx);
        listener.listen(on_val);
        listener
    }

    /// Construct a listener when you can't yet give it a callback.
    /// Call `listen` to set a callback.
    pub fn new_empty(cx: Scope) -> Listener<T> {
        let state = cx.create_rw_signal(Rc::new(RefCell::new(State {
            values: VecDeque::new(),
            next: 0,
            handlers: Vec::new(),
        })));
        Listener {
            cx,
            state,
            sent: cx.create_trigger(),
        }
    }

    pub fn scope(&self) -> Scope {
        self.cx
    }

    /// Listen for values sent to this listener.
    pub fn listen(self, on_val: impl Fn(T) + 'static) {
        self.listen_with(self.cx, on_val)
    }

    /// Listen for values sent to this listener.
    /// Allows creating the effect with a custom scope, letting it be disposed of.
    pub fn listen_with(self, cx: Scope, on_val: impl Fn(T) + 'static) {
        let state = self.state.get_untracked();
        let alive = Rc::new(());
        let next = {
            let mut state = state.borrow_mut();
            let next = Rc::new(RefCell::new(
                state.values.back().map_or(state.next, |(n, _)| *n),
            ));
            state.handlers.push((Rc::downgrade(&alive), next.clone()));
            next
        };
        let sent = self.sent;
        // Gone once `cx` is disposed, which a handler can do while it runs.
        let in_scope = cx.create_rw_signal(());
        cx.create_effect(move |_| {
            let _alive = &alive;
            sent.track();
            loop {
                if in_scope.try_get_untracked().is_none() {
                    break;
                }
                let value = {
                    let state = state.borrow();
                    let at = *next.borrow();
                    let front = state.values.front().map_or(at, |(n, _)| *n);
                    state
                        .values
                        .get(at.saturating_sub(front) as usize)
                        .map(|(n, v)| (*n, v.clone()))
                };
                let Some((n, value)) = value else { break };
                *next.borrow_mut() = n + 1;
                on_val(value);
            }
            state.borrow_mut().prune();
        });
    }

    /// Send a value to the listener.
    pub fn send(&self, v: T) {
        let Some(state) = self.state.try_get_untracked() else {
            return;
        };
        {
            let mut state = state.borrow_mut();
            let n = state.next;
            state.next += 1;
            state.values.push_back((n, v));
            state.prune();
        }
        self.sent.notify();
        Effect::flush();
    }
}

impl<T: 'static> Copy for Listener<T> {}

impl<T: 'static> Clone for Listener<T> {
    fn clone(&self) -> Self {
        *self
    }
}

#[cfg(test)]
mod tests {
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    use floem::reactive::{Effect, RwSignal, Scope, SignalGet, SignalUpdate};

    use super::Listener;

    type Log = Rc<RefCell<Vec<u32>>>;

    /// A listener with two handlers, each logging what it gets.
    fn two_handlers() -> (Listener<u32>, Log, Log) {
        let (first, second) = (Log::default(), Log::default());
        let listener = Listener::new(Scope::new(), {
            let first = first.clone();
            move |v| first.borrow_mut().push(v)
        });
        listener.listen({
            let second = second.clone();
            move |v| second.borrow_mut().push(v)
        });
        (listener, first, second)
    }

    #[test]
    fn values_sent_in_one_effect_run_reach_every_handler_in_order() {
        let (listener, first, second) = two_handlers();
        let go = RwSignal::new(false);
        Effect::new(move |_| {
            if go.get() {
                for v in 1..=3 {
                    listener.send(v);
                }
            }
        });
        go.set(true);
        assert_eq!(*first.borrow(), [1, 2, 3], "first handler");
        assert_eq!(*second.borrow(), [1, 2, 3], "second handler");
    }

    #[test]
    fn values_sent_in_one_batch_reach_every_handler_in_order() {
        let (listener, first, second) = two_handlers();
        Effect::batch(|| {
            for v in 0..150 {
                listener.send(v);
            }
        });
        let all: Vec<u32> = (0..150).collect();
        assert_eq!(*first.borrow(), all, "first handler");
        assert_eq!(*second.borrow(), all, "second handler");
    }

    #[test]
    fn a_value_sent_in_a_batch_reaches_every_handler_before_send_returns() {
        let (listener, first, second) = two_handlers();
        Effect::batch(|| {
            for v in 1..=3 {
                listener.send(v);
                assert_eq!(first.borrow().last(), Some(&v), "first handler");
                assert_eq!(second.borrow().last(), Some(&v), "second handler");
            }
        });
        assert_eq!(*first.borrow(), [1, 2, 3]);
        assert_eq!(*second.borrow(), [1, 2, 3]);
    }

    #[test]
    fn in_a_batch_a_write_after_a_send_lands_after_the_handlers_write() {
        let focus = RwSignal::new("none");
        let listener =
            Listener::new(Scope::new(), move |_: u32| focus.set("handler"));
        Effect::batch(|| {
            listener.send(1);
            focus.set("callback");
        });
        assert_eq!(focus.get_untracked(), "callback");
    }

    #[test]
    fn a_value_sent_outside_a_batch_reaches_every_handler_before_send_returns() {
        let (listener, first, second) = two_handlers();
        for v in 1..=3 {
            listener.send(v);
            assert_eq!(first.borrow().last(), Some(&v), "first handler");
            assert_eq!(second.borrow().last(), Some(&v), "second handler");
        }
        assert_eq!(*first.borrow(), [1, 2, 3]);
        assert_eq!(*second.borrow(), [1, 2, 3]);
    }

    #[test]
    fn a_value_sent_from_a_handler_reaches_it_after_the_current_one() {
        let got = Log::default();
        let listener = Listener::new_empty(Scope::new());
        listener.listen({
            let got = got.clone();
            move |v: u32| {
                got.borrow_mut().push(v);
                if v == 1 {
                    listener.send(2);
                }
            }
        });
        listener.send(1);
        assert_eq!(*got.borrow(), [1, 2]);
    }

    #[test]
    fn a_send_after_the_listeners_scope_is_disposed_does_nothing() {
        let cx = Scope::new();
        let got = Log::default();
        let listener = Listener::new(cx, {
            let got = got.clone();
            move |v| got.borrow_mut().push(v)
        });
        listener.send(1);
        cx.dispose();
        listener.send(2);
        assert_eq!(*got.borrow(), [1]);
    }

    #[test]
    fn a_handler_added_later_runs_once_with_the_last_value_then_gets_the_next() {
        let listener = Listener::new_empty(Scope::new());
        listener.send(1);
        listener.send(2);
        let got = Log::default();
        listener.listen({
            let got = got.clone();
            move |v| got.borrow_mut().push(v)
        });
        assert_eq!(*got.borrow(), [2], "added after two sends");
        listener.send(3);
        assert_eq!(*got.borrow(), [2, 3]);
    }

    #[test]
    fn a_handler_added_while_another_has_values_queued_starts_at_the_last_one_sent()
    {
        let first = Log::default();
        let listener = Listener::new(Scope::new(), {
            let first = first.clone();
            move |v| first.borrow_mut().push(v)
        });
        let second = Log::default();
        Effect::batch(|| {
            listener.send(1);
            listener.send(2);
            listener.listen({
                let second = second.clone();
                move |v| second.borrow_mut().push(v)
            });
            listener.send(3);
        });
        assert_eq!(*first.borrow(), [1, 2, 3], "first handler");
        assert_eq!(*second.borrow(), [2, 3], "second handler");
    }

    #[test]
    fn a_handler_runs_once_per_value_whatever_signals_it_reads() {
        let other = RwSignal::new(0);
        let got = Rc::new(RefCell::new(Vec::new()));
        let listener = Listener::new(Scope::new(), {
            let got = got.clone();
            move |v: u32| got.borrow_mut().push((v, other.get()))
        });
        listener.send(1);
        other.set(5);
        other.set(6);
        assert_eq!(*got.borrow(), [(1, 0)]);
    }

    #[test]
    fn a_handler_that_disposes_its_scope_runs_none_of_the_values_queued_behind() {
        let listener = Listener::new_empty(Scope::new());
        let handler_scope = Scope::new();
        let got = Log::default();
        listener.listen_with(handler_scope, {
            let got = got.clone();
            move |v: u32| {
                got.borrow_mut().push(v);
                if v == 1 {
                    handler_scope.dispose();
                }
            }
        });
        Effect::batch(|| {
            listener.send(1);
            listener.send(2);
        });
        listener.send(3);
        assert_eq!(*got.borrow(), [1]);
    }

    /// A value that counts how many copies of it are alive.
    struct Live(Rc<Cell<i32>>);

    impl Live {
        fn new(count: &Rc<Cell<i32>>) -> Live {
            count.set(count.get() + 1);
            Live(count.clone())
        }
    }

    impl Clone for Live {
        fn clone(&self) -> Live {
            Live::new(&self.0)
        }
    }

    impl Drop for Live {
        fn drop(&mut self) {
            self.0.set(self.0.get() - 1);
        }
    }

    #[test]
    fn after_a_batch_its_live_handler_has_run_the_listener_holds_one_value() {
        let listener = Listener::new(Scope::new(), |_: Live| {});
        let live = Rc::new(Cell::new(0));
        Effect::batch(|| {
            for _ in 0..1000 {
                listener.send(Live::new(&live));
            }
        });
        assert_eq!(live.get(), 1);
    }

    /// A value that counts its drops.
    #[derive(Clone)]
    struct Counted(Rc<Cell<u32>>);

    impl Drop for Counted {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    #[test]
    fn with_no_handler_only_the_last_value_is_kept() {
        let listener = Listener::new_empty(Scope::new());
        let drops = Rc::new(Cell::new(0));
        for _ in 0..1000 {
            listener.send(Counted(drops.clone()));
        }
        assert_eq!(drops.get(), 999);
    }

    #[test]
    fn once_a_handlers_scope_is_disposed_it_runs_nothing_and_only_the_last_value_is_kept()
     {
        let listener = Listener::new_empty(Scope::new());
        let handler_scope = Scope::new();
        let runs = Rc::new(Cell::new(0));
        listener.listen_with(handler_scope, {
            let runs = runs.clone();
            move |_: Counted| runs.set(runs.get() + 1)
        });
        handler_scope.dispose();
        let drops = Rc::new(Cell::new(0));
        for _ in 0..1000 {
            listener.send(Counted(drops.clone()));
        }
        assert_eq!(runs.get(), 0, "a disposed handler runs nothing");
        assert_eq!(drops.get(), 999);
    }

    #[test]
    fn a_handler_whose_scope_is_disposed_stops_holding_values_for_the_others() {
        let listener = Listener::new_empty(Scope::new());
        let handler_scope = Scope::new();
        listener.listen_with(handler_scope, |_: Counted| {});
        let drops = Rc::new(Cell::new(0));
        let go = RwSignal::new(false);
        Effect::new({
            let drops = drops.clone();
            move |_| {
                if go.get() {
                    for _ in 0..10 {
                        listener.send(Counted(drops.clone()));
                    }
                    handler_scope.dispose();
                }
            }
        });
        go.set(true);
        listener.send(Counted(Rc::new(Cell::new(0))));
        assert_eq!(
            drops.get(),
            10,
            "the values the disposed handler never ran are dropped"
        );
    }
}
