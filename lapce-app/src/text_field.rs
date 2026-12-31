use std::{cell::RefCell, ops::Range, rc::Rc};

use floem::{
    AnyView, IntoView,
    accesskit::Role,
    event::{
        EventCallbackConfig, EventPropagation, ImeEvent, KeyEvent, Phases, listener,
    },
    menu::Menu,
    reactive::{Effect, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
    style::{CursorColor, CursorStyle, SelectionColor},
    ui_events::keyboard::{Key, NamedKey},
    views::{Decorators, TextArea, TextFieldHandle, TextInput},
};
use lapce_core::command::EditCommand;

use crate::{
    command::{CommandKind, LapceCommand, LapceWorkbenchCommand},
    config::color::LapceColor,
    focus_target::{FocusTarget, FocusedField, focus_target_view},
    window_tab::CommonData,
};

/// A text field of floem's, which edits its text itself, in Lapce's focus, colours and menu.
pub struct TextField {
    text: Box<dyn Fn() -> String>,
    on_change: Box<dyn Fn(String)>,
    name: &'static str,
    placeholder: Option<&'static str>,
    target: FocusTarget,
    common: Rc<CommonData>,
    is_multiline: bool,
    begins_at_end: bool,
    composed: Option<Composed>,
    selection: Option<LastSelection>,
    selects: Option<Box<dyn Fn() -> usize>>,
}

/// What an input method composes in a field, which has it in no text yet. A field that is taken away
/// has nobody to tell, so what ends with it asks here.
#[derive(Clone, Copy, Debug)]
pub struct Composed(RwSignal<Option<Composition>>);

#[derive(Debug)]
struct Composition {
    /// The text of the field with what is composed.
    text: String,
    /// The text without it.
    around: String,
    /// Whether the field can still tell that what was selected has gone for it. It tells that before
    /// the next key.
    is_to_tell: bool,
}

impl Composed {
    pub fn new(cx: Scope) -> Self {
        Self(cx.create_rw_signal(None))
    }

    /// The text of the field with what is composed in it, if anything is.
    pub fn take(&self) -> Option<String> {
        self.0.with_untracked(Option::is_some).then_some(())?;
        let composition = self.0.try_update(Option::take).flatten();
        composition.map(|composition| composition.text)
    }

    /// Runs `read` on that text, tracked.
    pub fn with<T>(&self, read: impl FnOnce(Option<&str>) -> T) -> T {
        self.0
            .with(|now| read(now.as_ref().map(|now| now.text.as_str())))
    }

    /// The text `now` with what is composed in it, untracked. Another text has nothing of it.
    pub fn put_in(&self, now: String) -> String {
        self.0.with_untracked(|composition| match composition {
            Some(of) if of.around == now => of.text.clone(),
            _ => now,
        })
    }

    fn compose(&self, field: &TextFieldHandle, composed: &str) {
        if composed.is_empty() {
            self.take();
            return;
        }
        let (mut around, selected) = (field.text(), field.selection());
        let at = selected.start;
        around.replace_range(selected, "");
        let mut text = around.clone();
        text.insert_str(at, composed);
        self.0.set(Some(Composition {
            text,
            around,
            is_to_tell: true,
        }));
    }

    /// The field has the key `key` now, or something else that a person asks for.
    fn is_asked(&self, key: Option<&Key>) {
        // The field drops then what is composed, and tells nobody.
        if key == Some(&Key::Named(NamedKey::Escape)) {
            self.take();
        }
        self.tells_no_more();
    }

    fn tells_no_more(&self) {
        let is_to_tell = |now: &Option<Composition>| {
            now.as_ref().is_some_and(|now| now.is_to_tell)
        };
        if self.0.with_untracked(is_to_tell) {
            self.0.update(|now| {
                if let Some(now) = now {
                    now.is_to_tell = false;
                }
            });
        }
    }

    /// The field has the text `now`. A selection goes as the composition in its place begins, and any
    /// other change ends that.
    fn follow(&self, now: &str) {
        let goes_on = |composition: &Option<Composition>| {
            let mut of = composition.iter();
            of.any(|of| of.is_to_tell && of.around == now)
        };
        if self.0.with_untracked(goes_on) {
            self.tells_no_more();
        } else {
            self.take();
        }
    }
}

/// The selection of a field that was taken away, for the one that goes on in its place.
pub type LastSelection = Rc<RefCell<Option<Range<usize>>>>;

impl TextField {
    /// A field of one line that shows and writes `text`, where the focus target `target` is.
    /// `name` is its placeholder, and what assistive technology calls it.
    pub fn new(
        text: RwSignal<String>,
        name: &'static str,
        target: FocusTarget,
        common: Rc<CommonData>,
    ) -> Self {
        let on_change = move |now| text.set(now);
        Self::following(move || text.get(), on_change, name, target, common)
    }

    /// As [`Self::new`], for a text that is kept elsewhere: `on_change` is told what a person makes
    /// of it.
    pub fn following(
        text: impl Fn() -> String + 'static,
        on_change: impl Fn(String) + 'static,
        name: &'static str,
        target: FocusTarget,
        common: Rc<CommonData>,
    ) -> Self {
        Self {
            text: Box::new(text),
            on_change: Box::new(on_change),
            name,
            placeholder: None,
            target,
            common,
            is_multiline: false,
            begins_at_end: false,
            composed: None,
            selection: None,
            selects: None,
        }
    }

    /// Says something else than its name while it is empty.
    pub fn placeholder(mut self, placeholder: &'static str) -> Self {
        self.placeholder = Some(placeholder);
        self
    }

    /// Makes it a field of several lines, as high as its text or its style.
    pub fn multiline(mut self) -> Self {
        self.is_multiline = true;
        self
    }

    /// Has the caret after the text that is there, and not before it.
    pub fn caret_at_end(mut self) -> Self {
        self.begins_at_end = true;
        self
    }

    /// Tells `composed` of what an input method composes in it.
    pub fn composes_in(mut self, composed: Composed) -> Self {
        self.composed = Some(composed);
        self
    }

    /// Goes on with the selection of the field before it, and leaves its own there at its end.
    pub fn goes_on_with(mut self, selection: LastSelection) -> Self {
        self.selection = Some(selection);
        self
    }

    /// Selects all of the text each time that `when` is another number.
    pub fn selects_all(mut self, when: impl Fn() -> usize + 'static) -> Self {
        self.selects = Some(Box::new(when));
        self
    }
}

impl IntoView for TextField {
    type V = AnyView;
    type Intermediate = AnyView;

    fn into_intermediate(self) -> AnyView {
        let composed = self.composed;
        let composed = composed.unwrap_or_else(|| Composed::new(Scope::current()));
        // The letters of a field that this one takes the place of are not in this one.
        composed.take();
        let on_change = self.on_change;
        let on_change = move |now: String| {
            composed.follow(&now);
            on_change(now);
        };
        let placeholder = self.placeholder.unwrap_or(self.name);
        let (field, handle, role) = if self.is_multiline {
            let area = TextArea::new(self.text)
                .on_change(on_change)
                .placeholder(placeholder)
                .rows(1);
            let handle = area.handle();
            (area.into_any(), handle, Role::MultilineTextInput)
        } else {
            let input = TextInput::new(self.text)
                .on_change(on_change)
                .placeholder(placeholder);
            let handle = input.handle();
            (input.into_any(), handle, Role::TextInput)
        };
        let last = self.selection.unwrap_or_default();
        match last.take() {
            Some(selection) => handle.select(selection),
            None if self.begins_at_end => handle.move_to_end(),
            None => {}
        }
        if let Some(when) = self.selects {
            Effect::new(move |before: Option<usize>| {
                let now = when();
                if before.unwrap_or(0) != now {
                    handle.select(0..handle.text().len());
                }
                now
            });
        }
        let config = self.common.config;
        let common = self.common.clone();
        let name = self.name;
        let id = field.id();
        let keyboard_focus = common.keyboard_focus;
        let edit: Rc<dyn Fn(EditCommand)> = Rc::new(move |command| {
            composed.is_asked(None);
            run_edit(&handle, command)
        });
        focus_target_view(
            field,
            common.focus_targets,
            self.target,
            role,
            move || name.to_string(),
        )
        // Before the field, which keeps it to itself.
        .on_event_with_config(
            listener::ImePreedit,
            EventCallbackConfig {
                phases: Phases::TARGET | Phases::CAPTURE,
                ..Default::default()
            },
            move |_, event| {
                if let ImeEvent::Preedit { text, .. } = event {
                    composed.compose(&handle, text);
                }
                EventPropagation::Continue
            },
        )
        .on_event_with_config(
            listener::KeyDown,
            EventCallbackConfig {
                phases: Phases::TARGET | Phases::CAPTURE,
                ..Default::default()
            },
            move |_, KeyEvent { event, .. }| {
                composed.is_asked(Some(&event.key));
                EventPropagation::Continue
            },
        )
        .on_event_cont(listener::FocusGained, move |_, _| {
            keyboard_focus.set(Some(FocusedField::new(id, edit.clone())));
        })
        .on_event_cont(listener::FocusLost, move |_, _| {
            FocusedField::leave(keyboard_focus, id);
        })
        .on_cleanup(move || {
            FocusedField::leave(keyboard_focus, id);
            last.replace(Some(handle.selection()));
        })
        .context_menu(move || edit_menu(handle, &common))
        .style(move |s| {
            let config = config.get();
            s.border(1.0)
                .border_radius(6.0)
                .border_color(config.color(LapceColor::LAPCE_BORDER))
                .background(config.color(LapceColor::EDITOR_BACKGROUND))
                .set(CursorColor, config.color(LapceColor::EDITOR_CARET))
                .set(SelectionColor, config.color(LapceColor::EDITOR_SELECTION))
                .cursor(CursorStyle::Text)
                .keyboard_navigable()
        })
        .into_any()
    }
}

fn run_edit(field: &TextFieldHandle, command: EditCommand) {
    match command {
        EditCommand::ClipboardCut => field.cut(),
        EditCommand::ClipboardCopy => field.copy(),
        EditCommand::ClipboardPaste => field.paste(),
        EditCommand::Undo => field.undo(),
        EditCommand::Redo => field.redo(),
        _ => {}
    }
}

fn edit_menu(field: TextFieldHandle, common: &CommonData) -> Menu {
    let lapce_command = common.lapce_command;
    let label = |kind: &CommandKind| kind.desc().unwrap_or(kind.str());
    let edits = [
        EditCommand::ClipboardCut,
        EditCommand::ClipboardCopy,
        EditCommand::ClipboardPaste,
    ];
    let menu = edits.into_iter().fold(Menu::new(), |menu, edit| {
        menu.item(label(&CommandKind::Edit(edit.clone())), |item| {
            item.action(move || run_edit(&field, edit.clone()))
        })
    });
    let palette = CommandKind::Workbench(LapceWorkbenchCommand::PaletteCommand);
    menu.separator().item(label(&palette), |item| {
        let kind = palette.clone();
        item.action(move || {
            lapce_command.send(LapceCommand {
                kind: kind.clone(),
                data: None,
            })
        })
    })
}
