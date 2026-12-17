use floem::reactive::{RwSignal, Scope, SignalGet, SignalUpdate};

/// A signal listener that receives 'events' from the outside and runs the callback.  
/// This is implemented using effects and normal rw signals. This should be used when it doesn't  
/// make sense to think of it as 'storing' a value, like an `RwSignal` would typically be used for.
///  
/// Copied/Cloned listeners refer to the same listener.
#[derive(Debug)]
pub struct Listener<T: 'static> {
    cx: Scope,
    val: RwSignal<Option<T>>,
}

impl<T: Clone + 'static> Listener<T> {
    pub fn new(cx: Scope, on_val: impl Fn(T) + 'static) -> Listener<T> {
        let val = cx.create_rw_signal(None);

        let listener = Listener { val, cx };
        listener.listen(on_val);

        listener
    }

    /// Construct a listener when you can't yet give it a callback.  
    /// Call `listen` to set a callback.
    pub fn new_empty(cx: Scope) -> Listener<T> {
        let val = cx.create_rw_signal(None);
        Listener { val, cx }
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
        let val = self.val;

        cx.create_effect(move |_| {
            // TODO(minor): Signals could have a `take` method to avoid cloning.
            if let Some(cmd) = val.get() {
                on_val(cmd);
            }
        });
    }

    /// Send a value to the listener.
    pub fn send(&self, v: T) {
        self.val.set(Some(v));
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
    fn values_sent_in_one_batch_reach_every_handler_in_order_after_it_ends() {
        let (listener, first, second) = two_handlers();
        Effect::batch(|| {
            for v in 0..150 {
                listener.send(v);
            }
            assert!(first.borrow().is_empty(), "ran inside the batch");
        });
        let all: Vec<u32> = (0..150).collect();
        assert_eq!(*first.borrow(), all, "first handler");
        assert_eq!(*second.borrow(), all, "second handler");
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
