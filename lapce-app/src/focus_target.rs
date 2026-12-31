//! The views Lapce sends keys to, so floem's focus can follow Lapce's.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

use floem::{
    AnyView, IntoView, View, ViewId,
    accesskit::Role,
    event::{EventPropagation, listener},
    reactive::{ReadSignal, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
    style::{FocusScope, Style},
    ui_events::keyboard::{Code, Key, Modifiers, NamedKey},
    views::{Decorators, Scroll},
};
use lapce_core::command::EditCommand;
use lapce_rpc::terminal::TermId;

use floem::views::editor::id::EditorId;

use crate::{
    config::{LapceConfig, color::LapceColor},
    editor_tab::EditorTabChild,
    panel::kind::PanelKind,
};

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
    /// The field for the commit's message, which edits its text itself.
    CommitMessage,
    /// The field that searches the extensions, which edits its text itself.
    ExtensionSearch,
    /// The field that searches the branches and pull requests, which edits its text itself.
    BranchSearch,
    /// The field of the comment that is open with the caret in this editor, which edits its text
    /// itself.
    Comment(EditorId),
    CodeAction,
    About,
    Alert,
    Panel(PanelKind),
    Terminal(TermId),
}

/// The view each [`FocusTarget`] is shown in, while it is shown, and the text inputs shown that
/// Lapce does not route keys to.
#[derive(Clone, Copy)]
pub struct FocusTargets {
    views: RwSignal<HashMap<FocusTarget, ViewId>>,
    inputs: RwSignal<HashSet<ViewId>>,
}

/// The field that has floem's focus and hears the keys of editing itself.
#[derive(Clone)]
pub struct FocusedField {
    view: ViewId,
    edit: Rc<dyn Fn(EditCommand)>,
}

impl FocusedField {
    /// The field `view`, on which `edit` does what the command's key does there.
    pub fn new(view: ViewId, edit: Rc<dyn Fn(EditCommand)>) -> Self {
        Self { view, edit }
    }

    /// Asks for the focus, unless the field was removed. Returns whether it was there.
    pub fn request_focus(&self) -> bool {
        let is_there = self.view.is_valid();
        if is_there {
            self.view.request_focus();
        }
        is_there
    }

    pub fn edit(&self, command: EditCommand) {
        (self.edit)(command)
    }

    /// Empties `focused` if it holds `view`: it lost the focus, or is removed.
    pub fn leave(focused: RwSignal<Option<FocusedField>>, view: ViewId) {
        let is_view = focused
            .try_with_untracked(|field| {
                field.and_then(|field| field.as_ref().map(|f| f.view == view))
            })
            .unwrap_or(false);
        if is_view {
            focused.set(None);
        }
    }
}

impl FocusTarget {
    /// Whether it is a field that takes the keys of editing before Lapce hears them.
    pub fn edits_itself(&self) -> bool {
        matches!(
            self,
            FocusTarget::CommitMessage
                | FocusTarget::ExtensionSearch
                | FocusTarget::BranchSearch
                | FocusTarget::Comment(_)
        )
    }

    /// Whether it is a field, an editor or a terminal, which tells itself whether an input method
    /// may type into it.
    pub fn has_text(&self) -> bool {
        match self {
            FocusTarget::Editor(_)
            | FocusTarget::Find(_)
            | FocusTarget::Replace(_)
            | FocusTarget::CommitMessage
            | FocusTarget::ExtensionSearch
            | FocusTarget::BranchSearch
            | FocusTarget::Comment(_)
            | FocusTarget::Terminal(_) => true,
            FocusTarget::EditorTabChild(_)
            | FocusTarget::CodeAction
            | FocusTarget::About
            | FocusTarget::Alert
            | FocusTarget::Panel(_) => false,
        }
    }
}

impl FocusTargets {
    pub fn new(cx: Scope) -> Self {
        Self {
            views: cx.create_rw_signal(HashMap::new()),
            inputs: cx.create_rw_signal(HashSet::new()),
        }
    }

    /// Records `view` as a text input Lapce does not route keys to. Call
    /// [`FocusTargets::unregister_input`] when the view is removed.
    pub fn register_input(&self, view: ViewId) {
        self.inputs.update(|inputs| {
            inputs.insert(view);
        });
    }

    pub fn unregister_input(&self, view: ViewId) {
        self.inputs.update(|inputs| {
            inputs.remove(&view);
        });
    }

    /// Whether `view` is a text input Lapce does not route keys to, untracked.
    pub fn is_input(&self, view: ViewId) -> bool {
        self.inputs.with_untracked(|inputs| inputs.contains(&view))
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

    /// The innermost target whose view `holds` floem's focus, with that view, untracked.
    pub fn holding_focus(
        &self,
        holds: impl Fn(ViewId) -> bool,
    ) -> Option<(FocusTarget, ViewId)> {
        self.views.with_untracked(|targets| {
            targets
                .iter()
                .filter(|(_, view)| holds(**view))
                .max_by_key(|(_, view)| {
                    std::iter::successors(view.parent(), ViewId::parent).count()
                })
                .map(|(target, view)| (target.clone(), *view))
        })
    }

    /// The view `target` is shown in, tracked.
    pub fn view(&self, target: &FocusTarget) -> Option<ViewId> {
        self.views.with(|targets| targets.get(target).copied())
    }
}

/// Styles a control Tab reaches: keyboard navigable, with a ring in the theme's `editor.focus`
/// colour while it has keyboard focus.
pub fn navigable(s: Style, config: &LapceConfig) -> Style {
    s.keyboard_navigable()
        .outline_color(config.color(LapceColor::EDITOR_FOCUS))
        .focus_visible(|s| s.outline(2.0))
}

/// Makes `button`, beside a field that Lapce sends keys to, one that Tab reaches and that Enter
/// and Space press. Lapce hears its other keys.
pub fn button_beside_field(
    button: impl IntoView,
    config: ReadSignal<Arc<LapceConfig>>,
) -> AnyView {
    button
        .into_any()
        .on_event(listener::KeyDown, |_, event| {
            let is_own =
                matches!(event.key, Key::Named(NamedKey::Enter | NamedKey::Tab))
                    || event.code == Code::Space;
            // Lapce would type them into the field, and floem does its part after this.
            match is_own && (event.modifiers - Modifiers::SHIFT).is_empty() {
                true => EventPropagation::Stop,
                false => EventPropagation::Continue,
            }
        })
        // A click leaves the keys to the field.
        .on_event_cont(listener::PointerDown, |cx, _| cx.prevent_default())
        .style(move |s| navigable(s, &config.get()))
        .into_any()
}

/// Has a list take the keys wherever one of its rows is pressed. A label there would take them for
/// itself, and Enter would then be a click on that row.
pub fn focused_by_a_press(list: Scroll) -> Scroll {
    let id = list.id();
    list.on_event_cont(listener::PointerDown, move |cx, _| {
        id.request_focus();
        cx.prevent_default();
    })
}

/// Styles a popup to keep Tab inside it and to return floem's focus, when it closes holding it,
/// to what had it before.
pub fn popup_focus_scope(s: Style) -> Style {
    s.focus_scope(FocusScope::new().restore_focus(true).contain(true))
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
