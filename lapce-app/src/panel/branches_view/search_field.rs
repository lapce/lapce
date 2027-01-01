//! The field over the list of all work.

use std::{cell::RefCell, rc::Rc};

use floem::{
    IntoView, ParentView,
    event::{EventCallbackConfig, EventPropagation, KeyEvent, Phases, listener},
    reactive::{Effect, Memo, Scope, SignalGet, SignalUpdate, SignalWith},
    ui_events::keyboard::{Key, Modifiers, NamedKey},
    views::{Decorators, PlaceholderTextClass, Stack},
};

use crate::{
    app::{field_icon, tooltip_label},
    command::LapceWorkbenchCommand,
    config::{color::LapceColor, icon::LapceIcons},
    focus_target::FocusTarget,
    panel::kind::PanelKind,
    review::Step,
    text_field::{Composed, TextField},
    window_tab::{Focus, WindowTabData},
    work_search::{self, Query},
};

/// What the field does to the list under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Move {
    Step(Step),
    Enter,
    /// To where a list begins that is searched for something else.
    Anew,
    /// Nowhere, as the list is about to be searched for nothing.
    Stay,
}

/// What the button of the cross has beside its icon, and what stands between it and the field's end.
const AROUND_CROSS: f64 = 10.0;
const FROM_END: f64 = 3.0;

type Moved = Box<dyn Fn(Move)>;

#[derive(Clone, Default)]
pub(super) struct Moves(Rc<RefCell<Option<Moved>>>);

impl Moves {
    pub(super) fn on(&self, moved: impl Fn(Move) + 'static) {
        self.0.replace(Some(Box::new(moved)));
    }

    fn go(&self, to: Move) {
        if let Some(moved) = &*self.0.borrow() {
            moved(to);
        }
    }
}

pub(super) struct SearchField {
    tab: Rc<WindowTabData>,
    moves: Moves,
    to_list: Box<dyn Fn()>,
    has_buttons_under: Memo<bool>,
}

impl SearchField {
    /// `to_list` gives the keys to the list under it. Tab does that too, unless it
    /// `has_buttons_under` it.
    pub(super) fn new(
        tab: &Rc<WindowTabData>,
        moves: Moves,
        to_list: impl Fn() + 'static,
        has_buttons_under: Memo<bool>,
    ) -> Self {
        Self {
            tab: tab.clone(),
            moves,
            to_list: Box::new(to_list),
            has_buttons_under,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum FieldKey {
    Move(Move),
    ToList,
    Escape,
    /// The field's own.
    Other,
}

fn field_key(key: &Key, modifiers: Modifiers) -> FieldKey {
    let Key::Named(key) = key else {
        return FieldKey::Other;
    };
    if !modifiers.is_empty() {
        return FieldKey::Other;
    }
    match key {
        NamedKey::ArrowDown => FieldKey::Move(Move::Step(Step::Next)),
        NamedKey::ArrowUp => FieldKey::Move(Move::Step(Step::Previous)),
        NamedKey::Enter => FieldKey::Move(Move::Enter),
        NamedKey::Tab => FieldKey::ToList,
        NamedKey::Escape => FieldKey::Escape,
        _ => FieldKey::Other,
    }
}

impl IntoView for SearchField {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self {
            tab,
            moves,
            to_list,
            has_buttons_under,
        } = self;
        let search = tab.all_work.search;
        let common = tab.common.clone();
        let (config, focus) = (common.config, common.focus);
        let typing = common.window_common.typing.clone();
        let composed = Composed::new(Scope::current());
        let change = {
            let moves = moves.clone();
            Rc::new(move |now: String| {
                let is_emptied = Query::from_text(&now).is_none();
                Effect::batch(|| {
                    if is_emptied {
                        moves.go(Move::Stay);
                    }
                    if work_search::write(search, now) && !is_emptied {
                        moves.go(Move::Anew);
                    }
                });
            })
        };
        let [of_escape, of_cross] = [change.clone(), change.clone()];
        let is_empty = move || search.text().with(String::is_empty);
        let field = TextField::following(
            move || search.text().get(),
            move |now| change(now),
            "Search branches and pull requests",
            FocusTarget::BranchSearch,
            common.clone(),
        )
        .placeholder("Search by title, number, author")
        .composes_in(composed)
        .selects_all(move || search.selects().get())
        .style(move |s| {
            let config = config.get();
            let foreground = config.color(LapceColor::EDITOR_FOREGROUND);
            let cross = config.ui.icon_size() as f64 + AROUND_CROSS + FROM_END;
            s.width_full()
                .padding_horiz(9.0)
                .padding_vert(4.0)
                .line_height(1.6)
                .apply_if(!is_empty(), |s| s.padding_right(cross + 4.0))
                .color(foreground)
                .class(PlaceholderTextClass, move |s| s.color(foreground))
        });
        let before_the_field = EventCallbackConfig {
            phases: Phases::CAPTURE,
        };
        let field = Stack::new()
            .children(field)
            .on_event_with_config(
                listener::KeyDown,
                before_the_field,
                move |cx, KeyEvent { event, .. }| {
                    if composed.with(|composed| composed.is_some()) {
                        return EventPropagation::Continue;
                    }
                    match field_key(&event.key, event.modifiers) {
                        FieldKey::Move(to) => moves.go(to),
                        FieldKey::ToList if has_buttons_under.get_untracked() => {
                            return EventPropagation::Continue;
                        }
                        FieldKey::ToList => to_list(),
                        FieldKey::Escape => {
                            match search.text().with_untracked(String::is_empty) {
                                true => to_list(),
                                false => of_escape(String::new()),
                            }
                        }
                        FieldKey::Other => return EventPropagation::Continue,
                    }
                    // Tab would go on from there.
                    cx.prevent_default();
                    typing.leave_out();
                    EventPropagation::Stop
                },
            )
            .style(|s| s.width_full());
        let keypress = common.keypress;
        let tip = move || {
            let command = LapceWorkbenchCommand::ToggleBranchesFocus;
            let key = keypress.with(|keypress| {
                let command: &'static str = command.into();
                let keymap = keypress.command_keymaps.get(command)?.first()?;
                let keys = keymap.key.iter().map(|key| key.label());
                Some(keys.collect::<Vec<_>>().join(" "))
            });
            let key = key.map(|key| format!("  {key}")).unwrap_or_default();
            format!("By title, branch, number or author{key}")
        };
        let field = tooltip_label(config, field, tip)
            .style(|s| s.width_full().min_width(0.0));
        let empties = move || {
            of_cross(String::new());
            search.has_keys().set(true);
            focus.set(Focus::Panel(PanelKind::Branches));
        };
        let cross = Stack::new()
            .children(field_icon(
                || LapceIcons::CLOSE,
                empties,
                || false,
                || false,
                "Clear Search",
                config,
            ))
            .style(move |s| {
                s.absolute()
                    .inset_top(0.0)
                    .inset_bottom(0.0)
                    .inset_right(FROM_END)
                    .items_center()
                    .apply_if(is_empty(), |s| s.hide())
            });
        let field = Stack::new()
            .children((field, cross))
            .style(|s| s.width_full());
        Stack::new()
            .children(field)
            .style(|s| s.width_full().flex_shrink(0.0f32).padding(10.0))
    }
}

#[cfg(test)]
mod tests {
    use floem::ui_events::keyboard::{Key, Modifiers, NamedKey};

    use super::{FieldKey, Move, field_key};
    use crate::review::Step;

    #[test]
    fn letters_and_keys_with_others_are_the_fields_own() {
        let of = |key| field_key(&Key::Named(key), Modifiers::empty());
        assert_eq!(
            of(NamedKey::ArrowDown),
            FieldKey::Move(Move::Step(Step::Next))
        );
        assert_eq!(of(NamedKey::Enter), FieldKey::Move(Move::Enter));
        assert_eq!(of(NamedKey::Tab), FieldKey::ToList);
        assert_eq!(of(NamedKey::Escape), FieldKey::Escape);
        for own in [NamedKey::ArrowLeft, NamedKey::Home, NamedKey::End] {
            assert_eq!(of(own), FieldKey::Other, "{own:?}");
        }
        for letter in ["j", "g", "/"] {
            let key = Key::Character(letter.into());
            assert_eq!(field_key(&key, Modifiers::empty()), FieldKey::Other);
        }
        let back = Key::Named(NamedKey::Tab);
        assert_eq!(field_key(&back, Modifiers::SHIFT), FieldKey::Other);
    }
}
