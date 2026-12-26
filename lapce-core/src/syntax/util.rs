use lapce_xi_rope::{Rope, rope::ChunkIter};
use tree_sitter::TextProvider;

pub struct RopeChunksIterBytes<'a> {
    chunks: ChunkIter<'a>,
}
impl<'a> Iterator for RopeChunksIterBytes<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<Self::Item> {
        self.chunks.next().map(str::as_bytes)
    }
}

/// This allows tree-sitter to iterate over our Rope without us having to convert it into
/// a contiguous byte-list.
pub struct RopeProvider<'a>(pub &'a Rope);
impl<'a> TextProvider<&'a [u8]> for RopeProvider<'a> {
    type I = RopeChunksIterBytes<'a>;

    fn text(&mut self, node: tree_sitter::Node) -> Self::I {
        let edge = |offset: usize| {
            let offset = offset.min(self.0.len());
            self.0.at_or_prev_codepoint_boundary(offset).unwrap_or(0)
        };
        let (start, end) = (edge(node.start_byte()), edge(node.end_byte()));
        let chunks = self.0.iter_chunks(start.min(end)..end);
        RopeChunksIterBytes { chunks }
    }
}

/// Some of the text from `offset` on, or nothing at its end.
///
/// Tree-sitter calls this from C, which a panic can't pass: Lapce would end. The offset of a wrong
/// edit can be inside of a letter.
pub(super) fn bytes_from(text: &Rope, offset: usize) -> &[u8] {
    if offset >= text.len() {
        return &[];
    }
    let edge = text.at_or_prev_codepoint_boundary(offset).unwrap_or(0);
    let chunk = text.iter_chunks(edge..).next().unwrap_or_default();
    chunk.as_bytes().get(offset - edge..).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, atomic::AtomicUsize};

    use lapce_xi_rope::Rope;
    use tree_sitter::{InputEdit, Parser, Point, TextProvider};

    use super::{RopeProvider, bytes_from};
    use crate::syntax::{
        SyntaxLayers, edit::SyntaxEdit, highlight::HighlightConfiguration,
    };

    #[test]
    fn the_bytes_from_any_offset_are_those_of_the_text() {
        let text = "\u{5b57}a\u{f6}\n\u{1f980}".repeat(400);
        let rope = Rope::from(&text);
        for offset in 0..text.len() + 3 {
            let mut bytes = text.as_bytes().get(offset..).unwrap_or_default();
            let mut at = offset;
            loop {
                let some = bytes_from(&rope, at);
                assert!(bytes.starts_with(some), "{offset}");
                if some.is_empty() {
                    break;
                }
                at += some.len();
                bytes = &bytes[some.len()..];
            }
            assert_eq!(bytes, b"", "{offset}");
        }
    }

    /// The node of one text asks for its part of another.
    #[test]
    fn a_node_of_another_text_has_some_whole_letters() {
        let mut parser = Parser::new();
        parser.set_language(&tree_sitter_json::language()).unwrap();
        let tree = parser.parse("[\"a\", \"b\", 1234]", None).unwrap();
        let array = tree.root_node().child(0).unwrap();
        for text in [
            "",
            "\u{5b57}\u{2192}",
            "\u{1f980}\u{5b57}\u{2192}\u{1f980}\u{1f980}",
        ] {
            let rope = Rope::from(text);
            for n in 0..array.child_count() {
                let node = array.child(n).unwrap();
                let chunks = RopeProvider(&rope).text(node);
                let found = chunks.collect::<Vec<_>>().concat();
                assert!(text.contains(std::str::from_utf8(&found).unwrap()));
            }
        }
    }

    #[test]
    fn a_wrong_edit_does_not_end_the_process() {
        let old = "[\"a\", \"b\", \"c\"]";
        let config = HighlightConfiguration::new(
            tree_sitter_json::language(),
            "(string) @string",
            "",
            "",
        );
        let config = Arc::new(config.unwrap());
        let new = Rope::from("[\"\u{5b57}\", \"\u{5b57}\u{2192}\", 1]");
        for start in 0..=old.len() {
            for put_in in 0..12 {
                let at = |offset| Point::new(0, offset);
                let edit = SyntaxEdit::new(vec![InputEdit {
                    start_byte: start,
                    old_end_byte: start,
                    new_end_byte: start + put_in,
                    start_position: at(start),
                    old_end_position: at(start),
                    new_end_position: at(start + put_in),
                }]);
                let mut layers =
                    SyntaxLayers::new(Some(&Rope::from(old)), config.clone());
                let flag = AtomicUsize::new(0);
                let parsed = layers.update(0, 1, &new, Some(&[edit]), &flag);
                assert_eq!(parsed, Ok(()), "{start} {put_in}");
            }
        }
    }
}
