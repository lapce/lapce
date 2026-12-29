//! The comments of all windows of a Lapce.

use std::sync::Arc;

use floem::reactive::{SignalGet, SignalWith};
use floem_store::{Handle, InnerStep, KeyStep, RootPath, StoreRoot};
use lapce_rpc::source_control::text_id;

use super::{
    all_kept::{AllKept, WorkKept},
    comment::{About, Comment},
};

pub type AllComments = AllKept<Comment>;

pub type WorkComments = WorkKept<Comment>;

/// None till they are read. Deleted ones are among them.
pub type Comments = Option<Vec<Comment>>;

/// One of them, by its id.
pub type OneComment =
    Handle<StoreRoot<Comments>, KeyStep<InnerStep<RootPath<Comments>>, Comment>>;

impl WorkComments {
    pub fn one(&self, id: &str) -> OneComment {
        self.all().inner().by_key(id.to_string())
    }

    /// What they are about, all together, tracked.
    pub fn about(&self) -> Vec<About> {
        if self.all().is_none() {
            return Vec::new();
        }
        let all = self.all().inner();
        let about = |id| all.by_key(id).about().try_get();
        let about = all.keys().into_iter().filter_map(about);
        about.flatten().collect()
    }

    /// The whole text that a comment was written on, by its id.
    pub fn text(&self, id: &str) -> Option<Arc<str>> {
        self.beside.borrow().get(id).cloned()
    }

    /// Keeps `text` for the comments that are written on it, and gives its id.
    pub fn keep_text(&self, text: &str) -> String {
        let id = text_id(text.as_bytes());
        let mut texts = self.beside.borrow_mut();
        texts.entry(id.clone()).or_insert_with(|| text.into());
        id
    }

    /// Adds one for all windows, and on the disk within a second. Does nothing before they are read.
    pub fn add(&self, mut comment: Comment) {
        if self.all().with_untracked(Option::is_some) {
            // They are numbered by it, and the clock can be set back.
            let last = self.all().with_untracked(|all| {
                all.iter().flatten().map(|of| of.written).max()
            });
            comment.written = comment.written.max(last.unwrap_or(i64::MIN));
            self.all().inner().push(comment);
            self.has_changed();
        }
    }

    /// Changes one as [`Self::add`] adds one. Who reads a part of it that stays is not told.
    pub fn change(&self, id: &str, change: impl FnOnce(&mut Comment)) {
        let one = self.one(id);
        let Some(mut comment) = one.try_get_untracked() else {
            return;
        };
        change(&mut comment);
        if one.with_untracked(|before| *before != comment) {
            one.patch(comment);
            self.has_changed();
        }
    }
}
