//! The rows of the changed files that are in sight of a window tab, and the one that has the keys.

use std::{
    cell::RefCell,
    collections::HashSet,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use floem::reactive::{
    Effect, Memo, RwSignal, Scope, SignalGet, SignalTrack, SignalUpdate, SignalWith,
};
use lapce_rpc::source_control::{Review, ReviewFile};

use super::{
    ReviewData, Step,
    file_tree::{
        FileCounts, FileRow, FileTree, Folder, FolderSum, FolderSums, RowKey,
    },
    folds::WorkFolds,
};
use crate::{db::LapceDb, tree::TreeRow, window_tab::Focus};

/// The row that the keys of the list are at.
#[derive(Clone)]
struct Keys {
    key: RowKey,
    row: usize,
    /// Whether a key or a click in the list has brought them there. Till then one does nothing to
    /// the files of a folder.
    is_brought: bool,
}

#[derive(Default)]
struct Rows {
    root: PathBuf,
    is_tree: bool,
    closed: HashSet<String>,
    tree: FileTree,
    /// None while they are at the first row, as at the start.
    keys: Option<Keys>,
    /// How many times the rows were others.
    changes: u64,
}

impl Rows {
    fn follow(
        &mut self,
        review: Option<Arc<Review>>,
        root: &Path,
        is_tree: bool,
        closed: &HashSet<String>,
    ) {
        let Some(review) = review else {
            if !self.tree.rows().is_empty() {
                self.tree = FileTree::default();
                self.changes += 1;
            }
            return;
        };
        let is_same =
            self.tree.is_of(&review) && self.is_tree == is_tree && self.root == root;
        if is_same && self.closed == *closed {
            return;
        }
        if is_same {
            let changed = self.closed.symmetric_difference(closed);
            self.tree.follow(changed, closed);
        } else {
            if self.is_tree != is_tree {
                self.leave_the_folder();
            }
            let tree = FileTree::new(root, review, is_tree, closed);
            let before = std::mem::replace(&mut self.tree, tree);
            self.root = root.to_path_buf();
            self.is_tree = is_tree;
            self.leave_what_is_gone(&before);
        }
        self.closed.clone_from(closed);
        self.changes += 1;
        self.follow_with_the_keys();
    }

    /// There are none in the other view.
    fn leave_the_folder(&mut self) {
        if let Some(keys) = &mut self.keys
            && let RowKey::Folder(path) = &keys.key
            && let Some(folder) = self.tree.folder(path)
        {
            let first = self.tree.first_file_in(folder);
            keys.key = RowKey::File(first.diff.path().clone());
        }
    }

    /// The row that something has now, if it is there.
    fn row_now(&self, key: &RowKey) -> Option<RowKey> {
        match key {
            RowKey::Folder(path) => self.tree.row_with(&self.root, path),
            RowKey::File(_) => self.tree.rows().contains(key).then(|| key.clone()),
        }
    }

    /// A row that is gone leaves them to the one in its place: the next that is still there, or the
    /// last before it.
    fn leave_what_is_gone(&mut self, before: &FileTree) {
        let Some(keys) = &self.keys else {
            return;
        };
        let mut now = self.row_now(&keys.key);
        let is_gone = now.is_none();
        if is_gone {
            let rows = before.rows();
            let next = rows.rows(keys.row..rows.len());
            now = { next }.find_map(|row| self.row_now(&row.key)).or_else(|| {
                let back = (0..keys.row).rev().filter_map(|row| rows.row(row));
                { back }.find_map(|row| self.row_now(&row.key))
            });
        }
        if let (Some(now), Some(keys)) = (now, &mut self.keys) {
            keys.key = now;
            keys.is_brought &= !is_gone;
        }
    }

    /// One that is in a closed folder leaves them to that.
    fn follow_with_the_keys(&mut self) {
        let rows = self.tree.rows();
        let Some(keys) = self.keys.as_mut().filter(|_| !rows.is_empty()) else {
            return;
        };
        let row = rows.row_of(&keys.key);
        keys.row = row.unwrap_or(keys.row.min(rows.len() - 1));
        if let Some(now) = rows.row(keys.row).filter(|now| now.key != keys.key) {
            keys.key = now.key;
            keys.is_brought = false;
        }
    }

    fn row_with_keys(&self) -> Option<TreeRow<RowKey>> {
        self.tree
            .rows()
            .row(self.keys.as_ref().map_or(0, |keys| keys.row))
    }

    /// Brings the keys to a row, or to the closed folder that it is in. None if there is none.
    fn bring(&mut self, key: &RowKey, is_brought: bool) -> Option<RowKey> {
        let row = self.tree.rows().row_of(key)?;
        let key = self.tree.rows().row(row)?.key;
        self.keys = Some(Keys {
            key: key.clone(),
            row,
            is_brought,
        });
        Some(key)
    }
}

#[derive(Clone)]
pub struct FileRows {
    rows: Rc<RefCell<Rows>>,
    /// Another number once the rows are others. Whoever reads them asks for it first.
    changes: Memo<u64>,
    sums: Memo<Rc<FolderSums>>,
    is_tree: RwSignal<bool>,
    folds: RwSignal<Option<WorkFolds>>,
    /// How many times the keys were brought to a row.
    moves: RwSignal<u64>,
    /// The file in front that the keys have been to, or have been taken on from.
    known: Rc<RefCell<Option<PathBuf>>>,
}

impl FileRows {
    pub(super) fn new(
        cx: Scope,
        is_tree: RwSignal<bool>,
        folds: RwSignal<Option<WorkFolds>>,
        review: Memo<Option<Arc<Review>>>,
        root: Memo<PathBuf>,
        counts: impl Fn(&[Option<String>], &[ReviewFile]) -> Vec<FileCounts> + 'static,
    ) -> Self {
        // None till they are read.
        let closed = cx.create_memo(move |_| match folds.get() {
            Some(folds) => folds.closed(),
            None => Some(HashSet::new()),
        });
        let rows = Rc::new(RefCell::new(Rows::default()));
        let changes = {
            let rows = rows.clone();
            cx.create_memo(move |_| {
                let (review, root) = (review.get(), root.get());
                let is_tree = is_tree.get();
                closed.with(|closed| {
                    let rows = &mut rows.borrow_mut();
                    if let Some(closed) = closed {
                        rows.follow(review, &root, is_tree, closed);
                    }
                    rows.changes
                })
            })
        };
        let sums = {
            let rows = rows.clone();
            cx.create_memo(move |_| {
                changes.get();
                if !is_tree.get() {
                    return Rc::default();
                }
                let listed = rows.borrow().tree.listed().clone();
                Rc::new(FolderSums::new(counts(listed.names(), listed.files())))
            })
        };
        Self {
            rows,
            changes,
            sums,
            is_tree,
            folds,
            moves: cx.create_rw_signal(0),
            known: Rc::default(),
        }
    }

    fn read<T>(&self, read: impl FnOnce(&Rows) -> T) -> T {
        self.changes.get();
        read(&self.rows.borrow())
    }

    fn read_untracked<T>(&self, read: impl FnOnce(&Rows) -> T) -> T {
        self.changes.get_untracked();
        read(&self.rows.borrow())
    }

    /// Tracked, as all that the view reads.
    pub fn is_tree(&self) -> bool {
        self.is_tree.get()
    }

    pub fn is_tree_untracked(&self) -> bool {
        self.is_tree.get_untracked()
    }

    pub fn len(&self) -> usize {
        self.read(|rows| rows.tree.rows().len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn range(&self, range: Range<usize>) -> Vec<FileRow> {
        self.read(|rows| rows.tree.rows_in(range).collect())
    }

    /// Where a row stands, and whether it is open.
    pub fn place(&self, key: &RowKey) -> Option<TreeRow<RowKey>> {
        self.read(|rows| rows.tree.rows().item(key))
    }

    /// What the files of a folder come to. It goes by the path: which places in the list are the
    /// folder's is another matter once a file has come.
    pub fn sum(&self, folder: &Path) -> FolderSum {
        let folder = self.read(|rows| rows.tree.folder(folder).cloned());
        let of = |folder: Rc<Folder>| self.sums.with(|sums| sums.of(&folder));
        folder.map(of).unwrap_or_default()
    }

    /// The names of the files in a folder.
    fn names_in(&self, folder: &Path) -> Vec<String> {
        self.read_untracked(|rows| {
            let folder = rows.tree.folder(folder);
            folder.map_or_else(Vec::new, |folder| rows.tree.names_in(folder))
        })
    }

    /// The row that the keys are at.
    pub fn with_keys(&self) -> Option<RowKey> {
        self.moves.track();
        self.read(|rows| Some(rows.row_with_keys()?.key))
    }

    /// The number of that row, told again only when the keys are brought to one, and not as the rows
    /// around it change.
    pub fn brought_to(&self) -> Option<usize> {
        self.moves.track();
        self.read_untracked(|rows| Some(rows.keys.as_ref()?.row))
    }

    fn bring(&self, key: &RowKey, is_brought: bool) -> Option<RowKey> {
        self.changes.get_untracked();
        let key = self.rows.borrow_mut().bring(key, is_brought)?;
        self.moves.update(|moves| *moves += 1);
        Some(key)
    }

    /// Whether it is in the list, in a closed folder too, tracked.
    pub(super) fn has_file(&self, path: &Path) -> bool {
        self.read(|rows| rows.tree.file(path).is_some())
    }

    fn set_closed(&self, folders: &[String], is_closed: bool) {
        if let Some(folds) = self.folds.get_untracked() {
            folds.set_closed(folders, is_closed);
        }
    }

    /// Opens the folders that a file is in.
    pub(super) fn open_to(&self, file: &Path) {
        let folders = self.read_untracked(|rows| rows.tree.around(file));
        self.set_closed(&folders, false);
    }
}

impl ReviewData {
    pub fn rows(&self) -> &FileRows {
        &self.rows
    }

    /// Has the files under their folders or each by itself. It is so in all windows opened from now
    /// on.
    pub fn toggle_tree(&self) {
        let is_tree = !self.rows.is_tree.get_untracked();
        self.rows.is_tree.set(is_tree);
        LapceDb::global().save_review_tree(is_tree);
        self.rows.moves.update(|moves| *moves += 1);
    }

    /// Brings the keys of the list to a file that comes to the front.
    pub fn follow_front(&self, cx: Scope) {
        let review = self.clone();
        cx.create_effect(move |_| {
            review.main_split.active_editor.track();
            let front = review.active_file.get();
            review.rows.changes.get();
            let rows = &review.rows;
            // It is told of later than it is in front, and a key can have gone on till then.
            let path = Effect::untrack(|| review.main_split.active_path());
            if *rows.known.borrow() != path {
                rows.known.take();
            }
            let Some(front) = front else {
                return;
            };
            if rows.known.borrow().as_ref() != Some(&front)
                && rows.bring(&RowKey::File(front.clone()), false).is_some()
            {
                rows.known.replace(Some(front));
            }
        });
    }

    /// Goes to the row of a file, with the folders open that it is in, and opens it.
    pub fn go_to_file(&self, path: PathBuf) {
        self.rows.open_to(&path);
        self.go_to_row(&RowKey::File(path));
    }

    /// Goes to a row of the list, and opens its file if it is one.
    pub fn go_to_row(&self, key: &RowKey) {
        self.shows_first.set(false);
        let rows = &self.rows;
        let Some(key) = rows.bring(key, true) else {
            return;
        };
        if let RowKey::File(path) = &key
            && let Some(file) =
                rows.read_untracked(|rows| rows.tree.file(path).cloned())
        {
            self.open(&file);
        }
    }

    /// Goes to the row beside the one with the keys. The first one stays as it is for a step up
    /// before anything is opened.
    pub fn step_in_the_list(&self, step: Step) {
        let next = self.rows.read_untracked(|rows| {
            let last = rows.tree.rows().len().checked_sub(1)?;
            let at = rows.keys.as_ref().map(|keys| keys.row);
            let next = match step {
                Step::Next => (at.unwrap_or(0) + 1).min(last),
                Step::Previous => at?.saturating_sub(1),
            };
            let next = Some(next).filter(|next| at != Some(*next))?;
            Some(rows.tree.rows().row(next)?.key)
        });
        if let Some(next) = next {
            self.go_to_row(&next);
        }
    }

    pub fn go_to_the_end(&self, is_first: bool) {
        let key = self.rows.read_untracked(|rows| {
            let rows = rows.tree.rows();
            let row = if is_first {
                0
            } else {
                rows.len().checked_sub(1)?
            };
            Some(rows.row(row)?.key)
        });
        if let Some(key) = key {
            self.go_to_row(&key);
        }
    }

    fn row_with_keys(&self) -> Option<TreeRow<RowKey>> {
        self.rows.read_untracked(Rows::row_with_keys)
    }

    /// Opens the folder that the keys are at. In one that is open they go to its first row.
    pub fn go_right(&self) {
        let Some(row) = self.row_with_keys() else {
            return;
        };
        match row.is_open {
            Some(false) => self.fold(&row.key, false),
            Some(true) => {
                if self.rows.read_untracked(|rows| rows.keys.is_none()) {
                    self.rows.bring(&row.key, true);
                }
                self.step_in_the_list(Step::Next);
            }
            None => {}
        }
    }

    /// Closes the folder that the keys are at. From a file or a closed one they go to the folder
    /// around it.
    pub fn go_left(&self) {
        let Some(row) = self.row_with_keys() else {
            return;
        };
        if row.is_open == Some(true) {
            return self.fold(&row.key, true);
        }
        let around = self
            .rows
            .read_untracked(|rows| rows.tree.rows().above(&row.key).next().cloned());
        if let Some(around) = around {
            self.go_to_row(&around);
        }
    }

    fn fold(&self, key: &RowKey, is_closed: bool) {
        let RowKey::Folder(path) = key else {
            return;
        };
        let folders = self
            .rows
            .read_untracked(|rows| rows.tree.to_fold(path, is_closed));
        self.rows.set_closed(&folders, is_closed);
        self.go_to_row(key);
    }

    /// Closes or opens a folder, which then has the keys.
    pub fn turn_folder(&self, key: &RowKey) {
        let row = self.rows.read_untracked(|rows| rows.tree.rows().item(key));
        if let Some(is_open) = row.and_then(|row| row.is_open) {
            self.fold(key, is_open);
        }
    }

    /// Closes or opens the folder that has the keys, or goes into the text of the file.
    pub fn enter_row(&self) {
        let Some(TreeRow { key, .. }) = self.row_with_keys() else {
            return;
        };
        match &key {
            RowKey::Folder(_) => self.turn_folder(&key),
            RowKey::File(path) => {
                self.go_to_row(&key);
                self.go_into_text(path);
            }
        }
    }

    /// Has the text of a file of the list take the keys, if that is in front.
    pub fn go_into_text(&self, file: &Path) {
        if self
            .active_in_list()
            .is_some_and(|of| of.diff.path() == file)
        {
            self.main_split.common.focus.set(Focus::Workbench);
        }
    }

    /// Marks what the row with the keys has, or takes its marks off if all of it is reviewed.
    pub fn mark_row(&self) {
        let is_brought = self.rows.read_untracked(|rows| {
            rows.keys.as_ref().is_some_and(|keys| keys.is_brought)
        });
        match self.row_with_keys().map(|row| row.key) {
            Some(RowKey::File(path)) => self.turn_file(&path),
            Some(RowKey::Folder(path)) if is_brought => self.mark_folder(&path),
            _ => {}
        }
    }

    fn mark_folder(&self, path: &Path) {
        let names = self.rows.names_in(path);
        let sum = Effect::untrack(|| self.rows.sum(path));
        if let Some(what) = sum.turned().filter(|_| !names.is_empty()) {
            self.act_together(&names, what);
        }
    }

    /// Goes to the next comment in the files of a folder, or to the first one.
    pub fn go_to_next_comment_in_folder(&self, folder: &Path) {
        let names: HashSet<_> = self.rows.names_in(folder).into_iter().collect();
        self.go_to_next_comment_among(|file| names.contains(file));
    }
}

#[cfg(test)]
mod tests {
    use lapce_rpc::source_control::FileDiff;

    use super::*;

    const ROOT: &str = "/r";

    /// The keys of a list with the files of `before` are brought to `path`, and then its files are
    /// those of `after` with the folder of `closed` closed. Gives the row that has the keys and
    /// whether they were brought there.
    fn keys_after(
        before: &[&str],
        key: fn(PathBuf) -> RowKey,
        path: &str,
        (after, closed): (&[&str], &[&str]),
    ) -> (RowKey, bool) {
        let root = Path::new(ROOT);
        let review = |paths: &[&str]| {
            let of = |path: &&str| ReviewFile {
                diff: FileDiff::Modified(root.join(path)),
                lines: None,
                is_repository: false,
                left_out: None,
                texts: None,
            };
            Arc::new(Review {
                base: "main".into(),
                commit: None,
                is_related: true,
                files: paths.iter().map(of).collect(),
            })
        };
        let mut rows = Rows::default();
        let first = review(before);
        rows.follow(Some(first.clone()), root, true, &HashSet::new());
        rows.bring(&key(root.join(path)), true).unwrap();
        let then = if after == before {
            first
        } else {
            review(after)
        };
        let closed = closed.iter().map(|name| name.to_string()).collect();
        rows.follow(Some(then), root, true, &closed);
        let keys = rows.keys.unwrap();
        (keys.key, keys.is_brought)
    }

    /// Space marks no folder that nobody has chosen.
    #[test]
    fn a_row_that_is_left_with_the_keys_was_not_brought_them() {
        let folder = |path: &str| RowKey::Folder(Path::new(ROOT).join(path));
        let all = ["a/x", "a/y", "b/z", "m"];
        let to = |key, path, now| keys_after(&all, key, path, now);
        let stays = to(RowKey::Folder, "a", (&["a/x", "b/z", "m"], &[]));
        assert_eq!(stays, (folder("a"), true));
        let gone = to(RowKey::Folder, "a", (&["b/z", "m"], &[]));
        assert_eq!(gone, (folder("b"), false));
        let in_a_closed_one = to(RowKey::File, "a/y", (&all, &["a"]));
        assert_eq!(in_a_closed_one, (folder("a"), false));
        let itself = to(RowKey::Folder, "a", (&all, &["a"]));
        assert_eq!(itself, (folder("a"), true));
    }
}
