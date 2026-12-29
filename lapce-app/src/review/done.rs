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

#[cfg(test)]
mod tests {
    use floem::reactive::Scope;
    use lapce_rpc::source_control::{WorkName, text_id};

    use super::*;
    use crate::review::{
        PieceOfWork,
        all_comments::{AllComments, WorkComments},
        all_marks::Act,
        comment::{About, CommentSide},
        mark::Given,
    };

    fn comments(folder: &std::path::Path) -> WorkComments {
        let all = AllComments::new(folder.join("comments"));
        let work = PieceOfWork {
            repository: "/r/.git".into(),
            root: "/r".into(),
            name: WorkName::Branch("refs/heads/main".into()),
            before: Vec::new(),
        };
        let comments = all.open("Local".into(), &work, 0);
        comments.all().set(Some(Vec::new()));
        comments
    }

    #[test]
    fn the_last_hundred_acts_are_remembered_that_did_something() {
        let work = CommentedWork::new(Scope::new());
        for n in 0..=MOST {
            let act = Act::TakeBack(Given::default());
            work.has_marked(vec![(n.to_string(), act)]);
            work.has_marked(Vec::new());
        }
        let mut files = Vec::new();
        while let Some(Done::Marked(way_back)) = work.take_last_done() {
            files.push(way_back[0].0.parse::<usize>().unwrap());
        }
        assert_eq!(files, Vec::from_iter((1..=MOST).rev()));
    }

    #[test]
    fn a_deleted_comment_comes_back_with_the_text_that_it_was_written_on() {
        let disk = tempfile::tempdir().unwrap();
        let work = CommentedWork::new(Scope::new());
        work.comments.set(Some(comments(disk.path())));
        let about = About {
            side: CommentSide::New,
            lines: 0..1,
            path: "a.txt".into(),
            base_path: None,
            text: text_id(b"on"),
        };
        let comment = Comment::new("why?".into(), vec![about], true);
        let texts: [Arc<str>; 1] = ["on".into()];
        // Nothing of it is there any more.
        assert!(work.restore(&comment, &texts));
        let all = work.comments.get_untracked().unwrap();
        assert_eq!(all.text(&text_id(b"on")).as_deref(), Some("on"));
        let now = || all.one(&comment.id).get_untracked();
        assert_eq!((now().text, now().is_deleted), ("why?".into(), false));
        assert!(!work.restore(&comment, &texts), "it is there");
        work.delete(&comment.id);
        assert!(now().is_deleted);
        let Some(Done::Deleted(before, texts)) = work.take_last_done() else {
            panic!("it was deleted");
        };
        assert!(work.restore(&before, &texts));
        assert!(!now().is_deleted);
    }
}
