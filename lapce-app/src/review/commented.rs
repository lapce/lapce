//! The comments that a difference shows, with their places in its texts, and the one that is open.

use std::{collections::HashMap, ops::Range, path::PathBuf, rc::Rc};

use floem::{
    reactive::{Effect, Memo, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
    views::editor::id::EditorId,
};
use lapce_core::{buffer::rope_text::RopeText, cursor::CursorMode};
use lapce_rpc::source_control::{FileDiff, PieceOfWork};

use super::{
    ReviewAnswer, Texts,
    all_comments::WorkComments,
    comment::{About, Comment, CommentSide},
    done::Done,
    file_now, name_in,
    place::CommentPlace,
    places::{CommentPlaces, Found, Stamp, Wanted},
    version_of,
    works::Works,
};
use crate::{
    doc::{Doc, DocContent},
    editor::{
        CommentAt, DocSignal, EditorData, EditorViewKind,
        diff::Commented,
        diff_lines::{Moved, moved_line},
        diff_rows::Side,
        unified::Table,
    },
};

/// The piece of work of a window tab or of an open text, and its comments. What is open and what was
/// done last is one for the whole tab.
#[derive(Clone, Copy)]
pub struct CommentedWork {
    pub works: Works,
    /// The folder of the other worktree that this is of. None for the window's own.
    other: Memo<Option<PathBuf>>,
    /// None till it is told, and Some(None) where there is no repository.
    pub(super) work: Memo<Option<Option<PieceOfWork>>>,
    pub(super) comments: Memo<Option<WorkComments>>,
    /// The ids of the texts on disk of the files that have comments, of the window's own work.
    pub(super) texts: RwSignal<Texts>,
    /// The last answer to the choice, which stays while there is no review. It is of the window's
    /// own work.
    pub(super) review: RwSignal<Option<ReviewAnswer>>,
    open: RwSignal<Option<OpenComment>>,
    /// The last things that a person did, which nobody is told of.
    pub(super) done: RwSignal<Vec<Done>>,
    /// The editor that the button for a new comment is in, and where.
    button: RwSignal<Option<(EditorId, CommentAt)>>,
}

/// Why no comment can be written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoComment {
    /// The work is not known yet.
    Looking,
    NoRepository,
    /// The file is not of the repository.
    OtherFile,
    /// The lines are of a text that is neither the file nor the base of the review.
    OtherText,
    NotInReview,
}

impl NoComment {
    pub const fn words(self) -> &'static str {
        match self {
            NoComment::Looking => "Looking at the repository.",
            NoComment::NoRepository => "This folder is in no git repository.",
            NoComment::OtherFile => "Comments are for files of this repository.",
            NoComment::OtherText => "This text is not of the review.",
            NoComment::NotInReview => "Comments are written while Review is on.",
        }
    }
}

/// The comment whose box is open.
#[derive(Clone)]
pub struct OpenComment {
    /// The editor that the caret is in once it is closed.
    pub editor: EditorId,
    /// The difference that it is open in, by [`CommentsShown::id`].
    view: EditorId,
    /// As it was when it was opened. A new one is kept from its first letter on.
    comment: Comment,
    is_new: bool,
    comments: WorkComments,
}

impl OpenComment {
    pub fn id(&self) -> &str {
        &self.comment.id
    }

    /// Tracked.
    pub fn text(&self) -> String {
        let text = self.comments.one(self.id()).text().try_get();
        text.unwrap_or_default()
    }

    /// Takes what a person has made of the text.
    pub fn set_text(&self, text: String) {
        let one = self.comments.one(self.id());
        if one.try_with_untracked(|kept| kept.is_some()) {
            self.comments.change(self.id(), |kept| kept.set_text(text));
        } else if self.is_new && !text.trim().is_empty() {
            let mut comment = self.comment.clone();
            comment.set_text(text);
            self.comments.add(comment);
        }
    }

    /// One that was emptied is deleted. A new one has nothing to bring back.
    fn end(&self, work: &CommentedWork) {
        self.comments.change(self.id(), |kept| {
            if kept.is_deleted || !kept.text.trim().is_empty() {
                return;
            }
            if !self.is_new {
                work.has_deleted(self.comment.clone(), &self.comments);
            }
            kept.set_text(self.comment.text.clone());
            kept.delete();
            if self.is_new {
                kept.end_way_back();
            }
        });
    }
}

/// What a text is to comments: the side of a review, and its file's path from the root of the
/// repository.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Here {
    side: CommentSide,
    path: String,
}

/// The path of a file, also of an old text of it.
fn path_of(content: &DocContent) -> Option<&PathBuf> {
    match content {
        DocContent::History(of) => Some(&of.path),
        _ => content.path(),
    }
}

impl CommentedWork {
    pub fn new(cx: Scope) -> Self {
        let works = Works::new(cx);
        let other = cx.create_memo(|_| None);
        let (work, comments) = Self::at(cx, works, other);
        Self {
            works,
            other,
            work,
            comments,
            texts: cx.create_rw_signal(HashMap::new()),
            review: cx.create_rw_signal(None),
            open: cx.create_rw_signal(None),
            done: cx.create_rw_signal(Vec::new()),
            button: cx.create_rw_signal(None),
        }
    }

    fn at(
        cx: Scope,
        works: Works,
        other: Memo<Option<PathBuf>>,
    ) -> (
        Memo<Option<Option<PieceOfWork>>>,
        Memo<Option<WorkComments>>,
    ) {
        let at = cx.create_memo(move |_| works.at(other.get().as_deref()));
        (
            cx.create_memo(move |_| at.with(|at| at.piece.clone())),
            cx.create_memo(move |_| at.with(|at| at.comments.clone())),
        )
    }

    /// The work that the texts of a difference belong to, or a file by itself: that of the worktree
    /// that it is in, whatever the window's own is.
    fn of_texts(&self, cx: Scope, docs: [DocSignal; 2]) -> Self {
        let works = self.works;
        let other = cx.create_memo(move |_| {
            let [old, new] = docs.map(|doc| {
                let content = doc.get().content;
                content.with(|content| path_of(content).cloned())
            });
            works.other_of(&new.or(old)?)
        });
        let (work, comments) = Self::at(cx, works, other);
        Self {
            other,
            work,
            comments,
            ..*self
        }
    }

    /// Runs `read` on the last answer of the review, if this is of the work that is reviewed.
    /// Tracked.
    fn with_review<T>(&self, read: impl FnOnce(Option<&ReviewAnswer>) -> T) -> T {
        match self.other.with(Option::is_some) {
            true => read(None),
            false => self.review.with(|review| read(review.as_ref())),
        }
    }

    /// Where the button for a new comment is in an editor, tracked.
    pub fn button_in(&self, editor: EditorId) -> Option<CommentAt> {
        self.button
            .with(|at| at.filter(|(of, _)| *of == editor).map(|(_, at)| at))
    }

    /// Takes it from the editor that had it.
    pub fn put_button(&self, editor: EditorId, at: Option<CommentAt>) {
        let before = self.button.get_untracked();
        let is_here = before.is_some_and(|(of, _)| of == editor);
        let at = at.map(|at| (editor, at));
        if before != at && (at.is_some() || is_here) {
            self.button.set(at);
        }
    }

    /// The comment whose box is open, tracked.
    pub fn open(&self) -> Option<OpenComment> {
        self.open.get()
    }

    /// The editor that the open one is in, tracked.
    pub fn is_open_in(&self, editor: EditorId) -> bool {
        self.open
            .with(|open| open.as_ref().is_some_and(|open| open.editor == editor))
    }

    /// Has the one that is open in the difference `view` go on in `editor` of the difference `to`.
    fn move_open(&self, view: EditorId, to: EditorId, editor: EditorId) {
        let is_it = self.open.with_untracked(|open| {
            open.as_ref().is_some_and(|open| open.view == view)
        });
        if is_it {
            self.open.update(|open| {
                if let Some(open) = open {
                    (open.view, open.editor) = (to, editor);
                }
            });
        }
    }

    /// Closes the open one, which keeps its text.
    pub fn close(&self) {
        if let Some(open) = self.open.get_untracked() {
            Effect::batch(|| {
                self.open.set(None);
                open.end(self);
            });
        }
    }

    /// Opens a kept one in the difference `view`.
    fn open_kept(&self, id: &str, view: EditorId, editor: EditorId) {
        let comments = self.comments.get_untracked();
        let kept = comments
            .as_ref()
            .and_then(|comments| comments.one(id).try_get_untracked());
        if let Some(comment) = kept
            && let Some(comments) = comments
        {
            self.open_one(comment, false, comments, view, editor);
        }
    }

    fn open_one(
        &self,
        comment: Comment,
        is_new: bool,
        comments: WorkComments,
        view: EditorId,
        editor: EditorId,
    ) {
        self.close();
        self.open.set(Some(OpenComment {
            editor,
            view,
            comment,
            is_new,
            comments,
        }));
    }

    /// Changes one that is kept.
    pub fn change(&self, id: &str, change: impl FnOnce(&mut Comment)) {
        if let Some(comments) = self.comments.get_untracked() {
            comments.change(id, change);
        }
    }

    /// Of a comment of the work, tracked.
    pub fn number_of(&self, id: &str) -> Option<u32> {
        self.comments.get()?.one(id).number().try_get().flatten()
    }

    /// Runs `read` on the text of a comment, tracked, which is empty for one without a letter yet.
    pub fn with_text<T>(&self, id: &str, read: impl FnOnce(&str) -> T) -> T {
        let comments = self.comments.get();
        match comments.map(|comments| comments.one(id).text()) {
            Some(text) => text.try_with(|text| read(text.map_or("", |text| text))),
            None => read(""),
        }
    }

    /// Closes the open one where it is deleted, and with another piece of work.
    pub fn follow_open(self, cx: Scope) {
        cx.create_effect(move |_| {
            if let Some(open) = self.open.get() {
                let one = open.comments.one(open.id());
                if one.is_deleted().try_get() == Some(true) {
                    self.open.set(None);
                }
            }
        });
        // Another branch has other comments.
        let works = self.works;
        cx.create_effect(move |before: Option<Option<WorkComments>>| {
            let before = before.flatten();
            let (own, all) = works.comments();
            Effect::untrack(|| {
                let is_other = own.is_some() && before.is_some() && own != before;
                let is_over = |done: &Done| match done {
                    Done::Marked(_) => is_other,
                    Done::Deleted(_, _, of) => own.is_some() && !all.contains(of),
                };
                if self.done.with(|done| done.iter().any(is_over)) {
                    self.done.update(|done| done.retain(|done| !is_over(done)));
                }
                let open = self.open.get();
                if open.is_some_and(|open| !all.contains(&open.comments)) {
                    self.close();
                }
            });
            own.or(before)
        });
    }

    /// The deleted ones of a file cannot be brought back any more.
    pub fn end_ways_back(&self, path: &std::path::Path) {
        let work = Effect::untrack(|| {
            let other = self.works.other_of(path);
            self.works.at(other.as_deref())
        });
        let (Some(piece), Some(comments)) = (work.piece.flatten(), work.comments)
        else {
            return;
        };
        let Some(name) = name_in(&piece.root, path) else {
            return;
        };
        let of_file = |comment: &&Comment| {
            let mut about = comment.about.iter();
            comment.is_deleted
                && about.any(|about| {
                    about.path == name || about.base_path.as_ref() == Some(&name)
                })
        };
        let ids = comments.all().with_untracked(|all| {
            let all = all.iter().flatten().filter(of_file);
            all.map(|of| of.id.clone()).collect::<Vec<_>>()
        });
        for id in ids {
            comments.change(&id, Comment::end_way_back);
        }
    }

    /// Whether comments can be written, untracked, and where they are kept.
    fn to_write(&self) -> Result<(PieceOfWork, WorkComments), NoComment> {
        let work = self.work.get_untracked().ok_or(NoComment::Looking)?;
        let work = work.ok_or(NoComment::NoRepository)?;
        let comments = self.comments.get_untracked();
        let is_read =
            |comments: &WorkComments| comments.all().with_untracked(Option::is_some);
        let comments = comments.filter(is_read).ok_or(NoComment::Looking)?;
        Ok((work, comments))
    }

    /// The name of the new text of a difference with the base of the review, tracked.
    pub fn name_in_review(&self, texts: [&DocContent; 2]) -> Option<String> {
        let [old, new] = texts.map(|content| self.here(content));
        old.filter(|old| old.side == CommentSide::Old)?;
        new.filter(|new| new.side == CommentSide::New)
            .map(|new| new.path)
    }

    fn here(&self, content: &DocContent) -> Option<Here> {
        let work = self.work.get()??;
        let other = self.works.other_of(path_of(content)?);
        self.other.with(|own| *own == other).then_some(())?;
        match content {
            DocContent::File { path, .. } => Some(Here {
                side: CommentSide::New,
                path: name_in(&work.root, path)?,
            }),
            DocContent::History(of) => {
                let is_base = self.with_review(|review| match review {
                    Some(Ok(review)) => version_of(review) == of.version,
                    _ => false,
                });
                is_base.then_some(())?;
                Some(Here {
                    side: CommentSide::Old,
                    path: name_in(&work.root, &of.path)?,
                })
            }
            _ => None,
        }
    }

    /// The path in the base of a file, and whether it has changes. By the list of Review, untracked.
    fn in_base(&self, work: &PieceOfWork, path: &str) -> (Option<String>, bool) {
        let find = |review: Option<&ReviewAnswer>| {
            let files = &review?.as_ref().ok()?.files;
            files.iter().find_map(|file| {
                let is_it =
                    name_in(&work.root, file.diff.path()).as_deref() == Some(path);
                is_it.then(|| match &file.diff {
                    FileDiff::Added(_) => None,
                    FileDiff::Renamed { old, .. } => name_in(&work.root, old),
                    _ => Some(path.to_string()),
                })
            })
        };
        let found = Effect::untrack(|| self.with_review(find));
        match found {
            Some(old) => (old, true),
            None => (Some(path.to_string()), false),
        }
    }
}

/// A comment as a difference shows it, but for its number and its text. They are asked for by the id:
/// see [`CommentedWork::with_text`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownComment {
    pub id: String,
    pub is_deleted: bool,
    pub is_open: bool,
    /// Its lines on the sides, at least one.
    pub places: Vec<ShownPlace>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownPlace {
    /// Which one it is of those that the comment is about.
    about: usize,
    /// The side it is shown on.
    pub side: Side,
    pub place: CommentPlace,
    /// Whether it is about lines of the old text.
    pub is_removed: bool,
    /// The first of the lines, as it was written on, if they have changed or are gone.
    pub was: Option<String>,
}

impl ShownComment {
    /// The old line, over the text of one whose lines are not as they were.
    pub fn old_line(&self) -> Option<&str> {
        self.places.iter().find_map(|of| of.was.as_deref())
    }

    /// The lines it is about: "Lines 99 to 104", or of the old text "Removed 3165 to 3168, 3171".
    pub fn lines(&self) -> String {
        let numbers = |lines: &Range<usize>| match lines.len() {
            1 => format!("{}", lines.start + 1),
            _ => format!("{} to {}", lines.start + 1, lines.end),
        };
        let all = |is_removed: bool| {
            let of = self.places.iter();
            let of = of.filter(|of| of.is_removed == is_removed);
            of.map(|of| numbers(&of.place.lines)).collect::<Vec<_>>()
        };
        let mut parts = Vec::new();
        let (new, removed) = (all(false), all(true));
        if !new.is_empty() {
            let is_one = self.places.iter().filter(|of| !of.is_removed);
            let is_one = is_one.map(|of| of.place.lines.len()).sum::<usize>() == 1;
            let word = if is_one { "Line" } else { "Lines" };
            parts.push(format!("{word} {}", new.join(", ")));
        }
        if !removed.is_empty() {
            let word = if parts.is_empty() {
                "Removed"
            } else {
                "removed"
            };
            parts.push(format!("{word} {}", removed.join(", ")));
        }
        parts.join(", ")
    }

    /// The lines of the sides that it is about, in no order.
    pub fn about(&self) -> impl Iterator<Item = (Side, Range<usize>)> + '_ {
        self.places
            .iter()
            .map(|of| (of.side, of.place.lines.clone()))
    }

    pub fn is_about_one_line(&self) -> bool {
        let lines = self.places.iter().map(|of| of.place.lines.len());
        lines.sum::<usize>() == 1
    }
}

/// Lines of a comment to look for in the text of a side.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Asked {
    side: Side,
    comment: String,
    about: usize,
    lines: Range<usize>,
    text: String,
}

/// A comment of which a difference has a side.
#[derive(Clone, PartialEq)]
struct Owned {
    id: String,
    about: Vec<About>,
    /// The side that each part of it is looked for in.
    sides: Vec<(usize, Side)>,
    is_deleted: bool,
    is_open: bool,
}

/// The comments that a difference shows.
#[derive(Clone)]
pub struct CommentsShown {
    /// The editor of the new side stands for the difference.
    id: EditorId,
    work: CommentedWork,
    docs: [DocSignal; 2],
    here: Memo<[Option<Here>; 2]>,
    /// Where they were found last, moved along with edits since.
    found: RwSignal<Found>,
    shown: Memo<Vec<ShownComment>>,
}

impl CommentsShown {
    /// `tab` is the work of the window tab. `is_there` says of a side, tracked, whether it is a
    /// file's text. `is_of` says, tracked, whether the difference shows this text of a side by now.
    pub fn new(
        cx: Scope,
        id: EditorId,
        tab: CommentedWork,
        docs: [DocSignal; 2],
        is_there: impl Fn(Side) -> bool + 'static,
        is_of: impl Fn(Side, Stamp) -> bool + 'static,
    ) -> Self {
        let work = tab.of_texts(cx, docs);
        let here = cx.create_memo(move |_| {
            Side::BOTH.map(|side| {
                let content = docs[side as usize].get().content;
                let is_there = is_there(side);
                content
                    .with(|content| work.here(content))
                    .filter(|_| is_there)
            })
        });
        let owned = cx.create_memo(move |_| {
            let here = here.get();
            let open = work.open.get().filter(|open| open.view == id);
            let is_open =
                |id: &str| open.as_ref().is_some_and(|open| open.id() == id);
            let of = |id: String, about: Vec<About>, is_deleted: bool| {
                let sides = sides_of(&work, &here, &about);
                (!sides.is_empty()).then(|| Owned {
                    is_open: is_open(&id),
                    id,
                    about,
                    sides,
                    is_deleted,
                })
            };
            let comments = work.comments.get().map(|comments| comments.all());
            let comments = comments.filter(|all| all.is_some());
            let comments = comments.map(|all| all.inner());
            let ids = comments.map_or(Vec::new(), |all| all.keys());
            let is_kept = open
                .as_ref()
                .is_none_or(|open| ids.iter().any(|id| id == open.id()));
            let kept = ids.into_iter().filter_map(|id| {
                let one = comments?.by_key(id.clone());
                if one.is_over().try_get()? {
                    return None;
                }
                of(id, one.about().try_get()?, one.is_deleted().try_get()?)
            });
            let mut owned: Vec<_> = kept.collect();
            if let Some(open) = open.as_ref().filter(|_| !is_kept) {
                let about = open.comment.about.clone();
                owned.extend(of(open.comment.id.clone(), about, false));
            }
            owned
        });
        let asked = cx.create_memo(move |_| {
            owned.with(|owned| {
                let of = |comment: &Owned| {
                    let of = |(i, side): &(usize, Side)| Asked {
                        side: *side,
                        comment: comment.id.clone(),
                        about: *i,
                        lines: comment.about[*i].lines.clone(),
                        text: comment.about[*i].text.clone(),
                    };
                    comment.sides.iter().map(of).collect::<Vec<_>>()
                };
                owned.iter().flat_map(of).collect::<Vec<_>>()
            })
        });
        let found: RwSignal<Found> = cx.create_rw_signal(HashMap::new());
        let is_of = Rc::new(is_of);
        for side in Side::BOTH {
            let places = CommentPlaces::new(cx);
            let answer = places.found();
            let doc = docs[side as usize];
            cx.create_effect(move |_| {
                let wanted = asked.with(|asked| {
                    let comments = work.comments.get_untracked();
                    let of_side = asked.iter().filter(|of| of.side == side);
                    let wanted = of_side.filter_map(|of| {
                        Some(Wanted {
                            comment: of.comment.clone(),
                            about: of.about,
                            lines: of.lines.clone(),
                            text_id: of.text.clone(),
                            text: comments.as_ref()?.text(&of.text)?,
                        })
                    });
                    wanted.collect::<Vec<_>>()
                });
                let doc = doc.get();
                if !wanted.is_empty() && doc.loaded.get() {
                    let (text, stamp) = doc.buffer.with(|buffer| {
                        (buffer.text().clone(), stamp_of(&doc, buffer.rev()))
                    });
                    places.look(text, stamp, wanted);
                }
            });
            let is_of = is_of.clone();
            cx.create_effect(move |_| {
                answer.with(|answer| {
                    if let Some((stamp, places)) = answer
                        && is_of(side, *stamp)
                    {
                        found.update(|found| found.extend(places.clone()));
                    }
                })
            });
        }
        let shown = cx.create_memo(move |_| {
            owned.with(|owned| {
                found.with(|found| {
                    let comments = work.comments.get_untracked();
                    let of =
                        |owned: &Owned| shown_as(owned, found, comments.as_ref());
                    owned.iter().filter_map(of).collect()
                })
            })
        });
        Self {
            id,
            work,
            docs,
            here,
            found,
            shown,
        }
    }

    /// The work that they belong to.
    pub fn work(&self) -> CommentedWork {
        self.work
    }

    /// Tracked, in the order of their numbers.
    pub fn shown(&self) -> Memo<Vec<ShownComment>> {
        self.shown
    }

    /// Goes on with the places that `of` has them at, which this one is a copy of.
    pub fn take_places_of(&self, of: &CommentsShown) {
        self.found.set(of.found.get_untracked());
    }

    /// Has the one that is open in `of` be open in `editor` of this one.
    pub fn take_open_of(&self, of: &CommentsShown, editor: EditorId) {
        self.work.move_open(of.id, self.id, editor);
    }

    pub fn has_open(&self, open: &OpenComment) -> bool {
        open.view == self.id
    }

    /// Whether one of them is open, untracked.
    pub fn has_one_open(&self) -> bool {
        self.work.open.with_untracked(|open| {
            open.as_ref().is_some_and(|open| self.has_open(open))
        })
    }

    /// Whether the open one, tracked, is one of these and has its box in none of their texts.
    pub fn is_open_nowhere(&self) -> bool {
        let is_shown = |open: &OpenComment| {
            self.shown
                .with(|shown| shown.iter().any(|of| of.id == open.id()))
        };
        let open = self.work.open().filter(|open| open.view == self.id);
        open.is_some_and(|open| !is_shown(&open))
    }

    /// Opens one that is shown.
    pub fn open(&self, id: &str, editor: EditorId) {
        self.work.open_kept(id, self.id, editor);
    }

    /// Has the comments go along with the lines of an edit, till they are looked for in the new text.
    pub fn move_along(&self, moved: &[Moved; 2]) {
        let sides: HashMap<(String, usize), Side> =
            self.shown.with_untracked(|shown| {
                let of = |of: &ShownComment| {
                    let id = of.id.clone();
                    let sides = of.places.iter().map(|of| (of.about, of.side));
                    let sides = sides.collect::<Vec<_>>();
                    sides
                        .into_iter()
                        .map(move |(i, side)| ((id.clone(), i), side))
                };
                shown.iter().flat_map(of).collect()
            });
        if sides.is_empty() || moved.iter().all(Option::is_none) {
            return;
        }
        self.found.update(|found| {
            for (key, place) in found.iter_mut() {
                let Some(side) = sides.get(key) else {
                    continue;
                };
                let moved = &moved[*side as usize];
                let start = moved_line(moved, place.lines.start);
                let last = moved_line(moved, place.lines.end - 1);
                place.lines = start..last.max(start) + 1;
            }
        });
    }

    /// Opens the box of the line that the caret is in, or of those that are selected: the one that is
    /// there, or a new one while review is on. Says why there is none.
    pub fn comment(&self, editor: &EditorData) -> Result<(), NoComment> {
        let (lines, is_selection) = lines_at_the_caret(editor);
        self.comment_on(editor, lines, is_selection)
    }

    /// As [`Self::comment`], for a line of the editor, or for all that are selected if it is one of
    /// them.
    pub fn comment_on_line(
        &self,
        editor: &EditorData,
        line: usize,
    ) -> Result<(), NoComment> {
        match lines_at_the_caret(editor) {
            (lines, true) if lines.contains(&line) => {
                self.comment_on(editor, lines, true)
            }
            _ => self.comment_on(editor, line..line + 1, false),
        }
    }

    fn comment_on(
        &self,
        editor: &EditorData,
        lines: Range<usize>,
        is_selection: bool,
    ) -> Result<(), NoComment> {
        let both = editor.doc().both();
        let mut about = match (&both, editor.diff_rows()) {
            (Some(both), _) => on_sides(&both.table, lines),
            (None, None) => vec![(Side::Right, lines)],
            (None, Some((_, Side::Right))) => vec![(Side::Right, lines)],
            (None, Some((_, Side::Left))) => {
                let table = editor.kind.with_untracked(|kind| match kind {
                    EditorViewKind::Diff(diff) => {
                        diff.changes.with_untracked(|changes| Table::new(changes))
                    }
                    EditorViewKind::Normal => Table::default(),
                });
                // A deleted file has the old side alone.
                let has_new = self
                    .here
                    .with_untracked(|here| here[Side::Right as usize].is_some());
                match has_new {
                    true => lines
                        .filter_map(|line| table.line_of(Side::Left, line))
                        .flat_map(|line| on_sides(&table, line..line + 1))
                        .collect(),
                    false => vec![(Side::Left, lines)],
                }
            }
        };
        merge(&mut about);
        let is_it = |of: &&ShownComment| {
            let mut own: Vec<_> = of.about().collect();
            if is_selection {
                merge(&mut own);
                return own == about;
            }
            let lasts: Vec<_> = own
                .into_iter()
                .map(|(side, lines)| (side, lines.end - 1))
                .collect();
            let under = Commented::under(&lasts, both.as_deref());
            let line = |(side, lines): &(Side, Range<usize>)| (*side, lines.start);
            let at = about.first().map(line);
            under == at.and_then(|at| Commented::under(&[at], both.as_deref()))
        };
        let there = self.shown.with_untracked(|shown| {
            let there = shown.iter().filter(|of| !of.is_deleted).filter(is_it);
            there.last().map(|of| of.id.clone())
        });
        if let Some(id) = there {
            self.open(&id, editor.id());
            return Ok(());
        }
        if !editor.common.is_reviewing_untracked() {
            return Err(NoComment::NotInReview);
        }
        self.write(about, editor.id())
    }

    /// Opens a new one on lines of the sides, or says why there is none.
    fn write(
        &self,
        lines: Vec<(Side, Range<usize>)>,
        editor: EditorId,
    ) -> Result<(), NoComment> {
        let (work, comments) = self.work.to_write()?;
        let here = self.here.get_untracked();
        let mut had_changes = false;
        let about = lines.into_iter().filter_map(|(side, lines)| {
            let of = here[side as usize].clone()?;
            let doc = self.docs[side as usize].get_untracked();
            let text = doc
                .buffer
                .with_untracked(|buffer| buffer.text().to_string());
            let new = here[Side::Right as usize].as_ref();
            let (path, base_path) = match of.side {
                CommentSide::New => {
                    let (base_path, has_changes) =
                        self.work.in_base(&work, &of.path);
                    had_changes |= has_changes;
                    (of.path, base_path)
                }
                CommentSide::Old => {
                    had_changes = true;
                    let path = new.map_or(of.path.clone(), |new| new.path.clone());
                    (path, Some(of.path))
                }
            };
            Some(About {
                side: of.side,
                lines,
                path,
                base_path,
                text: comments.keep_text(&text),
            })
        });
        let about: Vec<_> = about.collect();
        if about.is_empty() {
            return Err(match here.iter().any(Option::is_some) {
                true => NoComment::OtherText,
                false => NoComment::OtherFile,
            });
        }
        let comment = Comment::new(String::new(), about, had_changes);
        self.work.open_one(comment, true, comments, self.id, editor);
        Ok(())
    }
}

/// The lines of the last caret or its selection, and whether it is one.
fn lines_at_the_caret(editor: &EditorData) -> (Range<usize>, bool) {
    let line_of = |offset| editor.editor.line_of_offset(offset);
    editor.cursor().with_untracked(|cursor| match &cursor.mode {
        CursorMode::Normal { offset, .. } => {
            let line = line_of(*offset);
            (line..line + 1, false)
        }
        CursorMode::Visual { start, end, .. } => {
            let [first, last] = [*start.min(end), *start.max(end)];
            (line_of(first)..line_of(last) + 1, true)
        }
        CursorMode::Insert(selection) => {
            let last = selection.last_inserted();
            let last = last.or(selection.regions().last());
            let [min, max] = last.map_or([0, 0], |of| [of.min(), of.max()]);
            let (first, last) = (line_of(min), line_of(max));
            // One that ends before the first letter of a line has nothing of it.
            let ends_before = last > first
                && editor.editor.rope_text().offset_of_line(last) == max;
            let last = if ends_before { last - 1 } else { last };
            (first..last + 1, min != max)
        }
    })
}

/// Lines of the text of both by the sides, those that are alike by the new one.
fn on_sides(table: &Table, lines: Range<usize>) -> Vec<(Side, Range<usize>)> {
    let on = lines.filter_map(|line| table.place(line));
    on.map(|(side, line)| (side, line..line + 1)).collect()
}

/// Makes one of those that follow each other, the old side first.
fn merge(lines: &mut Vec<(Side, Range<usize>)>) {
    lines.sort_by_key(|(side, lines)| (*side, lines.start));
    lines.dedup_by(|(side, next), (before, lines)| {
        let goes_on = side == before && next.start == lines.end;
        if goes_on {
            lines.end = next.end;
        }
        goes_on
    });
}

fn stamp_of(doc: &Doc, rev: u64) -> Stamp {
    (doc.buffer_id, rev)
}

/// The side that each part of a comment is looked for in: its own, or where a view lacks that the
/// one that is there.
fn sides_of(
    work: &CommentedWork,
    here: &[Option<Here>; 2],
    about: &[About],
) -> Vec<(usize, Side)> {
    let names = |about: &About| match about.side {
        // One that is gone from the disk can still be open.
        CommentSide::New => work.file_of(about).or_else(|| Some(about.path.clone())),
        CommentSide::Old => about.base_path.clone(),
    };
    let abouts = about.iter().enumerate();
    let own = abouts.clone().filter_map(|(i, about)| {
        let name = names(about)?;
        let is_here = |side: &Side| {
            let here = here[*side as usize].as_ref();
            here.is_some_and(|here| here.side == about.side && here.path == name)
        };
        Some((i, Side::BOTH.into_iter().find(is_here)?))
    });
    let own: Vec<_> = own.collect();
    if !own.is_empty() {
        return own;
    }
    let [left, right] = here;
    let (side, only) = match (left, right) {
        (Some(only), None) => (Side::Left, only),
        (None, Some(only)) => (Side::Right, only),
        _ => return Vec::new(),
    };
    let is_it = |about: &About| match only.side {
        CommentSide::New => about.path == only.path,
        CommentSide::Old => about.base_path.as_ref() == Some(&only.path),
    };
    abouts
        .filter(|(_, about)| about.side != only.side && is_it(about))
        .map(|(i, _)| (i, side))
        .collect()
}

fn shown_as(
    comment: &Owned,
    found: &Found,
    comments: Option<&WorkComments>,
) -> Option<ShownComment> {
    let places = comment.sides.iter().filter_map(|(i, side)| {
        let about = &comment.about[*i];
        let place = match found.get(&(comment.id.clone(), *i)) {
            Some(place) => place.clone(),
            // One that is just being written stands in the text that is there.
            None if comment.is_open => CommentPlace {
                lines: about.lines.clone(),
                sign: None,
            },
            None => return None,
        };
        let was = place.sign.and_then(|_| {
            let text = comments?.text(&about.text)?;
            Some(text.lines().nth(about.lines.start)?.trim().to_string())
        });
        Some(ShownPlace {
            about: *i,
            side: *side,
            place,
            is_removed: about.side == CommentSide::Old,
            was,
        })
    });
    let places: Vec<_> = places.collect();
    (!places.is_empty()).then(|| ShownComment {
        id: comment.id.clone(),
        is_deleted: comment.is_deleted,
        is_open: comment.is_open,
        places,
    })
}

impl CommentedWork {
    /// The file that the new side of a comment is about, by the name it has now. As in a comment it
    /// is from the root of the repository, with slashes.
    pub fn file_of(&self, about: &About) -> Option<String> {
        let work = self.work.get()??;
        if self.other.with(Option::is_some) {
            // Of a file elsewhere it is not told whether it was renamed.
            return Some(about.path.clone());
        }
        self.texts
            .with(|texts| file_now(&work.root, about, texts, self.review))
    }
}
