use std::{borrow::Cow, ops::Range, path::PathBuf, str::FromStr};

use floem::{
    reactive::{RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
    views::editor::id::EditorId,
};
use floem_rope::{DeltaElement, Rope, RopeDelta, Transformer};
use lapce_core::{
    buffer::{Buffer, rope_text::RopeText},
    rope_text_pos::RopeTextPosition,
    selection::Selection,
};
use lsp_types::{InlineCompletionTriggerKind, InsertTextFormat};

use crate::{config::LapceConfig, doc::Doc, editor::EditorData, snippet::Snippet};

// TODO: we could integrate completion lens with this, so it is considered at the same time

/// Redefinition of lsp types inline completion item with offset range
#[derive(Debug, Clone)]
pub struct InlineCompletionItem {
    /// The text to replace the range with.
    pub insert_text: String,
    /// Text used to decide if this inline completion should be shown.
    pub filter_text: Option<String>,
    /// The offsets in the document's text of now that it takes the place of. What is typed at its
    /// end belongs to it.
    pub range: Range<usize>,
    pub command: Option<lsp_types::Command>,
    pub insert_text_format: Option<InsertTextFormat>,
}
impl InlineCompletionItem {
    /// `offset` is the place it was asked for.
    pub fn from_lsp(
        buffer: &Buffer,
        item: lsp_types::InlineCompletionItem,
        offset: usize,
    ) -> Self {
        let range = item.range.map_or(offset..offset, |r| {
            let start = buffer.offset_of_position(&r.start);
            let end = buffer.offset_of_position(&r.end);
            start..end.max(start)
        });
        Self {
            insert_text: item.insert_text,
            filter_text: item.filter_text,
            range,
            command: item.command,
            insert_text_format: item.insert_text_format,
        }
    }

    pub fn apply(&self, editor: &EditorData) -> anyhow::Result<()> {
        let text_format = self
            .insert_text_format
            .unwrap_or(InsertTextFormat::PLAIN_TEXT);

        let affinity = editor.cursor().with_untracked(|c| c.affinity());
        let selection =
            Selection::region(self.range.start, self.range.end, affinity);

        match text_format {
            InsertTextFormat::PLAIN_TEXT => editor.do_edit(
                &selection,
                &[(selection.clone(), self.insert_text.as_str())],
            ),
            InsertTextFormat::SNIPPET => {
                editor.completion_apply_snippet(
                    &self.insert_text,
                    &selection,
                    Vec::new(),
                    self.range.start,
                )?;
            }
            _ => {
                // We don't know how to support this text format
            }
        }

        Ok(())
    }

    /// The part of it that `text` does not have yet, and the offset where that goes. `None` if
    /// there is none, or if the text in its range is not from it.
    fn missing(&self, text: &Rope) -> Option<(String, usize)> {
        let insert = match self
            .insert_text_format
            .unwrap_or(InsertTextFormat::PLAIN_TEXT)
        {
            InsertTextFormat::PLAIN_TEXT => Cow::Borrowed(&self.insert_text),
            InsertTextFormat::SNIPPET => {
                Cow::Owned(Snippet::from_str(&self.insert_text).ok()?.text())
            }
            // We don't know how to support this text format
            _ => return None,
        };
        let there = text.slice_to_cow(self.range.clone());
        let start: usize = insert
            .chars()
            .zip(there.chars())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum();
        // A range can go on behind the caret, as to a bracket that was closed by itself.
        let missing = insert[start..].strip_suffix(&there[start..])?;
        (!missing.is_empty())
            .then(|| (missing.to_string(), self.range.start + start))
    }

    /// Has it go along with an edit. False if what is before it is gone, which it was for.
    fn apply_delta(&mut self, delta: &RopeDelta) -> bool {
        let start = self.range.start;
        let stays = delta.els.iter().any(|el| match el {
            DeltaElement::Copy(from, to) => {
                start == 0 || (*from < start && start <= *to)
            }
            DeltaElement::Insert(_) => false,
        });
        if !stays && delta.base_len > 0 {
            return false;
        }
        let mut transformer = Transformer::new(delta);
        self.range = transformer.transform(start, false)
            ..transformer.transform(self.range.end, true);
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineCompletionStatus {
    /// The inline completion is not active.
    Inactive,
    /// The inline completion is active and is waiting for the server to respond.
    Started,
    /// The inline completion is active and has received a response from the server.
    Active,
}

#[derive(Clone)]
pub struct InlineCompletionData {
    pub status: InlineCompletionStatus,
    /// The active inline completion index in the list of completions.
    pub active: RwSignal<usize>,
    pub items: im::Vector<InlineCompletionItem>,
    pub path: PathBuf,
    /// The last request's. An answer to an earlier one comes too late.
    request_id: usize,
    /// The editor of the last request, with its text's revision and its caret's offset, and why the
    /// request was made.
    asked: Option<((EditorId, u64, usize), InlineCompletionTriggerKind)>,
}
impl InlineCompletionData {
    pub fn new(cx: Scope) -> Self {
        Self {
            status: InlineCompletionStatus::Inactive,
            active: cx.create_rw_signal(0),
            items: im::vector![],
            path: PathBuf::new(),
            request_id: 0,
            asked: None,
        }
    }

    pub fn current_item(&self) -> Option<&InlineCompletionItem> {
        let active = self.active.get_untracked();
        self.items.get(active)
    }

    pub fn next(&mut self) {
        if !self.items.is_empty() {
            let next_index = (self.active.get_untracked() + 1) % self.items.len();
            self.active.set(next_index);
        }
    }

    pub fn previous(&mut self) {
        if !self.items.is_empty() {
            let prev_index = if self.active.get_untracked() == 0 {
                self.items.len() - 1
            } else {
                self.active.get_untracked() - 1
            };
            self.active.set(prev_index);
        }
    }

    pub fn cancel(&mut self) {
        if self.status == InlineCompletionStatus::Inactive {
            return;
        }

        self.items.clear();
        self.status = InlineCompletionStatus::Inactive;
    }

    /// Notes that a server is asked, and returns the number to give to [`Self::receive`].
    /// `at` is where, as in [`Self::unanswered_at`].
    pub fn request(
        &mut self,
        at: (EditorId, u64, usize),
        kind: InlineCompletionTriggerKind,
    ) -> usize {
        self.status = InlineCompletionStatus::Started;
        self.asked = Some((at, kind));
        self.request_id += 1;
        self.request_id
    }

    /// Whether the answer to `request_id` is still waited for.
    pub fn waits_for(&self, request_id: usize) -> bool {
        self.status != InlineCompletionStatus::Inactive
            && self.request_id == request_id
    }

    /// Why the last request was made, if no server has answered it and it was for this editor,
    /// revision of its text and offset.
    pub fn unanswered_at(
        &self,
        at: (EditorId, u64, usize),
    ) -> Option<InlineCompletionTriggerKind> {
        let (asked_at, kind) = self.asked?;
        let is_waiting = self.status == InlineCompletionStatus::Started;
        (is_waiting && asked_at == at).then_some(kind)
    }

    /// Takes `items` for the file at `path`, the first as the active one.
    pub fn receive(
        &mut self,
        items: im::Vector<InlineCompletionItem>,
        path: PathBuf,
    ) {
        self.items = items;
        self.active.set(0);
        self.status = InlineCompletionStatus::Active;
        self.path = path;
    }

    /// Has the items go along with an edit of their file.
    pub fn apply_delta(&mut self, delta: &RopeDelta) {
        if !self.items.iter_mut().all(|item| item.apply_delta(delta)) {
            self.items.clear();
        }
    }

    /// Has `doc`, the file that the items are for, show what it lacks of the active one.
    pub fn show(&self, config: &LapceConfig, doc: &Doc) {
        let missing = self
            .current_item()
            .filter(|_| config.editor.enable_inline_completion)
            .and_then(|item| {
                doc.buffer.with_untracked(|buffer| {
                    let (text, offset) = item.missing(buffer.text())?;
                    let (line, col) = buffer.offset_to_line_col(offset);
                    Some((text, line, col))
                })
            });
        match missing {
            Some((text, line, col)) => doc.set_inline_completion(text, line, col),
            None => doc.clear_inline_completion(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use floem::{reactive::Scope, views::editor::id::EditorId};
    use floem_rope::{Rope, RopeDelta};
    use lsp_types::{InlineCompletionTriggerKind, InsertTextFormat};

    use super::{InlineCompletionData, InlineCompletionItem};

    fn item(insert: &str, range: Range<usize>) -> InlineCompletionItem {
        InlineCompletionItem {
            insert_text: insert.to_string(),
            filter_text: None,
            range,
            command: None,
            insert_text_format: None,
        }
    }

    fn missing(
        insert: &str,
        text: &str,
        range: Range<usize>,
    ) -> Option<(String, usize)> {
        item(insert, range).missing(&Rope::from(text))
    }

    #[test]
    fn an_item_shows_what_its_range_lacks() {
        let some = |text: &str, offset| Some((text.to_string(), offset));
        assert_eq!(missing("println", "a ", 2..2), some("println", 2));
        assert_eq!(missing("println", "a pri b", 2..5), some("ntln", 5));
        assert_eq!(missing("\u{f6}\u{df}e", "\u{f6}", 0..2), some("\u{df}e", 2));
        // The same first byte is not the same letter.
        assert_eq!(missing("\u{f6}", "\u{e4}", 0..2), None);
        assert_eq!(missing("f(a, b)", "f()", 0..3), some("a, b", 2));
        assert_eq!(missing("println", "x", 0..1), None);
        assert_eq!(missing("println", "println", 0..7), None);
        let mut snippet = item("f(${1:a})", 0..1);
        snippet.insert_text_format = Some(InsertTextFormat::SNIPPET);
        assert_eq!(snippet.missing(&Rope::from("f")), some("(a)", 1));
    }

    /// The range of an item at `range` of `text`, once `new` is in the place of `edited`.
    fn moved(
        text: &str,
        range: Range<usize>,
        edited: Range<usize>,
        new: &str,
    ) -> Option<Range<usize>> {
        let mut item = item("", range);
        let delta = RopeDelta::simple_edit(edited, Rope::from(new), text.len());
        item.apply_delta(&delta).then_some(item.range)
    }

    #[test]
    fn an_item_goes_along_with_edits_until_its_place_is_gone() {
        assert_eq!(moved("ab", 1..1, 1..1, "x"), Some(1..2), "typed at it");
        assert_eq!(moved("ab", 1..2, 2..2, "x"), Some(1..3), "typed behind it");
        assert_eq!(
            moved("ab", 1..2, 1..2, ""),
            Some(1..1),
            "what was typed goes"
        );
        assert_eq!(moved("ab", 1..1, 0..0, "xyz"), Some(4..4), "before it");
        assert_eq!(moved("ab", 1..1, 2..2, "x"), Some(1..1), "after it");
        assert_eq!(moved("ab", 0..0, 1..2, ""), Some(0..0), "after a first one");
        assert_eq!(moved("", 0..0, 0..0, "x"), Some(0..1), "in an empty file");
        assert_eq!(moved("ab", 1..1, 0..1, ""), None, "the letter before it");
        assert_eq!(moved("ab", 0..0, 0..2, "x"), None, "the whole text");
    }

    #[test]
    fn an_answer_is_waited_for_until_the_next_request_or_a_cancel() {
        let mut data = InlineCompletionData::new(Scope::new());
        let at = (EditorId::next(), 1, 0);
        let first = data.request(at, InlineCompletionTriggerKind::Automatic);
        assert!(data.waits_for(first));
        let second = data.request(at, InlineCompletionTriggerKind::Automatic);
        assert!(!data.waits_for(first) && data.waits_for(second));
        data.cancel();
        assert!(!data.waits_for(second));
        assert!(data.request(at, InlineCompletionTriggerKind::Automatic) != second);
    }
}
