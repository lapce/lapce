//! How far each file of the review is marked, and the marking of whole files. The texts of a file
//! are read only where it, or what it is compared with, is another than when it was marked.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

use floem::{
    Timer,
    reactive::{
        Effect, Memo, RcRwSignal, RwSignal, Scope, SignalGet, SignalTrack,
        SignalUpdate, SignalWith,
    },
};
use floem_rope::Rope;
use lapce_core::buffer::{Buffer, rope_text::RopeText};
use lapce_rpc::{
    buffer::BufferId,
    proxy::{ProxyResponse, ProxyRpcHandler},
    source_control::{FileDiff, ReadAt, ReviewText, TextIds},
};

use super::{
    ReviewData,
    all_marks::{Act, MarkChange, WayBack, WorkMarks},
    kept_work::Content,
    mark::{
        FileMarks, Judged, Lines, MarkedTexts, OLD, Reviewed, Shown, ShownText,
        ShownTexts, ids,
    },
    name_in, old_path, version_of,
};
use crate::main_split::MainSplitData;

mod then;

/// How many files are read at once.
const AT_ONCE: usize = 4;
/// What is done to many files is told of if it takes longer.
const TOLD_AFTER: Duration = Duration::from_secs(1);

/// A file of the review's list.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Listed {
    /// From the root of the repository, with slashes. Of a deleted file it is that in the base.
    name: String,
    /// The one in the base, if it is there.
    base_name: Option<String>,
    path: PathBuf,
    base_path: PathBuf,
    is_deleted: bool,
    is_repository: bool,
    is_left_out: bool,
    ids: Option<TextIds>,
}

/// The list, with what its texts are asked by.
#[derive(Clone, Debug, PartialEq, Eq)]
struct List {
    /// The name of the base, and the version of its files.
    base: String,
    version: String,
    files: Vec<Listed>,
    /// What the work has with these, where it is against its own base.
    content: Option<(Content, ReadAt)>,
}

impl List {
    /// Tracked. None while no review is answered, as the ids can be those of long ago then.
    fn read_review(review: &ReviewData) -> Option<Rc<Self>> {
        if review.base().is_none() || !review.is_answered() {
            return None;
        }
        let work = review.work()??;
        let answer = review.review()?.ok()?;
        let of = |file: &lapce_rpc::source_control::ReviewFile| {
            let base_path = old_path(&file.diff);
            let is_new = matches!(file.diff, FileDiff::Added(_));
            Some(Listed {
                name: name_in(&work.root, file.diff.path())?,
                base_name: match is_new {
                    true => None,
                    false => Some(name_in(&work.root, base_path)?),
                },
                path: file.diff.path().clone(),
                base_path: base_path.clone(),
                is_deleted: matches!(file.diff, FileDiff::Deleted(_)),
                is_repository: file.is_repository,
                is_left_out: file.left_out.is_some(),
                ids: file.texts.clone(),
            })
        };
        Some(Rc::new(Self {
            base: answer.base.clone(),
            version: version_of(&answer),
            files: answer.files.iter().filter_map(of).collect(),
            content: review.content(),
        }))
    }

    /// Asks for both texts of a file.
    fn read(
        &self,
        file: &Listed,
        proxy: &ProxyRpcHandler,
        answer: impl FnOnce(Option<TextsRead>) + Send + 'static,
    ) {
        if file.is_repository {
            // It is known by its commit, and has no text.
            let id = |id: String| ShownText { id, text: None };
            return answer(file.ids.clone().map(|ids| TextsRead {
                shown: ids.clone().map(|of| of.map(id)),
                ids,
            }));
        }
        let old = file.base_name.is_some();
        let old = old.then(|| (file.base_path.clone(), self.version.clone()));
        let new = (!file.is_deleted).then(|| (file.path.clone(), file.is_left_out));
        proxy.review_texts(old, new, move |response| {
            answer(match response {
                Ok(ProxyResponse::ReviewTextsResponse { texts }) => {
                    let id = |of: &Option<ReviewText>| Some(of.as_ref()?.id.clone());
                    Some(TextsRead {
                        ids: texts.each_ref().map(id),
                        shown: texts.map(|of| of.map(as_shown)),
                    })
                }
                _ => None,
            });
        });
    }
}

/// Both texts of a file that were read.
struct TextsRead {
    /// Of what is in the files, as the list has them.
    ids: TextIds,
    shown: ShownTexts,
}

/// The text that an editor has of what was read: it takes a lone CR for the end of a line and
/// writes it as the others.
fn as_shown(read: ReviewText) -> ShownText {
    let ReviewText { id, text } = read;
    let Some(text) = text else {
        return ShownText { id, text: None };
    };
    let bytes = text.as_bytes();
    let is_lone =
        |at: usize| bytes[at] == b'\r' && bytes.get(at + 1) != Some(&b'\n');
    let has_lone_cr = (0..bytes.len()).any(is_lone);
    let text = Rope::from(text);
    match has_lone_cr {
        true => ShownText::from(Buffer::new(text).text().clone()),
        false => ShownText {
            id,
            text: Some(text),
        },
    }
}

/// Which marks are those of each file. A renamed one has those that were made under its old name.
fn marks_of<'a>(
    files: &[Listed],
    all: &'a [FileMarks],
) -> HashMap<String, &'a FileMarks> {
    let names: HashSet<_> = files.iter().map(|file| file.name.as_str()).collect();
    let by_path: HashMap<_, _> = all
        .iter()
        .filter(|marks| marks.has_any())
        .map(|marks| (marks.path.as_str(), marks))
        .collect();
    let mut left: Vec<_> = by_path
        .values()
        .copied()
        .filter(|marks| !names.contains(marks.path.as_str()))
        .collect();
    left.sort_by(|a, b| a.path.cmp(&b.path));
    let mut found = HashMap::new();
    for file in files {
        let own = by_path.get(file.name.as_str()).copied();
        let of_base = || {
            let base_name = file.base_name.as_ref()?;
            let is_it = |marks: &&&FileMarks| {
                let mut bases = marks.old.iter();
                marks.path == *base_name
                    || bases.any(|of| of.path.as_ref() == Some(base_name))
            };
            left.iter().find(is_it).copied()
        };
        if let Some(marks) = own.or_else(of_base) {
            found.insert(file.name.clone(), marks);
        }
    }
    // A new file has no other name to be known by than its text.
    let new = files.iter().filter(|file| file.base_name.is_none());
    let mut by_text: HashMap<&String, Vec<&Listed>> = HashMap::new();
    for file in new {
        if let Some([_, Some(id)]) = &file.ids {
            by_text.entry(id).or_default().push(file);
        }
    }
    let was_new = |marks: &&FileMarks| marks.old.iter().all(|of| of.path.is_none());
    let left = left.into_iter().filter(was_new);
    let mut left_by_text: HashMap<&String, Vec<&FileMarks>> = HashMap::new();
    for marks in left {
        if let Some(id) = last_text(marks) {
            left_by_text.entry(id).or_default().push(marks);
        }
    }
    for (id, marks) in left_by_text {
        if let ([marks], Some([file])) =
            (&marks[..], by_text.get(id).map(Vec::as_slice))
        {
            found.entry(file.name.clone()).or_insert(marks);
        }
    }
    found
}

/// The new text that a file had when it was marked last.
fn last_text(marks: &FileMarks) -> Option<&String> {
    let seen = marks.old.iter().rev();
    let seen = seen.filter_map(|of| of.seen.as_ref()?.0.as_ref()).next();
    seen.or_else(|| marks.new.as_ref().map(|new| &new.text))
}

/// What the state of a file was worked out from.
#[derive(Clone, PartialEq)]
struct Basis {
    marks: FileMarks,
    version: String,
    ids: Option<TextIds>,
    /// The text of one that is open.
    open: Option<(BufferId, u64)>,
}

#[derive(Clone)]
struct ToLookAt {
    list: Rc<List>,
    file: Listed,
    from: Basis,
    open: Option<Rope>,
}

/// What a whole file is marked with, or its marks are taken off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whole {
    Mark,
    TakeOff,
}

/// What came of marking whole files.
#[derive(Debug, Default)]
pub struct FilesMarked {
    pub way_back: WayBack,
    /// Those that were left as they are, since a file or its old text is another by now than the
    /// list was told, or cannot be read.
    pub others: Vec<String>,
}

/// How many files of the list are reviewed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AllReviewed {
    pub files: usize,
    pub reviewed: usize,
    pub in_part: usize,
}

impl AllReviewed {
    pub fn state(&self) -> Reviewed {
        match self {
            Self {
                files, reviewed, ..
            } if reviewed == files && *files > 0 => Reviewed::All,
            Self {
                reviewed: 0,
                in_part: 0,
                ..
            } => Reviewed::None,
            _ => Reviewed::Part,
        }
    }
}

/// What is being done to all files of the list or of a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OnAll {
    pub what: Whole,
    pub files: usize,
}

/// The list, and those of its files that have marks, by their names.
type Marked = (Rc<List>, Rc<BTreeMap<String, (Listed, FileMarks)>>);

/// An old text, None where there is no such file, and what it was read for.
type OldText = (Basis, Option<ShownText>);

/// The files of the review with their marks, till its scope ends.
#[derive(Clone)]
pub struct ReviewedFiles {
    scope: Scope,
    review: ReviewData,
    list: Memo<Option<Rc<List>>>,
    marked: Memo<Option<Marked>>,
    /// Of each file with marks, None till it is known.
    states: RwSignal<Rc<HashMap<String, Option<Reviewed>>>>,
    from: Rc<RefCell<HashMap<String, Basis>>>,
    waiting: Rc<RefCell<VecDeque<ToLookAt>>>,
    at_once: Rc<Cell<usize>>,
    /// The old texts of files that are open, by the files' names.
    old: Rc<RefCell<HashMap<String, OldText>>>,
    is_on_all: Rc<Cell<bool>>,
    on_all: RcRwSignal<Option<OnAll>>,
    /// What a person did last to the marks, till it is known what came of it.
    acted: RwSignal<Option<Whole>>,
    /// How many times the states were worked out.
    looks: RwSignal<usize>,
}

impl ReviewedFiles {
    pub fn new(cx: Scope, review: ReviewData) -> Self {
        let list = {
            let review = review.clone();
            cx.create_memo(move |_| List::read_review(&review))
        };
        let marked = {
            let review = review.clone();
            cx.create_memo(move |_| {
                let list = list.get()?;
                let marks = review.marks()?;
                let found = marks.all().with(|all| {
                    let found = marks_of(&list.files, all.as_ref()?);
                    let of = |file: &Listed| {
                        let marks = (*found.get(&file.name)?).clone();
                        Some((file.name.clone(), (file.clone(), marks)))
                    };
                    Some(list.files.iter().filter_map(of).collect())
                })?;
                Some((list, Rc::new(found)))
            })
        };
        let it = Self {
            scope: cx,
            review,
            list,
            marked,
            states: cx.create_rw_signal(Rc::default()),
            from: Rc::default(),
            waiting: Rc::default(),
            at_once: Rc::default(),
            old: Rc::default(),
            is_on_all: Rc::default(),
            on_all: RcRwSignal::new(None),
            acted: cx.create_rw_signal(None),
            looks: cx.create_rw_signal(0),
        };
        let docs = it.review.main_split.docs;
        let this = it.clone();
        cx.create_effect(move |_| {
            let Some((list, marked)) = marked.get() else {
                // Till another answer comes, those of the last one stay.
                if this.review.base().is_none() {
                    this.from.borrow_mut().clear();
                    this.states.set(Rc::default());
                }
                return;
            };
            let mut states = (*this.states.get_untracked()).clone();
            let mut from = HashMap::new();
            let mut to_look_at = Vec::new();
            for (file, marks) in marked.values() {
                let open = docs.with(|docs| docs.get(&file.path).cloned());
                // One that is deleted can still be open with the text that it had.
                let open = open.filter(|doc| {
                    // What an open picture has for its text is why it cannot be read.
                    doc.content.track();
                    !file.is_deleted && doc.loaded.get() && !doc.has_no_text()
                });
                let open = open.map(|doc| {
                    let of = doc.buffer;
                    of.with(|of| ((doc.buffer_id, of.rev()), of.text().clone()))
                });
                let now = Basis {
                    marks: marks.clone(),
                    version: list.version.clone(),
                    ids: file.ids.clone(),
                    open: open.as_ref().map(|(of, _)| *of),
                };
                let is_same = this.from.borrow().get(&file.name) == Some(&now);
                from.insert(file.name.clone(), now.clone());
                if is_same {
                    continue;
                }
                let known = file.ids.as_ref().filter(|_| open.is_none());
                match known.and_then(|ids| marks.seen(ids)) {
                    Some(reviewed) => {
                        states.insert(file.name.clone(), Some(reviewed));
                    }
                    None => {
                        // What it was is shown till then.
                        states.entry(file.name.clone()).or_default();
                        to_look_at.push(ToLookAt {
                            list: list.clone(),
                            file: file.clone(),
                            from: now,
                            open: open.map(|(_, text)| text),
                        });
                    }
                }
            }
            states.retain(|name, _| from.contains_key(name));
            this.old.borrow_mut().retain(|name, _| {
                from.get(name).is_some_and(|of| of.open.is_some())
            });
            this.from.replace(from);
            if *this.states.get_untracked() != states {
                this.states.set(Rc::new(states));
            }
            this.waiting.borrow_mut().extend(to_look_at);
            this.look_at_next();
            this.looks.update(|looks| *looks += 1);
        });
        it.follow_acts(cx);
        it.follow_kept(cx);
        it
    }

    /// Keeps the work as reviewed once a person has marked the last file, and no more as they take a
    /// mark off.
    fn follow_acts(&self, cx: Scope) {
        let it = self.clone();
        cx.create_effect(move |_| {
            it.looks.track();
            let Some(what) = it.acted.get() else {
                return;
            };
            let Some((list, marked)) = it.marked.get() else {
                return;
            };
            if !it.are_known(&marked) {
                return;
            }
            it.acted.set(None);
            if let Some((content, _)) = &list.content {
                let state = Effect::untrack(|| it.all()).map(|all| all.state());
                it.review
                    .has_acted(what, state.unwrap_or_default(), content);
            }
        });
    }

    /// Whether the states are those of these marks.
    fn are_known(&self, marked: &BTreeMap<String, (Listed, FileMarks)>) -> bool {
        let from = self.from.borrow();
        let is_of_now = |(name, (_, marks)): (&String, &(Listed, FileMarks))| {
            from.get(name).is_some_and(|of| of.marks == *marks)
        };
        self.waiting.borrow().is_empty()
            && self.at_once.get() == 0
            && from.len() == marked.len()
            && marked.iter().all(is_of_now)
    }

    /// The marks of this work, once they are read.
    pub fn marks(&self) -> Option<WorkMarks> {
        let marks = self.review.marks_untracked();
        marks.filter(|marks| marks.all().with_untracked(Option::is_some))
    }

    /// What the work has with the files of the list, if that is against its own base.
    pub fn content(&self) -> Option<(Content, ReadAt)> {
        self.list
            .with_untracked(|list| list.as_ref()?.content.clone())
    }

    /// Where the differences of the window tab are.
    pub fn main_split(&self) -> &MainSplitData {
        &self.review.main_split
    }

    /// How far a file is reviewed, by its name from the root of the repository, tracked. None for
    /// one with marks whose texts are still looked at.
    pub fn reviewed(&self, file: &str) -> Option<Reviewed> {
        let known = self.states.with(|states| states.get(file).copied());
        known.unwrap_or(Some(Reviewed::None))
    }

    /// As [`Self::reviewed`], of many files. One without a name has no marks.
    pub fn reviewed_of(&self, files: &[Option<String>]) -> Vec<Option<Reviewed>> {
        self.states.with(|states| {
            let known = |file: &Option<String>| states.get(file.as_ref()?).copied();
            let files = files.iter();
            files
                .map(|file| known(file).unwrap_or(Some(Reviewed::None)))
                .collect()
        })
    }

    /// How far all of them are reviewed, tracked. None while there is no list.
    pub fn all(&self) -> Option<AllReviewed> {
        let list = self.list.get()?;
        self.states.with(|states| {
            let marked = |of: Reviewed| {
                let is_it =
                    |file: &&Listed| states.get(&file.name) == Some(&Some(of));
                list.files.iter().filter(is_it).count()
            };
            Some(AllReviewed {
                files: list.files.len(),
                reviewed: marked(Reviewed::All),
                in_part: marked(Reviewed::Part),
            })
        })
    }

    /// The first file of the list that can be opened and is not reviewed as a whole, tracked. The
    /// outer None is till that is known.
    pub fn first_open(&self) -> Option<Option<PathBuf>> {
        let (list, marked) = self.marked.get()?;
        self.states.with(|states| {
            for file in list.files.iter().filter(|file| !file.is_repository) {
                let reviewed = match marked.contains_key(&file.name) {
                    true => states.get(&file.name).copied().flatten()?,
                    false => Reviewed::None,
                };
                if reviewed != Reviewed::All {
                    return Some(Some(file.path.clone()));
                }
            }
            Some(None)
        })
    }

    /// The names of all files of the list, untracked.
    pub fn names(&self) -> Vec<String> {
        self.list.with_untracked(|list| {
            let files = list.iter().flat_map(|list| &list.files);
            files.map(|file| file.name.clone()).collect()
        })
    }

    /// Whether `of` is what the file is still to be known by.
    fn is_wanted(&self, of: &ToLookAt) -> bool {
        self.from.borrow().get(&of.file.name) == Some(&of.from)
    }

    fn look_at_next(&self) {
        while self.at_once.get() < AT_ONCE {
            let next = self.waiting.borrow_mut().pop_front();
            let Some(next) = next else {
                return;
            };
            if self.is_wanted(&next) {
                self.at_once.set(self.at_once.get() + 1);
                self.look_at(next);
            }
        }
    }

    fn look_at(&self, of: ToLookAt) {
        let is_open = of.open.is_some();
        if let Some(old) = self.old_text(&of).filter(|_| is_open) {
            return self.judge(of, Some([old, None]));
        }
        let it = self.clone();
        let (list, file) = (of.list.clone(), of.file.clone());
        let answer = self.scope.create_sender(move |texts: Option<TextsRead>| {
            let texts = texts.map(|texts| texts.shown);
            if let Some([old, _]) = texts.as_ref().filter(|_| is_open) {
                let known = (of.from.clone(), old.clone());
                it.old.borrow_mut().insert(of.file.name.clone(), known);
            }
            it.judge(of, texts);
        });
        list.read(&file, &self.review.proxy, answer);
    }

    /// The old text of a file that is open, if it was read already.
    fn old_text(&self, of: &ToLookAt) -> Option<Option<ShownText>> {
        let old = self.old.borrow();
        let (from, text) = old.get(&of.file.name)?;
        let id = |from: &Basis| from.ids.as_ref().map(|ids| ids[OLD].clone());
        let is_it = from.version == of.from.version && id(from) == id(&of.from);
        is_it.then(|| text.clone())
    }

    fn judge(&self, of: ToLookAt, texts: Option<ShownTexts>) {
        let text = self.review.marks_untracked().map(|marks| marks.text());
        let it = self.clone();
        let name = of.file.name.clone();
        let from = of.from.clone();
        let done = self.scope.create_sender(move |reviewed| {
            it.at_once.set(it.at_once.get() - 1);
            if it.from.borrow().get(&name) == Some(&from) {
                let mut states = (*it.states.get_untracked()).clone();
                if states.insert(name, Some(reviewed)) != Some(Some(reviewed)) {
                    it.states.set(Rc::new(states));
                }
            }
            it.look_at_next();
            it.looks.update(|looks| *looks += 1);
        });
        rayon::spawn(move || {
            let texts = texts.map(|[old, new]| match of.open {
                Some(open) => [old, Some(ShownText::from(open))],
                None => [old, new],
            });
            // One that cannot be read is not shown as reviewed.
            let reviewed = texts.map(|texts| {
                let marks = &of.from.marks;
                // It is known of one too that is too large to be read, if its difference was marked.
                let known = marks.seen(&ids(&texts));
                known.unwrap_or_else(|| {
                    judge(marks, &texts, &|id| text.as_ref()?(id)).reviewed
                })
            });
            done(reviewed.unwrap_or_default());
        });
    }

    /// Marks the files of these names as they are in the list, or takes their marks off. `done`
    /// hears of it once that shows.
    pub fn act_on_files(
        &self,
        files: &[String],
        what: Whole,
        done: impl FnOnce(FilesMarked) + 'static,
    ) {
        let list = self.list.get_untracked();
        let (Some(list), Some(marks)) = (list, self.review.marks_untracked()) else {
            return done(FilesMarked::default());
        };
        let acts = self.acts();
        let done = move |came| {
            acts(what);
            done(came);
        };
        let wanted: HashSet<_> = files.iter().collect();
        let files = list.files.iter().filter(|of| wanted.contains(&of.name));
        let act = Rc::new(ActOnFiles {
            scope: self.scope,
            proxy: self.review.proxy.clone(),
            files: RefCell::new(files.cloned().collect()),
            names: names_of_marks(&list, &marks),
            list,
            marks,
            what,
            reading: Cell::new(0),
            changes: RefCell::default(),
            others: RefCell::default(),
            done: Cell::new(Some(Box::new(done))),
        });
        act.go_on();
    }

    /// As [`Self::act_on_files`], for the whole list or a folder, which is told of if it takes long.
    /// It does nothing and is false while another one is still at work.
    pub fn act_together(
        &self,
        names: &[String],
        what: Whole,
        done: impl FnOnce(FilesMarked) + 'static,
    ) -> bool {
        if self.is_on_all.replace(true) {
            return false;
        }
        let files = names.len();
        let on_all = self.on_all.clone();
        let tell = Timer::after(TOLD_AFTER, move || {
            on_all.set(Some(OnAll { what, files }))
        });
        let (is_on_all, on_all) = (self.is_on_all.clone(), self.on_all.clone());
        self.act_on_files(names, what, move |came| {
            tell.cancel();
            is_on_all.set(false);
            on_all.set(None);
            done(came);
        });
        true
    }

    /// What is being done to many files for longer than a second, tracked.
    pub fn on_all(&self) -> Option<OnAll> {
        self.on_all.get()
    }

    /// Marks lines of a file, by its name, in the texts that they were shown in, or takes their
    /// marks off.
    pub fn act_on_lines(
        &self,
        file: &str,
        texts: [Option<Rope>; 2],
        lines: [Lines; 2],
        what: Whole,
        done: impl FnOnce(WayBack) + 'static,
    ) {
        let list = self.list.get_untracked();
        let (Some(list), Some(marks)) = (list, self.review.marks_untracked()) else {
            return;
        };
        let Some(file) = list.files.iter().find(|of| of.name == file) else {
            return;
        };
        let texts = texts.map(|text| text.map(ShownText::from));
        let names = names_of_marks(&list, &marks);
        let was = names.get(&file.name).cloned();
        let of = (file.name.clone(), file.base_name.clone());
        let change = change(&list, of, was, texts, lines, what);
        let acts = self.acts();
        marks.act(vec![change], move |way_back| {
            acts(what);
            done(way_back);
        });
    }

    /// Takes back one act: what it has marked where that still is, and the marks that it has taken
    /// off where their lines still are. `done` hears the names that the files have now, or None if that
    /// was nowhere.
    pub fn take_back(
        &self,
        way_back: WayBack,
        done: impl FnOnce(Option<Vec<String>>) + 'static,
    ) {
        let acts = self.acts();
        self.take_marks_back(way_back, move |names| {
            acts(Whole::TakeOff);
            done(names);
        });
    }

    /// Hears what a person has done to marks once that is done.
    fn acts(&self) -> impl Fn(Whole) + use<> {
        let (review, acted) = (self.review.clone(), self.acted);
        move |what| {
            review.somebody_acts();
            acted.set(Some(what));
        }
    }

    /// As [`Self::take_back`], and what is kept as reviewed stays.
    pub fn take_marks_back(
        &self,
        way_back: WayBack,
        done: impl FnOnce(Option<Vec<String>>) + 'static,
    ) {
        let Some(marks) = self.review.marks_untracked() else {
            return;
        };
        self.acted.set(None);
        let list = self.list.get_untracked();
        let names = list.as_ref().map(|list| names_of_marks(list, &marks));
        let names = names.unwrap_or_default();
        let files = list.as_ref().map_or(&[][..], |list| &list.files);
        let changes = way_back.into_iter().map(|(name, act)| {
            // It can have another name since, which its marks may not go by yet.
            let has_its_marks = |of: &&Listed| names.get(&of.name) == Some(&name);
            let was_it = |of: &&Listed| of.base_name.as_ref() == Some(&name);
            let is_listed = files.iter().any(|of| of.name == name);
            let now = files
                .iter()
                .find(has_its_marks)
                .or_else(|| files.iter().find(was_it).filter(|_| !is_listed));
            let now = now.map_or(&name, |of| &of.name).clone();
            let was = names.get(&now).cloned();
            MarkChange::new(now, was, act)
        });
        let changes: Vec<_> = changes.collect();
        let names = changes.iter().map(|change| change.file.clone()).collect();
        marks.take_back(changes, move |was_there| done(was_there.then_some(names)));
    }
}

fn judge(
    marks: &FileMarks,
    texts: &ShownTexts,
    text: &dyn Fn(&str) -> Option<Rope>,
) -> Judged {
    let known = marks.texts().map(|id| Some((id.to_string(), text(id)?)));
    let known: MarkedTexts = known.flatten().collect();
    marks.judge(texts, &known)
}

/// The names that the marks of the files go by.
fn names_of_marks(list: &List, marks: &WorkMarks) -> HashMap<String, String> {
    marks.all().with_untracked(|all| {
        let found = marks_of(&list.files, all.as_deref().unwrap_or_default());
        let names = found.into_iter();
        names
            .map(|(name, marks)| (name, marks.path.clone()))
            .collect()
    })
}

fn change(
    list: &List,
    (name, base_path): (String, Option<String>),
    was: Option<String>,
    texts: ShownTexts,
    lines: [Lines; 2],
    what: Whole,
) -> MarkChange {
    let shown = Shown {
        base: list.base.clone(),
        base_path,
        texts,
    };
    let act = match what {
        Whole::Mark => Act::Mark(shown, lines),
        Whole::TakeOff => Act::TakeOff(shown, lines),
    };
    MarkChange::new(name, was, act)
}

type Done = Box<dyn FnOnce(FilesMarked)>;

/// Reads whole files, a few at a time, and then marks all of them at once.
struct ActOnFiles {
    scope: Scope,
    proxy: ProxyRpcHandler,
    list: Rc<List>,
    marks: WorkMarks,
    names: HashMap<String, String>,
    what: Whole,
    files: RefCell<VecDeque<Listed>>,
    reading: Cell<usize>,
    changes: RefCell<Vec<MarkChange>>,
    others: RefCell<Vec<String>>,
    done: Cell<Option<Done>>,
}

impl ActOnFiles {
    fn go_on(self: Rc<Self>) {
        while self.reading.get() < AT_ONCE {
            let Some(file) = self.files.borrow_mut().pop_front() else {
                break;
            };
            self.reading.set(self.reading.get() + 1);
            let it = self.clone();
            let of = file.clone();
            let answer = self.scope.create_sender(move |texts| {
                it.reading.set(it.reading.get() - 1);
                it.take(&of, texts);
                it.go_on();
            });
            self.list.read(&file, &self.proxy, answer);
        }
        if self.reading.get() == 0
            && let Some(done) = self.done.take()
        {
            let others = self.others.take();
            self.marks.act(self.changes.take(), move |way_back| {
                done(FilesMarked { way_back, others })
            });
        }
    }

    fn take(&self, file: &Listed, texts: Option<TextsRead>) {
        // A person has seen no other text than the one that the list was told of.
        let is_it = |texts: &TextsRead| file.ids.as_ref() == Some(&texts.ids);
        let Some(texts) = texts.filter(is_it) else {
            self.others.borrow_mut().push(file.name.clone());
            return;
        };
        let was = self.names.get(&file.name).cloned();
        let all = [Lines::all(), Lines::all()];
        let of = (file.name.clone(), file.base_name.clone());
        let change = change(&self.list, of, was, texts.shown, all, self.what);
        self.changes.borrow_mut().push(change);
    }
}

/// The marks in a text that is shown, which hold for it as it is.
#[derive(Clone)]
pub struct MarkedLines {
    judged: RwSignal<Option<Judged>>,
}

impl MarkedLines {
    /// Of a file by its name, in the texts that `shown` gives, tracked.
    pub fn new(
        cx: Scope,
        files: &ReviewedFiles,
        file: String,
        shown: impl Fn() -> [Option<Rope>; 2] + 'static,
    ) -> Self {
        let judged = cx.create_rw_signal(None);
        let latest = Rc::new(Cell::new(0_u64));
        let review = files.review.clone();
        let marked = files.marked;
        let marks = cx.create_memo(move |_| {
            marked.with(|marked| Some(marked.as_ref()?.1.get(&file)?.1.clone()))
        });
        cx.create_effect(move |_| {
            let texts = shown();
            let marks = marks.get().unwrap_or_default();
            let look = latest.get() + 1;
            latest.set(look);
            let latest = latest.clone();
            let send = cx.create_sender(move |found| {
                if latest.get() == look {
                    judged.set(Some(found));
                }
            });
            let text = review.marks_untracked().map(|marks| marks.text());
            rayon::spawn(move || {
                let texts = texts.map(|text| text.map(ShownText::from));
                send(judge(&marks, &texts, &|id| text.as_ref()?(id)));
            });
        });
        Self { judged }
    }

    /// None till it is worked out, tracked.
    pub fn judged(&self) -> Option<Judged> {
        self.judged.get()
    }
}

#[cfg(test)]
mod tests {
    use super::{AllReviewed, Reviewed};

    #[test]
    fn a_list_is_reviewed_once_all_of_its_files_are() {
        for (files, reviewed, in_part, state) in [
            (0, 0, 0, Reviewed::None),
            (3, 0, 0, Reviewed::None),
            (3, 0, 1, Reviewed::Part),
            (3, 2, 0, Reviewed::Part),
            (3, 2, 1, Reviewed::Part),
            (3, 3, 0, Reviewed::All),
        ] {
            let all = AllReviewed {
                files,
                reviewed,
                in_part,
            };
            assert_eq!(all.state(), state, "{all:?}");
        }
    }
}
