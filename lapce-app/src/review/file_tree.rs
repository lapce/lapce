//! The changed files as rows: under the folders that they are in, or each by itself.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::{Component, Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use lapce_rpc::source_control::{ChangedLines, Review, ReviewFile};

use super::{
    mark::Reviewed,
    mark_boxes::turned,
    name_in,
    reviewed::{AllReviewed, Whole},
};
use crate::tree::{Tree, TreeRow};

/// One path can be that of a file that was deleted and of a new folder.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RowKey {
    Folder(PathBuf),
    File(PathBuf),
}

/// A folder with changed files in it. One that has only a folder in it is one row with that.
#[derive(Debug, PartialEq, Eq)]
pub struct Folder {
    /// The one that has more than a folder in it.
    pub path: PathBuf,
    /// "lapce-proxy/src".
    pub name: String,
    /// All folders of the row from the root of the repository, with slashes, the outermost first.
    names: Vec<String>,
    /// Those of the list that are in it.
    files: Range<usize>,
}

impl Folder {
    fn is_closed(&self, closed: &HashSet<String>) -> bool {
        self.names.iter().any(|name| closed.contains(name))
    }
}

/// The files of the list with their names from the root of the repository.
#[derive(Clone, Default)]
pub struct ListedFiles {
    review: Option<Arc<Review>>,
    names: Rc<[Option<String>]>,
}

impl ListedFiles {
    fn new(root: &Path, review: Arc<Review>) -> Self {
        let names = review.files.iter();
        let names = names.map(|file| name_in(root, file.diff.path())).collect();
        Self {
            review: Some(review),
            names,
        }
    }

    pub fn files(&self) -> &[ReviewFile] {
        self.review.as_ref().map_or(&[], |review| &review.files)
    }

    pub fn names(&self) -> &[Option<String>] {
        &self.names
    }
}

/// What a row shows.
#[derive(Clone, Debug)]
pub enum FileRow {
    Folder(Rc<Folder>),
    File(ReviewFile),
}

#[derive(Default)]
pub struct FileTree {
    listed: ListedFiles,
    rows: Tree<RowKey>,
    folders: HashMap<PathBuf, Rc<Folder>>,
    /// The folder of the row that a folder is in, by its name.
    row_of: HashMap<String, PathBuf>,
}

fn parts_of<'a>(root: &Path, path: &'a Path) -> Vec<Component<'a>> {
    let path = path.strip_prefix(root).unwrap_or(path);
    path.components().collect()
}

type Items = Vec<(RowKey, usize)>;

impl FileTree {
    /// `root` is that of the repository, and the files stand in the order of the list.
    pub fn new(
        root: &Path,
        review: Arc<Review>,
        has_folders: bool,
        closed: &HashSet<String>,
    ) -> Self {
        let mut it = Self {
            listed: ListedFiles::new(root, review.clone()),
            ..Default::default()
        };
        let paths = review.files.iter().map(|file| file.diff.path().as_path());
        let mut items = Items::with_capacity(review.files.len());
        if has_folders {
            let parts: Vec<_> = paths.map(|path| parts_of(root, path)).collect();
            it.add(root, &parts, 0..parts.len(), (0, 0), &mut items);
        } else {
            items.extend(paths.map(|path| (RowKey::File(path.into()), 0)));
        }
        let folders = &it.folders;
        it.rows = Tree::new(items, |key| match key {
            RowKey::Folder(path) => folders[path].is_closed(closed),
            RowKey::File(_) => false,
        });
        it
    }

    /// Adds those of `files` that are in one folder, whose path has `depth` parts.
    fn add(
        &mut self,
        root: &Path,
        parts: &[Vec<Component<'_>>],
        files: Range<usize>,
        (depth, level): (usize, usize),
        items: &mut Items,
    ) {
        let mut at = files.start;
        while at < files.end {
            let first = &parts[at];
            if first.len() <= depth + 1 {
                let path = self.listed.files()[at].diff.path().clone();
                items.push((RowKey::File(path), level));
                at += 1;
                continue;
            }
            let is_in = |of: &Vec<Component<'_>>| {
                of.len() > depth + 1 && of[depth] == first[depth]
            };
            let within = parts[at..files.end].iter().take_while(|of| is_in(of));
            let end = at + within.count();
            // Its folders stand before its files, so all are in one if the last is.
            let last = &parts[end - 1];
            let mut inner = depth + 1;
            while last.len() > inner + 1
                && first.len() > inner + 1
                && last[inner] == first[inner]
            {
                inner += 1;
            }
            let name = |parts: &[Component<'_>]| {
                let names = parts.iter().map(|part| part.as_os_str());
                let names = names.map(|name| name.to_string_lossy());
                names.collect::<Vec<_>>().join("/")
            };
            let folder = Folder {
                path: root.join(first[..inner].iter().collect::<PathBuf>()),
                name: name(&first[depth..inner]),
                names: (depth..inner).map(|n| name(&first[..=n])).collect(),
                files: at..end,
            };
            items.push((RowKey::Folder(folder.path.clone()), level));
            for name in &folder.names {
                self.row_of.insert(name.clone(), folder.path.clone());
            }
            self.folders.insert(folder.path.clone(), Rc::new(folder));
            self.add(root, parts, at..end, (inner, level + 1), items);
            at = end;
        }
    }

    /// Takes in that other folders are closed: those of `changed` are, or are not any more.
    pub fn follow<'a>(
        &mut self,
        changed: impl Iterator<Item = &'a String>,
        closed: &HashSet<String>,
    ) {
        for name in changed {
            if let Some(path) = self.row_of.get(name) {
                let is_closed = self.folders[path].is_closed(closed);
                self.rows
                    .set_closed(&RowKey::Folder(path.clone()), is_closed);
            }
        }
    }

    pub fn is_of(&self, review: &Arc<Review>) -> bool {
        let own = self.listed.review.as_ref();
        own.is_some_and(|own| Arc::ptr_eq(own, review))
    }

    pub fn listed(&self) -> &ListedFiles {
        &self.listed
    }

    pub fn rows(&self) -> &Tree<RowKey> {
        &self.rows
    }

    pub fn folder(&self, path: &Path) -> Option<&Rc<Folder>> {
        self.folders.get(path)
    }

    /// The row that the folder at `path` is in, by itself or with others.
    pub fn row_with(&self, root: &Path, path: &Path) -> Option<RowKey> {
        let name = path.strip_prefix(root).ok()?.iter();
        let name: Vec<_> = name.map(|name| name.to_string_lossy()).collect();
        let path = self.row_of.get(&name.join("/"))?;
        Some(RowKey::Folder(path.clone()))
    }

    pub fn file(&self, path: &Path) -> Option<&ReviewFile> {
        let files = self.listed.files();
        files.get(super::find(files, path).ok()?)
    }

    pub fn first_file_in(&self, folder: &Folder) -> &ReviewFile {
        &self.listed.files()[folder.files.start]
    }

    /// The names of all files that are in it.
    pub fn names_in(&self, folder: &Folder) -> Vec<String> {
        let names = &self.listed.names[folder.files.clone()];
        names.iter().flatten().cloned().collect()
    }

    /// What is to be closed for the row to be closed, or opened for it to be open.
    pub fn to_fold(&self, folder: &Path, is_closed: bool) -> Vec<String> {
        let names = self.folder(folder).map_or(&[][..], |of| &of.names);
        match is_closed {
            true => names.last().cloned().into_iter().collect(),
            false => names.to_vec(),
        }
    }

    /// The folders around a file.
    pub fn around(&self, file: &Path) -> Vec<String> {
        let folders = self.rows.above(&RowKey::File(file.to_path_buf()));
        let names = folders.map(|key| match key {
            RowKey::Folder(path) => self.to_fold(path, false),
            RowKey::File(_) => Vec::new(),
        });
        names.flatten().collect()
    }

    pub fn rows_in(&self, range: Range<usize>) -> impl Iterator<Item = FileRow> {
        self.rows.rows(range).filter_map(|TreeRow { key, .. }| {
            Some(match &key {
                RowKey::Folder(path) => FileRow::Folder(self.folder(path)?.clone()),
                RowKey::File(path) => FileRow::File(self.file(path)?.clone()),
            })
        })
    }
}

/// What a folder is told of one of its files.
#[derive(Clone, Copy, Debug, Default)]
pub struct FileCounts {
    pub lines: Option<ChangedLines>,
    pub comments: usize,
    /// None while it is not known.
    pub reviewed: Option<Reviewed>,
}

/// What the files of a folder come to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FolderSum {
    pub added: usize,
    pub removed: usize,
    pub comments: usize,
    pub all: AllReviewed,
    /// How many are still looked at.
    pub unknown: usize,
}

impl FolderSum {
    /// What Space makes of the files. None while one is still looked at, as that can be reviewed.
    pub fn turned(&self) -> Option<Whole> {
        (self.unknown == 0).then(|| turned(self.all.state()))
    }

    fn numbers(&self) -> [usize; 7] {
        let Self {
            added,
            removed,
            comments,
            all,
            unknown,
        } = *self;
        let AllReviewed {
            files,
            reviewed,
            in_part,
        } = all;
        [added, removed, comments, files, reviewed, in_part, unknown]
    }

    fn of_numbers(numbers: [usize; 7]) -> Self {
        let [added, removed, comments, files, reviewed, in_part, unknown] = numbers;
        Self {
            added,
            removed,
            comments,
            all: AllReviewed {
                files,
                reviewed,
                in_part,
            },
            unknown,
        }
    }
}

/// The sums of all folders, by one pass over the files.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct FolderSums {
    /// Of the files before each, and of all at the end.
    before: Vec<FolderSum>,
}

impl FolderSums {
    pub fn new(files: impl IntoIterator<Item = FileCounts>) -> Self {
        let mut sum = FolderSum::default();
        let mut before = vec![sum];
        for file in files {
            if let Some(lines) = file.lines {
                sum.added += lines.added;
                sum.removed += lines.removed;
            }
            sum.comments += file.comments;
            sum.all.files += 1;
            match file.reviewed {
                Some(Reviewed::All) => sum.all.reviewed += 1,
                Some(Reviewed::Part) => sum.all.in_part += 1,
                Some(Reviewed::None) => {}
                None => sum.unknown += 1,
            }
            before.push(sum);
        }
        Self { before }
    }

    pub fn of(&self, folder: &Folder) -> FolderSum {
        let Range { start, end } = folder.files;
        let (Some(start), Some(end)) =
            (self.before.get(start), self.before.get(end))
        else {
            return FolderSum::default();
        };
        let start = start.numbers();
        let mut numbers = end.numbers();
        for (number, before) in numbers.iter_mut().zip(start) {
            *number -= before;
        }
        FolderSum::of_numbers(numbers)
    }
}

#[cfg(test)]
mod tests {
    use lapce_rpc::source_control::FileDiff;

    use super::*;
    use crate::review::file_order::place;

    fn review(paths: &[&str]) -> Arc<Review> {
        let of = |path: &&str| ReviewFile {
            diff: FileDiff::Modified(Path::new("/r").join(path)),
            lines: None,
            is_repository: false,
            left_out: None,
            texts: None,
        };
        let mut files: Vec<_> = paths.iter().map(of).collect();
        files.sort_by(|a, b| place(a.diff.path()).cmp(&place(b.diff.path())));
        Arc::new(Review {
            base: "main".into(),
            commit: None,
            content: None,
            is_related: true,
            files,
        })
    }

    fn closed(names: &[&str]) -> HashSet<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    fn tree(paths: &[&str], closed_ones: &[&str]) -> FileTree {
        let closed = closed(closed_ones);
        FileTree::new(Path::new("/r"), review(paths), true, &closed)
    }

    /// By their names, two spaces for each level, "-" before an open folder and "+" before a closed
    /// one.
    fn shown(tree: &FileTree) -> Vec<String> {
        let rows = tree.rows().rows(0..usize::MAX);
        let rows = rows.zip(tree.rows_in(0..usize::MAX));
        let row = |(of, row): (TreeRow<RowKey>, FileRow)| {
            let name = match row {
                FileRow::Folder(folder) => folder.name.clone(),
                FileRow::File(file) => {
                    let name = file.diff.path().file_name().unwrap();
                    name.to_str().unwrap().to_string()
                }
            };
            let sign = of.is_open.map_or("", |is| if is { "-" } else { "+" });
            format!("{}{sign}{name}", "  ".repeat(of.level))
        };
        rows.map(row).collect()
    }

    #[test]
    fn a_folder_with_only_a_folder_shares_its_row() {
        let paths = ["a/b/c/x", "a/b/c/y", "a/b/d/e/z", "k/l", "m"];
        assert_eq!(
            shown(&tree(&paths, &[])),
            [
                "-a/b", "  -c", "    x", "    y", "  -d/e", "    z", "-k", "  l",
                "m"
            ]
        );
        assert_eq!(
            shown(&tree(&paths, &["a/b/c", "k"])),
            ["-a/b", "  +c", "  -d/e", "    z", "+k", "m"]
        );
        // By any folder of the row.
        for name in ["a", "a/b"] {
            assert_eq!(shown(&tree(&paths, &[name])), ["+a/b", "-k", "  l", "m"]);
        }
        let flat =
            FileTree::new(Path::new("/r"), review(&paths), false, &closed(&["a"]));
        assert_eq!(shown(&flat), ["x", "y", "z", "l", "m"]);
    }

    /// What is closed is told by the folders and not by the rows.
    #[test]
    fn a_closed_folder_stays_so_as_rows_join_and_split() {
        let of = |paths: &[&str], closed: &[&str]| shown(&tree(paths, closed));
        let one = ["a/b/x"];
        assert_eq!(tree(&one, &[]).to_fold(Path::new("/r/a/b"), true), ["a/b"]);
        assert_eq!(of(&one, &["a/b"]), ["+a/b"]);
        let more = ["a/b/x", "a/y"];
        assert_eq!(of(&more, &["a/b"]), ["-a", "  +b", "  y"]);
        assert_eq!(of(&more, &["a"]), ["+a"]);
        assert_eq!(of(&one, &["a"]), ["+a/b"]);
        let open = tree(&one, &["a"]).to_fold(Path::new("/r/a/b"), false);
        assert_eq!(open, ["a", "a/b"]);
    }

    #[test]
    fn a_file_and_a_folder_can_have_one_path() {
        let tree = tree(&["a", "a/b", "c"], &[]);
        assert_eq!(shown(&tree), ["-a", "  b", "a", "c"]);
        let folder = tree.folder(Path::new("/r/a")).unwrap();
        assert_eq!(tree.names_in(folder), ["a/b"]);
        assert_eq!(tree.around(Path::new("/r/a")), Vec::<String>::new());
        assert_eq!(tree.around(Path::new("/r/a/b")), ["a"]);
    }

    #[test]
    fn a_fold_changes_the_rows_as_a_tree_made_anew_has_them() {
        let paths = ["a/b/c/x", "a/b/d/y", "a/b/z", "k/l/m", "n"];
        let mut followed = tree(&paths, &[]);
        let mut now = closed(&[]);
        let names = ["a", "a/b/c", "a/b", "k/l", "k", "a/b/c", "gone", "k", "a"];
        for name in names {
            if !now.remove(name) {
                now.insert(name.to_string());
            }
            followed.follow([name.to_string()].iter(), &now);
            let anew = FileTree::new(Path::new("/r"), review(&paths), true, &now);
            assert_eq!(shown(&followed), shown(&anew), "{now:?}");
            assert_eq!(followed.rows().len(), anew.rows().len());
        }
    }

    #[test]
    fn a_folder_is_told_what_all_files_in_it_come_to() {
        let tree = tree(&["a/b/x", "a/b/y", "a/z", "a", "c/d"], &[]);
        let lines = |added, removed| Some(ChangedLines { added, removed });
        let of = |lines, comments, reviewed| FileCounts {
            lines,
            comments,
            reviewed,
        };
        let sums = FolderSums::new([
            of(lines(1, 2), 1, Some(Reviewed::All)),
            of(None, 0, Some(Reviewed::All)),
            of(lines(30, 0), 2, Some(Reviewed::Part)),
            // The only one of "c", which is the last folder.
            of(lines(400, 5), 4, None),
            of(lines(1000, 1000), 8, Some(Reviewed::None)),
        ]);
        let sum = |path: &str| sums.of(tree.folder(Path::new(path)).unwrap());
        let ab = sum("/r/a/b");
        assert_eq!(ab.numbers(), [1, 2, 1, 2, 2, 0, 0]);
        assert_eq!(ab.turned(), Some(Whole::TakeOff));
        let a = sum("/r/a");
        assert_eq!(a.numbers(), [31, 2, 3, 3, 2, 1, 0]);
        assert_eq!(a.turned(), Some(Whole::Mark));
        assert_eq!(sum("/r/c").numbers(), [400, 5, 4, 1, 0, 0, 1]);
        assert_eq!(sum("/r/c").turned(), None);
        // As the list has changed, and the sums have not yet.
        let old = FolderSums::default();
        assert_eq!(
            old.of(tree.folder(Path::new("/r/c")).unwrap()).numbers(),
            [0; 7]
        );
    }

    /// Run by hand, in release.
    #[test]
    #[ignore]
    fn time_of_3000_files() {
        let names: Vec<_> = (0..3000)
            .map(|n| format!("crate{}/src/part{}/file{n}.rs", n % 20, n % 200))
            .collect();
        let review = review(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let begun = std::time::Instant::now();
        let mut now = closed(&[]);
        let mut tree = FileTree::new(Path::new("/r"), review, true, &now);
        println!("a new list: {:?}", begun.elapsed());
        let begun = std::time::Instant::now();
        for n in 0..20 {
            let name = format!("crate{n}/src");
            now.insert(name.clone());
            tree.follow([name].iter(), &now);
            let len = tree.rows().len();
            tree.rows_in(len.saturating_sub(50)..len).for_each(drop);
        }
        println!("a fold and 50 rows: {:?}", begun.elapsed() / 20);
    }
}
