//! The views Lapce sends keys to, so floem's focus can follow Lapce's.

use std::collections::HashMap;

use floem::{
    AnyView, IntoView, View, ViewId,
    accesskit::Role,
    reactive::{RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
    views::Decorators,
};
use lapce_rpc::terminal::TermId;

use floem::views::editor::id::EditorId;

use crate::{editor_tab::EditorTabChild, panel::kind::PanelKind};

/// What Lapce sends keys to for its focus.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FocusTarget {
    /// An editor or a text input Lapce routes keys to: the active editor, the palette, rename
    /// and panel search inputs.
    Editor(EditorId),
    /// The find input in this editor's find bar. Every editor shows its own over the shared
    /// find editor.
    Find(EditorId),
    /// The replace input in this editor's find bar.
    Replace(EditorId),
    /// A tab that is not an editor: settings, keymap, theme colours, a plugin.
    EditorTabChild(EditorTabChild),
    CodeAction,
    About,
    Alert,
    Panel(PanelKind),
    Terminal(TermId),
}

/// The view each [`FocusTarget`] is shown in, while it is shown.
#[derive(Clone, Copy)]
pub struct FocusTargets {
    views: RwSignal<HashMap<FocusTarget, ViewId>>,
    pocket_removed: RwSignal<bool>,
}

impl FocusTargets {
    pub fn new(cx: Scope) -> Self {
        Self {
            views: cx.create_rw_signal(HashMap::new()),
            pocket_removed: cx.create_rw_signal(false),
        }
    }

    /// Notes that a pocket was removed while it held floem's focus. Lapce's pin of floem leaves
    /// focus on a removed view, so the window gives it to the target instead.
    pub fn pocket_removed(&self) {
        self.pocket_removed.set(true);
    }

    /// Whether a pocket was removed holding focus since the last call.
    pub fn take_pocket_removed(&self) -> bool {
        let removed = self.pocket_removed.get_untracked();
        if removed {
            self.pocket_removed.set(false);
        }
        removed
    }

    /// Records `view` as where `target` is shown. Call [`FocusTargets::unregister`] when the
    /// view is removed.
    pub fn register(&self, target: FocusTarget, view: ViewId) {
        self.views.update(|targets| {
            targets.insert(target, view);
        });
    }

    /// Forgets `view` for `target`, unless another view has taken its place.
    pub fn unregister(&self, target: &FocusTarget, view: ViewId) {
        if self
            .views
            .with_untracked(|targets| targets.get(target) == Some(&view))
        {
            self.views.update(|targets| {
                targets.remove(target);
            });
        }
    }

    /// The views targets are shown in, untracked.
    pub fn views(&self) -> Vec<ViewId> {
        self.views
            .with_untracked(|targets| targets.values().copied().collect())
    }

    /// The view `target` is shown in, tracked.
    pub fn view(&self, target: &FocusTarget) -> Option<ViewId> {
        self.views.with(|targets| targets.get(target).copied())
    }
}

/// Shows `view` as where `target` is: focusable, with `role` and `name` for assistive
/// technology.
pub fn focus_target_view(
    view: impl IntoView,
    targets: FocusTargets,
    target: FocusTarget,
    role: Role,
    name: impl Fn() -> String + 'static,
) -> AnyView {
    let view = view.into_any();
    let id = view.id();
    targets.register(target.clone(), id);
    view.on_cleanup(move || targets.unregister(&target, id))
        .semantics(move |node| {
            node.set_role(role);
            node.set_label(name());
        })
        .style(|s| s.focusable())
        .into_any()
}
