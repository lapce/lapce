//! Which folders of the changed files are closed, for each piece of work.

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap, HashSet},
};

use floem::reactive::SignalWith;
use floem_store::Store;
use lapce_rpc::source_control::WorkBefore;
use serde::{Deserialize, Serialize};

use super::{
    all_kept::{AllKept, WorkKept},
    comment::now,
    kept_folder::{Kept, Texts},
};

pub type AllFolds = AllKept<Fold>;

pub type WorkFolds = WorkKept<Fold>;

/// A folder that is closed or was. One that is open again stays, as another Lapce can still have it
/// closed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Store)]
pub struct Fold {
    /// From the root of the repository, with slashes.
    #[store(key, rename = key)]
    pub folder: String,
    pub is_closed: bool,
    /// In milliseconds since 1970.
    pub changed: i64,
}

/// The folders of both, each once: the later change wins.
fn joined(all: Vec<Fold>, others: &[Fold]) -> Vec<Fold> {
    let mut by_folder: BTreeMap<String, Fold> = BTreeMap::new();
    let when = |of: &Fold| (of.changed, of.is_closed);
    for fold in all.into_iter().chain(others.iter().cloned()) {
        let known = by_folder.get(&fold.folder);
        if known.is_none_or(|known| when(known) < when(&fold)) {
            by_folder.insert(fold.folder.clone(), fold);
        }
    }
    by_folder.into_values().collect()
}

impl Kept for Fold {
    const NAME: &'static str = "folds";
    const VERSION: u32 = 1;
    // They have none.
    const TEXTS: &'static str = "fold-texts";
    const IS_READ_WITH_TEXTS: bool = false;
    const HAS_SAFE_TEXTS: bool = false;

    type Beside = ();
    type Change = Vec<Self>;

    fn to_write(all: &[Self], _: &mut ()) -> Vec<Self> {
        all.to_vec()
    }

    fn both(before: Vec<Self>, after: Vec<Self>) -> Vec<Self> {
        joined(before, &after)
    }

    fn texts_with(_: &Vec<Self>) -> HashMap<&str, Cow<'_, str>> {
        HashMap::new()
    }

    fn changed(
        on_disk: Vec<Self>,
        change: &Vec<Self>,
        _: &(dyn Fn(&str) -> Option<String> + Sync),
    ) -> Vec<Self> {
        joined(on_disk, change)
    }

    fn taken_in(
        ours: Vec<Self>,
        on_disk: Vec<Self>,
        _: bool,
        _: &mut (),
        _: Texts,
    ) -> Vec<Self> {
        joined(ours, &on_disk)
    }

    fn joined(all: Vec<Self>, others: &[Self]) -> Vec<Self> {
        joined(all, others)
    }

    fn texts(&self) -> impl Iterator<Item = &str> {
        std::iter::empty()
    }

    fn was_there(&self, _: &WorkBefore) -> bool {
        true
    }

    fn is_gone(&self) -> bool {
        !self.is_closed
    }

    fn goes_along(&mut self) -> bool {
        false
    }

    fn give_numbers(_: &mut [Self], _: Option<u32>) -> Option<u32> {
        None
    }
}

impl WorkFolds {
    /// The folders that are closed, tracked. None till they are read.
    pub fn closed(&self) -> Option<HashSet<String>> {
        self.all().with(|all| {
            let closed = all.as_ref()?.iter().filter(|of| of.is_closed);
            Some(closed.map(|of| of.folder.clone()).collect())
        })
    }

    /// Closes folders or opens them for all windows, and on the disk within a second. Does nothing
    /// before they are read.
    pub fn set_closed(&self, folders: &[String], is_closed: bool) {
        let Some(mut all) = self.all().with_untracked(Clone::clone) else {
            return;
        };
        let mut has_changed = false;
        for folder in folders {
            let at = all.iter().position(|of| of.folder == *folder);
            let was = at.map(|at| &all[at]);
            if was.is_some_and(|of| of.is_closed) == is_closed {
                continue;
            }
            let fold = Fold {
                folder: folder.clone(),
                is_closed,
                // The clock can be set back.
                changed: was.map_or(i64::MIN, |of| of.changed + 1).max(now()),
            };
            match at {
                Some(at) => all[at] = fold,
                None => all.push(fold),
            }
            has_changed = true;
        }
        if has_changed {
            self.all().patch(Some(all));
            self.has_changed();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use lapce_rpc::source_control::WorkName;

    use super::*;
    use crate::review::kept_folder::KeptFolder;

    fn fold(folder: &str, is_closed: bool, changed: i64) -> Fold {
        Fold {
            folder: folder.to_string(),
            is_closed,
            changed,
        }
    }

    fn branch(name: &str) -> WorkName {
        WorkName::Branch(format!("refs/heads/{name}"))
    }

    #[test]
    fn of_two_lapces_the_later_change_of_a_folder_wins() {
        let disk = tempfile::tempdir().unwrap();
        let folder =
            || KeptFolder::<Fold>::new(disk.path(), "Local", Path::new("/r/.git"));
        let work = branch("work");
        let one = vec![fold("a", true, 1), fold("b", true, 5)];
        folder().join(&work, &one).unwrap();
        // It has not heard of the first one.
        let other = vec![fold("b", false, 4), fold("a", false, 2)];
        let (kept, _) = folder().join(&work, &other).unwrap();
        assert_eq!(kept, [fold("a", false, 2), fold("b", true, 5)]);
        assert_eq!(folder().open(&work, &[]).unwrap().0, kept);
        assert_eq!(folder().open(&branch("other"), &[]).unwrap().0, []);
    }

    #[test]
    fn work_that_goes_on_from_other_work_has_its_closed_folders() {
        let disk = tempfile::tempdir().unwrap();
        let folder =
            KeptFolder::<Fold>::new(disk.path(), "Local", Path::new("/r/.git"));
        let was = vec![fold("a", true, 1), fold("b", false, 2)];
        folder.join(&branch("work"), &was).unwrap();
        let before = WorkBefore {
            name: branch("work"),
            until: 0,
            is_of_base: false,
        };
        let next = branch("next");
        let (kept, _) = folder.open(&next, &[before]).unwrap();
        assert_eq!(kept, [fold("a", true, 1)]);
        folder.join(&next, &vec![fold("a", false, 3)]).unwrap();
        let (kept, _) = folder.open(&branch("work"), &[]).unwrap();
        assert_eq!(kept, was);
    }
}
