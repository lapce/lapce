use std::path::PathBuf;

use floem::peniko::kurbo::Vec2;
use lapce_core::{buffer::rope_text::RopeText, rope_text_pos::RopeTextPosition};
use lsp_types::Position;

use crate::doc::offset_within;

#[derive(Clone, Debug, PartialEq)]
pub struct EditorLocation {
    pub path: PathBuf,
    pub position: Option<EditorPosition>,
    pub scroll_offset: Option<Vec2>,
    // This will ignore unconfirmed editors, and always create new editors
    // if there's no match path on the active editor tab
    pub ignore_unconfirmed: bool,
    // This will stop finding matching path on different editor tabs
    pub same_editor_tab: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorPosition {
    Line(usize),
    Position(Position),
    Offset(usize),
}

impl EditorPosition {
    pub fn to_offset(&self, text: &impl RopeText) -> usize {
        match self {
            EditorPosition::Line(n) => text.first_non_blank_character_on_line(*n),
            EditorPosition::Position(position) => text.offset_of_position(position),
            // The text can have changed since the offset was saved.
            EditorPosition::Offset(offset) => offset_within(text.text(), *offset),
        }
    }
}

#[cfg(test)]
mod tests {
    use lapce_core::buffer::rope_text::RopeTextVal;
    use lapce_xi_rope::Rope;

    use super::EditorPosition;

    #[test]
    fn a_saved_offset_is_held_within_a_text_that_changed_since() {
        let text = RopeTextVal::new(Rope::from("a\u{e9}b"));
        let offsets = [1, 2, 3, 4, 9]
            .map(|offset| EditorPosition::Offset(offset).to_offset(&text));
        assert_eq!(offsets, [1, 1, 3, 4, 4]);
    }
}
