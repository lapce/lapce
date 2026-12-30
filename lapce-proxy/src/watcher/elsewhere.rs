use crossbeam_channel::Sender;
use notify::{Event, RecommendedWatcher, Watcher, recommended_watcher};

use super::{Watchee, mode_from_bool};

/// One watcher for all paths.
pub(super) struct Inner(RecommendedWatcher);

impl Inner {
    pub(super) fn new(sender: Sender<Result<Event, notify::Error>>) -> Self {
        Self(recommended_watcher(sender).expect("watcher should spawn"))
    }

    /// Watches the last of `watchees`, which is new.
    pub(super) fn added(&mut self, watchees: &[Watchee]) {
        let Some((w, before)) = watchees.split_last() else {
            return;
        };
        if !before.iter().any(|w2| w.path == w2.path)
            && let Err(err) = self.0.watch(&w.path, mode_from_bool(w.recursive))
        {
            tracing::error!("{:?}", err);
        }
    }

    /// Ends the watch of `removed`, which is no more in `watchees`.
    pub(super) fn removed(&mut self, removed: &Watchee, watchees: &[Watchee]) {
        if !watchees.iter().any(|w| w.path == removed.path)
            && let Err(err) = self.0.unwatch(&removed.path)
        {
            tracing::error!("{:?}", err);
        }
        //TODO: Ideally we would be tracking what paths we're watching with
        // some prefix-tree-like structure, which would let us keep track
        // of when some child path might need to be reregistered. How this
        // works and when registration would be required is dependent on
        // the underlying notification mechanism, however. There's an
        // in-progress rewrite of the Notify crate which use under the
        // hood, and a component of that rewrite is adding this
        // functionality; so until that lands we're using a fairly coarse
        // heuristic to determine if we need to re-watch subpaths.

        // if this was recursive, check if any child paths need to be
        // manually re-added
        if removed.recursive {
            for w in watchees
                .iter()
                .filter(|w| w.path.starts_with(&removed.path))
            {
                if let Err(err) = self.0.watch(&w.path, mode_from_bool(w.recursive))
                {
                    tracing::error!("{:?}", err);
                }
            }
        }
    }
}
