//! What a person has done in a review and can take back: marks, and deleted comments.

use std::sync::Arc;

use floem::reactive::{SignalGet, SignalUpdate};

use super::{all_marks::WayBack, comment::Comment, commented::CommentedWork};

/// How much is remembered.
const MOST: usize = 100;

pub enum Done {
    /// Lines got marks or lost them.
    Marked(WayBack),
    /// This one was deleted. It has its text, and beside it are those that it was written on.
    Deleted(Box<Comment>, Vec<Arc<str>>),
}

impl CommentedWork {
    /// Remembers what was marked or lost its marks, if anything did.
    pub fn has_marked(&self, way_back: WayBack) {
        if !way_back.is_empty() {
            self.has_done(Done::Marked(way_back));
        }
    }

    fn has_done(&self, done: Done) {
        self.done.update(|all| {
            if all.len() == MOST {
                all.remove(0);
            }
            all.push(done);
        });
    }

    /// Deletes a comment.
    pub fn delete(&self, id: &str) {
        let comments = self.comments.get_untracked();
        let kept = comments.and_then(|of| of.one(id).try_get_untracked());
        if let Some(comment) = kept.filter(|comment| !comment.is_deleted) {
            self.has_deleted(comment);
            self.change(id, Comment::delete);
        }
    }

    /// Remembers a comment as it was before it was deleted.
    pub(super) fn has_deleted(&self, comment: Comment) {
        let Some(comments) = self.comments.get_untracked() else {
            return;
        };
        let about = comment.about.iter();
        let texts = about.filter_map(|about| comments.text(&about.text));
        let texts = texts.collect();
        self.has_done(Done::Deleted(Box::new(comment), texts));
    }

    /// What was done last, which is not remembered any more.
    pub(super) fn take_last_done(&self) -> Option<Done> {
        self.done.try_update(Vec::pop).flatten()
    }

    /// Brings back a deleted comment as it was. False if it is there.
    pub(super) fn restore(&self, comment: &Comment, texts: &[Arc<str>]) -> bool {
        let Some(comments) = self.comments.get_untracked() else {
            return false;
        };
        let kept = comments.one(&comment.id).try_get_untracked();
        if kept.as_ref().is_some_and(|kept| !kept.is_deleted) {
            return false;
        }
        for text in texts {
            comments.keep_text(text);
        }
        match kept {
            Some(_) => comments.change(&comment.id, |now| now.restore(comment)),
            None => {
                let mut again = comment.clone();
                again.restore(comment);
                comments.add(again);
            }
        }
        true
    }
}
