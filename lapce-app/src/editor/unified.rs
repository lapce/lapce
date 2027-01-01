//! The two sides of a difference as one text: the lines that did not change once, and the removed
//! ones before the added ones. Its lines know the side and the line that they come from.

use std::{cell::Cell, ops::Range, path::PathBuf, rc::Rc};

use floem::reactive::{
    Effect, Memo, RwSignal, Scope, SignalGet, SignalTrack, SignalUpdate, SignalWith,
};
use floem_rope::{Rope, RopeInfo, tree::TreeBuilder};
use lapce_core::buffer::{
    diff::{DiffBothInfo, DiffLines},
    rope_text::RopeText,
};

use serde::{Deserialize, Serialize};

use super::{
    EditorData, EditorViewKind,
    diff::Commented,
    diff::{ChangeStarts, DiffInfo, rows},
    diff_lines::{Moved, moved_line},
    diff_rows::{DiffRows, Side},
    diff_scroll::{DiffScroll, Moves},
};
use crate::{
    doc::{Doc, DocContent},
    id::{DiffEditorId, EditorTabId},
    main_split::Editors,
    review::{commented::CommentsShown, diff_marks::DiffMarks},
    window_tab::CommonData,
};

/// How a difference is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffView {
    #[default]
    SideBySide,
    /// One column, with the lines hidden that are far from a change.
    Unified,
    /// One column with all lines.
    FullFile,
}

impl DiffView {
    pub fn next(self) -> DiffView {
        match self {
            DiffView::SideBySide => DiffView::Unified,
            DiffView::Unified => DiffView::FullFile,
            DiffView::FullFile => DiffView::SideBySide,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Alike,
    Removed,
    Added,
}

impl Kind {
    fn is_of(self, side: Side) -> bool {
        match self {
            Kind::Alike => true,
            Kind::Removed => side == Side::Left,
            Kind::Added => side == Side::Right,
        }
    }
}

/// Lines of one kind, one after the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    /// Its first line in the text of both.
    pub top: usize,
    pub len: usize,
    pub kind: Kind,
    /// Its first line on each side. For a side that has none of it, the line that comes next.
    starts: [usize; 2],
}

impl Run {
    pub fn lines(&self) -> Range<usize> {
        self.top..self.top + self.len
    }
}

/// Where the lines of the text of both come from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Table {
    runs: Vec<Run>,
}

impl Table {
    pub fn new(changes: &[DiffLines]) -> Table {
        Table {
            runs: runs(changes).map(|(run, _)| run).collect(),
        }
    }

    pub fn len(&self) -> usize {
        self.runs.last().map_or(0, |run| run.lines().end)
    }

    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    /// A line's own on each side.
    pub fn numbers(&self, line: usize) -> [Option<usize>; 2] {
        let after = self.runs.partition_point(|run| run.top <= line);
        let run = after.checked_sub(1).map(|i| self.runs[i]);
        let Some(run) = run.filter(|run| run.lines().contains(&line)) else {
            return [None, None];
        };
        Side::BOTH.map(|side| {
            let start = run.starts[side as usize];
            run.kind.is_of(side).then(|| start + line - run.top)
        })
    }

    /// The side that a line stands for, the new one if it is on both, and its line there.
    pub fn place(&self, line: usize) -> Option<(Side, usize)> {
        let [left, right] = self.numbers(line);
        let right = right.map(|line| (Side::Right, line));
        right.or(left.map(|line| (Side::Left, line)))
    }

    /// Where a line of a side is in the text of both.
    pub fn line_of(&self, side: Side, line: usize) -> Option<usize> {
        let start = |run: &Run| run.starts[side as usize];
        let after = self.runs.partition_point(|run| start(run) <= line);
        let mut before = self.runs[..after].iter().rev();
        // Those with none of this side start where the next one does.
        let run = before.find(|run| run.kind.is_of(side))?;
        let n = line - start(run);
        (n < run.len).then_some(run.top + n)
    }

    /// The line of a side that a line is, or else the nearest one before it that the side has.
    pub fn line_on(&self, side: Side, line: usize) -> usize {
        let after = self.runs.partition_point(|run| run.top <= line);
        let run = self.runs[..after].iter().rev().find_map(|run| {
            let n = line.min(run.lines().end - 1) - run.top;
            run.kind.is_of(side).then(|| run.starts[side as usize] + n)
        });
        run.unwrap_or(0)
    }

    /// The runs that changed and reach into `lines`.
    pub fn changed(&self, lines: Range<usize>) -> impl Iterator<Item = &Run> {
        let first = self
            .runs
            .partition_point(|run| run.lines().end <= lines.start);
        self.runs[first..]
            .iter()
            .take_while(move |run| run.top < lines.end)
            .filter(|run| run.kind != Kind::Alike)
    }

    /// The text of both, that `texts` are the sides of.
    pub fn text(&self, texts: [&Rope; 2]) -> Rope {
        let mut builder: TreeBuilder<RopeInfo> = TreeBuilder::new();
        for (i, run) in self.runs.iter().enumerate() {
            let side = run.kind.is_of(Side::Right) as usize;
            let (text, start) = (texts[side], run.starts[side]);
            let end = start + run.len;
            builder.push(
                text.subseq(text.offset_of_line(start)..text.offset_of_line(end)),
            );
            let is_open = end > text.last_line();
            if is_open && i + 1 < self.runs.len() {
                builder.push(Rope::from("\n"));
            }
        }
        builder.build()
    }
}

/// The runs of a difference, each with what of it is hidden.
fn runs(
    changes: &[DiffLines],
) -> impl Iterator<Item = (Run, Option<Range<usize>>)> + '_ {
    let mut top = 0;
    let mut at = [0, 0];
    let parts = changes.iter().flat_map(|change| match change {
        DiffLines::Left(lines) => {
            [Some((Kind::Removed, lines.len(), None)), None, None]
        }
        DiffLines::Right(lines) => {
            [Some((Kind::Added, lines.len(), None)), None, None]
        }
        DiffLines::Both(both) => {
            let [left, right] = [both.left.len(), both.right.len()];
            let alike = left.min(right);
            let skip = both.skip.clone();
            let skip = skip.map(|skip| skip.start..skip.end.min(alike));
            let skip = skip.filter(|skip| !skip.is_empty());
            [
                Some((Kind::Alike, alike, skip)),
                Some((Kind::Removed, left - alike, None)),
                Some((Kind::Added, right - alike, None)),
            ]
        }
    });
    parts
        .flatten()
        .filter(|(_, len, _)| *len > 0)
        .map(move |(kind, len, skip)| {
            let starts = at;
            let run = Run {
                top,
                len,
                kind,
                starts,
            };
            top += len;
            for side in Side::BOTH {
                at[side as usize] += if kind.is_of(side) { len } else { 0 };
            }
            (run, skip)
        })
}

/// The lines of the text of both as a difference of it with itself, which is how the table of rows
/// takes what is hidden and what is a change.
pub fn column(changes: &[DiffLines], shows_all: bool) -> Vec<DiffLines> {
    let mut column = Vec::new();
    let mut runs = runs(changes).peekable();
    while let Some((run, skip)) = runs.next() {
        if run.kind == Kind::Alike {
            column.push(DiffLines::Both(DiffBothInfo {
                left: run.lines(),
                right: run.lines(),
                skip: skip.filter(|_| !shows_all),
            }));
            continue;
        }
        let mut lines = run.lines();
        while let Some((next, _)) = runs.next_if(|(run, _)| run.kind != Kind::Alike)
        {
            lines.end = next.lines().end;
        }
        column.push(DiffLines::Left(lines.clone()));
        column.push(DiffLines::Right(lines));
    }
    column
}

/// What the text of both sides is made of: the two texts of one comparison.
pub struct Both {
    pub table: Table,
    docs: [Rc<Doc>; 2],
    texts: [Rope; 2],
    revs: [u64; 2],
}

impl Both {
    /// `texts` are the ones that `changes` is of, with their revisions.
    pub fn new(
        changes: &[DiffLines],
        docs: [Rc<Doc>; 2],
        texts: [(Rope, u64); 2],
    ) -> Both {
        let [(left, left_rev), (right, right_rev)] = texts;
        Both {
            table: Table::new(changes),
            docs,
            texts: [left, right],
            revs: [left_rev, right_rev],
        }
    }

    pub fn doc(&self, side: Side) -> &Rc<Doc> {
        &self.docs[side as usize]
    }

    /// Whether the sides still have the texts that this is of.
    pub fn is_current(&self) -> bool {
        let mut docs = self.docs.iter().zip(self.revs);
        docs.all(|(doc, rev)| doc.rev() == rev)
    }

    /// Where a line of the new side is.
    pub fn line_of_the_file(&self, line: usize) -> usize {
        let last = self.texts[1].last_line();
        self.table.line_of(Side::Right, line.min(last)).unwrap_or(0)
    }

    /// The line of the new side for one of a side, or the nearest one before it.
    pub fn line_in_the_file(&self, side: Side, line: usize) -> usize {
        match side {
            Side::Right => line,
            Side::Left => {
                let line = self.table.line_of(side, line).unwrap_or(0);
                self.table.line_on(Side::Right, line)
            }
        }
    }

    /// How many lines the longer side has.
    pub fn most_lines(&self) -> usize {
        let lines = |text: &Rope| text.last_line() + 1;
        lines(&self.texts[0]).max(lines(&self.texts[1]))
    }

    pub fn text(&self) -> Rope {
        self.table.text(self.texts.each_ref())
    }

    /// Where a line is once the sides have the texts of `now`, with their own lines moved so. For
    /// one that is gone it is the nearest one before it.
    fn line_in(&self, now: &Both, moved: &[Moved; 2], line: usize) -> usize {
        let mut docs = self.docs.iter().zip(&now.docs);
        if !docs.all(|(before, now)| Rc::ptr_eq(before, now)) {
            return 0;
        }
        let line_now = |line: usize| {
            let numbers = self.table.numbers(line);
            [Side::Right, Side::Left].into_iter().find_map(|side| {
                let line =
                    kept_line(&moved[side as usize], numbers[side as usize]?)?;
                now.table.line_of(side, line)
            })
        };
        (0..=line).rev().find_map(line_now).unwrap_or(0)
    }
}

/// Where `line` is after an edit, if it is still there.
fn kept_line(moved: &Moved, line: usize) -> Option<usize> {
    let is_there = moved.as_ref().is_none_or(|moved| {
        moved.iter().any(|change| {
            matches!(change, DiffLines::Both(both) if both.left.contains(&line))
        })
    });
    is_there.then(|| moved_line(moved, line))
}

/// The one column of a difference: a read only text of both sides, in an editor of its own.
#[derive(Clone)]
pub struct Unified {
    pub editor: EditorData,
    pub rows: Memo<Rc<DiffRows>>,
    pub scroll: DiffScroll,
    changes: RwSignal<Vec<DiffLines>>,
    shows_all: Rc<Cell<bool>>,
}

impl Unified {
    pub fn new(
        cx: Scope,
        diff: (EditorTabId, DiffEditorId),
        (comments, starts, marks): (
            &CommentsShown,
            ChangeStarts,
            RwSignal<Option<DiffMarks>>,
        ),
        (confirmed, is_shown): (RwSignal<bool>, RwSignal<bool>),
        path: PathBuf,
        editors: Editors,
        common: Rc<CommonData>,
    ) -> Unified {
        let content = DocContent::Both { path };
        let doc = Rc::new(Doc::new_content(cx, content, editors, common.clone()));
        let editor = editors.make_from_doc(
            cx,
            doc.clone(),
            None,
            Some(diff),
            Some(confirmed),
            common,
        );
        let changes = cx.create_rw_signal(Vec::new());
        editor.comments.set(Some(comments.clone()));
        let rows = rows(
            cx,
            changes.read_only(),
            Commented::follow(cx, comments, [&editor, &editor]),
            [&editor, &editor],
            move || is_shown.get(),
        );
        editor.kind.set(EditorViewKind::Diff(DiffInfo {
            is_file: false,
            is_right: true,
            changes: changes.read_only(),
            rows,
            starts: Rc::new(move || {
                let Some(both) = doc.both() else {
                    return Vec::new();
                };
                let starts = Side::BOTH.into_iter().zip(starts());
                let mut starts: Vec<_> = starts
                    .flat_map(|(side, lines)| {
                        let table = &both.table;
                        let line_of = move |line| table.line_of(side, line);
                        lines.into_iter().filter_map(line_of)
                    })
                    .collect();
                starts.sort_unstable();
                starts
            }),
            marks,
        }));
        let scroll = DiffScroll::new(
            cx,
            [editor.clone(), editor.clone()],
            rows,
            comments.clone(),
            || true,
        );
        Unified {
            editor,
            rows,
            scroll,
            changes,
            shows_all: Rc::default(),
        }
    }

    /// Draws the lines anew when a side does, as once its colours are known.
    pub fn follow_sides(&self, cx: Scope, sides: [EditorData; 2]) {
        let doc = self.editor.doc();
        cx.create_effect(move |_| {
            for side in &sides {
                side.doc_signal().get().cache_rev.track();
            }
            Effect::untrack(|| doc.renew_both());
        });
    }

    pub fn set_path(&self, path: PathBuf) {
        self.editor.doc().content.set(DocContent::Both { path });
    }

    pub fn shows_all(&self) -> bool {
        self.shows_all.get()
    }

    pub fn both(&self) -> Option<Rc<Both>> {
        self.editor.doc().both()
    }

    /// Goes on with another comparison. The rows of all lines that are shown are counted anew, also
    /// those of runs that did not change: a saving would go here, with the counts of these runs
    /// kept for where they are now.
    ///
    /// The caret and the view go along with an edit, which `moved` is of. Without one they are at the
    /// start.
    pub fn show(
        &self,
        both: Both,
        moved: Option<[Moved; 2]>,
        changes: &[DiffLines],
    ) {
        let both = Rc::new(both);
        let line_now: Moves = self.both().zip(moved).map(|(before, moved)| {
            let now = both.clone();
            Rc::new(move |line| before.line_in(&now, &moved, line)) as Rc<_>
        });
        Effect::batch(|| {
            let doc = self.editor.doc();
            doc.show_both(both, line_now.as_deref().unwrap_or(&|_| 0));
            self.scroll.moved.replace([line_now.clone(), line_now]);
            self.changes.set(column(changes, self.shows_all.get()));
            self.scroll.changes_have_come();
        });
    }

    /// Lets go of the comparison, as its documents are replaced.
    pub fn clear(&self) {
        Effect::batch(|| {
            self.editor.doc().show_neither();
            self.changes.set(Vec::new());
        });
    }

    /// Shows the lines of `changes` that are not hidden, or all.
    pub fn show_lines(&self, changes: &[DiffLines], shows_all: bool) {
        self.shows_all.set(shows_all);
        let column = column(changes, shows_all);
        if self.changes.with_untracked(|before| *before != column) {
            self.changes.set(column);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, atomic::AtomicU64};

    use super::*;
    use crate::editor::{
        diff_lines::{diff_lines, hide_far_lines},
        diff_rows::{DiffRows, Place},
    };

    struct Random(u64);

    impl Random {
        fn below(&mut self, end: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % end as u64) as usize
        }

        fn text(&mut self) -> String {
            let lines = self.below(30);
            let mut text: String = (0..lines)
                .map(|_| {
                    let line = ["", "a", "b", "é", "a b"][self.below(5)];
                    format!("{line}{}", ["\n", "\r\n"][self.below(8) / 7])
                })
                .collect();
            if self.below(3) == 0 {
                text += "end";
            }
            text
        }

        /// `text` with some lines taken out and some put in.
        fn edited(&mut self, text: &str) -> String {
            let mut edited = String::new();
            for line in text.split_inclusive('\n') {
                match self.below(8) {
                    0 => {}
                    1 => {
                        edited += "new\n";
                        edited += line;
                    }
                    2 => edited += "other\n",
                    _ => edited += line,
                }
            }
            edited
        }
    }

    fn compare(texts: [&Rope; 2]) -> Vec<DiffLines> {
        diff_lines(texts, 0, &Arc::new(AtomicU64::new(0))).unwrap()
    }

    /// The lines of a text without their ends.
    fn lines(text: &Rope) -> Vec<String> {
        (0..=text.last_line())
            .map(|line| {
                let line = text.line_content(line).to_string();
                line.trim_end_matches(['\r', '\n']).to_string()
            })
            .collect()
    }

    fn differences() -> impl Iterator<Item = ([Rope; 2], Vec<DiffLines>)> {
        let mut random = Random(0x2545_f491_4f6c_dd1d);
        (0..3000).map(move |n| {
            let left = random.text();
            let right = match n % 4 {
                0 => random.text(),
                _ => random.edited(&left),
            };
            let texts = [left, right].map(Rope::from);
            let mut changes = compare([&texts[0], &texts[1]]);
            if n % 2 == 0 {
                hide_far_lines(&mut changes);
            }
            (texts, changes)
        })
    }

    #[test]
    fn every_line_of_both_sides_is_there_once_and_in_order() {
        for (texts, changes) in differences() {
            let table = Table::new(&changes);
            let text = table.text([&texts[0], &texts[1]]);
            let both = lines(&text);
            assert_eq!(both.len(), table.len(), "{texts:?}");
            let sides = texts.each_ref().map(lines);
            let mut next = [0, 0];
            for (line, words) in both.iter().enumerate() {
                let numbers = table.numbers(line);
                assert_ne!(numbers, [None, None]);
                for side in Side::BOTH {
                    let i = side as usize;
                    if let Some(number) = numbers[i] {
                        assert_eq!(number, next[i], "{texts:?}");
                        next[i] += 1;
                        assert_eq!(&sides[i][number], words, "{texts:?}");
                        assert_eq!(table.line_of(side, number), Some(line));
                    }
                }
            }
            assert_eq!(next, sides.each_ref().map(Vec::len), "{texts:?}");
            assert_eq!(table.numbers(table.len()), [None, None]);
            for side in Side::BOTH {
                assert_eq!(table.line_of(side, next[side as usize]), None);
            }
        }
    }

    #[test]
    fn the_changed_runs_are_those_of_the_lines_of_one_side() {
        let mut random = Random(0x9e37_79b9_7f4a_7c15);
        for (_, changes) in differences() {
            let table = Table::new(&changes);
            let start = random.below(table.len() + 1);
            let view = start..start + random.below(12);
            let changed: Vec<_> = table.changed(view.clone()).collect();
            for line in view.start..view.end.min(table.len()) {
                let mut here =
                    changed.iter().filter(|run| run.lines().contains(&line));
                let kind = here.next().map(|run| run.kind);
                assert!(here.next().is_none());
                let wanted = match table.numbers(line) {
                    [Some(_), None] => Some(Kind::Removed),
                    [None, Some(_)] => Some(Kind::Added),
                    _ => None,
                };
                assert_eq!(kind, wanted);
            }
        }
    }

    #[test]
    fn one_column_hides_the_lines_that_two_hide() {
        for (_, changes) in differences() {
            let table = Table::new(&changes);
            let two = DiffRows::new(&changes, |_, _| 1);
            let one = DiffRows::new(&column(&changes, false), |_, _| 1);
            let all = DiffRows::new(&column(&changes, true), |_, _| 1);
            assert_eq!(all.height(), table.len());
            assert_eq!(all.bars().count(), 0);
            for line in 0..table.len() {
                assert_eq!(
                    all.at(Side::Right, line),
                    Place::Line { line, index: 0 }
                );
                let (side, number) = table.place(line).unwrap();
                assert_eq!(
                    one.hides(Side::Right, line),
                    two.hides(side, number),
                    "{changes:?}"
                );
            }
            let hidden = |rows: &DiffRows| {
                rows.bars().map(|(_, _, lines)| lines).collect::<Vec<_>>()
            };
            assert_eq!(hidden(&one), hidden(&two), "{changes:?}");
        }
    }
}
