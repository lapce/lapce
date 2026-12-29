use std::{cell::RefCell, ops::Range, rc::Rc};

use floem::{
    AnyView, IntoView,
    accesskit::Role,
    event::listener,
    menu::Menu,
    reactive::{RwSignal, SignalGet, SignalUpdate},
    style::{CursorColor, CursorStyle, SelectionColor},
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
    target: FocusTarget,
    common: Rc<CommonData>,
    is_multiline: bool,
    begins_at_end: bool,
    selection: Option<LastSelection>,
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
            target,
            common,
            is_multiline: false,
            begins_at_end: false,
            selection: None,
        }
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

    /// Goes on with the selection of the field before it, and leaves its own there at its end.
    pub fn goes_on_with(mut self, selection: LastSelection) -> Self {
        self.selection = Some(selection);
        self
    }
}

impl IntoView for TextField {
    type V = AnyView;
    type Intermediate = AnyView;

    fn into_intermediate(self) -> AnyView {
        let (field, handle, role) = if self.is_multiline {
            let area = TextArea::new(self.text)
                .on_change(self.on_change)
                .placeholder(self.name)
                .rows(1);
            let handle = area.handle();
            (area.into_any(), handle, Role::MultilineTextInput)
        } else {
            let input = TextInput::new(self.text)
                .on_change(self.on_change)
                .placeholder(self.name);
            let handle = input.handle();
            (input.into_any(), handle, Role::TextInput)
        };
        let last = self.selection.unwrap_or_default();
        match last.take() {
            Some(selection) => handle.select(selection),
            None if self.begins_at_end => handle.move_to_end(),
            None => {}
        }
        let config = self.common.config;
        let common = self.common.clone();
        let name = self.name;
        let id = field.id();
        let keyboard_focus = common.keyboard_focus;
        let edit: Rc<dyn Fn(EditCommand)> =
            Rc::new(move |command| run_edit(&handle, command));
        focus_target_view(
            field,
            common.focus_targets,
            self.target,
            role,
            move || name.to_string(),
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
