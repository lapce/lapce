//! A comment in Review, and how two Lapces' states of the same ones become one.

use std::{
    borrow::Cow,
    collections::HashMap,
    hash::{BuildHasher, RandomState},
    ops::Range,
    time::{SystemTime, UNIX_EPOCH},
};

use floem_store::Store;
use lapce_rpc::source_control::WorkBefore;
use serde::{Deserialize, Serialize};

use super::kept_folder::{Kept, Texts};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommentSide {
    Old,
    New,
}

/// The lines of one side that a comment is about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct About {
    pub side: CommentSide,
    pub lines: Range<usize>,
    /// From the root of the repository, with slashes.
    pub path: String,
    /// The path in the base, if the file is there.
    pub base_path: Option<String>,
    /// The id of the whole text it was written on, which is kept beside.
    pub text: String,
}

/// What was done with a comment since its text is as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Given {
    New,
    /// It was on the clipboard. Whether it was pasted is not known.
    Copied,
    Sent,
}

/// The text that a comment had when it was copied or sent.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Copied {
    pub at: i64,
    pub text: String,
    /// Whether an agent got this text.
    #[serde(default)]
    pub is_sent: bool,
}

impl Copied {
    pub fn given(&self, text: &str) -> Given {
        match self.is_sent {
            _ if self.text != text => Given::New,
            true => Given::Sent,
            false => Given::Copied,
        }
    }
}

/// Times are in milliseconds since 1970.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Store)]
pub struct Comment {
    #[store(key, rename = key)]
    pub id: String,
    /// None till it is on disk, where no other Lapce can take the same.
    pub number: Option<u32>,
    pub text: String,
    pub written: i64,
    /// When its text was changed, or it was deleted or brought back.
    pub changed: i64,
    pub is_deleted: bool,
    /// A deleted one that cannot be brought back any more. Its number stays taken.
    pub is_over: bool,
    pub copied: Option<Copied>,
    /// Whether its file had changes as it was written.
    pub had_changes: bool,
    /// Whether it went from the base's own branch to one that was made of it.
    pub gone_along: bool,
    pub about: Vec<About>,
}

impl Comment {
    pub fn new(text: String, about: Vec<About>, had_changes: bool) -> Self {
        let now = now();
        Self {
            id: new_id(),
            number: None,
            text,
            written: now,
            changed: now,
            is_deleted: false,
            is_over: false,
            copied: None,
            had_changes,
            gone_along: false,
            about,
        }
    }

    pub fn given(&self) -> Given {
        let copied = self.copied.as_ref();
        copied.map_or(Given::New, |copied| copied.given(&self.text))
    }

    pub fn set_text(&mut self, text: String) {
        if self.text != text {
            self.text = text;
            self.has_changed();
        }
    }

    pub fn delete(&mut self) {
        if !self.is_deleted {
            self.is_deleted = true;
            self.has_changed();
        }
    }

    pub fn bring_back(&mut self) {
        if self.is_deleted && !self.is_over {
            self.is_deleted = false;
            self.has_changed();
        }
    }

    /// Has it be again as it was before it was deleted, also once its way back has ended.
    pub fn restore(&mut self, before: &Self) {
        *self = Self {
            number: self.number.or(before.number),
            changed: self.changed,
            ..before.clone()
        };
        self.has_changed();
    }

    /// Ends the way back of a deleted one, and with it all that is kept but its number. That is no
    /// change by a person, so a later one made elsewhere wins.
    pub fn end_way_back(&mut self) {
        if self.is_deleted && !self.is_over {
            self.is_over = true;
            self.text.clear();
            self.copied = None;
            self.about.clear();
        }
    }

    /// One that was sent stays so if it is copied too.
    pub fn set_given(&mut self, is_sent: bool) {
        let is_sent = is_sent || self.given() == Given::Sent;
        let before = self.copied.as_ref().map_or(0, |copied| copied.at + 1);
        self.copied = Some(Copied {
            at: now().max(before),
            text: self.text.clone(),
            is_sent,
        });
    }

    fn has_changed(&mut self) {
        // The clock can be set back.
        self.changed = now().max(self.changed + 1);
    }

    /// Takes in what `other` has of the same comment. It does not matter which one takes in which.
    fn join(&mut self, other: &Self) {
        let number = self
            .number
            .min(other.number)
            .or(self.number.max(other.number));
        let copied = self.copied.clone().max(other.copied.clone());
        let gone_along = self.gone_along || other.gone_along;
        let rank =
            |of: &Self| (of.changed, of.is_over, of.is_deleted, of.text.clone());
        if rank(other) > rank(self) {
            *self = other.clone();
        }
        self.number = number;
        self.gone_along = gone_along;
        self.copied = copied.filter(|_| !self.is_over);
    }
}

/// The comments of both, each once: the later change wins.
pub fn joined(mut all: Vec<Comment>, others: &[Comment]) -> Vec<Comment> {
    let mut at: HashMap<String, usize> = HashMap::new();
    for (n, comment) in all.iter().enumerate() {
        at.insert(comment.id.clone(), n);
    }
    for other in others {
        match at.get(&other.id) {
            Some(n) => all[*n].join(other),
            None => all.push(other.clone()),
        }
    }
    all.sort_by(|a, b| {
        // Those without a number get one in the order in which they were written.
        let place = |of: &Comment| (of.number.unwrap_or(u32::MAX), of.written);
        place(a).cmp(&place(b))
    });
    all
}

pub fn now() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |now| now.as_millis() as i64)
}

fn new_id() -> String {
    // Each state has random keys.
    let word = |n: u8| RandomState::new().hash_one((n, now(), std::process::id()));
    format!("{:016x}{:016x}", word(0), word(1))
}

/// All comments of a window, with the texts that they were written on.
#[derive(Clone, Debug, Default)]
pub struct CommentsToWrite {
    pub comments: Vec<Comment>,
    pub texts: Texts,
}

impl Kept for Comment {
    const NAME: &'static str = "comments";
    const VERSION: u32 = 1;
    const TEXTS: &'static str = "texts";
    const IS_READ_WITH_TEXTS: bool = true;
    const HAS_SAFE_TEXTS: bool = true;

    type Beside = Texts;
    type Change = CommentsToWrite;

    fn to_write(all: &[Self], texts: &mut Texts) -> CommentsToWrite {
        let ids = all.iter().flat_map(Kept::texts);
        let texts = ids.filter_map(|id| texts.get_key_value(id));
        CommentsToWrite {
            comments: all.to_vec(),
            texts: texts.map(|(id, text)| (id.clone(), text.clone())).collect(),
        }
    }

    fn both(_: CommentsToWrite, after: CommentsToWrite) -> CommentsToWrite {
        // It has all of them.
        after
    }

    fn texts_with(change: &CommentsToWrite) -> HashMap<&str, Cow<'_, str>> {
        let texts = change.texts.iter();
        texts
            .map(|(id, text)| (id.as_str(), Cow::Borrowed(&**text)))
            .collect()
    }

    fn changed(
        on_disk: Vec<Self>,
        change: &CommentsToWrite,
        _: &(dyn Fn(&str) -> Option<String> + Sync),
    ) -> Vec<Self> {
        joined(on_disk, &change.comments)
    }

    fn taken_in(
        ours: Vec<Self>,
        on_disk: Vec<Self>,
        _has_changed: bool,
        texts: &mut Texts,
        more: Texts,
    ) -> Vec<Self> {
        texts.extend(more);
        joined(ours, &on_disk)
    }

    fn joined(all: Vec<Self>, others: &[Self]) -> Vec<Self> {
        joined(all, others)
    }

    fn texts(&self) -> impl Iterator<Item = &str> {
        self.about.iter().map(|about| about.text.as_str())
    }

    fn was_there(&self, before: &WorkBefore) -> bool {
        self.written / 1000 <= before.until
            && !(before.is_of_base && self.gone_along)
    }

    fn is_gone(&self) -> bool {
        self.is_deleted
    }

    fn goes_along(&mut self) -> bool {
        !std::mem::replace(&mut self.gone_along, true)
    }

    fn give_numbers(all: &mut [Self], next: Option<u32>) -> Option<u32> {
        let highest = all.iter().filter_map(|comment| comment.number).max();
        let mut next = next.unwrap_or(1).max(highest.map_or(1, |n| n + 1));
        for comment in all.iter_mut() {
            // A deleted one can come back, and stands where it was then.
            if comment.number.is_none() && !comment.is_over {
                comment.number = Some(next);
                next += 1;
            }
        }
        Some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_later_than_the_one_before_whatever_the_clock_says() {
        let mut comment = Comment::new("one".into(), Vec::new(), true);
        comment.changed += 3_600_000;
        let before = comment.clone();
        comment.set_text("two".into());
        assert_eq!(joined(vec![before], &[comment.clone()]), [comment]);
    }

    #[test]
    fn it_does_not_matter_which_of_two_states_takes_in_which() {
        let one = Comment::new("one".into(), Vec::new(), true);
        let with = |change: fn(&mut Comment)| {
            let mut comment = one.clone();
            change(&mut comment);
            comment
        };
        let states = [
            one.clone(),
            with(|comment| comment.number = Some(1)),
            with(|comment| comment.text = "two".into()),
            with(|comment| comment.set_text("three".into())),
            with(|of| of.set_given(false)),
            with(Comment::delete),
            with(|comment| comment.gone_along = true),
            with(|comment| {
                comment.delete();
                comment.end_way_back();
            }),
        ];
        let of = |a: &Comment, b: &Comment| joined(vec![a.clone()], &[b.clone()]);
        for a in &states {
            for b in &states {
                assert_eq!(of(a, b), of(b, a));
                for c in &states {
                    let [ab, bc] = [of(a, b), of(b, c)];
                    assert_eq!(of(&ab[0], c), of(a, &bc[0]));
                }
            }
        }
        let over = &states[7];
        assert_eq!(of(&states[4], over)[0].copied, None);
        assert_eq!(of(&states[1], over)[0].number, Some(1));
    }

    #[test]
    fn a_later_change_wins_against_a_deletion_that_is_over() {
        let mut one = Comment::new("one".into(), Vec::new(), true);
        one.number = Some(1);
        let mut over = one.clone();
        over.delete();
        let mut back = over.clone();
        over.end_way_back();
        let mut edited = one;
        edited.changed = over.changed;
        edited.set_text("two".into());
        back.bring_back();
        for later in [edited, back] {
            for (a, b) in [(&over, &later), (&later, &over)] {
                assert_eq!(joined(vec![a.clone()], &[b.clone()]), [later.clone()]);
            }
        }
    }

    #[test]
    fn a_copied_one_is_new_again_once_its_text_is_another() {
        let mut comment = Comment::new("one".into(), Vec::new(), true);
        assert_eq!(comment.given(), Given::New);
        comment.set_given(false);
        assert_eq!(comment.given(), Given::Copied);
        comment.set_text("two".into());
        assert_eq!(comment.given(), Given::New);
        comment.set_text("one".into());
        assert_eq!(comment.given(), Given::Copied);
    }

    #[test]
    fn one_that_was_sent_stays_so_until_its_text_is_another() {
        let mut comment = Comment::new("one".into(), Vec::new(), true);
        for (is_sent, given) in [
            (false, Given::Copied),
            (true, Given::Sent),
            (false, Given::Sent),
        ] {
            comment.set_given(is_sent);
            assert_eq!(comment.given(), given);
        }
        comment.set_text("two".into());
        assert_eq!(comment.given(), Given::New);
        comment.set_given(false);
        assert_eq!(comment.given(), Given::Copied);
        // As a Lapce wrote it that sent nothing.
        let copied = r#"{ "at": 1, "text": "two" }"#;
        comment.copied = Some(serde_json::from_str(copied).unwrap());
        assert_eq!(comment.given(), Given::Copied);
    }
}
