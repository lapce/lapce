//! Where the comments of a file are in the text it has now, worked out beside the drawing thread.

use std::{
    collections::HashMap,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use floem::reactive::{RwSignal, Scope, SignalUpdate};
use floem_rope::Rope;
use lapce_rpc::buffer::BufferId;
use rayon::iter::{IntoParallelIterator, ParallelIterator};

use super::place::CommentPlace;
use crate::editor::diff_lines::diff_lines;

/// The lines of a comment that are looked for.
#[derive(Clone, Debug)]
pub struct Wanted {
    pub comment: String,
    /// Which one of those that the comment is about.
    pub about: usize,
    pub lines: Range<usize>,
    /// The id of the text it was written on, and the text.
    pub text_id: String,
    pub text: Arc<str>,
}

/// A text by its document and the revision that it has there.
pub type Stamp = (BufferId, u64);

/// The places by the comment's id and which one of its [`about`](Wanted::about) it is.
pub type Found = HashMap<(String, usize), CommentPlace>;

#[derive(Clone)]
pub struct CommentPlaces {
    scope: Scope,
    /// None till the first answer.
    found: RwSignal<Option<(Stamp, Found)>>,
    /// The number of the last look. A comparison for an earlier one ends.
    latest: Arc<AtomicU64>,
}

impl CommentPlaces {
    pub fn new(cx: Scope) -> Self {
        Self {
            scope: cx,
            found: cx.create_rw_signal(None),
            latest: Arc::default(),
        }
    }

    /// Those of the last look that is over, and the text that it was in.
    pub fn found(&self) -> RwSignal<Option<(Stamp, Found)>> {
        self.found
    }

    /// Has them at places that are known without a look, and ends the look before.
    pub fn take(&self, of: Stamp, found: Found) {
        self.latest.fetch_add(1, Ordering::AcqRel);
        self.found.set(Some((of, found)));
    }

    /// Looks for `wanted` in the text `now`, and for nothing that was asked for before.
    pub fn look(&self, now: Rope, of: Stamp, wanted: Vec<Wanted>) {
        let look = self.latest.fetch_add(1, Ordering::AcqRel) + 1;
        let (latest, signal) = (self.latest.clone(), self.found);
        let is_latest = {
            let latest = latest.clone();
            move || latest.load(Ordering::Acquire) == look
        };
        let send = self.scope.create_sender(move |found: Option<Found>| {
            if let Some(found) = found
                && is_latest()
            {
                signal.set(Some((of, found)));
            }
        });
        rayon::spawn(move || send(find_all(&now, wanted, look, &latest)));
    }
}

/// None if `look` is no longer the latest.
fn find_all(
    now: &Rope,
    wanted: Vec<Wanted>,
    look: u64,
    latest: &Arc<AtomicU64>,
) -> Option<Found> {
    // One comparison for all that were written on the same text.
    let mut by_text: HashMap<String, (Arc<str>, Vec<Wanted>)> = HashMap::new();
    for wanted in wanted {
        let of_text = by_text
            .entry(wanted.text_id.clone())
            .or_insert_with(|| (wanted.text.clone(), Vec::new()));
        of_text.1.push(wanted);
    }
    let of_text = |(text, wanted): (Arc<str>, Vec<Wanted>)| {
        let was = Rope::from(&*text);
        let changes = diff_lines([&was, now], look, latest)?;
        let find = |wanted: Wanted| {
            let place = CommentPlace::find([&was, now], &changes, wanted.lines);
            ((wanted.comment, wanted.about), place)
        };
        Some(wanted.into_iter().map(find).collect::<Vec<_>>())
    };
    let texts: Vec<_> = by_text.into_values().collect();
    let found: Option<Vec<_>> = texts.into_par_iter().map(of_text).collect();
    let found = found?.into_iter().flatten().collect();
    (latest.load(Ordering::Acquire) == look).then_some(found)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use floem::reactive::{SignalGet, deliveries};

    use super::*;

    /// An answer of the look that is still under way would put the places back.
    #[test]
    fn taking_the_places_ends_the_look_before() {
        let places = CommentPlaces::new(Scope::new());
        let look = |text: &str| {
            let of = (BufferId::next(), 0);
            let wanted = Wanted {
                comment: "a".to_string(),
                about: 0,
                lines: 1..2,
                text_id: "text".to_string(),
                text: "a\nb\n".into(),
            };
            places.look(Rope::from(text), of, vec![wanted]);
            of
        };
        let of = || places.found().get_untracked().map(|(of, _)| of);
        let start = Instant::now();
        let looked_in = look("b\n");
        while of() != Some(looked_in) {
            assert!(start.elapsed() < Duration::from_secs(20), "no answer");
            std::thread::sleep(Duration::from_millis(1));
            deliveries::run();
        }
        let is_there_by = start.elapsed() * 5 + Duration::from_millis(100);

        look("c\nb\n");
        let taken = (BufferId::next(), 0);
        places.take(taken, Found::new());
        let start = Instant::now();
        while start.elapsed() < is_there_by {
            deliveries::run();
            assert_eq!(of(), Some(taken));
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}
