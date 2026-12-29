//! The works that the open texts of a window tab belong to: that of its own folder, and those of
//! other worktrees of the repository.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use floem::reactive::{RwSignal, Scope, SignalGet, SignalUpdate, SignalWith};
use lapce_rpc::source_control::{PieceOfWork, WorkName};

use super::{all_comments::WorkComments, short_name};

/// How many letters of a work's name a tab has.
const LETTERS_IN_A_TAB: usize = 17;

/// A piece of work with its comments.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Work {
    /// None till it is told, and Some(None) where there is no repository.
    pub(super) piece: Option<Option<PieceOfWork>>,
    pub(super) comments: Option<WorkComments>,
}

#[derive(Clone, Copy)]
pub struct Works {
    own: RwSignal<Work>,
    /// By the folder of each, of which the proxy tells before it gives a file in it.
    others: RwSignal<BTreeMap<PathBuf, Work>>,
}

impl Works {
    pub(super) fn new(cx: Scope) -> Self {
        Self {
            own: cx.create_rw_signal(Work::default()),
            others: cx.create_rw_signal(BTreeMap::new()),
        }
    }

    pub(super) fn set_own(&self, work: Work) {
        self.own.set(work);
    }

    pub(super) fn set_other(&self, root: PathBuf, work: Work) {
        self.others.update(|others| {
            others.insert(root, work);
        });
    }

    /// The one in the folder `other`, or the window's own. Tracked.
    pub(super) fn at(&self, other: Option<&Path>) -> Work {
        let Some(other) = other else {
            return self.own.get();
        };
        let known = self.others.with(|others| others.get(other).cloned());
        known.unwrap_or_default()
    }

    /// The comments of the window's own work, and those of all that are known. Tracked.
    pub(super) fn comments(&self) -> (Option<WorkComments>, Vec<WorkComments>) {
        let own = self.own.with(|own| own.comments.clone());
        let others = self.others.with(|others| {
            let of = others.values().map(|work| work.comments.clone());
            of.collect::<Vec<_>>()
        });
        let all = others.into_iter().chain([own.clone()]).flatten().collect();
        (own, all)
    }

    /// The folder of the other worktree that the file at `path` is in, tracked. Each worktree can be
    /// within another.
    pub fn other_of(&self, path: &Path) -> Option<PathBuf> {
        let nearest = self.others.with(|others| {
            let above = others.keys().filter(|root| path.starts_with(root));
            above.max_by_key(|root| root.components().count()).cloned()
        })?;
        let is_own = self.own.with(|own| {
            let own = own.piece.as_ref().and_then(Option::as_ref);
            own.is_some_and(|own| {
                path.starts_with(&own.root) && own.root.starts_with(&nearest)
            })
        });
        (!is_own).then_some(nearest)
    }

    /// The name of the other worktree's work that the file at `path` belongs to: its branch, or the
    /// name of its folder where it is on none. Tracked.
    pub fn name_of_other(&self, path: &Path) -> Option<String> {
        let root = self.other_of(path)?;
        let piece = self.at(Some(&root)).piece.flatten();
        Some(match piece.map(|piece| piece.name) {
            Some(WorkName::Branch(name)) => short_name(&name).to_string(),
            _ => {
                let folder = root.file_name().unwrap_or(root.as_os_str());
                folder.to_string_lossy().into_owned()
            }
        })
    }

    /// What the tab of the file at `path` has after its name, tracked: " (blame-in-the-gutt…)".
    pub fn mark_of_other(&self, path: &Path) -> String {
        let Some(name) = self.name_of_other(path) else {
            return String::new();
        };
        let mut letters = name.chars();
        let mut short: String = letters.by_ref().take(LETTERS_IN_A_TAB).collect();
        if letters.next().is_some() {
            short.push('…');
        }
        format!(" ({short})")
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use floem::reactive::Scope;
    use lapce_rpc::source_control::{PieceOfWork, WorkName};

    use super::{Work, Works};

    fn at(root: &str, name: WorkName) -> Work {
        Work {
            piece: Some(Some(PieceOfWork {
                repository: PathBuf::from("/repo/.git"),
                root: root.into(),
                name,
                before: Vec::new(),
            })),
            comments: None,
        }
    }

    fn branch(name: &str) -> WorkName {
        WorkName::Branch(format!("refs/heads/{name}"))
    }

    #[test]
    fn a_file_is_of_the_worktree_that_is_nearest_to_it() {
        let works = Works::new(Scope::new());
        let mark = |path: &str| works.mark_of_other(Path::new(path));
        works.set_own(at("/repo/in/own", branch("own")));
        assert_eq!(mark("/repo/a.rs"), "", "none is told yet");
        works.set_other("/repo".into(), at("/repo", branch("main")));
        works.set_other(
            "/repo/in/low".into(),
            at("/repo/in/low", branch("agent/low")),
        );
        assert_eq!(mark("/repo/a.rs"), " (main)");
        assert_eq!(mark("/repo/in/a.rs"), " (main)");
        assert_eq!(mark("/repo/in/own/a.rs"), "");
        assert_eq!(mark("/repo/in/low/a.rs"), " (agent/low)");
        assert_eq!(mark("/repository/a.rs"), "");
    }

    #[test]
    fn a_tab_has_the_beginning_of_a_long_name() {
        let works = Works::new(Scope::new());
        let mut mark = |name: WorkName| {
            works.set_other("/low".into(), at("/low", name));
            works.mark_of_other(Path::new("/low/a.rs"))
        };
        assert_eq!(mark(branch("seventeen-letters")), " (seventeen-letters)");
        assert_eq!(mark(branch("eighteen-letters-é")), " (eighteen-letters-…)");
        assert_eq!(mark(WorkName::Commit("1234".into())), " (low)");
        works.set_other("/low".into(), Work::default());
        assert_eq!(works.mark_of_other(Path::new("/low/a.rs")), " (low)");
    }
}
