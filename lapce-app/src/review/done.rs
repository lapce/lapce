//! What a person has done in a review and can take back: marks, and deleted comments.

use std::sync::Arc;

use floem::reactive::{SignalGet, SignalUpdate};

use super::{
    all_comments::WorkComments, all_marks::AllGiven, comment::Comment,
    commented::CommentedWork,
};

/// How much is remembered.
const MOST: usize = 100;

pub enum Done {
    /// These lines got a mark.
    Marked(AllGiven),
    /// This one was deleted. It has its text, and beside it are those that it was written on, and
    /// the comments that it was one of.
    Deleted(Box<Comment>, Vec<Arc<str>>, WorkComments),
}

impl CommentedWork {
    /// Remembers what was marked, if anything was.
    pub fn has_marked(&self, given: AllGiven) {
        if given.iter().any(|(_, of)| !of.is_empty()) {
            self.has_done(Done::Marked(given));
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
        let Some(comments) = self.comments.get_untracked() else {
            return;
        };
        let kept = comments.one(id).try_get_untracked();
        if let Some(comment) = kept.filter(|comment| !comment.is_deleted) {
            self.has_deleted(comment, &comments);
            comments.change(id, Comment::delete);
        }
    }

    /// Remembers one of `comments` as it was before it was deleted.
    pub(super) fn has_deleted(&self, comment: Comment, comments: &WorkComments) {
        let about = comment.about.iter();
        let texts = about.filter_map(|about| comments.text(&about.text));
        let texts = texts.collect();
        let comments = comments.clone();
        self.has_done(Done::Deleted(Box::new(comment), texts, comments));
    }

    /// What was done last, which is not remembered any more.
    pub(super) fn take_last_done(&self) -> Option<Done> {
        self.done.try_update(Vec::pop).flatten()
    }
}

impl WorkComments {
    /// Brings back a deleted comment as it was. False if it is there.
    pub(super) fn restore(&self, comment: &Comment, texts: &[Arc<str>]) -> bool {
        let kept = self.one(&comment.id).try_get_untracked();
        if kept.as_ref().is_some_and(|kept| !kept.is_deleted) {
            return false;
        }
        for text in texts {
            self.keep_text(text);
        }
        match kept {
            Some(_) => self.change(&comment.id, |now| now.restore(comment)),
            None => {
                let mut again = comment.clone();
                again.restore(comment);
                self.add(again);
            }
        }
        true
    }
}
