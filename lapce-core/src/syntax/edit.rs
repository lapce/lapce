use floem_editor_core::buffer::rope_text::{RopeText, RopeTextRef};
use lapce_xi_rope::{
    Rope, RopeDelta, RopeInfo,
    delta::{DeltaElement, InsertDelta},
    multiset::{CountMatcher, Subset},
};
use tree_sitter::Point;

#[derive(Clone)]
pub struct SyntaxEdit(pub(crate) Vec<tree_sitter::InputEdit>);

impl SyntaxEdit {
    pub fn new(edits: Vec<tree_sitter::InputEdit>) -> Self {
        Self(edits)
    }

    pub fn from_delta(text: &Rope, delta: RopeDelta) -> SyntaxEdit {
        let (ins_delta, deletes) = delta.factor();

        Self::from_factored_delta(text, &ins_delta, &deletes)
    }

    pub fn from_factored_delta(
        text: &Rope,
        ins_delta: &InsertDelta<RopeInfo>,
        deletes: &Subset,
    ) -> SyntaxEdit {
        let deletes = deletes.transform_expand(&ins_delta.inserted_subset());

        let mut edits = Vec::new();

        let mut insert_edits = Vec::new();
        // Two inserts without a copy between them stand at one place of the old text.
        let mut old_offset = 0;
        for element in &ins_delta.els {
            match element {
                DeltaElement::Copy(_, end) => old_offset = *end,
                DeltaElement::Insert(inserted) => {
                    insert_edits
                        .push(create_insert_edit(text, old_offset, inserted));
                }
            }
        }
        insert_edits.reverse();
        edits.append(&mut insert_edits);

        let text = ins_delta.apply(text);
        let mut delete_edits: Vec<tree_sitter::InputEdit> = deletes
            .range_iter(CountMatcher::NonZero)
            .map(|(start, end)| create_delete_edit(&text, start, end))
            .collect();
        delete_edits.reverse();
        edits.append(&mut delete_edits);

        SyntaxEdit::new(edits)
    }
}

fn point_at_offset(text: &Rope, offset: usize) -> Point {
    let text = RopeTextRef::new(text);
    let line = text.line_of_offset(offset);
    let col = offset - text.offset_of_line(line);
    Point::new(line, col)
}

fn traverse(point: Point, text: &str) -> Point {
    let Point {
        mut row,
        mut column,
    } = point;

    for ch in text.chars() {
        if ch == '\n' {
            row += 1;
            column = 0;
        } else {
            column += ch.len_utf8();
        }
    }
    Point { row, column }
}

pub fn create_insert_edit(
    old_text: &Rope,
    start: usize,
    inserted: &Rope,
) -> tree_sitter::InputEdit {
    let start_position = point_at_offset(old_text, start);
    tree_sitter::InputEdit {
        start_byte: start,
        old_end_byte: start,
        new_end_byte: start + inserted.len(),
        start_position,
        old_end_position: start_position,
        new_end_position: traverse(
            start_position,
            &inserted.slice_to_cow(0..inserted.len()),
        ),
    }
}

pub fn create_delete_edit(
    old_text: &Rope,
    start: usize,
    end: usize,
) -> tree_sitter::InputEdit {
    let start_position = point_at_offset(old_text, start);
    let end_position = point_at_offset(old_text, end);
    tree_sitter::InputEdit {
        start_byte: start,
        // The old end byte position was at the end
        old_end_byte: end,
        // but since we're deleting everything up to it, it gets 'moved' to where we start
        new_end_byte: start,

        start_position,
        old_end_position: end_position,
        new_end_position: start_position,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, atomic::AtomicUsize};

    use lapce_xi_rope::{Delta, Interval, Rope, RopeDelta};
    use tree_sitter::{InputEdit, Point};

    use super::SyntaxEdit;
    use crate::{
        buffer::{Buffer, rope_text::RopeText},
        cursor::CursorAffinity,
        editor::EditType,
        selection::{SelRegion, Selection},
        syntax::{SyntaxLayers, highlight::HighlightConfiguration},
    };

    /// A column counts the bytes from the start of its line.
    #[test]
    fn an_edit_has_the_places_of_its_ends() {
        let text = Rope::from("one\ntwo \u{5b57} three\nfour");
        let in_two = text.offset_of_line(1) + 4;
        let point = Point::new;
        for (from, to, new, places) in [
            (in_two, in_two, "a\u{f6}", [(1, 4), (1, 4), (1, 7)]),
            (in_two, in_two, "a\n\u{5b57}b", [(1, 4), (1, 4), (2, 4)]),
            (in_two, in_two + 3, "", [(1, 4), (1, 7), (1, 4)]),
            (2, in_two, "", [(0, 2), (1, 4), (0, 2)]),
            (text.len(), text.len(), "x", [(2, 4), (2, 4), (2, 5)]),
        ] {
            let interval = Interval::new(from, to);
            let delta = Delta::simple_edit(interval, Rope::from(new), text.len());
            let SyntaxEdit(edits) = SyntaxEdit::from_delta(&text, delta);
            let [edit] = edits.as_slice() else {
                panic!("{} edits", edits.len());
            };
            let found = [
                edit.start_position,
                edit.old_end_position,
                edit.new_end_position,
            ];
            let places = places.map(|(row, column)| point(row, column));
            assert_eq!(found, places, "{from}..{to} for {new:?}");
        }
    }

    /// The bytes of the text after each edit, the one before them first. Those that an edit puts in
    /// are as `new` has them.
    fn texts_between(old: &str, new: &str, edits: &[InputEdit]) -> Vec<Vec<u8>> {
        let mut ids: Vec<usize> = (0..old.len()).collect();
        let mut texts = vec![ids.clone()];
        let mut next_id = old.len();
        for edit in edits {
            let put_in = edit.new_end_byte - edit.start_byte;
            let put_in_ids = next_id..next_id + put_in;
            next_id += put_in;
            ids.splice(edit.start_byte..edit.old_end_byte, put_in_ids);
            texts.push(ids.clone());
        }
        assert_eq!(ids.len(), new.len(), "the length after {edits:?}");
        let mut bytes = old.as_bytes().to_vec();
        bytes.resize(next_id, b'?');
        for (id, byte) in ids.iter().zip(new.bytes()) {
            if *id < old.len() {
                assert_eq!(bytes[*id], byte, "{old:?} to {new:?} by {edits:?}");
            }
            bytes[*id] = byte;
        }
        let as_bytes = |ids: Vec<usize>| ids.iter().map(|id| bytes[*id]).collect();
        texts.into_iter().map(as_bytes).collect()
    }

    /// Claims that the edits make the new text of the old one, each place given in bytes and in rows
    /// and columns.
    #[track_caller]
    fn assert_leads_to(old: &Rope, delta: &RopeDelta) {
        let SyntaxEdit(edits) = SyntaxEdit::from_delta(old, delta.clone());
        let new = delta.apply(old).to_string();
        let texts = texts_between(&old.to_string(), &new, &edits);
        let point = |text: &[u8], offset: usize| {
            let before = &text[..offset];
            let line = before.iter().rposition(|byte| *byte == b'\n');
            let row = before.iter().filter(|byte| **byte == b'\n').count();
            Point::new(row, offset - line.map_or(0, |at| at + 1))
        };
        for (edit, between) in edits.iter().zip(texts.windows(2)) {
            let places = [
                point(&between[0], edit.start_byte),
                point(&between[0], edit.old_end_byte),
                point(&between[1], edit.new_end_byte),
            ];
            let given = [
                edit.start_position,
                edit.old_end_position,
                edit.new_end_position,
            ];
            assert_eq!(given, places, "{old:?} to {new:?} by {edits:?}");
        }
    }

    /// The numbers of a seed.
    struct Random(u64);

    impl Random {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as usize % n
        }

        /// Where a letter of `text` begins or it ends.
        fn place(&mut self, text: &Rope) -> usize {
            let offset = self.below(text.len() + 1);
            text.at_or_prev_codepoint_boundary(offset).unwrap_or(0)
        }

        /// Carets and selections, of which many begin where another ends.
        fn selection(&mut self, text: &Rope) -> Selection {
            let count = 1 + self.below(4);
            let mut places: Vec<_> =
                (0..count + 1).map(|_| self.place(text)).collect();
            places.sort();
            let mut selection = Selection::new();
            for ends in places.windows(2) {
                let from = if self.below(3) == 0 { ends[1] } else { ends[0] };
                selection.add_region(SelRegion::new(
                    from,
                    ends[1],
                    CursorAffinity::Backward,
                    None,
                ));
            }
            selection
        }
    }

    #[test]
    fn the_edits_of_any_change_lead_to_the_new_text() {
        const PARTS: [&str; 6] =
            ["", "a", "\n", "\u{5b57}", "b\u{f6}\n", "\u{2192}\nc\n"];
        for seed in 1..=300 {
            let mut random = Random(seed * 0x9e37_79b9);
            let mut buffer = Buffer::new("one\ntwo \u{5b57}\n\u{2192}\nfour\n");
            for _ in 0..30 {
                let old = buffer.text().clone();
                let change = match random.below(5) {
                    0 => buffer.do_undo().map(|undo| undo.1),
                    1 => buffer.do_redo().map(|redo| redo.1),
                    _ => {
                        let selection = random.selection(&old);
                        let part = PARTS[random.below(PARTS.len())];
                        buffer.reset_edit_type();
                        let edit = buffer.edit([(selection, part)], EditType::Other);
                        Some(edit.1)
                    }
                };
                if let Some(delta) = change {
                    assert_leads_to(&old, &delta);
                }
            }
        }
    }

    /// The undo puts in the two parts of the block, with the line that was gone before between them.
    #[test]
    fn a_block_that_comes_back_around_a_deleted_line_is_parsed() {
        let mut lines: Vec<_> = (0..12)
            .map(|n| format!("\"{}\", {n},\n", "\u{2192}".repeat(n % 5)))
            .collect();
        let mut buffer = Buffer::new(format!("[\n{}1]", lines.concat()));
        let config = HighlightConfiguration::new(
            tree_sitter_json::language(),
            "(string) @string",
            "",
            "",
        );
        let config = Arc::new(config.unwrap());
        let mut layers = SyntaxLayers::new(Some(buffer.text()), config.clone());
        let nodes = |layers: &SyntaxLayers| {
            let root = layers.try_tree().unwrap().root_node();
            let mut cursor = root.walk();
            let mut nodes = vec![(root.kind(), root.range())];
            while cursor.goto_first_child() || cursor.goto_next_sibling() || {
                while cursor.goto_parent() && !cursor.goto_next_sibling() {}
                cursor.node() != root
            } {
                nodes.push((cursor.node().kind(), cursor.node().range()));
            }
            nodes
        };
        let mut parse = |rev: u64, (old, delta): (Rope, RopeDelta)| {
            let text = delta.apply(&old);
            let edits = [SyntaxEdit::from_delta(&old, delta)];
            let flag = AtomicUsize::new(0);
            let parsed = layers.update(rev, rev + 1, &text, Some(&edits), &flag);
            assert_eq!(parsed, Ok(()));
            let anew = SyntaxLayers::new(Some(&text), config.clone());
            assert_eq!(nodes(&layers), nodes(&anew), "at {rev}");
        };
        for (rev, (from, to)) in [(5, 6), (3, 7)].into_iter().enumerate() {
            let start = |n: usize| 2 + lines[..n].concat().len();
            let affinity = CursorAffinity::Backward;
            let block = Selection::region(start(from), start(to), affinity);
            lines.drain(from..to);
            buffer.reset_edit_type();
            let (old, delta, _) = buffer.edit([(block, "")], EditType::Delete);
            parse(rev as u64, (old, delta));
        }
        let (old, delta, ..) = buffer.do_undo().unwrap();
        parse(2, (old, delta));
    }
}
