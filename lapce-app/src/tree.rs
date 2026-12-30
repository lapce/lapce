//! The rows of a tree whose items can be closed. It draws nothing, and which items are closed is told
//! to it by whoever keeps that.

use std::{collections::HashMap, hash::Hash, ops::Range};

struct Item<K> {
    key: K,
    level: usize,
    above: Option<usize>,
    /// Where the next item stands that is not below this one.
    end: usize,
    place: usize,
    siblings: usize,
    is_closed: bool,
    /// How many rows there are below it while it is open.
    rows_below: usize,
}

impl<K: Clone> Item<K> {
    fn as_row(&self, at: usize) -> TreeRow<K> {
        let has_any = self.end > at + 1;
        TreeRow {
            key: self.key.clone(),
            level: self.level,
            is_open: has_any.then_some(!self.is_closed),
            place: self.place,
            siblings: self.siblings,
        }
    }
}

impl<K> Item<K> {
    /// With its own.
    fn rows(&self) -> usize {
        1 + if self.is_closed { 0 } else { self.rows_below }
    }
}

/// A row that is not in a closed item.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TreeRow<K> {
    pub key: K,
    pub level: usize,
    /// None for an item that has none below it.
    pub is_open: Option<bool>,
    /// Among the items beside it, from 0.
    pub place: usize,
    /// How many they are with itself.
    pub siblings: usize,
}

/// Items by their keys, each before those below it.
pub struct Tree<K> {
    items: Vec<Item<K>>,
    at: HashMap<K, usize>,
    rows: usize,
}

impl<K> Default for Tree<K> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            at: HashMap::new(),
            rows: 0,
        }
    }
}

impl<K: Clone + Eq + Hash> Tree<K> {
    /// The tree of `items`, each given with its level and followed by those below it. A key stands
    /// for one item.
    pub fn new(
        items: impl IntoIterator<Item = (K, usize)>,
        is_closed: impl Fn(&K) -> bool,
    ) -> Self {
        let mut tree = Self::default();
        // The last item of each level that is still being filled.
        let mut open: Vec<usize> = Vec::new();
        let mut children = HashMap::<Option<usize>, usize>::new();
        for (at, (key, level)) in items.into_iter().enumerate() {
            debug_assert!(level <= open.len());
            for ended in open.drain(level.min(open.len())..) {
                tree.items[ended].end = at;
            }
            let above = open.last().copied();
            let children = children.entry(above).or_default();
            open.push(at);
            tree.at.insert(key.clone(), at);
            tree.items.push(Item {
                is_closed: is_closed(&key),
                key,
                level,
                above,
                end: 0,
                place: *children,
                siblings: 0,
                rows_below: 0,
            });
            *children += 1;
        }
        let len = tree.items.len();
        for ended in open {
            tree.items[ended].end = len;
        }
        for at in (0..len).rev() {
            let item = &mut tree.items[at];
            item.siblings = children[&item.above];
            let (above, rows) = (item.above, item.rows());
            match above {
                Some(above) => tree.items[above].rows_below += rows,
                None => tree.rows += rows,
            }
        }
        tree
    }

    /// How many rows there are.
    pub fn len(&self) -> usize {
        self.rows
    }

    pub fn is_empty(&self) -> bool {
        self.rows == 0
    }

    /// Closes the item or opens it. Those below it stay as they are.
    pub fn set_closed(&mut self, key: &K, is_closed: bool) {
        let Some(at) = self.at.get(key).copied() else {
            return;
        };
        let item = &mut self.items[at];
        let before = item.rows();
        item.is_closed = is_closed;
        let now = item.rows();
        let mut above = item.above;
        while let Some(at) = above {
            let item = &mut self.items[at];
            item.rows_below = item.rows_below + now - before;
            if item.is_closed {
                return;
            }
            above = item.above;
        }
        self.rows = self.rows + now - before;
    }

    /// Those of `range` that there are.
    pub fn rows(&self, range: Range<usize>) -> impl Iterator<Item = TreeRow<K>> {
        let mut at = self.item_of_row(range.start);
        range.map_while(move |_| {
            let item = self.items.get(at)?;
            let row = item.as_row(at);
            at = match item.is_closed {
                true => item.end,
                false => at + 1,
            };
            Some(row)
        })
    }

    pub fn row(&self, row: usize) -> Option<TreeRow<K>> {
        self.rows(row..row + 1).next()
    }

    /// The row that the item has where no item above it is closed.
    pub fn item(&self, key: &K) -> Option<TreeRow<K>> {
        let at = *self.at.get(key)?;
        Some(self.items[at].as_row(at))
    }

    /// The end of the items if there is no such row.
    fn item_of_row(&self, row: usize) -> usize {
        let (mut at, mut left) = (0, row);
        while let Some(item) = self.items.get(at) {
            if left == 0 {
                break;
            }
            if left < item.rows() {
                left -= 1;
                at += 1;
            } else {
                left -= item.rows();
                at = item.end;
            }
        }
        at
    }

    /// The row of the item, or of the closed one that it is in.
    pub fn row_of(&self, key: &K) -> Option<usize> {
        let wanted = *self.at.get(key)?;
        let (mut at, mut row) = (0, 0);
        while at != wanted {
            let item = &self.items[at];
            if wanted >= item.end {
                row += item.rows();
                at = item.end;
            } else if item.is_closed {
                break;
            } else {
                row += 1;
                at += 1;
            }
        }
        Some(row)
    }

    pub fn contains(&self, key: &K) -> bool {
        self.at.contains_key(key)
    }

    /// The items that it is in, from the nearest one.
    pub fn above<'a>(&'a self, key: &K) -> impl Iterator<Item = &'a K> + use<'a, K> {
        let item = self.at.get(key).map(|at| &self.items[*at]);
        let mut above = item.and_then(|item| item.above);
        std::iter::from_fn(move || {
            let item = &self.items[above?];
            above = item.above;
            Some(&item.key)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    struct Random(u64);

    impl Random {
        fn below(&mut self, end: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % end as u64) as usize
        }
    }

    /// Items of a random shape: `depth` is how readily one goes below the one before it.
    fn items(random: &mut Random, depth: usize) -> Vec<(u32, usize)> {
        let mut keys: Vec<u32> = (0..80).collect();
        let mut level = 0;
        let mut items = Vec::new();
        for _ in 0..random.below(60) {
            let key = keys.swap_remove(random.below(keys.len()));
            items.push((key, level));
            level = match random.below(10) < depth {
                true => level + 1,
                false => random.below(level + 1),
            };
        }
        items
    }

    /// Every row, by looking at each item alone.
    fn flat(items: &[(u32, usize)], closed: &HashSet<u32>) -> Vec<TreeRow<u32>> {
        let above = |at: usize| {
            let (_, level) = items[at];
            (0..at).rev().find(|before| items[*before].1 < level)
        };
        let is_seen = |at: usize| {
            let mut next = above(at);
            while let Some(at) = next {
                if closed.contains(&items[at].0) {
                    return false;
                }
                next = above(at);
            }
            true
        };
        let row = |at: usize| {
            let beside: Vec<_> = (0..items.len())
                .filter(|of| above(*of) == above(at))
                .collect();
            let (key, level) = items[at];
            let has_any = (0..items.len()).any(|of| above(of) == Some(at));
            TreeRow {
                key,
                level,
                is_open: has_any.then(|| !closed.contains(&key)),
                place: beside.iter().position(|of| *of == at).unwrap(),
                siblings: beside.len(),
            }
        };
        (0..items.len())
            .filter(|at| is_seen(*at))
            .map(row)
            .collect()
    }

    fn assert_same(tree: &Tree<u32>, items: &[(u32, usize)], closed: &HashSet<u32>) {
        let wanted = flat(items, closed);
        assert_eq!(tree.len(), wanted.len());
        assert_eq!(tree.is_empty(), wanted.is_empty());
        let all: Vec<_> = tree.rows(0..usize::MAX).collect();
        assert_eq!(all, wanted);
        for start in 0..=wanted.len() {
            let some: Vec<_> = tree.rows(start..start + 3).collect();
            let end = wanted.len().min(start + 3);
            assert_eq!(some, wanted[start..end]);
        }
        for (at, (key, level)) in items.iter().enumerate() {
            let mut level = *level;
            let mut seen = *key;
            let mut above = Vec::new();
            for (before, of) in items[..at].iter().rev() {
                if *of < level {
                    level = *of;
                    above.push(*before);
                    if closed.contains(before) {
                        seen = *before;
                    }
                }
            }
            let row = wanted.iter().position(|row| row.key == seen);
            assert_eq!(tree.row_of(key), row);
            let own = wanted.iter().find(|row| row.key == *key);
            assert!(own.is_none_or(|own| tree.item(key).as_ref() == Some(own)));
            assert_eq!(tree.above(key).copied().collect::<Vec<_>>(), above);
        }
        assert_eq!(tree.row_of(&1000), None);
    }

    #[test]
    fn its_rows_are_those_of_a_list_made_anew_after_any_folds_and_items() {
        let mut random = Random(7);
        for round in 0..400 {
            let mut closed = HashSet::new();
            // Now flat and wide, now deep.
            let mut all = items(&mut random, round % 10);
            let mut tree = Tree::new(all.clone(), |_| false);
            for _ in 0..30 {
                match random.below(8) {
                    0 => {
                        all = items(&mut random, round % 10);
                        tree = Tree::new(all.clone(), |key| closed.contains(key));
                    }
                    // Of a key that is not there too.
                    _ => {
                        let key = random.below(80) as u32;
                        let is_closed = random.below(2) == 0;
                        match is_closed {
                            true => closed.insert(key),
                            false => closed.remove(&key),
                        };
                        tree.set_closed(&key, is_closed);
                    }
                }
                assert_same(&tree, &all, &closed);
            }
        }
    }

    /// Run by hand, in release.
    #[test]
    #[ignore]
    fn time_of_a_fold_among_3000_items() {
        let items = (0..3000).map(|n| (n, usize::from(n % 30 > 0)));
        let begun = std::time::Instant::now();
        let mut tree = Tree::new(items, |_| false);
        println!("made in {:?}", begun.elapsed());
        let begun = std::time::Instant::now();
        for n in 0..100 {
            tree.set_closed(&(n * 30), true);
            assert_eq!(tree.rows(tree.len() - 50..tree.len()).count(), 50);
        }
        println!("a fold and the last rows: {:?}", begun.elapsed() / 100);
    }
}
