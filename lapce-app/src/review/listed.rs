//! The comments of a piece of work in the order of the review's files, and where they are now. The
//! texts of files that are not open are read for it, so it is there only while it is used.

use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
};

use floem::reactive::{
    Effect, Memo, RwSignal, Scope, SignalGet, SignalTrack, SignalUpdate, SignalWith,
};
use floem_rope::Rope;
use lapce_core::buffer::rope_text::RopeText;
use lapce_rpc::{
    buffer::BufferId,
    proxy::ProxyResponse,
    source_control::{OldText, WorkName},
};

use crate::main_split::dispose_after_update;

use super::{
    ReviewData, Texts, UNCOMMITTED,
    all_comments::WorkComments,
    base_name,
    comment::{About, CommentSide, Given},
    copied_text::{CommentToCopy, Heading, LinesToCopy},
    file_order::{Place, place},
    name_in, old_path,
    place::{CommentPlace, Sign},
    places::{CommentPlaces, Stamp, Wanted},
    short_name, version_of,
};

/// A text of the review: a file by its name from the root of the repository.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct TextAt {
    /// Whether it is that of the base.
    is_old: bool,
    name: String,
}

/// Lines to look for, without the text they were written on.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Asked {
    comment: String,
    about: usize,
    lines: Range<usize>,
    text: String,
}

/// Where a part of a comment is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedPlace {
    about: usize,
    /// Whether it is in the text of the base.
    pub is_old: bool,
    pub lines: Range<usize>,
    pub sign: Option<Sign>,
}

/// A comment but for its number, its text and whether it was copied, which are asked for by the id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedComment {
    pub id: String,
    /// From the root of the repository, by the name it has now.
    pub file: String,
    /// The place of its file in the list of the review.
    pub(super) in_list: Option<usize>,
    /// Those of the old side first.
    pub places: Vec<ListedPlace>,
    /// Its file had changes as it was written, and has none now.
    pub has_no_changes_now: bool,
    /// There is no place to go to.
    pub is_file_gone: bool,
}

/// By what they are ordered: the files as in the list, then the others in the same way, and the lines.
pub(super) type Order<'a> = (usize, Place<'a>, usize, bool);

impl ListedComment {
    pub(super) fn order(&self) -> Order<'_> {
        let at = self.goes_to();
        let (is_old, line) = at.unwrap_or_default();
        (
            self.in_list.unwrap_or(usize::MAX),
            place(Path::new(&self.file)),
            line,
            !is_old,
        )
    }

    /// The last of its lines, which its box is under, and whether that is an old one.
    pub fn goes_to(&self) -> Option<(bool, usize)> {
        let last = self.places.last()?;
        Some((last.is_old, last.lines.end - 1))
    }

    /// The lines that a row tells.
    pub fn lines(&self) -> Option<Range<usize>> {
        let last = self.places.last()?;
        let of_side = self.places.iter().filter(|of| of.is_old == last.is_old);
        let start = of_side.map(|of| of.lines.start).min()?;
        Some(start..last.lines.end)
    }

    pub fn sign(&self) -> Option<Sign> {
        let signs = || self.places.iter().filter_map(|of| of.sign);
        signs()
            .find(|sign| *sign == Sign::Gone)
            .or_else(|| signs().next())
    }
}

/// The places in one text, which are looked for again whenever that is another.
#[derive(Clone)]
struct InText {
    scope: Scope,
    review: ReviewData,
    asked: RwSignal<Vec<Asked>>,
    places: CommentPlaces,
    /// The text that was looked in last.
    latest: RwSignal<Option<Stamp>>,
}

type Answer = Box<dyn FnOnce(Option<Rope>) + Send>;

impl InText {
    fn new(cx: Scope, review: ReviewData, at: &TextAt, asked: Vec<Asked>) -> Self {
        let scope = cx.create_child();
        let it = Self {
            scope,
            review,
            asked: scope.create_rw_signal(asked),
            places: CommentPlaces::new(scope),
            latest: scope.create_rw_signal(None),
        };
        match at.is_old {
            true => it.follow_base(at.name.clone()),
            false => it.follow_file(at.name.clone()),
        }
        it
    }

    fn path(&self, name: String) -> Memo<Option<PathBuf>> {
        let work = self.review.commented.work;
        self.scope.create_memo(move |_| {
            work.with(|work| Some(work.as_ref()?.as_ref()?.root.join(&name)))
        })
    }

    fn follow_base(&self, name: String) {
        let path = self.path(name);
        let answer = self.review.review;
        let version = self.scope.create_memo(move |_| {
            answer.with(|answer| {
                let review = answer.as_ref()?.as_ref().ok()?;
                Some(version_of(review))
            })
        });
        let it = self.clone();
        self.scope.create_effect(move |_| {
            it.asked.track();
            let (Some(path), Some(version)) = (path.get(), version.get()) else {
                return it.take_as_written();
            };
            it.read(|send| {
                let proxy = &it.review.proxy;
                proxy.get_buffer_head(path, version, move |answer| {
                    let Ok(ProxyResponse::BufferHeadResponse { content, .. }) =
                        answer
                    else {
                        return send(None);
                    };
                    send(match content {
                        OldText::Text(text) => Some(Rope::from(text)),
                        OldText::Absent => Some(Rope::from("")),
                        OldText::Unreadable(_) => None,
                    });
                });
            });
        });
    }

    fn follow_file(&self, name: String) {
        let path = self.path(name.clone());
        let docs = self.review.main_split.docs;
        let open = self.scope.create_memo(move |_| {
            let path = path.get()?;
            docs.with(|docs| docs.get(&path).map(|doc| doc.buffer_id))
        });
        let texts = self.review.commented.texts;
        let on_disk = self.scope.create_memo(move |_| {
            texts.with(|texts| texts.get(&name).cloned().flatten())
        });
        let it = self.clone();
        self.scope.create_effect(move |_| {
            it.asked.track();
            let Some(path) = path.get() else {
                return;
            };
            let doc = open
                .get()
                .and_then(|_| docs.with_untracked(|docs| docs.get(&path).cloned()));
            let doc = doc.filter(|doc| doc.loaded.get());
            if let Some(doc) = doc {
                // One that is open counts with its text here, saved or not.
                let (text, rev) = doc
                    .buffer
                    .with(|buffer| (buffer.text().clone(), buffer.rev()));
                let stamp = (doc.buffer_id, rev);
                it.latest.set(Some(stamp));
                return it.look(text, stamp);
            }
            on_disk.track();
            it.read(|send| {
                it.review.proxy.read_disk_text(path, move |answer| {
                    send(match answer {
                        Ok(ProxyResponse::DiskText { content, .. }) => {
                            Some(Rope::from(content))
                        }
                        _ => None,
                    });
                });
            });
        });
    }

    fn read(&self, ask: impl FnOnce(Answer)) {
        let stamp = self.begin();
        let it = self.clone();
        ask(Box::new(self.scope.create_sender(move |text| {
            if it.latest.get_untracked() != Some(stamp) {
                return;
            }
            match text {
                Some(text) => it.look(text, stamp),
                None => it.take_as_written(),
            }
        })));
    }

    fn begin(&self) -> Stamp {
        let stamp = (BufferId::next(), 0);
        self.latest.set(Some(stamp));
        stamp
    }

    fn look(&self, text: Rope, stamp: Stamp) {
        let comments = self.review.commented.comments.get_untracked();
        let wanted = self.asked.get_untracked().into_iter().filter_map(|asked| {
            Some(Wanted {
                text: comments.as_ref()?.text(&asked.text)?,
                comment: asked.comment,
                about: asked.about,
                lines: asked.lines,
                text_id: asked.text,
            })
        });
        self.places.look(text, stamp, wanted.collect());
    }

    /// They are told where they were written, as there is no text to look in.
    fn take_as_written(&self) {
        let place = |of: &Asked| {
            let lines = of.lines.clone();
            let place = CommentPlace { lines, sign: None };
            ((of.comment.clone(), of.about), place)
        };
        let asked = self.asked.get_untracked();
        let stamp = self.begin();
        self.places.take(stamp, asked.iter().map(place).collect());
    }

    /// Whether what is asked for was looked for in the text as it is, tracked.
    fn is_settled(&self) -> bool {
        let latest = self.latest.get();
        let found = self.places.found();
        found.with(|found| {
            latest.is_some() && found.as_ref().map(|(of, _)| *of) == latest
        })
    }
}

#[derive(Clone)]
pub struct ListedComments {
    review: ReviewData,
    sought: Memo<Vec<Sought>>,
    texts: RwSignal<Rc<BTreeMap<TextAt, InText>>>,
    listed: Memo<Vec<ListedComment>>,
}

/// One of the comments with the texts that its parts are looked for in, where there are any.
#[derive(Clone, PartialEq)]
struct Sought {
    id: String,
    about: Vec<About>,
    texts: Vec<Option<TextAt>>,
}

impl ListedComments {
    /// Those of the review's work, till `cx` ends.
    pub fn new(cx: Scope, review: ReviewData) -> Self {
        let sought = {
            let review = review.clone();
            cx.create_memo(move |_| sought(&review))
        };
        let asked = cx.create_memo(move |_| {
            let mut asked: BTreeMap<TextAt, Vec<Asked>> = BTreeMap::new();
            sought.with(|sought| {
                for comment in sought {
                    let parts = comment.about.iter().zip(&comment.texts);
                    for (about, (part, text)) in parts.enumerate() {
                        let Some(text) = text else { continue };
                        asked.entry(text.clone()).or_default().push(Asked {
                            comment: comment.id.clone(),
                            about,
                            lines: part.lines.clone(),
                            text: part.text.clone(),
                        });
                    }
                }
            });
            asked
        });
        let texts: RwSignal<Rc<BTreeMap<TextAt, InText>>> =
            cx.create_rw_signal(Rc::default());
        {
            let review = review.clone();
            cx.create_effect(move |_| {
                let asked = asked.get();
                let before = texts.get_untracked();
                let mut now = BTreeMap::new();
                for (at, asked) in asked {
                    let of = match before.get(&at) {
                        Some(of) => {
                            if of.asked.with_untracked(|before| *before != asked) {
                                of.asked.set(asked);
                            }
                            of.clone()
                        }
                        None => InText::new(cx, review.clone(), &at, asked),
                    };
                    now.insert(at, of);
                }
                let gone = before.iter().filter(|(at, _)| !now.contains_key(at));
                let gone: Vec<_> = gone.map(|(_, of)| of.scope).collect();
                let is_same = gone.is_empty() && before.len() == now.len();
                if !is_same {
                    texts.set(Rc::new(now));
                }
                gone.into_iter().for_each(dispose_after_update);
            });
        }
        let files = {
            let review = review.clone();
            cx.create_memo(move |_| files_in_order(&review))
        };
        let listed = {
            let review = review.clone();
            cx.create_memo(move |_| {
                let comments = review.comments();
                // The list can be old while git fails.
                let is_old = review.failed().with(Option::is_some);
                let texts = texts.get();
                let on_disk = review.commented.texts.get();
                files.with(|files| {
                    sought.with(|sought| {
                        let of = |sought: &Sought| {
                            listed(
                                sought,
                                (&texts, &on_disk),
                                (files.as_ref(), is_old),
                                comments.as_ref(),
                            )
                        };
                        let mut all: Vec<_> = sought.iter().filter_map(of).collect();
                        // Those at one place stay in the order of their numbers.
                        all.sort_by(|a, b| a.order().cmp(&b.order()));
                        all
                    })
                })
            })
        };
        Self {
            review,
            sought,
            texts,
            listed,
        }
    }

    /// Tracked by who reads it.
    pub fn listed(&self) -> Memo<Vec<ListedComment>> {
        self.listed
    }

    /// What was done with a comment as it reads now. It tracks the text, so a view asks in a memo.
    pub fn given(&self, id: &str) -> Given {
        let Some(comments) = self.review.comments() else {
            return Given::Copied;
        };
        let one = comments.one(id);
        let copied = one.copied().try_get().flatten();
        one.text().try_with(|text| match (text, &copied) {
            (Some(text), Some(copied)) => copied.given(text),
            (Some(_), None) => Given::New,
            (None, _) => Given::Copied,
        })
    }

    pub fn is_new(&self, id: &str) -> bool {
        self.given(id) == Given::New
    }

    /// One of them, tracked.
    pub fn one(&self, id: &str) -> Option<ListedComment> {
        self.listed
            .with(|all| all.iter().find(|of| of.id == id).cloned())
    }

    /// Whether it is known where one of them is, tracked.
    pub fn is_placed(&self, id: &str) -> bool {
        self.is_told(id) && self.is_looked_for(id)
    }

    /// Whether it is told that the file of one of them is there or gone, tracked. Its text is not read
    /// either way, and that can be known before.
    fn is_told(&self, id: &str) -> bool {
        let is_told = |of: &ListedComment| {
            let texts = self.review.commented.texts;
            of.in_list.is_some() || texts.with(|texts| texts.contains_key(&of.file))
        };
        let one = self.one(id);
        self.review.base().is_none() || one.as_ref().is_some_and(is_told)
    }

    fn is_looked_for(&self, id: &str) -> bool {
        let is_found = |(n, at): (usize, &Option<TextAt>)| {
            let Some(at) = at else {
                return true;
            };
            let text = self.texts.with(|texts| texts.get(at).cloned());
            text.is_some_and(|text| {
                let found = text.places.found();
                text.is_settled()
                    && found.with(|found| {
                        let found = found.as_ref();
                        found.is_some_and(|(_, places)| {
                            places.contains_key(&(id.to_string(), n))
                        })
                    })
            })
        };
        self.sought.with(|sought| {
            let of = sought.iter().find(|of| of.id == id);
            of.is_some_and(|of| of.texts.iter().enumerate().all(is_found))
        })
    }

    /// Whether it is known where they are, tracked.
    pub fn is_found(&self) -> bool {
        let Some(comments) = self.review.comments() else {
            return self.review.work().is_some();
        };
        let is_answered = self.review.base().is_none() || self.review.is_answered();
        let is_read = comments.all().is_some();
        is_answered
            && is_read
            && self
                .texts
                .with(|texts| texts.values().all(InText::is_settled))
    }

    /// Whether all is known that a text of them needs, tracked: where they are, and their numbers.
    pub fn is_settled(&self) -> bool {
        self.is_found()
            && self.review.comments().is_none_or(|comments| {
                self.listed.with(|listed| {
                    let number = |of: &ListedComment| {
                        comments.one(&of.id).number().try_get().flatten()
                    };
                    listed.iter().all(|of| number(of).is_some())
                })
            })
    }

    /// What the text for an agent is made of, untracked.
    pub fn to_copy(&self, ids: &[String]) -> (Heading, Vec<CommentToCopy>) {
        let commented = &self.review.commented;
        let heading = Heading {
            work: commented.work.with_untracked(|work| {
                let work = work.as_ref().and_then(Option::as_ref);
                work.map_or_else(String::new, |work| work_name(&work.name))
            }),
            base: self.review.review.with_untracked(|answer| {
                let review = answer.as_ref()?.as_ref().ok()?;
                let commit = review.commit.as_deref().map(short_commit);
                let name = match review.base.as_str() {
                    UNCOMMITTED => "the last commit".to_string(),
                    name => base_name(name),
                };
                Some((name, commit.map(str::to_string)))
            }),
        };
        let comments = commented.comments.get_untracked();
        let to_copy = self.listed.with_untracked(|listed| {
            let wanted = listed.iter().filter(|of| ids.contains(&of.id));
            let of = |of| comment_to_copy(of, comments.as_ref()?);
            wanted.filter_map(of).collect()
        });
        (heading, to_copy)
    }
}

fn comment_to_copy(
    of: &ListedComment,
    comments: &WorkComments,
) -> Option<CommentToCopy> {
    let comment = comments.one(&of.id).try_get_untracked()?;
    let side = |is_old: bool| {
        let parts: Vec<_> =
            of.places.iter().filter(|of| of.is_old == is_old).collect();
        let first = &comment.about[parts.first()?.about];
        let path = match (is_old, &first.base_path) {
            (true, Some(path)) => path.clone(),
            _ => of.file.clone(),
        };
        let mut lines: Vec<Range<usize>> = Vec::new();
        for part in &parts {
            match lines.last_mut() {
                Some(last) if last.end == part.lines.start => {
                    last.end = part.lines.end;
                }
                _ => lines.push(part.lines.clone()),
            }
        }
        let quote = parts.iter().flat_map(|part| {
            let about = &comment.about[part.about];
            let text = comments.text(&about.text);
            let text = text.as_deref().unwrap_or_default();
            let lines = text.lines().skip(about.lines.start);
            let lines = lines.take(about.lines.len()).map(str::to_string);
            lines.collect::<Vec<_>>()
        });
        let signs = || parts.iter().filter_map(|part| part.sign);
        Some(LinesToCopy {
            path,
            lines,
            sign: signs().find(|of| *of == Sign::Gone).or(signs().next()),
            written_on: parts
                .iter()
                .map(|part| comment.about[part.about].lines.len())
                .sum(),
            quote: quote.collect(),
        })
    };
    Some(CommentToCopy {
        number: comment.number?,
        text: comment.text.clone(),
        old: side(true),
        new: side(false),
        has_no_changes_now: of.has_no_changes_now,
        is_file_gone: of.is_file_gone,
    })
}

fn work_name(name: &WorkName) -> String {
    match name {
        WorkName::Branch(name) => short_name(name).to_string(),
        WorkName::Commit(commit) => format!("commit {}", short_commit(commit)),
    }
}

fn short_commit(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

fn sought(review: &ReviewData) -> Vec<Sought> {
    let Some(comments) = review.comments() else {
        return Vec::new();
    };
    if comments.all().is_none() {
        return Vec::new();
    }
    let all = comments.all().inner();
    let of = |id: String| {
        let one = all.by_key(id.clone());
        if one.is_deleted().try_get()? {
            return None;
        }
        let about = one.about().try_get()?;
        let text = |of: &About| {
            let old = || {
                let name = of.base_path.clone()?;
                Some(TextAt { is_old: true, name })
            };
            match of.side {
                CommentSide::Old => old(),
                CommentSide::New => match review.file_of(of) {
                    Some(name) => Some(TextAt {
                        is_old: false,
                        name,
                    }),
                    // Of a deleted file the old text is there alone.
                    None => old(),
                },
            }
        };
        let texts = about.iter().map(text).collect();
        Some(Sought { id, about, texts })
    };
    all.keys().into_iter().filter_map(of).collect()
}

impl ReviewData {
    /// What a comment at a line would be ordered by, untracked.
    pub(super) fn order<'a>(
        &self,
        file: &'a str,
        is_old: bool,
        line: usize,
    ) -> Order<'a> {
        let files = Effect::untrack(|| files_in_order(self));
        let at = files.and_then(|files| files.get(file).copied());
        (
            at.unwrap_or(usize::MAX),
            place(Path::new(file)),
            line,
            !is_old,
        )
    }
}

/// The names of the files in the list, and those that they have in the base, by their places. None
/// while there is no list.
fn files_in_order(review: &ReviewData) -> Option<HashMap<String, usize>> {
    let work = review.work()??;
    let answer = review.review()?.ok()?;
    let mut files = HashMap::new();
    for (n, file) in answer.files.iter().enumerate() {
        let old = name_in(&work.root, old_path(&file.diff));
        files.extend(old.map(|name| (name, n)));
    }
    for (n, file) in answer.files.iter().enumerate() {
        let new = name_in(&work.root, file.diff.path());
        files.extend(new.map(|name| (name, n)));
    }
    Some(files)
}

fn listed(
    sought: &Sought,
    (texts, on_disk): (&BTreeMap<TextAt, InText>, &Texts),
    (files, is_old): (Option<&HashMap<String, usize>>, bool),
    comments: Option<&WorkComments>,
) -> Option<ListedComment> {
    let new = sought.about.iter().zip(&sought.texts).find_map(|(of, at)| {
        let at = at.as_ref().filter(|at| !at.is_old)?;
        (of.side == CommentSide::New).then(|| at.name.clone())
    });
    let file = match new {
        Some(name) => name,
        None => sought.about.first()?.path.clone(),
    };
    let in_list = files.and_then(|files| files.get(&file)).copied();
    let is_file_gone = in_list.is_none() && matches!(on_disk.get(&file), Some(None));
    let place = |(n, of): (usize, &About)| {
        let at = sought.texts[n].as_ref();
        let look_in = at.filter(|_| !is_file_gone);
        let found = look_in.and_then(|at| texts.get(at)).and_then(|text| {
            let key = (sought.id.clone(), n);
            let found = text.places.found();
            found.with(|found| found.as_ref()?.1.get(&key).cloned())
        });
        let is_gone = at.is_none() && of.side == CommentSide::New;
        // As it was written, till it is found and where there is no file.
        let place = found.unwrap_or(CommentPlace {
            lines: of.lines.clone(),
            sign: is_gone.then_some(Sign::Gone),
        });
        ListedPlace {
            about: n,
            is_old: at.map_or(of.side == CommentSide::Old, |at| at.is_old),
            lines: place.lines,
            sign: place.sign,
        }
    };
    let mut places: Vec<_> = sought.about.iter().enumerate().map(place).collect();
    places.sort_by_key(|of| (!of.is_old, of.lines.start));
    let had_changes = comments.is_some_and(|comments| {
        comments.one(&sought.id).had_changes().try_get() == Some(true)
    });
    Some(ListedComment {
        id: sought.id.clone(),
        is_file_gone,
        file,
        in_list,
        places,
        has_no_changes_now: files.is_some()
            && !is_old
            && in_list.is_none()
            && had_changes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn those_of_files_that_are_not_in_the_list_come_after_it_in_its_order() {
        let comment = |file: &str, in_list, line| ListedComment {
            id: format!("{file} {line}"),
            file: file.to_string(),
            in_list,
            places: vec![ListedPlace {
                about: 0,
                is_old: false,
                lines: line..line + 1,
                sign: None,
            }],
            has_no_changes_now: false,
            is_file_gone: false,
        };
        let sorted = [
            comment("z.txt", Some(0), 3),
            comment("a.txt", Some(1), 1),
            comment("a/x.txt", None, 2),
            comment("a/x.txt", None, 10),
            comment("a-b/x.txt", None, 1),
            comment("a9.txt", None, 1),
            comment("a10.txt", None, 1),
        ];
        let mut all = sorted.to_vec();
        all.sort_by(|a, b| a.id.cmp(&b.id));
        assert_ne!(all, sorted);
        all.sort_by(|a, b| a.order().cmp(&b.order()));
        assert_eq!(all, sorted);
    }
}
