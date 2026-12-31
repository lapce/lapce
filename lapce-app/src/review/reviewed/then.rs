//! The marks of files that were reviewed while no Review of them was open.

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    path::PathBuf,
    rc::Rc,
};

use floem::reactive::{Scope, SignalGet, SignalWith};
use floem_rope::Rope;
use lapce_rpc::{
    proxy::ProxyResponse,
    source_control::{ReviewBase, ReviewText, WorkId},
};

use super::{
    AT_ONCE, List, Listed, ReviewedFiles, Whole, as_shown, change, names_of_marks,
};
use crate::review::{
    all_marks::{MarkChange, WorkMarks, changes_back},
    kept_work::{FilesThen, KeptOfRepository, KeptWork, Reviewed, ReviewedFile},
    mark::{Lines, NEW, OLD, ShownText, ShownTexts},
};

impl ReviewedFiles {
    /// Makes the marks of what is kept as soon as there is a list.
    pub(super) fn follow_kept(&self, cx: Scope) {
        let review = self.review.clone();
        let list = self.list;
        let kept = cx.create_memo(move |_| {
            let is_its_own = review.base() == Some(ReviewBase::Automatic)
                && list.with(Option::is_some);
            let marks = review.marks().filter(|_| is_its_own)?;
            if !marks.all().with(Option::is_some) {
                return None;
            }
            let id = WorkId::from(&review.work()??);
            let kept = review.kept_work().get()?;
            let reviewed = kept.all().with(|all| {
                let one = KeptWork::find(all.as_ref()?, &id)?;
                one.reviewed.clone().filter(|of| of.files.is_some())
            })?;
            Some((id, reviewed))
        });
        let it = self.clone();
        cx.create_effect(move |_| {
            if let Some((id, reviewed)) = kept.get() {
                floem::reactive::Effect::untrack(|| it.mark_as_then(id, reviewed));
            }
        });
    }

    fn mark_as_then(&self, id: WorkId, reviewed: Reviewed) {
        let (Some(list), Some(marks), Some(kept), Some(Some(work))) = (
            self.list.get_untracked(),
            self.marks(),
            self.review.kept_work().get_untracked(),
            self.review.work(),
        ) else {
            return;
        };
        let Some(then) = kept.files_then(&reviewed) else {
            kept.has_marks(&id, reviewed.at, marks, Vec::new());
            return;
        };
        let marking = Marking {
            files: self.clone(),
            list,
            marks,
            kept,
            id,
            at: reviewed.at,
            what: match reviewed.content {
                Some(_) => Whole::Mark,
                None => Whole::TakeOff,
            },
            root: work.root,
            waiting: RefCell::new(then.files.iter().cloned().collect()),
            then,
            reading: Cell::new(0),
            read: RefCell::default(),
            is_done: Cell::new(false),
        };
        Rc::new(marking).go_on();
    }
}

/// Reads the texts of then, a few files at a time, and makes all marks at once.
struct Marking {
    files: ReviewedFiles,
    list: Rc<List>,
    marks: WorkMarks,
    kept: KeptOfRepository,
    id: WorkId,
    /// When it was reviewed.
    at: i64,
    what: Whole,
    root: PathBuf,
    then: FilesThen,
    waiting: RefCell<VecDeque<ReviewedFile>>,
    reading: Cell<usize>,
    read: RefCell<Vec<(ReviewedFile, ShownTexts)>>,
    is_done: Cell<bool>,
}

/// What came of reading one: None where git does not have it any more.
type Read = Option<ShownText>;

impl Marking {
    fn go_on(self: Rc<Self>) {
        while self.reading.get() < AT_ONCE {
            let Some(file) = self.waiting.borrow_mut().pop_front() else {
                break;
            };
            self.reading.set(self.reading.get() + 1);
            self.clone().read_file(file);
        }
        if self.reading.get() == 0 && !self.is_done.replace(true) {
            self.mark();
        }
    }

    fn listed(&self, file: &ReviewedFile) -> Option<&Listed> {
        self.list.files.iter().find(|of| of.name == file.path)
    }

    /// Reads the old text, and then the new one.
    fn read_file(self: Rc<Self>, file: ReviewedFile) {
        let is_repository = self.listed(&file).is_some_and(|of| of.is_repository);
        if is_repository {
            let shown = |id: String| ShownText { id, text: None };
            let texts = file.texts.clone().map(|id| id.map(shown));
            return self.has_read(file, Some(texts));
        }
        let old = file.base_path.as_ref().unwrap_or(&file.path).clone();
        let of_old = (file.texts[OLD].clone(), old, self.then.commit.clone());
        let it = self.clone();
        self.read(of_old, move |old| {
            let Some(old) = old else {
                return it.has_read(file, None);
            };
            let uncommitted = file.uncommitted.as_ref().and_then(|id| {
                let text = it.kept.text(id)?.to_string();
                let id = id.clone();
                Some(as_shown(ReviewText {
                    id,
                    text: Some(text),
                }))
            });
            if uncommitted.is_some() {
                return it.has_read(file, Some([old, uncommitted]));
            }
            let head = it.then.head.clone();
            let of_new = (file.texts[NEW].clone(), file.path.clone(), head);
            let this = it.clone();
            it.read(of_new, move |new| {
                this.has_read(file, new.map(|new| [old, new]));
            });
        });
    }

    /// Asks for the text with this id, of the file at this path in this commit. `done` hears None if
    /// that is not there, and Some(None) where there was no such file.
    fn read(
        &self,
        (id, path, commit): (Option<String>, String, Option<String>),
        done: impl FnOnce(Option<Read>) + 'static,
    ) {
        let Some(id) = id else {
            return done(Some(None));
        };
        let Some(commit) = commit else {
            return done(None);
        };
        let done =
            self.files
                .scope
                .create_sender(move |text: Option<ReviewText>| {
                    let text = text.filter(|text| text.id == id);
                    done(text.map(|text| Some(as_shown(text))));
                });
        let of = Some((self.root.join(path), commit));
        self.files
            .review
            .proxy
            .review_texts(of, None, move |answer| {
                done(match answer {
                    Ok(ProxyResponse::ReviewTextsResponse { texts: [text, _] }) => {
                        text
                    }
                    _ => None,
                });
            });
    }

    /// Reads the new text of now too where that is another one, for its ends of lines.
    fn has_read(self: Rc<Self>, file: ReviewedFile, texts: Option<ShownTexts>) {
        let is_another = |of: &&Listed| {
            let id = texts.as_ref().and_then(|texts| {
                let new = texts[NEW].as_ref()?;
                new.text.is_some().then_some(&new.id)
            });
            let now = of.ids.as_ref().map(|ids| ids[NEW].as_ref());
            id.is_some() && now != Some(id)
        };
        let Some(listed) = self.listed(&file).filter(is_another).cloned() else {
            return self.has_come(file, texts);
        };
        let it = self.clone();
        let done = self.files.scope.create_sender(move |now: ShownTexts| {
            let texts = texts.map(|[old, new]| {
                let new = match (new, &now[NEW]) {
                    (Some(new), Some(now)) => Some(with_ends_of(new, now)),
                    (new, _) => new,
                };
                [old, new]
            });
            it.has_come(file, texts);
        });
        let proxy = &self.files.review.proxy;
        self.list.read(&listed, proxy, move |read| {
            done(read.map_or_else(ShownTexts::default, |read| read.shown));
        });
    }

    fn has_come(self: Rc<Self>, file: ReviewedFile, texts: Option<ShownTexts>) {
        self.reading.set(self.reading.get() - 1);
        if let Some(texts) = texts {
            self.read.borrow_mut().push((file, texts));
        }
        self.go_on();
    }

    fn mark(&self) {
        // Something else was kept meanwhile, whose marks are made then.
        if !self.kept.is_kept(&self.id, self.at) {
            return;
        }
        let names = names_of_marks(&self.list, &self.marks);
        let changes = self.read.take().into_iter().map(|(file, texts)| {
            let was = names.get(&file.path).cloned();
            self.change(file, was, texts)
        });
        let (kept, marks) = (self.kept.clone(), self.marks.clone());
        let (id, at) = (self.id.clone(), self.at);
        self.marks.act(changes.collect(), move |way_back| {
            let not_kept = kept.has_marks(&id, at, marks.clone(), way_back);
            if !not_kept.is_empty() {
                marks.take_back(changes_back(not_kept), |_| {});
            }
        });
    }

    fn change(
        &self,
        file: ReviewedFile,
        was: Option<String>,
        texts: ShownTexts,
    ) -> MarkChange {
        let base_name = file.base_path.unwrap_or_else(|| file.path.clone());
        let of = (file.path, texts[OLD].is_some().then_some(base_name));
        let all = [Lines::all(), Lines::all()];
        change(&self.list, of, was, texts, all, self.what)
    }
}

/// `was` with the ends of lines that `now` has. Git can have others than the disk, and a mark is of
/// lines with their ends.
fn with_ends_of(was: ShownText, now: &ShownText) -> ShownText {
    let (Some(old), Some(new)) = (&was.text, &now.text) else {
        return was;
    };
    let [old, new] = [old, new].map(|text| text.to_string());
    let plain = |text: &str| text.replace("\r\n", "\n");
    if plain(&old) == plain(&new) {
        return now.clone();
    }
    let has_cr = |text: &str| text.contains("\r\n");
    match (has_cr(&old), has_cr(&new)) {
        (false, true) => ShownText::of(Rope::from(old.replace('\n', "\r\n"))),
        (true, false) => ShownText::of(Rope::from(plain(&old))),
        _ => was,
    }
}

#[cfg(test)]
mod tests {
    use floem_rope::Rope;

    use super::with_ends_of;
    use crate::review::mark::ShownText;

    #[test]
    fn a_text_of_git_gets_the_ends_that_the_disk_has() {
        for (was, now, expected) in [
            ("a\nb\n", "a\r\nb\r\n", "a\r\nb\r\n"),
            ("a\nb\n", "a\r\nb\n", "a\r\nb\n"),
            ("a\nb\n", "a\r\nc\r\n", "a\r\nb\r\n"),
            ("a\r\nb\r\n", "a\nc\n", "a\nb\n"),
            ("a\nb\n", "a\nc\n", "a\nb\n"),
            ("a", "b\r\n", "a"),
        ] {
            let [was, now, expected] =
                [was, now, expected].map(|of| ShownText::of(Rope::from(of)));
            let text = with_ends_of(was, &now);
            assert_eq!(text.id, expected.id, "{:?}", text.text);
        }
    }
}
