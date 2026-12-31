//! Going through a review: a change is marked, and the next one shown that is not reviewed.

use std::{ops::Range, path::Path};

use floem::reactive::{
    Effect, Scope, SignalGet, SignalTrack, SignalUpdate, SignalWith,
};
use lapce_core::{buffer::rope_text::RopeText, cursor::Cursor, units::Function};
use lapce_rpc::source_control::ReviewFile;

use super::{
    ReviewData, Step,
    acts::OneAct,
    beside,
    diff_marks::{DiffMarks, lines_of},
    done::Done,
    mark::{Lines, Reviewed, ShownLines},
    mark_boxes::turned,
    reviewed::{AllReviewed, OnAll, Whole},
};
use crate::{
    caret_note::{MarkedFunction, Why},
    editor::{
        changes::{Change, Changes},
        diff::{DiffEditorData, Front},
        diff_rows::Side,
    },
    main_split::MainSplitData,
    panel::kind::PanelKind,
    window_tab::Focus,
};

/// What a key does with the changes that are to be reviewed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkStep {
    Change,
    Function,
    Next,
}

/// Where a person goes after the last change of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Then {
    /// To those of the file that are left before it, and to another file once there is none.
    StaysInTheFile,
    ToAnotherFile,
}

/// The changes that a person is at.
#[derive(Clone)]
struct Here {
    diff: DiffEditorData,
    marks: DiffMarks,
    /// Those that the caret is at.
    at: Range<usize>,
}

/// The function that the caret is in, if it is in one.
struct FunctionHere {
    /// None for one without a name.
    name: Option<String>,
    /// The changes that are of it.
    changes: Vec<usize>,
}

fn open_one(reviewed: &[Reviewed], among: Range<usize>) -> Option<usize> {
    among.into_iter().find(|n| reviewed[*n] != Reviewed::All)
}

fn lines_of_all(changes: &Changes, which: &[usize]) -> [Lines; 2] {
    let none = [Lines::default(), Lines::default()];
    which.iter().fold(none, |[old, new], n| {
        let [more_old, more_new] = lines_of(&changes.all()[*n]);
        [old.or(&more_old), new.or(&more_new)]
    })
}

/// The changes of the innermost of `functions` that one begins in, which are lines of `side`. The
/// name is that of the innermost one, unless there is a change of one around it.
fn changes_of_a_function<'a>(
    changes: &Changes,
    functions: &'a [Function],
    side: Side,
) -> Option<(&'a Function, Vec<usize>)> {
    let begins_in = |of: &Function, change: &Change| {
        let lines = &change.lines[side as usize];
        // One without lines of this side stands above the line that it is at.
        let first = of.lines.start + lines.is_empty() as usize;
        (first..of.lines.end).contains(&lines.start)
    };
    let touches = |of: &Function, change: &Change| {
        let lines = &change.lines[side as usize];
        lines.start < of.lines.end && lines.end > of.lines.start
    };
    let all = |is_of: &dyn Fn(&Change) -> bool| {
        let all = changes.all().iter().enumerate();
        let all = all.filter(|(_, change)| is_of(change));
        all.map(|(n, _)| n).collect::<Vec<_>>()
    };
    for function in functions.iter().rev() {
        let begin = all(&|change| begins_in(function, change));
        // A change goes on through what is within a function.
        if !begin.is_empty() || all(&|change| touches(function, change)).is_empty() {
            return Some((function, begin));
        }
    }
    let outermost = functions.first()?;
    Some((outermost, all(&|change| touches(outermost, change))))
}

impl MainSplitData {
    /// The difference of Review that is the active tab, with its marks.
    fn active_marks(&self) -> Option<(DiffEditorData, DiffMarks)> {
        Effect::untrack(|| {
            let diff = self.active_diff()?;
            let marks = diff.marks().filter(DiffMarks::is_known)?;
            Some((diff, marks))
        })
    }

    fn marks_here(&self) -> Option<Here> {
        let (diff, marks) = self.active_marks()?;
        let (side, line) = diff.line_of_caret();
        let is_beside = Effect::untrack(|| diff.front()) == Front::Sides;
        let changes = Effect::untrack(|| marks.changes());
        let at = match changes.at(side, line, is_beside) {
            at if at.is_empty() => {
                let next = changes.below(side, line);
                next..next
            }
            at => at,
        };
        Some(Here { diff, marks, at })
    }

    /// The function that the caret is in, by the syntax tree of the text it is in.
    fn function_here(&self) -> Option<FunctionHere> {
        let here = self.marks_here();
        let (doc, side, line) = match &here {
            Some(Here { diff, .. }) => {
                let (side, line) = diff.line_of_caret();
                let editor = match side {
                    Side::Left => &diff.left,
                    Side::Right => &diff.right,
                };
                (editor.doc(), side, line)
            }
            None => {
                let editor = self.active_editor.get_untracked()?;
                let offset = editor.cursor().with_untracked(Cursor::offset);
                let line = editor.editor.line_of_offset(offset);
                let (side, line) = match editor.doc().both() {
                    Some(both) => both.table.place(line)?,
                    None => (Side::Right, line),
                };
                (editor.doc(), side, line)
            }
        };
        let functions = doc.functions_around(doc.rev(), line);
        let changes = here.map(|here| Effect::untrack(|| here.marks.changes()));
        let changes = changes.unwrap_or_default();
        let (function, changes) = changes_of_a_function(&changes, &functions, side)?;
        let name = function.name.clone();
        let name = name.map(|name| {
            let text = &doc.buffer;
            text.with_untracked(|text| text.slice_to_cow(name).into_owned())
        });
        Some(FunctionHere { name, changes })
    }

    /// What a press would make of the change that the caret is at, of its function and of the file.
    pub fn marks_of_a_menu(&self) -> Option<[Option<Whole>; 3]> {
        let here = self.marks_here()?;
        let reviewed = Effect::untrack(|| here.marks.reviewed());
        let of = |which: &mut dyn Iterator<Item = usize>| {
            let mut which = which.peekable();
            which.peek()?;
            Some(match which.all(|n| reviewed[n] == Reviewed::All) {
                true => turned(Reviewed::All),
                false => turned(Reviewed::None),
            })
        };
        let function = self.function_here();
        let function = function.map_or_else(Vec::new, |of| of.changes);
        Some([
            of(&mut here.at.clone()),
            of(&mut function.into_iter()),
            of(&mut (0..reviewed.len())),
        ])
    }

    /// Marks the change that the caret is at or takes its mark off, and stays there.
    pub fn turn_change(&self, what: Whole) {
        if let Some(Here { marks, at, .. }) = self.marks_here() {
            let changes = Effect::untrack(|| marks.changes());
            let which: Vec<_> = at.collect();
            marks.act_as_a_person(lines_of_all(&changes, &which), what);
        }
    }

    pub fn turn_function(&self, what: Whole) {
        if let Some(Here { marks, .. }) = self.marks_here()
            && let Some(function) = self.function_here()
        {
            let changes = Effect::untrack(|| marks.changes());
            let lines = lines_of_all(&changes, &function.changes);
            marks.act_as_a_person(lines, what);
        }
    }

    pub fn turn_file(&self, what: Whole) {
        if let Some(diff) = Effect::untrack(|| self.active_diff()) {
            diff.mark_file(what);
        }
    }
}

impl ReviewData {
    /// Whether marks can be made, or a note says why not.
    fn can_mark(&self) -> bool {
        let is_reviewing = self.main_split.common.is_reviewing_untracked();
        if !is_reviewing {
            self.tell(Why::MarksInReview);
        }
        is_reviewing
    }

    /// Does what a key asked for in a file of the list once it is told what is reviewed there.
    /// Another key does not come behind it, and it ends as another file comes to the front.
    pub fn follow_asked(&self, cx: Scope) {
        let review = self.clone();
        cx.create_effect(move |_| {
            let Some((path, step)) = review.asked.get() else {
                return;
            };
            let main_split = &review.main_split;
            main_split.active_editor.track();
            let diff = main_split.active_diff();
            if !main_split.common.is_reviewing()
                || main_split.active_path().as_ref() != Some(&path)
            {
                review.asked.set(None);
                return;
            }
            // It is one as soon as its text is there.
            let Some(diff) = diff else {
                return;
            };
            let to = review.clone();
            diff.once_shown(move || {
                if to.asked.get_untracked().is_some() {
                    to.asked.set(None);
                    to.take_step(step);
                }
            });
        });
    }

    /// Whether `step` waits for the file in front, of which nothing is told yet.
    fn waits(&self, step: MarkStep) -> bool {
        let is_told = match Effect::untrack(|| self.main_split.active_diff()) {
            Some(diff) => Effect::untrack(|| diff.is_told()),
            None => {
                let editor = self.main_split.active_editor.get_untracked();
                self.active_in_list().is_none()
                    || editor.is_none_or(|of| of.doc().loaded.get_untracked())
            }
        };
        if !is_told && self.asked.with_untracked(Option::is_none) {
            let path = self.main_split.active_path();
            self.asked.set(path.map(|path| (path, step)));
        }
        !is_told
    }

    fn take_step(&self, step: MarkStep) {
        match step {
            MarkStep::Change => self.mark_change(),
            MarkStep::Function => self.mark_function(),
            MarkStep::Next => self.go_to_next_open_change(),
        }
    }

    /// Marks the change that the caret is at, and goes to the next one that is not reviewed. Where
    /// something of it was not in sight yet it goes there, and marks nothing.
    pub fn mark_change(&self) {
        if !self.can_mark() || self.waits(MarkStep::Change) {
            return;
        }
        self.passed.take();
        let here = self.main_split.marks_here();
        if self.is_open_without_lines() {
            return self.mark_file();
        }
        let Some(here) = here else {
            return self.go_to_an_open_file(Vec::new());
        };
        let reviewed = Effect::untrack(|| here.marks.reviewed());
        let Some(n) = open_one(&reviewed, here.at.clone()) else {
            let then = Then::StaysInTheFile;
            return self.go_on(&here.diff, &here.marks, here.at.end, then);
        };
        let changes = Effect::untrack(|| here.marks.changes());
        let change = &changes.all()[n];
        if let Some((side, line, row)) = here.diff.first_unseen(&here.marks, change)
        {
            return here.diff.show_row(side, line, row);
        }
        self.mark_and_go_on(&here, lines_of(change), n + 1);
    }

    /// Whether the active difference, which has no changed lines, is known to be not reviewed.
    fn is_open_without_lines(&self) -> bool {
        Effect::untrack(|| {
            let diff = self.main_split.active_diff()?;
            let name = diff.name_in_review().filter(|_| diff.is_without_lines())?;
            let files = self.main_split.common.marking.files.get()?;
            files.reviewed(&name)
        })
        .is_some_and(|reviewed| reviewed != Reviewed::All)
    }

    /// Marks what has changed in the function that the caret is in, seen or not, and goes on.
    pub fn mark_function(&self) {
        if !self.can_mark() || self.waits(MarkStep::Function) {
            return;
        }
        self.passed.take();
        let here = self.main_split.marks_here();
        let is_on_a_change = here.as_ref().is_some_and(|here| !here.at.is_empty());
        let Some(function) = self.main_split.function_here() else {
            return self.tell(Why::NoFunction { is_on_a_change });
        };
        let Some(here) = here.filter(|_| !function.changes.is_empty()) else {
            let function = MarkedFunction(function.name);
            return self.tell(Why::NothingChanged {
                function,
                is_on_a_change,
            });
        };
        let changes = Effect::untrack(|| here.marks.changes());
        let lines = lines_of_all(&changes, &function.changes);
        let next = function.changes.last().map_or(0, |last| last + 1);
        self.mark_and_go_on(&here, lines, next);
    }

    /// Marks all that has changed in the file, seen or not, and goes on.
    pub fn mark_file(&self) {
        if !self.can_mark() {
            return;
        }
        let Some(diff) = Effect::untrack(|| self.main_split.active_diff()) else {
            return;
        };
        self.passed.take();
        let review = self.clone();
        let of = diff.clone();
        let name = Effect::untrack(|| diff.name_in_review());
        diff.act_on_file(Whole::Mark, move |is_done| {
            if is_done && review.is_active(&of, name.as_deref()) {
                review.go_to_an_open_file(Vec::from_iter(name));
            }
        });
    }

    /// Whether the file of this name is in front, in `diff`. That can show another one by now.
    fn is_active(&self, diff: &DiffEditorData, name: Option<&str>) -> bool {
        let active = Effect::untrack(|| self.main_split.active_diff());
        active.is_some_and(|active| {
            active.id == diff.id
                && Effect::untrack(|| active.name_in_review()).as_deref() == name
        })
    }

    fn mark_and_go_on(&self, here: &Here, lines: [Lines; 2], next: usize) {
        let (review, remember) = (self.clone(), self.commented.to_remember());
        let (diff, marks) = (here.diff.clone(), here.marks.clone());
        here.marks.act(lines, Whole::Mark, move |way_back| {
            remember(way_back);
            if review.is_active(&diff, Some(marks.name())) {
                review.go_on(&diff, &marks, next, Then::StaysInTheFile);
            }
        });
    }

    /// Goes to the next change that is not reviewed, after the caret and then in all files.
    pub fn go_to_next_open_change(&self) {
        if self.waits(MarkStep::Next) {
            return;
        }
        self.passed.take();
        match self.main_split.marks_here() {
            Some(here) => {
                let then = Then::ToAnotherFile;
                self.go_on(&here.diff, &here.marks, here.at.end, then);
            }
            None => self.go_to_an_open_file(Vec::new()),
        }
    }

    /// Goes on from a file that a step of a person has come through, which has nothing left. The
    /// list can take it for one that is not reviewed: the step comes there once.
    pub fn leave_reviewed(&self, name: String) {
        let active =
            Effect::untrack(|| self.main_split.active_diff()?.name_in_review());
        if active.as_ref() == Some(&name) {
            self.passed.borrow_mut().push(name);
            self.go_to_an_open_file(Vec::new());
        }
    }

    fn has_passed(&self, file: &ReviewFile) -> bool {
        let name = Effect::untrack(|| self.name_of(file.diff.path()));
        name.is_some_and(|name| self.passed.borrow().contains(&name))
    }

    /// Goes to the first change from `from` on that is not reviewed, and without one on by `then`.
    fn go_on(
        &self,
        diff: &DiffEditorData,
        marks: &DiffMarks,
        from: usize,
        then: Then,
    ) {
        let reviewed = Effect::untrack(|| marks.reviewed());
        let show = |n: usize| {
            let changes = Effect::untrack(|| marks.changes());
            diff.show_change(&changes.all()[n]);
        };
        let from = from.min(reviewed.len());
        if let Some(n) = open_one(&reviewed, from..reviewed.len()) {
            return show(n);
        }
        match open_one(&reviewed, 0..from) {
            Some(n) if then == Then::StaysInTheFile => {
                show(n);
                let is_left = |of: &&Reviewed| **of != Reviewed::All;
                let left = reviewed.iter().filter(is_left).count();
                self.tell(Why::LeftInFile(left));
            }
            _ => self.go_to_an_open_file(Vec::new()),
        }
    }

    /// The files of the list from the one after the active one on, which is the last one.
    fn files_from_here(&self) -> Vec<ReviewFile> {
        let active = self.main_split.active_path();
        self.review.with_untracked(|review| {
            let Some(Ok(review)) = review else {
                return Vec::new();
            };
            let mut files = review.files.clone();
            let next = beside(&files, active.as_deref(), Step::Next).unwrap_or(0);
            files.rotate_left(next);
            files
        })
    }

    fn is_reviewed(&self, file: &ReviewFile, marked: &[String]) -> bool {
        Effect::untrack(|| {
            let Some(name) = self.name_of(file.diff.path()) else {
                return false;
            };
            let files = self.main_split.common.marking.files.get();
            marked.contains(&name)
                || files.and_then(|files| files.reviewed(&name))
                    == Some(Reviewed::All)
        })
    }

    /// Goes to the first change that is not reviewed in the files after the active one, then in
    /// those before it, and at last in it. Without one it says that all is reviewed. The files of
    /// `marked` have just been marked, which the list does not tell yet.
    fn go_to_an_open_file(&self, marked: Vec<String>) {
        let active = self.main_split.active_path();
        let here = self.main_split.active_marks();
        let files = self.files_from_here();
        if files.is_empty() {
            return;
        }
        for file in &files {
            let is_here =
                here.is_some() && active.as_ref() == Some(file.diff.path());
            // One whose marks are not known yet goes on by itself if nothing is open.
            if !is_here
                && !self.is_reviewed(file, &marked)
                && !self.has_passed(file)
                && let Some(diff) = self.open(file)
            {
                return diff.start_at_open();
            }
        }
        if let Some((diff, marks)) = here {
            let reviewed = Effect::untrack(|| marks.reviewed());
            if let Some(n) = open_one(&reviewed, 0..reviewed.len()) {
                let changes = Effect::untrack(|| marks.changes());
                return diff.show_change(&changes.all()[n]);
            }
        }
        let left = files.iter().filter(|file| {
            (file.is_repository || self.has_passed(file))
                && !self.is_reviewed(file, &marked)
        });
        let names = left
            .filter_map(|file| Effect::untrack(|| self.name_of(file.diff.path())));
        let has_comments = self.commented.comments.with_untracked(|comments| {
            let all = comments.as_ref().map(|comments| comments.all());
            let is_there = |all: &Option<Vec<super::comment::Comment>>| {
                all.iter().flatten().any(|comment| !comment.is_deleted)
            };
            all.is_some_and(|all| all.with_untracked(is_there))
        });
        self.tell(Why::AllReviewed {
            files: files.len(),
            left: names.collect(),
            has_comments,
        });
    }

    /// How far a file of the list is reviewed, tracked. None while that is not known.
    pub fn reviewed(&self, path: &Path) -> Option<Reviewed> {
        let files = self.main_split.common.marking.files.get()?;
        files.reviewed(&self.name_of(path)?)
    }

    pub fn all_reviewed(&self) -> Option<AllReviewed> {
        self.main_split.common.marking.files.get()?.all()
    }

    /// What is being done to many files for longer than a second, tracked.
    pub fn on_all(&self) -> Option<OnAll> {
        self.main_split.common.marking.files.get()?.on_all()
    }

    fn act_on(&self, names: &[String], what: Whole) {
        let remember = self.commented.to_remember();
        if let Some(files) = self.main_split.common.marking.files.get_untracked() {
            files.act_on_files(names, what, move |came| remember(came.way_back));
        }
    }

    /// Marks a file of the list, or takes its marks off if all of it has them.
    pub fn turn_file(&self, path: &Path) {
        let (name, reviewed) =
            Effect::untrack(|| (self.name_of(path), self.reviewed(path)));
        if let (Some(name), Some(reviewed)) = (name, reviewed) {
            self.act_on(&[name], turned(reviewed));
        }
    }

    /// Marks all files of the list, or takes their marks off.
    pub fn act_on_all(&self, what: Whole) {
        if let Some(files) = self.main_split.common.marking.files.get_untracked() {
            // Without the panel there is no list till review is on.
            if files.names().is_empty() && !self.can_mark() {
                return;
            }
            self.act_together(&files.names(), what);
        }
    }

    /// Marks many files as one act.
    pub(super) fn act_together(&self, names: &[String], what: Whole) {
        if let Some(files) = self.main_split.common.marking.files.get_untracked() {
            let remember = self.commented.to_remember();
            files.act_together(names, what, move |came| remember(came.way_back));
        }
    }

    pub fn turn_all(&self) {
        if let Some(all) = Effect::untrack(|| self.all_reviewed()) {
            self.act_on_all(turned(all.state()));
        }
    }

    /// Marks the files of these names, which cannot be opened.
    pub fn mark_files(&self, names: &[String]) {
        let Some(files) = self.main_split.common.marking.files.get_untracked()
        else {
            return;
        };
        self.passed.take();
        let review = self.clone();
        let remember = self.commented.to_remember();
        let mut marked = names.to_vec();
        files.act_on_files(names, Whole::Mark, move |came| {
            remember(came.way_back);
            marked.retain(|name| !came.others.contains(name));
            review.go_to_an_open_file(marked);
        });
    }

    /// Shows the first file that is not reviewed as soon as that is known, with the keys on its row,
    /// unless a person does something before.
    pub fn show_first_open(&self) {
        self.shows_first.set(Some(self.acts.begin()));
    }

    pub fn follow_first_open(&self, cx: Scope) {
        let review = self.clone();
        cx.create_effect(move |_| {
            let Some(act) = review.shows_first.get() else {
                return;
            };
            let focus = review.main_split.common.focus.get();
            if focus != Focus::Panel(PanelKind::Review) || !act.is_last() {
                return review.shows_first.set(None);
            }
            let Some(files) = review.main_split.common.marking.files.get() else {
                return;
            };
            let Some(first) = files.first_open() else {
                return;
            };
            // The rows are there once it is read which folders are closed.
            if first
                .as_ref()
                .is_some_and(|path| !review.rows().has_file(path))
            {
                return;
            }
            review.shows_first.set(None);
            if let Some(path) = first {
                Effect::untrack(|| review.go_to_file(path));
            }
        });
    }

    /// Ends what is still to come of the last act of a person.
    pub fn begin_act(&self) {
        self.acts.begin();
    }

    /// Takes back what was done last, a mark or a deleted comment, through all files, and goes to
    /// it.
    pub fn undo(&self) {
        self.undo_by(self.acts.begin());
    }

    fn undo_by(&self, act: OneAct) {
        let focus = self.main_split.common.focus.get_untracked();
        let is_in_the_panel = focus == Focus::Panel(PanelKind::Review);
        while let Some(done) = self.commented.take_last_done() {
            match done {
                Done::Marked(way_back) => {
                    let files = &self.main_split.common.marking.files;
                    let Some(files) = files.get_untracked() else {
                        return;
                    };
                    let review = self.clone();
                    let lines = way_back.first().map(|(_, act)| act.lines());
                    return files.take_back(way_back, move |names| {
                        match (names.as_deref(), lines) {
                            (None, _) => review.undo_by(act),
                            // Many files are taken back where a person is.
                            (Some([name]), Some(lines)) if act.is_last() => {
                                let is_in = is_in_the_panel;
                                review.go_to_marked(name, lines, is_in, act);
                            }
                            _ => {}
                        }
                    });
                }
                Done::Deleted(comment, texts) => {
                    // It can have been brought back at its place.
                    if self.commented.restore(&comment, &texts) {
                        match is_in_the_panel {
                            true => {
                                self.open_comment_list(true);
                                self.at_comment.set(Some(comment.id));
                                self.keys_to_comments.set(Some(act));
                            }
                            false => self.go_to_brought_back(comment.id, act),
                        }
                        return;
                    }
                }
            }
        }
        self.tell(Why::NothingToUndo);
    }

    /// Goes to a file, and in its text to the first change that has one of `lines`.
    fn go_to_marked(
        &self,
        name: &str,
        lines: ShownLines,
        is_in_the_panel: bool,
        act: OneAct,
    ) {
        let Some(path) = self.path_of(name) else {
            return;
        };
        let Some(file) = self.file_in_review(&path) else {
            return self.tell_here(Why::UndoneIn(name.to_string()));
        };
        if is_in_the_panel {
            return self.go_to_file(path);
        }
        if let Some(diff) = self.open(&file) {
            self.main_split.common.focus.set(Focus::Workbench);
            diff.start_at_lines(lines, act);
        }
    }
}
