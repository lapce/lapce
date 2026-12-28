//! What the window's workspace is reviewed against, and the files that differ.

pub mod comment;
pub mod comment_folder;
pub mod comment_store;
pub mod place;
pub mod places;

use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
};

use floem::reactive::{
    Effect, Memo, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith,
};
use lapce_rpc::{
    proxy::ProxyRpcHandler,
    source_control::{
        FileDiff, HEAD, PieceOfWork, Review, ReviewBase, ReviewError, ReviewFile,
    },
};
use serde::{Deserialize, Serialize};

use self::{
    comment::{About, CommentSide},
    comment_store::WorkComments,
};
use crate::{
    command::InternalCommand,
    doc::{DocContent, DocHistory},
    listener::Listener,
    main_split::MainSplitData,
    panel::kind::PanelKind,
};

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
}

#[derive(Clone)]
pub struct ReviewData {
    /// What to review against while the panel shows.
    choice: RwSignal<ReviewBase>,
    base: RwSignal<Option<ReviewBase>>,
    /// The last answer to the choice, which stays while there is no review.
    review: RwSignal<Option<ReviewAnswer>>,
    /// Whether an answer has come since there is a review.
    is_answered: RwSignal<bool>,
    /// One that waits for the list.
    step: RwSignal<Option<Step>>,
    /// None till it is told, and Some(None) where there is no repository.
    work: RwSignal<Option<Option<PieceOfWork>>>,
    comments: RwSignal<Option<WorkComments>>,
    /// The ids of the texts on disk of the files that have comments.
    texts: RwSignal<Texts>,
    active_file: Memo<Option<PathBuf>>,
    main_split: MainSplitData,
    proxy: ProxyRpcHandler,
    internal_command: Listener<InternalCommand>,
}

impl ReviewData {
    pub fn new(cx: Scope, base: ReviewBase, main_split: MainSplitData) -> Self {
        let review: RwSignal<Option<ReviewAnswer>> = cx.create_rw_signal(None);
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
        let work: RwSignal<Option<Option<PieceOfWork>>> = cx.create_rw_signal(None);
        let comments: RwSignal<Option<WorkComments>> = cx.create_rw_signal(None);
        let texts: RwSignal<Texts> = cx.create_rw_signal(HashMap::new());
        let commented =
            cx.create_memo(move |_| {
                let all = comments.get().and_then(|comments| comments.all().get());
                let (Some(Some(work)), Some(all)) = (work.get(), all) else {
                    return BTreeSet::new();
                };
                let mut paths = BTreeSet::new();
                for about in all.iter().flat_map(|comment| &comment.about) {
                    if about.side == CommentSide::New {
                        paths.insert(about.path.clone());
                        // One that was renamed is told of by the name it has now, too.
                        paths.extend(texts.with(|texts| {
                            file_now(&work.root, about, texts, review)
                        }));
                    }
                }
                paths
            });
        let proxy = main_split.common.proxy.clone();
        cx.create_effect(move |before: Option<bool>| {
            let paths = commented.get();
            let has_any = !paths.is_empty();
            if has_any || before == Some(true) {
                proxy.commented_files(paths.into_iter().collect());
            }
            has_any
        });
        Self {
            choice: cx.create_rw_signal(base),
            base: cx.create_rw_signal(None),
            work,
            comments,
            texts,
            review,
            is_answered: cx.create_rw_signal(false),
            step: cx.create_rw_signal(None),
            active_file,
            proxy: main_split.common.proxy.clone(),
            internal_command: main_split.common.internal_command,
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
        self.base.set(base.clone());
        self.proxy.review(base);
    }

    /// Takes an answer of the proxy, which can be to a base that was left since.
    pub fn receive(
        &self,
        base: &ReviewBase,
        review: &Result<Review, ReviewError>,
        texts: &[(String, Option<String>)],
    ) {
        if self.base.with_untracked(|now| now.as_ref() != Some(base)) {
            return;
        }
        self.texts.set(texts.iter().cloned().collect());
        let mut review = review.clone();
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
        self.review.set(Some(review.map(Arc::new)));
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
        let comments = work.as_ref().map(|work| store.open(machine, work, clock));
        Effect::batch(|| {
            self.work.set(Some(work.clone()));
            self.comments.set(comments);
        });
    }

    /// None till it is told, and Some(None) where there is no repository.
    pub fn work(&self) -> Option<Option<PieceOfWork>> {
        self.work.get()
    }

    /// Those of the work that is reviewed.
    pub fn comments(&self) -> Option<WorkComments> {
        self.comments.get()
    }

    /// The file that the new side of a comment is about, by the name it has now. As in a comment it
    /// is from the root of the repository, with slashes.
    pub fn file_of(&self, about: &About) -> Option<String> {
        let work = self.work.get()??;
        self.texts
            .with(|texts| file_now(&work.root, about, texts, self.review))
    }

    /// The id of the text that a file with comments has on disk, None if that is not told or it is
    /// not there.
    pub fn text_of(&self, file: &str) -> Option<String> {
        self.texts.with(|texts| texts.get(file).cloned().flatten())
    }

    pub fn open(&self, file: &ReviewFile) {
        if let Some(DocHistory { path: old, version }) = self.old_of(file) {
            self.internal_command
                .send(InternalCommand::OpenFileChanges {
                    old,
                    version,
                    path: file.diff.path().clone(),
                    is_left_out: file.left_out.is_some(),
                });
        }
    }

    /// What the text of `file` is compared with, or None where there is nothing to show.
    pub fn old_of(&self, file: &ReviewFile) -> Option<DocHistory> {
        let version = self.review.with_untracked(|review| match review {
            Some(Ok(review)) => Some(version_of(review)),
            _ => None,
        })?;
        (!file.is_repository).then(|| DocHistory {
            path: old_path(&file.diff).clone(),
            version,
        })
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

    /// The place of the active file in the list. Tells of another active file, and not of another
    /// list.
    pub fn active_index(&self) -> Option<usize> {
        let active = self.active_file.get()?;
        self.review.with_untracked(|review| match review {
            Some(Ok(review)) => find(&review.files, &active).ok(),
            _ => None,
        })
    }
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

fn version_of(review: &Review) -> String {
    review.commit.clone().unwrap_or_else(|| HEAD.to_string())
}

/// By folder and then by name.
fn place(path: &Path) -> impl Ord + '_ {
    (path.parent(), path.file_name())
}

fn find(files: &[ReviewFile], path: &Path) -> Result<usize, usize> {
    files.binary_search_by(|file| place(file.diff.path()).cmp(&place(path)))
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

    use super::{Step, beside, place};

    fn files(paths: &[&str]) -> Vec<ReviewFile> {
        let file = |path: &&str| ReviewFile {
            diff: FileDiff::Modified(path.trim_end_matches('/').into()),
            lines: None,
            is_repository: path.ends_with('/'),
            left_out: None,
        };
        paths.iter().map(file).collect()
    }

    #[test]
    fn files_stand_by_folder_and_then_by_name() {
        let sorted = ["/w/b", "/w/z", "/w/a/z", "/w/a/b/c", "/w/a-b/a", "/w/c/a"];
        let mut paths = sorted;
        paths.sort();
        assert_ne!(paths, sorted);
        paths.sort_by(|a, b| place(Path::new(a)).cmp(&place(Path::new(b))));
        assert_eq!(paths, sorted);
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
