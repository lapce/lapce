use std::rc::Rc;

use floem::{
    AnyView, IntoView,
    accesskit::Role,
    menu::Menu,
    reactive::{RwSignal, SignalGet},
    style::{CursorColor, CursorStyle, SelectionColor},
    views::{Decorators, TextArea, TextFieldHandle, TextInput},
};
use lapce_core::command::EditCommand;

use crate::{
    command::{CommandKind, LapceCommand, LapceWorkbenchCommand},
    config::color::LapceColor,
    focus_target::{FocusTarget, focus_target_view},
    window_tab::CommonData,
};

/// A text field of floem's, which edits its text itself, in Lapce's focus, colours and menu.
pub struct TextField {
    text: RwSignal<String>,
    name: &'static str,
    target: FocusTarget,
    common: Rc<CommonData>,
    is_multiline: bool,
}

impl TextField {
    /// A field of one line that shows and writes `text`, where the focus target `target` is.
    /// `name` is its placeholder, and what assistive technology calls it.
    pub fn new(
        text: RwSignal<String>,
        name: &'static str,
        target: FocusTarget,
        common: Rc<CommonData>,
    ) -> Self {
        Self {
            text,
            name,
            target,
            common,
            is_multiline: false,
        }
    }

    /// Makes it a field of several lines, as high as its text or its style.
    pub fn multiline(mut self) -> Self {
        self.is_multiline = true;
        self
    }
}

impl IntoView for TextField {
    type V = AnyView;
    type Intermediate = AnyView;

    fn into_intermediate(self) -> AnyView {
        let (field, handle, role) = if self.is_multiline {
            let area = TextArea::new_rw(self.text).placeholder(self.name).rows(1);
            let handle = area.handle();
            (area.into_any(), handle, Role::MultilineTextInput)
        } else {
            let input = TextInput::new_rw(self.text).placeholder(self.name);
            let handle = input.handle();
            (input.into_any(), handle, Role::TextInput)
        };
        let config = self.common.config;
        let common = self.common.clone();
        let name = self.name;
        focus_target_view(
            field,
            common.focus_targets,
            self.target,
            role,
            move || name.to_string(),
        )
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

fn edit_menu(field: TextFieldHandle, common: &CommonData) -> Menu {
    let lapce_command = common.lapce_command;
    let label = |kind: &CommandKind| kind.desc().unwrap_or(kind.str());
    let edits: [(_, fn(&TextFieldHandle)); 3] = [
        (EditCommand::ClipboardCut, TextFieldHandle::cut),
        (EditCommand::ClipboardCopy, TextFieldHandle::copy),
        (EditCommand::ClipboardPaste, TextFieldHandle::paste),
    ];
    let menu = edits.into_iter().fold(Menu::new(), |menu, (edit, run)| {
        menu.item(label(&CommandKind::Edit(edit)), |item| {
            item.action(move || run(&field))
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
