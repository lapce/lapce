use std::{cell::RefCell, path::PathBuf, rc::Rc};

use floem::{
    peniko::kurbo::Vec2,
    reactive::{RwSignal, Scope, SignalUpdate, SignalWith},
};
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

/// The places that Go Back and Go Forward lead to: a list for the window tab, and one for each of
/// its tab groups.
#[derive(Clone, Default)]
pub struct JumpLists(Rc<RefCell<Vec<RwSignal<im::Vector<EditorLocation>>>>>);

impl JumpLists {
    /// Another list, which begins with `places` and ends with `cx`.
    pub fn list(
        &self,
        cx: Scope,
        places: im::Vector<EditorLocation>,
    ) -> RwSignal<im::Vector<EditorLocation>> {
        let list = cx.create_rw_signal(places);
        self.0.borrow_mut().push(list);
        list
    }

    /// Has `change` do its part on the places that `is_meant` picks.
    pub fn change(
        &self,
        is_meant: impl Fn(&EditorLocation) -> bool,
        change: impl Fn(&mut EditorLocation),
    ) {
        self.0.borrow_mut().retain(|list| {
            let has_any = list.try_with_untracked(|places| {
                places.map(|places| places.iter().any(&is_meant))
            });
            if has_any == Some(true) {
                list.update(|places| {
                    for place in places.iter_mut().filter(|place| is_meant(place)) {
                        change(place);
                    }
                });
            }
            has_any.is_some()
        });
    }
}

#[cfg(test)]
mod tests {
    use floem_rope::Rope;
    use lapce_core::buffer::rope_text::RopeTextVal;

    use super::EditorPosition;

    #[test]
    fn a_saved_offset_is_held_within_a_text_that_changed_since() {
        let text = RopeTextVal::new(Rope::from("a\u{e9}b"));
        let offsets = [1, 2, 3, 4, 9]
            .map(|offset| EditorPosition::Offset(offset).to_offset(&text));
        assert_eq!(offsets, [1, 1, 3, 4, 4]);
    }
}
