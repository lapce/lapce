use std::hash::Hash;

use floem::{IntoView, ParentView, views::Stack};

pub fn keyed_stack<IF, I, T, KF, K, VF, V>(
    each_fn: IF,
    key_fn: KF,
    view_fn: VF,
) -> Stack
where
    IF: Fn() -> I + 'static,
    I: IntoIterator<Item = T>,
    KF: Fn(&T) -> K + 'static,
    K: Eq + Hash + 'static,
    VF: Fn(T) -> V + 'static,
    V: IntoView + 'static,
    T: 'static,
{
    Stack::new().keyed_children(each_fn, key_fn, view_fn)
}
