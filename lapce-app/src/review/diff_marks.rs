//! The marks in one difference of a review: which of its changes are reviewed, and which of its
//! lines a person has had in sight.

use std::{ops::Range, rc::Rc};

use floem::reactive::{
    Effect, Memo, ReactiveId, RwSignal, Scope, SignalGet, SignalTrack, SignalUpdate,
    SignalWith,
};
use floem_rope::Rope;
use lapce_core::buffer::diff::DiffLines;

use super::{
    Reviewing,
    all_marks::AllGiven,
    commented::CommentedWork,
    mark::{Lines, Reviewed},
    reviewed::{MarkedLines, ReviewedFiles, Whole},
    seen::{Seen, SeenFiles, Stamp},
};
use crate::editor::{
    DocSignal,
    changes::{Change, Changes},
    diff::ChangeStarts,
    diff_rows::Side,
};

/// What the differences of a window tab have for their marks.
#[derive(Clone)]
pub struct Marking {
    /// There from the start of the window tab on.
    pub files: RwSignal<Option<ReviewedFiles>>,
    seen: SeenFiles,
}

impl Marking {
    pub fn new(cx: Scope) -> Self {
        Self {
            files: cx.create_rw_signal(None),
            seen: Rc::default(),
        }
    }
}

/// Both texts of a difference as they are shown, None for a side that has no such file. Tracked.
pub type ShownOf = Rc<dyn Fn() -> [Option<(Stamp, Rope)>; 2]>;

/// What a changed line is drawn as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineMark {
    Open,
    /// The rest of its change is reviewed, or some of it.
    OpenInPart,
    Reviewed,
}

/// The texts of a difference, and what is told of them.
pub struct OfDiff {
    pub shown: ShownOf,
    pub changes: RwSignal<Vec<DiffLines>>,
    pub starts: ChangeStarts,
    pub docs: [DocSignal; 2],
    pub reviewing: RwSignal<Option<Reviewing>>,
    pub work: CommentedWork,
}

#[derive(Clone)]
pub struct DiffMarks {
    name: String,
    work: CommentedWork,
    files: ReviewedFiles,
    seen: SeenFiles,
    shown: ShownOf,
    lines: MarkedLines,
    /// What was marked and is not in `lines` yet.
    recent: RwSignal<[Lines; 2]>,
    marked: Memo<Rc<[Lines; 2]>>,
    changes: Memo<Rc<Changes>>,
    reviewed: Memo<Rc<Vec<Reviewed>>>,
}

/// How much of a change is marked.
fn reviewed(change: &Change, marked: &[Lines; 2]) -> Reviewed {
    let of_side = |side: usize| {
        let lines = change.lines[side].clone();
        lines.filter(|line| marked[side].contains(*line)).count()
    };
    let all = change.lines.iter().map(Range::len).sum::<usize>();
    match of_side(0) + of_side(1) {
        0 => Reviewed::None,
        marked if marked == all => Reviewed::All,
        _ => Reviewed::Part,
    }
}

impl DiffMarks {
    /// Of the file that has this name in the review, till `cx` ends.
    pub fn new(
        cx: Scope,
        marking: &Marking,
        name: String,
        of: OfDiff,
    ) -> Option<Self> {
        let files = marking.files.get()?;
        let shown = of.shown.clone();
        let texts = move || shown().map(|text| text.map(|(_, text)| text));
        let lines = MarkedLines::new(cx, &files, name.clone(), texts);
        let recent: RwSignal<[Lines; 2]> = cx.create_rw_signal(Default::default());
        {
            let lines = lines.clone();
            cx.create_effect(move |_| {
                lines.judged();
                if recent.with_untracked(|of| of.iter().any(|of| !of.is_empty())) {
                    recent.set(Default::default());
                }
            });
        }
        let marked = {
            let lines = lines.clone();
            cx.create_memo(move |_| {
                let marked = lines.judged().unwrap_or_default().marked;
                Rc::new(recent.with(|recent| match recent {
                    [old, new] if old.is_empty() && new.is_empty() => marked,
                    [old, new] => [marked[0].or(old), marked[1].or(new)],
                }))
            })
        };
        let OfDiff {
            changes,
            starts,
            docs,
            reviewing,
            work,
            ..
        } = of;
        let is_shown = cx.create_memo(move |_| {
            reviewing.with(Option::is_some)
                || marked.with(|marked| marked.iter().any(|of| !of.is_empty()))
        });
        let changes = cx.create_memo(move |_| {
            // Each letter would have the functions looked for anew.
            if !is_shown.get() {
                return Rc::default();
            }
            for doc in docs {
                let syntax = doc.get().syntax;
                syntax.track();
            }
            Rc::new(changes.with(|changes| Changes::new(changes, &starts())))
        });
        let reviewed = cx.create_memo(move |_| {
            let (changes, marked) = (changes.get(), marked.get());
            let all = changes.all().iter();
            Rc::new(all.map(|of| reviewed(of, &marked)).collect::<Vec<_>>())
        });
        Some(Self {
            name,
            work,
            files,
            seen: marking.seen.clone(),
            shown: of.shown,
            lines,
            recent,
            marked,
            changes,
            reviewed,
        })
    }

    /// From the root of the repository, with slashes.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Those of another file, or made anew, have another one.
    pub fn id(&self) -> ReactiveId {
        self.recent.id()
    }

    /// Whether the marks are worked out, tracked.
    pub fn is_known(&self) -> bool {
        self.lines.judged().is_some()
    }

    /// None while review is off and nothing is marked, tracked.
    pub fn changes(&self) -> Rc<Changes> {
        self.changes.get()
    }

    /// How far each of [`Self::changes`] is reviewed, tracked.
    pub fn reviewed(&self) -> Rc<Vec<Reviewed>> {
        self.reviewed.get()
    }

    /// Tells of anything that [`Self::of_line`] goes by.
    pub fn track(&self) {
        self.marked.track();
        self.reviewed.track();
    }

    pub fn of_line(&self, side: Side, line: usize) -> LineMark {
        let is_marked =
            |marked: &Rc<[Lines; 2]>| marked[side as usize].contains(line);
        if self.marked.with_untracked(is_marked) {
            return LineMark::Reviewed;
        }
        let at = self
            .changes
            .with_untracked(|changes| changes.at(side, line, false).start);
        let of = self.reviewed.with_untracked(|all| all.get(at).copied());
        match of {
            Some(Reviewed::Part) => LineMark::OpenInPart,
            _ => LineMark::Open,
        }
    }

    /// Marks the changed ones of `lines`, or takes their marks off, in the texts that are shown.
    /// `done` hears what got a mark.
    pub fn act(
        &self,
        lines: [Lines; 2],
        what: Whole,
        done: impl FnOnce(AllGiven) + 'static,
    ) {
        let texts = Effect::untrack(|| (self.shown)());
        let texts = texts.map(|text| text.map(|(_, text)| text));
        let recent = self.recent;
        let marked = lines.clone();
        self.files
            .act_on_lines(&self.name, texts, lines, what, move |given| {
                if what == Whole::Mark && given.iter().any(|(_, of)| !of.is_empty())
                {
                    // It can be closed by now.
                    recent.try_update(|[old, new]| {
                        (*old, *new) = (old.or(&marked[0]), new.or(&marked[1]));
                    });
                }
                done(given);
            });
    }

    /// As [`Self::act`], and has it be taken back with the last things that were done.
    pub fn act_as_a_person(&self, lines: [Lines; 2], what: Whole) {
        let work = self.work;
        self.act(lines, what, move |given| work.has_marked(given));
    }

    /// What was in sight of the texts that are shown.
    pub fn with_seen<T>(&self, read: impl FnOnce(&mut Seen) -> T) -> T {
        let texts = Effect::untrack(|| (self.shown)());
        let mut all = self.seen.borrow_mut();
        let seen = all.entry(self.name.clone()).or_default();
        let texts = texts.each_ref();
        seen.follow(texts.map(|of| of.as_ref().map(|(stamp, text)| (*stamp, text))));
        read(seen)
    }
}

/// The lines of a change.
pub fn lines_of(change: &Change) -> [Lines; 2] {
    change.lines.clone().map(Lines::from)
}
