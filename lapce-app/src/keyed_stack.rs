use std::hash::Hash;

use floem::{IntoView, views::DynStack};

// floem's `keyed_children` builds inside its effect and disposes scopes before views; switch here once it matches `dyn_stack`.
#[allow(deprecated)]
pub fn keyed_stack<IF, I, T, KF, K, VF, V>(
    each_fn: IF,
    key_fn: KF,
    view_fn: VF,
) -> DynStack<T>
where
    IF: Fn() -> I + 'static,
    I: IntoIterator<Item = T>,
    KF: Fn(&T) -> K + 'static,
    K: Eq + Hash + 'static,
    VF: Fn(T) -> V + 'static,
    V: IntoView + 'static,
    T: 'static,
{
    floem::views::dyn_stack(each_fn, key_fn, view_fn)
}
