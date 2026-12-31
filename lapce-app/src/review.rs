//! What the window's workspace is reviewed against, and the files that differ.

pub mod acts;
pub mod all_comments;
pub mod all_kept;
pub mod all_marks;
pub mod comment;
pub mod comment_actions;
pub mod comment_box;
pub mod comment_list;
pub mod commented;
pub mod copied_text;
pub mod diff_marks;
pub mod done;
pub mod file_order;
pub mod file_rows;
pub mod file_tree;
pub mod folds;
pub mod kept_folder;
pub mod kept_work;
pub mod listed;
pub mod mark;
pub mod mark_boxes;
pub mod mark_steps;
pub mod place;
pub mod places;
pub mod reviewed;
pub mod seen;
pub mod send_to;
pub mod sending;
pub mod sent_text;

use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use floem::reactive::{
    Effect, Memo, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith,
};
use lapce_rpc::{
    proxy::ProxyRpcHandler,
    source_control::{
        FileDiff, HEAD, PieceOfWork, ReadAt, Review, ReviewBase, ReviewError,
        ReviewFile, WorkId,
    },
};
use serde::{Deserialize, Serialize};

use self::{
    acts::{Acts, OneAct},
    all_comments::WorkComments,
    all_marks::WorkMarks,
    comment::About,
    commented::CommentedWork,
    file_order::place,
    file_rows::FileRows,
    file_tree::FileCounts,
    folds::WorkFolds,
    kept_work::{Content, KeptOfRepository, KeptWork},
    listed::ListedComments,
    mark::Reviewed,
    mark_steps::MarkStep,
    reviewed::{ReviewedFiles, Whole},
    sending::ToSend,
    turn::{Compared, DiffOrigin},
};
use crate::{
    caret_note::Why,
    db::LapceDb,
    doc::{DocContent, DocHistory},
    editor::diff::DiffEditorData,
    main_split::MainSplitData,
    panel::kind::PanelKind,
};

pub mod turn;

/// The name that stands for what is not committed.
pub const UNCOMMITTED: &str = "HEAD";

/// The id of the text on disk of each file that has comments, if it is there.
type Texts = HashMap<String, Option<String>>;

pub type ReviewAnswer = Result<Arc<Review>, ReviewError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Next,
    Previous,
}

/// Review is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reviewing {
    /// The panel in whose place Review came, or none if none was shown there.
    pub panel_before: Option<PanelKind>,
    /// Whether that one had the keys, which it gets back.
    #[serde(default)]
    pub had_keys: bool,
}

#[derive(Clone)]
pub struct ReviewData {
    /// What to review against while the panel shows.
    choice: RwSignal<ReviewBase>,
    base: RwSignal<Option<ReviewBase>>,
    /// The last answer to the choice, which stays while there is no review.
    review: RwSignal<Option<ReviewAnswer>>,
    commented: CommentedWork,
    listed: RwSignal<Option<ListedComments>>,
    /// None till the work is told.
    marks: RwSignal<Option<WorkMarks>>,
    folds: RwSignal<Option<WorkFolds>>,
    /// What was looked at and reviewed of all work of the repository.
    kept_work: RwSignal<Option<KeptOfRepository>>,
    rows: FileRows,
    is_list_open: RwSignal<bool>,
    /// How many times something was copied in the last moment.
    has_copied: RwSignal<usize>,
    /// Why nothing was sent, while the list tells it.
    note_in_panel: RwSignal<Option<Why>>,
    /// What waits for a person to choose a terminal.
    to_send: RwSignal<Option<ToSend>>,
    /// Whether an answer has come since there is a review.
    is_answered: RwSignal<bool>,
    /// When what the proxy told last was read.
    read: RwSignal<ReadAt>,
    /// What git said if the last answer was its error and the one before still stands.
    failed: RwSignal<Option<String>>,
    /// One that waits for the list.
    step: RwSignal<Option<Step>>,
    /// What a key asked for in the file of this path, till it is told what is reviewed there.
    asked: RwSignal<Option<(PathBuf, MarkStep)>>,
    /// The comment whose row in the list the keys are at.
    at_comment: RwSignal<Option<String>>,
    acts: Acts,
    /// Has the list of comments take the keys, once it has the row that they are to be at.
    keys_to_comments: RwSignal<Option<OneAct>>,
    /// Whether the first file that is not reviewed is to be shown, once it is known which that is.
    shows_first: RwSignal<Option<OneAct>>,
    /// The names of the files that the last step of a person has gone through by itself.
    passed: Rc<RefCell<Vec<String>>>,
    active_file: Memo<Option<PathBuf>>,
    main_split: MainSplitData,
    proxy: ProxyRpcHandler,
}

impl ReviewData {
    pub fn new(cx: Scope, base: ReviewBase, main_split: MainSplitData) -> Self {
        let commented = main_split.common.commented;
        let CommentedWork {
            work,
            comments,
            texts,
            review,
            ..
        } = commented;
        let version = cx.create_memo(move |_| {
            review.with(|review| match review {
                Some(Ok(review)) => Some(version_of(review)),
                _ => None,
            })
        });
        let active_file = {
            let main_split = main_split.clone();
            cx.create_memo(move |_| {
                let version = version.get()?;
                let diff = main_split.active_diff()?;
                let [old, new] = [diff.left, diff.right]
                    .map(|side| side.doc_signal().get().content.get());
                match old {
                    DocContent::History(old) if old.version == version => {
                        new.path_now().cloned()
                    }
                    _ => None,
                }
            })
        };
        let commented_files = cx.create_memo(move |_| {
            let (Some(Some(work)), Some(comments)) = (work.get(), comments.get())
            else {
                return BTreeSet::new();
            };
            let mut paths = BTreeSet::new();
            for about in &comments.about() {
                // Of an old line too, as it is told whether the file is there.
                paths.insert(about.path.clone());
                // One that was renamed is told of by the name it has now, too.
                paths.extend(
                    texts.with(|texts| file_now(&work.root, about, texts, review)),
                );
            }
            paths
        });
        let proxy = main_split.common.proxy.clone();
        cx.create_effect(move |before: Option<bool>| {
            let paths = commented_files.get();
            let has_any = !paths.is_empty();
            if has_any || before == Some(true) {
                proxy.commented_files(paths.into_iter().collect());
            }
            has_any
        });
        let folds = cx.create_rw_signal(None);
        let listed = cx.create_rw_signal(None::<ListedComments>);
        let rows = {
            let answered =
                cx.create_memo(move |_| review.with(|review| review.clone()?.ok()));
            let workspace = main_split.common.workspace.path.clone();
            let root = cx.create_memo(move |_| {
                let root = |work: &PieceOfWork| work.root.clone();
                let own = work.with(|work| work.as_ref()?.as_ref().map(root));
                own.or_else(|| workspace.clone()).unwrap_or_default()
            });
            let marked = main_split.common.marking.files;
            let counts = move |names: &[Option<String>], files: &[ReviewFile]| {
                counts_of(names, files, marked.get(), listed.get())
            };
            let is_tree = cx.create_rw_signal(LapceDb::global().is_review_tree());
            FileRows::new(cx, is_tree, folds, answered, root, counts)
        };
        Self {
            choice: cx.create_rw_signal(base),
            base: cx.create_rw_signal(None),
            commented,
            listed,
            marks: cx.create_rw_signal(None),
            kept_work: cx.create_rw_signal(None),
            folds,
            rows,
            is_list_open: cx
                .create_rw_signal(LapceDb::global().is_comment_list_open()),
            has_copied: cx.create_rw_signal(0),
            note_in_panel: cx.create_rw_signal(None),
            to_send: cx.create_rw_signal(None),
            review,
            is_answered: cx.create_rw_signal(false),
            read: cx.create_rw_signal(ReadAt::default()),
            failed: cx.create_rw_signal(None),
            step: cx.create_rw_signal(None),
            asked: cx.create_rw_signal(None),
            at_comment: cx.create_rw_signal(None),
            acts: Acts::default(),
            keys_to_comments: cx.create_rw_signal(None),
            shows_first: cx.create_rw_signal(None),
            passed: Rc::default(),
            active_file,
            proxy: main_split.common.proxy.clone(),
            main_split,
        }
    }

    pub fn choice(&self) -> ReviewBase {
        self.choice.get()
    }

    pub fn choice_untracked(&self) -> ReviewBase {
        self.choice.get_untracked()
    }

    pub fn choose(&self, base: ReviewBase) {
        if self.choice.with_untracked(|now| *now != base) {
            self.review.set(None);
            self.failed.set(None);
            self.choice.set(base);
        }
    }

    /// What is reviewed against, or None while there is no review.
    pub fn base(&self) -> Option<ReviewBase> {
        self.base.get()
    }

    /// None until the first answer to the choice has come.
    pub fn review(&self) -> Option<ReviewAnswer> {
        self.review.get()
    }

    /// Why git could not compare the last time, where the answer from before still stands.
    pub fn failed(&self) -> RwSignal<Option<String>> {
        self.failed
    }

    /// Whether an answer has come since there is a review, tracked.
    pub fn is_answered(&self) -> bool {
        self.is_answered.get()
    }

    /// The file whose diff of this review is the active tab.
    pub fn active_file(&self) -> Memo<Option<PathBuf>> {
        self.active_file
    }

    /// Reviews against `base`, or ends the review.
    pub fn set_base(&self, base: Option<ReviewBase>) {
        if self.base.with_untracked(|now| *now == base) {
            return;
        }
        if base.is_none() {
            self.step.set(None);
        }
        self.is_answered.set(false);
        self.main_split.reviewed.set(None);
        self.base.set(base.clone());
        self.proxy.review(base);
    }

    /// Takes an answer of the proxy, which can be to a base that was left since.
    pub fn receive(
        &self,
        base: &ReviewBase,
        review: &Result<Review, ReviewError>,
        read: ReadAt,
        texts: &[(String, Option<String>)],
    ) {
        if self.base.with_untracked(|now| now.as_ref() != Some(base)) {
            return;
        }
        self.commented.texts.set(texts.iter().cloned().collect());
        let mut review = review.clone();
        // A file that is written again and again can fail each look for a while.
        let last = self.review.get_untracked().and_then(Result::ok);
        let failed = match (&review, last) {
            (Err(ReviewError::Git(why)), Some(last)) => {
                let why = why.clone();
                review = Ok(Review::clone(&last));
                Some(why)
            }
            _ => None,
        };
        if self.failed.with_untracked(|known| *known != failed) {
            self.failed.set(failed);
        }
        if let Ok(review) = &mut review {
            review
                .files
                .sort_by(|a, b| place(a.diff.path()).cmp(&place(b.diff.path())));
            if let Some(commit) = &review.commit {
                self.main_split.move_diffs(commit, |path| {
                    match find(&review.files, path) {
                        Ok(at) => old_path(&review.files[at].diff).clone(),
                        Err(_) => path.to_path_buf(),
                    }
                });
            }
        }
        self.main_split.follow_index();
        let review = review.map(Arc::new);
        self.main_split.reviewed.set(review.clone().ok());
        // One that has failed is still that of before.
        if self.failed.with_untracked(Option::is_none) {
            self.read.set(read);
        }
        self.review.set(Some(review));
        self.is_answered.set(true);
        if let Some(step) = self.step.get_untracked() {
            self.step.set(None);
            self.step(step);
        }
    }

    /// Takes the piece of work that the proxy tells of, whose clock had `clock` then.
    pub fn receive_work(&self, work: &Option<PieceOfWork>, clock: i64) {
        let common = &self.main_split.common;
        let machine = common.workspace.kind.to_string();
        let store = &common.window_common.comments;
        let of_marks = &common.window_common.marks;
        let marks = work
            .as_ref()
            .map(|work| of_marks.open(machine.clone(), work, clock));
        let of_folds = &common.window_common.folds;
        let folds = work
            .as_ref()
            .map(|work| of_folds.open(machine.clone(), work, clock));
        let comments = work.as_ref().map(|work| store.open(machine, work, clock));
        Effect::batch(|| {
            self.commented.work.set(Some(work.clone()));
            self.commented.comments.set(comments);
            self.marks.set(marks);
            self.folds.set(folds);
        });
    }

    /// What the piece of work has now, if this review tells that as it changes, tracked. One against
    /// a base that somebody chose does not.
    pub fn content(&self) -> Option<(Content, ReadAt)> {
        let is_live =
            self.base.get() == Some(ReviewBase::Automatic) && self.is_answered.get();
        self.review.with(|review| {
            let review = review.as_ref().filter(|_| is_live)?.as_ref().ok()?;
            let content = Content::from(review.content.as_ref()?);
            Some((content, self.read.get_untracked()))
        })
    }

    /// None till it is told, and Some(None) where there is no repository.
    pub fn work(&self) -> Option<Option<PieceOfWork>> {
        self.commented.work.get()
    }

    pub(crate) fn work_untracked(&self) -> Option<PieceOfWork> {
        self.commented.work.get_untracked().flatten()
    }

    /// The bases that were chosen for a piece of work in the place of its own, tracked.
    pub fn chosen_bases(&self) -> Vec<(WorkId, ReviewBase)> {
        match self.choice() {
            ReviewBase::Automatic => Vec::new(),
            base => {
                let work = self.work().flatten().map(|work| WorkId::from(&work));
                work.map(|id| (id, base)).into_iter().collect()
            }
        }
    }

    /// Those of the work that is reviewed.
    pub fn comments(&self) -> Option<WorkComments> {
        self.commented.comments.get()
    }

    /// The marks of the work that is reviewed.
    pub fn marks(&self) -> Option<WorkMarks> {
        self.marks.get()
    }

    pub fn kept_work(&self) -> RwSignal<Option<KeptOfRepository>> {
        self.kept_work
    }

    /// A person does something to marks, after which the list of all work takes nothing back that it
    /// did before.
    fn somebody_acts(&self) {
        let kept = self.kept_work.get_untracked();
        if let Some((kept, work)) = kept.zip(self.work_untracked()) {
            kept.has_acted(&WorkId::from(&work));
        }
    }

    /// A person has done this to marks of the files of `content`, which are reviewed so far now.
    fn has_acted(&self, what: Whole, reviewed: Reviewed, content: &Content) {
        let kept = self.kept_work.get_untracked();
        let work = self.commented.work.get_untracked().flatten();
        let (Some(kept), Some(work)) = (kept, work) else {
            return;
        };
        let id = WorkId::from(&work);
        let has_box = kept.with_all(|all| {
            let kept = all.get(&id).and_then(|one| one.reviewed.as_ref());
            KeptWork::is_reviewed(kept, Some(content))
        });
        match reviewed {
            Reviewed::All if !has_box => {
                kept.review(&id, Some(content.clone()), None);
            }
            Reviewed::None | Reviewed::Part if has_box && what == Whole::TakeOff => {
                kept.review(&id, None, None);
            }
            _ => {}
        }
    }

    fn marks_untracked(&self) -> Option<WorkMarks> {
        self.marks.get_untracked()
    }

    /// The file that the new side of a comment is about, by the name it has now. As in a comment it
    /// is from the root of the repository, with slashes.
    pub fn file_of(&self, about: &About) -> Option<String> {
        self.commented.file_of(about)
    }

    /// The id of the text that a file with comments has on disk, None if that is not told or it is
    /// not there.
    pub fn text_of(&self, file: &str) -> Option<String> {
        let texts = self.commented.texts;
        texts.with(|texts| texts.get(file).cloned().flatten())
    }

    /// Opens a file of the list, and the folders that it is in. None where there is nothing to show.
    pub fn open(&self, file: &ReviewFile) -> Option<DiffEditorData> {
        let since = self.review.with_untracked(|review| match review {
            Some(Ok(review)) => compared_with(review, file),
            _ => None,
        })?;
        self.rows.open_to(file.diff.path());
        self.main_split
            .open_changes(file.diff.path(), since, DiffOrigin::List)
    }

    /// Opens the file beside the active one in the list, once there is an answer.
    pub fn step(&self, step: Step) {
        if !self.is_answered.get_untracked() {
            self.step.set(Some(step));
            return;
        }
        if let Some(file) = self.beside_active(step) {
            self.open(&file);
        }
    }

    /// The file beside the active one in the list.
    pub fn beside_active(&self, step: Step) -> Option<ReviewFile> {
        let active = self.main_split.active_path();
        self.review.with_untracked(|review| {
            let files = &review.as_ref()?.as_ref().ok()?.files;
            // The list can have files from beside the workspace, which is a folder of a repository.
            let active = active.filter(|path| {
                find(files, path).is_ok() || self.is_in_workspace(path)
            });
            Some(files[beside(files, active.as_deref(), step)?].clone())
        })
    }

    /// The active file, if it is in the list.
    pub fn active_in_list(&self) -> Option<ReviewFile> {
        let active = self.main_split.active_path()?;
        self.review.with_untracked(|review| {
            let files = &review.as_ref()?.as_ref().ok()?.files;
            Some(files[find(files, &active).ok()?].clone())
        })
    }

    fn is_in_workspace(&self, path: &Path) -> bool {
        let workspace = &self.main_split.common.workspace.path;
        workspace.as_ref().is_some_and(|of| path.starts_with(of))
    }
}

/// What the files tell the folders that they are in, tracked.
fn counts_of(
    names: &[Option<String>],
    files: &[ReviewFile],
    marked: Option<ReviewedFiles>,
    listed: Option<ListedComments>,
) -> Vec<FileCounts> {
    let mut comments = HashMap::<String, usize>::new();
    if let Some(listed) = listed {
        listed.listed().with(|all| {
            for comment in all {
                *comments.entry(comment.file.clone()).or_default() += 1;
            }
        });
    }
    let reviewed = match marked {
        Some(marked) => marked.reviewed_of(names),
        None => vec![Some(Reviewed::None); names.len()],
    };
    let files = files.iter().zip(names).zip(reviewed);
    files
        .map(|((file, name), reviewed)| FileCounts {
            lines: file.lines,
            comments: name
                .as_ref()
                .and_then(|name| comments.get(name).copied())
                .unwrap_or(0),
            reviewed,
        })
        .collect()
}

/// The file at the path of `about`, or if that is gone the one that has the same path in the base.
/// None if there is neither.
fn file_now(
    root: &Path,
    about: &About,
    texts: &Texts,
    review: RwSignal<Option<ReviewAnswer>>,
) -> Option<String> {
    // Till it is told it is taken to be there.
    if texts.get(&about.path).is_none_or(Option::is_some) {
        return Some(about.path.clone());
    }
    let in_base = about.base_path.as_ref()?;
    review.with(|review| {
        let files = &review.as_ref()?.as_ref().ok()?.files;
        files.iter().find_map(|file| match &file.diff {
            FileDiff::Renamed { old, new, .. }
                if name_in(root, old).as_ref() == Some(in_base) =>
            {
                name_in(root, new)
            }
            _ => None,
        })
    })
}

/// The name of the file at `path` in the repository at `root`, which can be of another system.
fn name_in(root: &Path, path: &Path) -> Option<String> {
    let names = path.strip_prefix(root).ok()?.iter();
    let names: Option<Vec<_>> = names.map(|name| name.to_str()).collect();
    Some(names?.join("/"))
}

/// A base as a person is told of it.
pub fn base_name(name: &str) -> String {
    match name {
        UNCOMMITTED => "Uncommitted changes".to_string(),
        name => short_name(name).to_string(),
    }
}

pub fn short_name(name: &str) -> &str {
    ["refs/heads/", "refs/remotes/", "refs/tags/"]
        .iter()
        .find_map(|kind| name.strip_prefix(kind))
        .unwrap_or(name)
}

fn version_of(review: &Review) -> String {
    review.commit.clone().unwrap_or_else(|| HEAD.to_string())
}

fn find(files: &[ReviewFile], path: &Path) -> Result<usize, usize> {
    files.binary_search_by(|file| place(file.diff.path()).cmp(&place(path)))
}

/// What a file is compared with, or None where there is nothing to show.
fn compared_with(review: &Review, file: &ReviewFile) -> Option<Compared> {
    (!file.is_repository).then(|| Compared {
        old: DocHistory {
            path: old_path(&file.diff).clone(),
            version: version_of(review),
        },
        is_left_out: file.left_out.is_some(),
    })
}

fn old_path(diff: &FileDiff) -> &PathBuf {
    match diff {
        FileDiff::Renamed { old, .. } => old,
        _ => diff.path(),
    }
}

/// The file that opens which is next to `active`, or to where that would stand. With none it is the
/// first one or the last.
fn beside(files: &[ReviewFile], active: Option<&Path>, step: Step) -> Option<usize> {
    let at = active.map(|active| find(files, active));
    let is_file = |at: &usize| !files[*at].is_repository;
    match step {
        Step::Next => {
            let from = at.map_or(0, |at| at.map_or_else(|at| at, |at| at + 1));
            (from..files.len()).find(is_file)
        }
        Step::Previous => {
            let to = at.map_or(files.len(), |at| at.unwrap_or_else(|at| at));
            (0..to).rev().find(is_file)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use lapce_rpc::source_control::{FileDiff, ReviewFile};

    use super::{Step, beside};

    fn files(paths: &[&str]) -> Vec<ReviewFile> {
        let file = |path: &&str| ReviewFile {
            diff: FileDiff::Modified(path.trim_end_matches('/').into()),
            lines: None,
            is_repository: path.ends_with('/'),
            left_out: None,
            texts: None,
        };
        paths.iter().map(file).collect()
    }

    #[test]
    fn a_step_goes_past_what_does_not_open_and_stops_at_the_ends() {
        let files = files(&["/w/a/", "/w/b", "/w/c/", "/w/d", "/w/f", "/w/g/"]);
        let step = |active: Option<&str>, step| {
            let at = beside(&files, active.map(Path::new), step)?;
            files[at].diff.path().to_str()
        };
        for (active, previous, next) in [
            (None, Some("/w/f"), Some("/w/b")),
            (Some("/w/b"), None, Some("/w/d")),
            (Some("/w/d"), Some("/w/b"), Some("/w/f")),
            (Some("/w/f"), Some("/w/d"), None),
            // Those that have left the list.
            (Some("/w/aa"), None, Some("/w/b")),
            (Some("/w/e"), Some("/w/d"), Some("/w/f")),
            (Some("/w/z"), Some("/w/f"), None),
        ] {
            assert_eq!(step(active, Step::Previous), previous, "before {active:?}");
            assert_eq!(step(active, Step::Next), next, "after {active:?}");
        }
        assert_eq!(beside(&[], None, Step::Next), None);
    }
}
