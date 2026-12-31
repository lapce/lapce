//! The keys of an editor while review is on. A key that types a character is one of vim's normal
//! or visual mode, for a person without modal editing too, whose caret stays one of insert mode.

use floem::{
    reactive::{SignalGet, SignalUpdate, SignalWith},
    ui_events::keyboard::Modifiers,
    views::editor::text::SystemClipboard,
};
use lapce_core::{
    buffer::rope_text::RopeText,
    command::EditCommand,
    cursor::{Cursor, CursorAffinity, CursorMode},
    mode::{Mode, VisualMode},
    register::{Clipboard, RegisterData},
    selection::{SelRegion, Selection},
};

use super::EditorData;
use crate::{
    command::{CommandExecuted, CommandKind, LapceCommand, OnText},
    keypress::{KeyPressFocus, condition::Condition},
};

/// The mode a character finds its binding in.
pub fn mode_to_read(cursor: &Cursor) -> Mode {
    match &cursor.mode {
        CursorMode::Insert(selection)
            if selection.regions().iter().all(|region| region.is_caret()) =>
        {
            Mode::Normal
        }
        CursorMode::Insert(_) => Mode::Visual(VisualMode::Normal),
        _ => cursor.get_mode(),
    }
}

/// Where the block of a caret of insert mode stands: on the character that vim's caret is on.
pub fn block_of(region: &SelRegion, text: &impl RopeText) -> usize {
    if region.is_caret() {
        text.offset_line_end(region.end, false).min(region.end)
    } else if region.end > region.start {
        text.prev_grapheme_offset(region.end, 1, region.start)
    } else {
        region.end
    }
}

fn has_several(cursor: &Cursor) -> bool {
    matches!(&cursor.mode, CursorMode::Insert(selection) if selection.len() > 1)
}

/// A caret or a selection of insert mode as vim has it. None for several, which it has not.
fn to_vims(mode: &CursorMode, text: &impl RopeText) -> Option<CursorMode> {
    let CursorMode::Insert(selection) = mode else {
        return None;
    };
    let [region] = selection.regions() else {
        return None;
    };
    let (end, affinity) = (block_of(region, text), region.affinity);
    if region.is_caret() {
        return Some(CursorMode::Normal {
            offset: end,
            affinity,
        });
    }
    let start = match region.start > region.end {
        true => text.prev_grapheme_offset(region.start, 1, region.end),
        false => region.start,
    };
    Some(CursorMode::Visual {
        start,
        end,
        mode: VisualMode::Normal,
        affinity,
    })
}

/// The other way: what is selected stays selected, with the caret at the same end.
fn to_insert(cursor: &Cursor, text: &impl RopeText) -> CursorMode {
    let selection = match &cursor.mode {
        CursorMode::Normal { offset, affinity } => {
            Selection::caret(*offset, *affinity)
        }
        CursorMode::Visual { start, end, .. } if end < start => {
            let mut turned = Selection::new();
            for region in cursor.edit_selection(text).regions() {
                turned.add_region(SelRegion::new(
                    region.max(),
                    region.min(),
                    region.affinity,
                    None,
                ));
            }
            turned
        }
        _ => cursor.edit_selection(text),
    };
    CursorMode::Insert(selection)
}

impl EditorData {
    pub fn is_modal(&self) -> bool {
        self.common
            .config
            .with_untracked(|config| config.core.modal)
    }

    /// Whether the keys are for reading.
    pub fn is_read(&self) -> bool {
        let is_in_a_field = self.common.find.visual.get_untracked()
            && self.find_focus.get_untracked();
        !is_in_a_field
            && self.common.is_reviewing_untracked()
            && !self.doc().content.with_untracked(|c| c.is_local())
    }

    /// Whether the caret is one of insert mode that looks like vim's.
    pub fn has_a_block_caret(&self) -> bool {
        self.common.is_reviewing_untracked()
            && !self.is_modal()
            && self.cursor().with_untracked(Cursor::is_insert)
            && !self.doc().content.with_untracked(|c| c.is_local())
    }

    /// Without modal editing the caret goes back to insert mode where a selection of visual mode
    /// has ended.
    pub fn end_visual_mode(&self) {
        if self.common.is_reviewing_untracked()
            && !self.is_modal()
            && self.cursor().with_untracked(Cursor::is_normal)
        {
            self.set_insert_mode();
        }
    }

    /// While review is on a selection ends, in either mode, with the caret at the end that it was at.
    pub fn end_selection_to_read(&self) {
        if !self.common.is_reviewing_untracked() {
            return;
        }
        let mut cursor = self.cursor().get_untracked();
        let text = self.rope_text();
        let at = match &cursor.mode {
            CursorMode::Visual { end, affinity, .. } => Some((*end, *affinity)),
            CursorMode::Insert(selection) => match selection.regions() {
                [region] if !region.is_caret() => {
                    Some((block_of(region, &text), region.affinity))
                }
                _ => None,
            },
            CursorMode::Normal { .. } => None,
        };
        let Some((offset, affinity)) = at else {
            return;
        };
        cursor.mode = match self.is_modal() {
            true => CursorMode::Normal { offset, affinity },
            false => CursorMode::Insert(Selection::caret(offset, affinity)),
        };
        self.cursor().set(cursor);
    }

    fn set_insert_mode(&self) {
        let mut cursor = self.cursor().get_untracked();
        cursor.mode = to_insert(&cursor, &self.rope_text());
        self.cursor().set(cursor);
    }

    fn set_vims_mode(&self) {
        let mut cursor = self.cursor().get_untracked();
        if let Some(mode) = to_vims(&cursor.mode, &self.rope_text()) {
            cursor.mode = mode;
            self.cursor().set(cursor);
        }
    }

    /// Review or modal editing has been turned on or off: takes the mode that is left.
    pub fn take_the_mode_left(&self) {
        if self.doc().content.with_untracked(|c| c.is_local()) {
            return;
        }
        let is_insert = self.cursor().with_untracked(Cursor::is_insert);
        match self.is_modal() {
            true if is_insert && self.common.is_reviewing_untracked() => {
                self.set_vims_mode();
                // Of several carets the one made last stays.
                let last = self.cursor().with_untracked(|cursor| {
                    cursor.is_insert().then(|| cursor.offset())
                });
                if let Some(offset) = last {
                    self.cursor().update(|cursor| {
                        let affinity = CursorAffinity::Backward;
                        cursor.mode = CursorMode::Normal { offset, affinity };
                    });
                }
            }
            false if !is_insert => {
                self.cursor().update(|cursor| cursor.motion_mode = None);
                self.set_insert_mode();
            }
            _ => {}
        }
    }
}

/// An editor that is read, for one key.
#[derive(Debug)]
pub struct Reading<'a> {
    pub editor: &'a EditorData,
    /// The key types a character. Another one, as Ctrl+C or an arrow, is one of the person's own
    /// mode.
    pub is_character: bool,
}

impl Reading<'_> {
    fn finds_vims_keys(&self) -> bool {
        self.is_character || self.editor.is_modal()
    }

    /// What `run` yanks goes to the clipboard too without modal editing, with which alone a person
    /// knows of the register.
    fn copying_what_is_yanked<T>(&self, run: impl FnOnce() -> T) -> T {
        if self.editor.is_modal() {
            return run();
        }
        let register = self.editor.common.register;
        let before = register.with_untracked(|register| register.unnamed.clone());
        register.update(|register| register.unnamed = RegisterData::default());
        let ran = run();
        let yanked =
            register.with_untracked(|register| register.unnamed.content.clone());
        if yanked.is_empty() {
            register.update(|register| register.unnamed = before);
        } else {
            SystemClipboard::new().put_string(yanked);
        }
        ran
    }
}

impl KeyPressFocus for Reading<'_> {
    fn get_mode(&self) -> Mode {
        match self.finds_vims_keys() {
            true => self.editor.cursor().with_untracked(mode_to_read),
            false => Mode::Insert,
        }
    }

    fn only_reads(&self) -> bool {
        self.is_character
    }

    fn check_condition(&self, condition: Condition) -> bool {
        self.editor.check_condition(condition)
    }

    fn run_command(
        &self,
        command: &LapceCommand,
        count: Option<usize>,
        mods: Modifiers,
    ) -> CommandExecuted {
        let editor = self.editor;
        // One of the window has nothing to do with the caret, which stays as it is.
        let is_of_the_window = matches!(command.kind, CommandKind::Workbench(_));
        if command.kind.on_text() == OnText::Keeps && !is_of_the_window {
            let (is_visual, has_a_motion) = editor
                .cursor()
                .with_untracked(|c| (c.is_visual(), c.motion_mode.is_some()));
            if self.finds_vims_keys() || has_a_motion {
                editor.set_vims_mode();
            } else if is_visual
                && matches!(command.kind, CommandKind::MultiSelection(_))
            {
                editor.set_insert_mode();
            }
        }
        // Vim has nothing to yank of several selections.
        let copy = LapceCommand {
            kind: CommandKind::Edit(EditCommand::ClipboardCopy),
            data: None,
        };
        let is_yank = command.kind == CommandKind::Edit(EditCommand::Yank);
        let command = match is_yank && editor.cursor().with_untracked(has_several) {
            true => &copy,
            false => command,
        };
        self.copying_what_is_yanked(|| editor.run_command(command, count, mods))
    }

    fn expect_char(&self) -> bool {
        self.editor.expect_char()
    }

    fn receive_char(&self, c: &str) {
        if !self.is_character {
            self.editor.receive_char(c);
        } else if self.expect_char() {
            self.editor.set_vims_mode();
            self.copying_what_is_yanked(|| self.editor.receive_char(c));
            self.editor.end_visual_mode();
        }
    }
}

#[cfg(test)]
mod tests {
    use lapce_core::buffer::rope_text::RopeTextVal;

    use super::*;

    const TEXT: &str = "one é\r\n\ntwo";

    fn text() -> RopeTextVal {
        RopeTextVal::new(TEXT.into())
    }

    fn insert(start: usize, end: usize) -> CursorMode {
        let affinity = CursorAffinity::Backward;
        CursorMode::Insert(Selection::region(start, end, affinity))
    }

    /// The modes for every place a caret can be at, and every two of them.
    fn regions() -> impl Iterator<Item = (usize, usize)> {
        let text = text();
        let places: Vec<_> = (0..=TEXT.len())
            .filter(|at| {
                *at == 0
                    || text.next_grapheme_offset(
                        text.prev_grapheme_offset(*at, 1, 0),
                        1,
                        TEXT.len(),
                    ) == *at
            })
            .collect();
        let ends = places.clone();
        places.into_iter().flat_map(move |start| {
            ends.clone().into_iter().map(move |end| (start, end))
        })
    }

    #[test]
    fn a_selection_is_the_same_one_in_both_modes() {
        let text = text();
        for (start, end) in regions().filter(|(start, end)| start != end) {
            let vims = to_vims(&insert(start, end), &text).unwrap();
            let cursor = Cursor::new(vims, None, None);
            assert!(cursor.is_visual());
            // One character has no direction in visual mode.
            let is_one = text.next_grapheme_offset(end, 1, TEXT.len()) == start;
            let (start, end) = if is_one { (end, start) } else { (start, end) };
            assert_eq!(to_insert(&cursor, &text), insert(start, end));
        }
    }

    #[test]
    fn a_caret_is_on_a_character_of_its_line_in_normal_mode() {
        let text = text();
        for (at, _) in regions().filter(|(start, end)| start == end) {
            let vims = to_vims(&insert(at, at), &text).unwrap();
            let cursor = Cursor::new(vims, None, None);
            let on = cursor.offset();
            assert!(cursor.is_normal());
            assert_eq!(text.line_of_offset(on), text.line_of_offset(at));
            assert_eq!(on, at.min(text.offset_line_end(at, false)));
            assert_eq!(to_insert(&cursor, &text), insert(on, on));
        }
        // Past the last letter of a line it is on that letter.
        let last = to_vims(&insert(6, 6), &text);
        let affinity = CursorAffinity::Backward;
        assert_eq!(
            last,
            Some(CursorMode::Normal {
                offset: 4,
                affinity
            })
        );
    }

    #[test]
    fn several_carets_stay() {
        let affinity = CursorAffinity::Backward;
        let mut selection = Selection::caret(0, affinity);
        selection.add_region(SelRegion::caret(3, affinity));
        assert_eq!(to_vims(&CursorMode::Insert(selection), &text()), None);
    }
}
