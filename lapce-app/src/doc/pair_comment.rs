use std::{collections::BTreeSet, ops::Range};

use floem_rope::{Rope, RopeDelta};
use lapce_core::{
    buffer::{Buffer, InvalLines, rope_text::RopeText},
    cursor::{Cursor, CursorAffinity},
    editor::EditType,
    selection::{SelRegion, Selection},
};

use super::move_cursor;

/// Toggles the comment of each line that `cursor` touches, in a language whose comments have an
/// end: `start` and `end` are put around the line, or taken off once every line has them.
pub fn toggle(
    cursor: &mut Cursor,
    buffer: &mut Buffer,
    start: &str,
    end: &str,
) -> Vec<(Rope, RopeDelta, InvalLines)> {
    let lines: Vec<_> = touched(cursor, buffer)
        .into_iter()
        .filter_map(|line| Line::new(buffer, line))
        .collect();
    let Some(indent) = lines.iter().map(|line| line.indent).min() else {
        return Vec::new();
    };
    let marks: Option<Vec<_>> =
        lines.iter().map(|line| line.marks(start, end)).collect();
    if let Some(marks) = marks {
        let mut selection = Selection::new();
        for marks in marks.iter().flatten() {
            selection.add_region(region(marks.start, marks.end));
        }
        let edit = buffer.edit([(&selection, "")], EditType::ToggleComment);
        cursor.apply_delta(&edit.1);
        return vec![edit];
    }

    let (before, after) = (format!("{start} "), format!(" {end}"));
    let (mut starts, mut ends) = (Selection::new(), Selection::new());
    let begin = |line: &Line| line.offset + line.text.floor_char_boundary(indent);
    for line in &lines {
        starts.add_region(region(begin(line), begin(line)));
        ends.add_region(region(
            line.offset + line.text.len(),
            line.offset + line.text.len(),
        ));
    }
    let edit = buffer.edit(
        [(&starts, before.as_str()), (&ends, after.as_str())],
        EditType::ToggleComment,
    );
    // A caret at the end of a line stays at the end of its text, within the comment.
    move_cursor(cursor, |offset| {
        let begun = lines.iter().filter(|line| begin(line) <= offset);
        let ended = lines
            .iter()
            .filter(|line| line.offset + line.text.len() < offset);
        offset + begun.count() * before.len() + ended.count() * after.len()
    });
    cursor.horiz = None;
    vec![edit]
}

fn region(start: usize, end: usize) -> SelRegion {
    SelRegion::new(start, end, CursorAffinity::Backward, None)
}

/// A line that is not blank.
struct Line {
    offset: usize,
    /// Without its line break.
    text: String,
    indent: usize,
}

impl Line {
    fn new(buffer: &Buffer, line: usize) -> Option<Line> {
        let offset = buffer.offset_of_line(line);
        let text = buffer.slice_to_cow(offset..buffer.offset_of_line(line + 1));
        let text = text.trim_end_matches(['\r', '\n']).to_string();
        let indent = text.len() - text.trim_start().len();
        (indent < text.len()).then_some(Line {
            offset,
            text,
            indent,
        })
    }

    /// Where the comment that the whole line is has its start and its end, each with the space
    /// beside it. The end can be in a later line, or missing.
    fn marks(&self, start: &str, end: &str) -> Option<Vec<Range<usize>>> {
        let within = self.text[self.indent..].strip_prefix(start)?;
        let space = usize::from(within.starts_with(' '));
        let first = self.indent..self.indent + start.len() + space;
        let mut marks = vec![first.clone()];
        if let Some(text) = within.trim_end().strip_suffix(end) {
            // `/* a */ b /* c */` is two comments, and `/* a /* b */ c */` is a line with one that
            // was put into another. In `/* a */ */` the first end is of an earlier line's comment.
            let ended = text.find(end);
            if ended.is_some_and(|ended| {
                !text[..ended].contains(start) && text[ended..].contains(start)
            }) {
                return None;
            }
            let last = self.text.len() - within.len() + text.len();
            let is_spaced = last > first.end && text.ends_with(' ');
            marks.push(last - usize::from(is_spaced)..last + end.len());
        } else if within.contains(end) {
            return None;
        }
        let shift =
            |mark: Range<usize>| self.offset + mark.start..self.offset + mark.end;
        Some(marks.into_iter().map(shift).collect())
    }
}

/// The lines of the cursor. A selection that ends at the start of a line leaves that one out.
fn touched(cursor: &Cursor, buffer: &Buffer) -> BTreeSet<usize> {
    let mut lines = BTreeSet::new();
    for region in cursor.edit_selection(buffer).regions() {
        let first = buffer.line_of_offset(region.min());
        let last = buffer.line_of_offset(region.max());
        let is_at_start =
            last > first && region.max() == buffer.offset_of_line(last);
        lines.extend(first..=last - usize::from(is_at_start));
    }
    lines
}

#[cfg(test)]
mod tests {
    use lapce_core::{
        buffer::Buffer,
        cursor::{Cursor, CursorMode},
        selection::Selection,
    };

    use super::region;

    /// Toggles in `text`, where `|` is a caret and `[` to `]` a selection, and shows it so.
    fn toggled(text: &str, start: &str, end: &str) -> String {
        let (mut buffer, mut cursor) = read(text);
        super::toggle(&mut cursor, &mut buffer, start, end);
        shown(&buffer, &cursor)
    }

    fn read(text: &str) -> (Buffer, Cursor) {
        let (mut plain, mut selection) = (String::new(), Selection::new());
        let mut from = 0;
        for c in text.chars() {
            match c {
                '|' => selection.add_region(region(plain.len(), plain.len())),
                '[' => from = plain.len(),
                ']' => selection.add_region(region(from, plain.len())),
                c => plain.push(c),
            }
        }
        let cursor = Cursor::new(CursorMode::Insert(selection), None, None);
        (Buffer::new(plain), cursor)
    }

    fn shown(buffer: &Buffer, cursor: &Cursor) -> String {
        let mut text = buffer.to_string();
        let CursorMode::Insert(selection) = &cursor.mode else {
            panic!("another mode");
        };
        for region in selection.regions().iter().rev() {
            if region.is_caret() {
                text.insert(region.end, '|');
            } else {
                text.insert(region.max(), ']');
                text.insert(region.min(), '[');
            }
        }
        text
    }

    #[track_caller]
    fn there_and_back(text: &str, commented: &str) {
        assert_eq!(toggled(text, "/*", "*/"), commented);
        assert_eq!(toggled(commented, "/*", "*/"), text);
    }

    #[test]
    fn a_line_is_put_between_the_marks_and_taken_out_again() {
        there_and_back("a\n  col|or: red;\nb\n", "a\n  /* col|or: red; */\nb\n");
        there_and_back("a|", "/* a| */");
        there_and_back("|a  \n", "/* |a   */\n");
        there_and_back("\t全|部\r\nb\r\n", "\t/* 全|部 */\r\nb\r\n");
    }

    #[test]
    fn each_line_of_a_selection_has_its_own_marks_and_a_blank_one_none() {
        there_and_back(
            "[  a\n\n    b\n   \n  c\n]d\n",
            "[  /* a */\n\n  /*   b */\n   \n  /* c */\n]d\n",
        );
    }

    #[test]
    fn lines_get_the_marks_until_all_of_them_have_them() {
        let text = toggled("[/* a */\nb\n]", "/*", "*/");
        assert_eq!(text, "/* [/* a */ */\n/* b */\n]");
        assert_eq!(toggled(&text, "/*", "*/"), "[/* a */\nb\n]");
    }

    #[test]
    fn a_start_without_its_end_is_taken_off() {
        assert_eq!(toggled("/* a|: b;\n", "/*", "*/"), "a|: b;\n");
        assert_eq!(toggled("[/* a\n/* b */\n]", "/*", "*/"), "[a\nb\n]");
        assert_eq!(toggled("/*|\n", "/*", "*/"), "|\n");
    }

    #[test]
    fn marks_without_a_space_are_taken_off_too() {
        assert_eq!(toggled("/*a|*/\n", "/*", "*/"), "a|\n");
        assert_eq!(toggled("|/**/\n", "/*", "*/"), "|\n");
        assert_eq!(toggled("|/* */\n", "/*", "*/"), "|\n");
    }

    #[test]
    fn a_line_with_a_comment_in_it_is_not_one() {
        there_and_back("/* a */ |b\n", "/* /* a */ |b */\n");
        there_and_back("a |/* b */\n", "/* a |/* b */ */\n");
        assert_eq!(
            toggled("/* a */ |b /* c */\n", "/*", "*/"),
            "/* /* a */ |b /* c */ */\n"
        );
    }

    #[test]
    fn the_lines_of_a_longer_comment_come_back() {
        there_and_back(
            "[/* a\n   b */\nc {}\n]",
            "/* [/* a */\n/*    b */ */\n/* c {} */\n]",
        );
    }

    #[test]
    fn a_line_may_be_indented_with_wider_white_space() {
        there_and_back(
            "[  a\n\u{3000}\u{3000}b\n  c\n]",
            "[  /* a */\n/* \u{3000}\u{3000}b */\n  /* c */\n]",
        );
    }

    #[test]
    fn a_line_with_two_carets_has_the_marks_once() {
        there_and_back("a|b|\nc|\nd\n", "/* a|b| */\n/* c| */\nd\n");
    }

    #[test]
    fn nothing_is_done_to_blank_lines() {
        let (mut buffer, mut cursor) = read("[\n  \n]a\n");
        assert!(super::toggle(&mut cursor, &mut buffer, "/*", "*/").is_empty());
        assert!(super::toggle(&mut read("|").1, &mut buffer, "/*", "*/").is_empty());
    }

    #[test]
    fn one_undo_takes_all_marks_back() {
        let (mut buffer, mut cursor) = read("[a\nb\n]");
        super::toggle(&mut cursor, &mut buffer, "<!--", "-->");
        assert_eq!(buffer.to_string(), "<!-- a -->\n<!-- b -->\n");
        buffer.do_undo().unwrap();
        assert_eq!(buffer.to_string(), "a\nb\n");
    }
}
