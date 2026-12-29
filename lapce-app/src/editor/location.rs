use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    path::PathBuf,
    rc::Rc,
};

use floem::{
    peniko::kurbo::Vec2,
    reactive::{ReactiveId, RwSignal, Scope, SignalUpdate, SignalWith},
};
use floem_rope::{Interval, Rope};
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

    /// Has `change` do its part on the places that `is_meant` picks. It runs in a batch, as what
    /// hears of a list may not run while they are gone through.
    pub fn change(
        &self,
        is_meant: impl Fn(&EditorLocation) -> bool,
        change: impl Fn(JumpId, &mut EditorLocation),
    ) {
        self.0.borrow_mut().retain(|list| {
            let has_any = list.try_with_untracked(|places| {
                places.map(|places| places.iter().any(&is_meant))
            });
            if has_any == Some(true) {
                list.update(|places| {
                    for (index, place) in places.iter_mut().enumerate() {
                        if is_meant(place) {
                            change(JumpId(SignalUpdate::id(list), index), place);
                        }
                    }
                });
            }
            has_any.is_some()
        });
    }

    fn stand(&self, is_meant: impl Fn(&EditorLocation) -> bool) -> Stand {
        let mut stand = Stand::new();
        for list in self.0.borrow().iter() {
            let id = SignalUpdate::id(list);
            list.try_with_untracked(|places| {
                for (index, place) in places.into_iter().flatten().enumerate() {
                    if is_meant(place) {
                        let at = (place.position, place.scroll_offset);
                        stand.insert(JumpId(id, index), at);
                    }
                }
            });
        }
        stand
    }
}

/// A place in one of the [`JumpLists`]: its list, and its number there, as a list only grows.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct JumpId(ReactiveId, usize);

type Stand = HashMap<JumpId, (Option<EditorPosition>, Option<Vec2>)>;

/// Where the places in a file stood in the texts that it had. An edit can take the text away that
/// a place is in, and an undo bring it back.
#[derive(Default)]
pub struct JumpsThen {
    texts: VecDeque<(Rope, Stand)>,
    /// Where the last edit left off if it was a letter, and whether that was put in.
    letter: Option<(usize, bool)>,
}

impl JumpsThen {
    const MOST: usize = 100;

    /// Keeps where the places of `lists` that `is_meant` picks stand in `text`, which gets `len`
    /// bytes for `taken` now. Returns whether there is any.
    pub fn keep(
        &mut self,
        text: &Rope,
        (taken, len): (Interval, usize),
        lists: &JumpLists,
        is_meant: impl Fn(&EditorLocation) -> bool,
    ) -> bool {
        let is_put_in = taken.is_empty();
        let is_letter =
            (is_put_in || len == 0) && (1..=4).contains(&(taken.size() + len));
        // Letters typed or deleted in a row are undone as one.
        let goes_on = is_letter
            && !self.texts.is_empty()
            && self.letter.is_some_and(|(at, was_put_in)| {
                was_put_in == is_put_in && (taken.start == at || taken.end == at)
            });
        self.letter = is_letter.then_some((taken.start + len, is_put_in));
        if goes_on {
            return true;
        }
        let stand = lists.stand(is_meant);
        if stand.is_empty() {
            return false;
        }
        self.texts.retain(|(then, _)| !is_same(then, text));
        self.texts.push_back((text.clone(), stand));
        if self.texts.len() > Self::MOST {
            self.texts.pop_front();
        }
        true
    }

    /// Where the places stood when the file had this text, if it had.
    pub fn stood(&self, text: &Rope) -> Option<&Stand> {
        let mut texts = self.texts.iter().rev();
        texts.find_map(|(then, stand)| is_same(then, text).then_some(stand))
    }
}

/// Texts of one file share nearly all their chunks, which are not read then.
fn is_same(one: &Rope, other: &Rope) -> bool {
    if one.len() != other.len() || one.ptr_eq(other) {
        return one.len() == other.len();
    }
    let mut chunks =
        [one, other].map(|text| text.iter_chunks(..).map(str::as_bytes));
    let mut rest: [&[u8]; 2] = [&[]; 2];
    let mut left = one.len();
    while left > 0 {
        for (rest, chunks) in rest.iter_mut().zip(&mut chunks) {
            while rest.is_empty() {
                *rest = chunks.next().unwrap_or_default();
            }
        }
        let len = rest[0].len().min(rest[1].len());
        let [(a, after_a), (b, after_b)] = rest.map(|rest| rest.split_at(len));
        if !std::ptr::eq(a, b) && a != b {
            return false;
        }
        rest = [after_a, after_b];
        left -= len;
    }
    true
}

#[cfg(test)]
mod tests {
    /// The chunks of the two do not begin at the same places.
    #[test]
    fn texts_are_the_same_by_their_letters() {
        let text = "a line é and more\n".repeat(400);
        let one = Rope::from(&text);
        let edit = |rope: &Rope, at: usize, new: &str| {
            let delta =
                floem_rope::Delta::simple_edit(at..at, new.into(), rope.len());
            delta.apply(rope)
        };
        let longer = edit(&edit(&one, 3000, &"x".repeat(700)), 10, "y");
        let mut back = floem_rope::DeltaBuilder::new(longer.len());
        back.delete(10..11);
        back.delete(3001..3701);
        let back = back.build().apply(&longer);
        assert!(!one.ptr_eq(&back));
        assert!(super::is_same(&one, &back));
        assert!(super::is_same(&Rope::from(""), &Rope::from("")));
        for at in [0, 3000, text.len() - 1] {
            let mut other = floem_rope::DeltaBuilder::new(text.len());
            other.replace(at..at + 1, "z".into());
            let other = other.build().apply(&back);
            assert_eq!(other.len(), one.len());
            assert!(!super::is_same(&one, &other), "{at}");
        }
    }

    #[test]
    fn only_the_last_texts_are_kept_for_an_undo() {
        let place = EditorLocation {
            path: "a.txt".into(),
            position: Some(EditorPosition::Offset(0)),
            scroll_offset: None,
            ignore_unconfirmed: false,
            same_editor_tab: false,
        };
        let cx = Scope::new();
        let lists = JumpLists::default();
        lists.list(cx, im::vector![place]);
        let mut then = JumpsThen::default();
        let text = |n: usize| Rope::from(format!("text {n}\n"));
        for n in 0..=JumpsThen::MOST {
            // More than a letter, so that each edit is undone by itself.
            let pasted = (Interval::new(0, 0), 10);
            assert!(then.keep(&text(n), pasted, &lists, |_| true));
        }
        assert!(then.stood(&text(0)).is_none());
        assert!(then.stood(&text(1)).is_some());
        assert!(then.stood(&text(JumpsThen::MOST)).is_some());
        cx.dispose();
    }

    use floem::reactive::Scope;
    use floem_rope::{Interval, Rope};
    use lapce_core::buffer::rope_text::RopeTextVal;

    use super::{EditorLocation, EditorPosition, JumpLists, JumpsThen};

    #[test]
    fn a_saved_offset_is_held_within_a_text_that_changed_since() {
        let text = RopeTextVal::new(Rope::from("a\u{e9}b"));
        let offsets = [1, 2, 3, 4, 9]
            .map(|offset| EditorPosition::Offset(offset).to_offset(&text));
        assert_eq!(offsets, [1, 1, 3, 4, 4]);
    }
}
