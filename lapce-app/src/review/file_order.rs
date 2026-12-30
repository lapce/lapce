//! The one order of the files of a review: in each folder its folders come first and then its files,
//! each by name.

use std::{cmp::Ordering, path::Path};

use lapce_rpc::file::compare_names;

/// Where the file at `path` stands among others.
pub fn place(path: &Path) -> Place<'_> {
    Place(path)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place<'a>(&'a Path);

impl Ord for Place<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        let (mut names, mut others) = (self.0.components(), other.0.components());
        loop {
            let (name, other) = match (names.next(), others.next()) {
                (Some(name), Some(other)) => (name, other),
                (name, other) => return name.is_some().cmp(&other.is_some()),
            };
            // A path can be that of a file that was deleted and of a new folder.
            let [is_file, is_other_file] =
                [&names, &others].map(|rest| rest.clone().next().is_none());
            let order = is_file.cmp(&is_other_file).then_with(|| {
                // The letter of a drive can be written small or large.
                match name == other {
                    true => Ordering::Equal,
                    false => compare_names(name.as_os_str(), other.as_os_str()),
                }
            });
            if order.is_ne() {
                return order;
            }
        }
    }
}

impl PartialOrd for Place<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeSet,
        path::{Path, PathBuf},
    };

    use super::place;

    #[test]
    fn a_folder_has_its_folders_before_its_files() {
        let sorted = [
            "/w/a/b/c", "/w/a/z", "/w/a-b/a", "/w/B/a", "/w/c/a", "/w/c2/a",
            "/w/c10/a", "/w/z/a", "/w/A", "/w/a", "/w/a1a", "/w/a01b", "/w/a12",
            "/w/a21", "/w/b", "/w/z",
        ];
        let mut paths = sorted;
        paths.sort();
        assert_ne!(paths, sorted);
        paths.sort_by(|a, b| place(Path::new(a)).cmp(&place(Path::new(b))));
        assert_eq!(paths, sorted);
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_is_the_same_by_a_small_and_a_large_letter() {
        use std::cmp::Ordering;

        let files = [r"C:\w\b\a.rs", r"C:\w\a.rs", r"C:\w\c.rs"].map(Path::new);
        assert!(files.is_sorted_by_key(|path| place(path)));
        for (at, file) in files.iter().enumerate() {
            let small = file.to_str().unwrap().replacen('C', "c", 1);
            let small = Path::new(&small);
            assert_eq!(place(small).cmp(&place(file)), Ordering::Equal);
            let found = files.binary_search_by(|one| place(one).cmp(&place(small)));
            assert_eq!(found, Ok(at), "{small:?}");
        }
    }

    /// Its letters and its numbers, and then itself.
    fn parts(name: &str) -> (Vec<(char, u64)>, String) {
        let mut parts: Vec<(char, u64)> = Vec::new();
        let mut was_digit = false;
        for char in name.to_lowercase().chars() {
            let digit = char.to_digit(10).map(u64::from);
            match (digit, parts.last_mut()) {
                (Some(digit), Some((_, number))) if was_digit => {
                    *number = *number * 10 + digit;
                }
                (Some(digit), _) => parts.push(('0', digit)),
                (None, _) => parts.push((char, 0)),
            }
            was_digit = digit.is_some();
        }
        (parts, name.to_string())
    }

    /// The files of `folder`, by a walk that asks for nothing but what is right in each one.
    fn walk(folder: &Path, all: &BTreeSet<PathBuf>, into: &mut Vec<PathBuf>) {
        let mut folders = BTreeSet::new();
        let mut files = Vec::new();
        for path in all {
            let Ok(rest) = path.strip_prefix(folder) else {
                continue;
            };
            let mut names = rest.iter();
            let Some(first) = names.next() else {
                continue;
            };
            let first = folder.join(first);
            match names.next() {
                None => files.push(first),
                Some(_) => _ = folders.insert(first),
            }
        }
        let name =
            |path: &PathBuf| parts(path.file_name().unwrap().to_str().unwrap());
        let mut folders = Vec::from_iter(folders);
        folders.sort_by_key(name);
        files.sort_by_key(name);
        for folder in folders {
            walk(&folder, all, into);
        }
        into.extend(files);
    }

    #[test]
    fn any_files_stand_as_a_walk_of_their_folders_meets_them() {
        const NAMES: [&str; 24] = [
            "a", "A", "b", "a1", "a01", "a10", "a2", "a1b", "a1c", "2a", "2b",
            "1bz", "1ca", "a-b", "a b", "a.rs", "\u{e4}", "\u{c4}", "1", "01",
            "a12", "a21", "a01b", "a1a",
        ];
        let mut random = 7_u64;
        let mut below = |end: usize| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % end as u64) as usize
        };
        let (mut folders_twice, mut both) = (0, 0);
        for _ in 0..1000 {
            let mut all = BTreeSet::new();
            for _ in 0..below(60) {
                let mut path = PathBuf::from("/w");
                for _ in 0..=below(4) {
                    path.push(NAMES[below(NAMES.len())]);
                }
                all.insert(path);
            }
            let mut walked = Vec::new();
            walk(Path::new("/w"), &all, &mut walked);
            assert_eq!(walked.len(), all.len());
            let mut sorted: Vec<_> = all.iter().rev().cloned().collect();
            sorted.sort_by(|a, b| place(a).cmp(&place(b)));
            assert_eq!(sorted, walked);
            for (at, path) in sorted.iter().enumerate() {
                let found =
                    sorted.binary_search_by(|one| place(one).cmp(&place(path)));
                assert_eq!(found, Ok(at));
            }
            let has = |start: &str| all.iter().any(|path| path.starts_with(start));
            folders_twice += usize::from(has("/w/2a") && has("/w/2b"));
            let mut folders = all.iter().filter_map(|path| path.parent());
            both += usize::from(folders.any(|folder| all.contains(folder)));
        }
        assert!(folders_twice > 100 && both > 100, "{folders_twice} {both}");
    }
}
