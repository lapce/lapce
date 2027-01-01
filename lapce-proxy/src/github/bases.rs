//! What the branches that are here stand on by what GitHub said last of their pull requests.

use std::{collections::HashMap, path::Path, sync::Arc};

use anyhow::Result;
use lapce_core::directory::Directory;
use lapce_rpc::github::{FromGithub, OfBranch};
use parking_lot::Mutex;

use super::{
    kept::Kept,
    matched::matched,
    remotes::{SshHosts, branches, repositories},
    with_parents,
};
use crate::dispatch::WorkspaceRepository;

/// The branch that a pull request is to be merged into.
#[derive(Debug, PartialEq)]
pub(crate) struct Base {
    pub(crate) name: String,
    /// The remotes that are its repository.
    pub(crate) remotes: Vec<String>,
    /// Its last commit as GitHub knows it.
    pub(crate) commit: String,
}

impl Base {
    /// Whether the branch with this full name is it, here or at a remote. Where its repository is no
    /// remote, any other's of that name is: that is a fork's.
    pub(crate) fn is(&self, full: &str) -> bool {
        if let Some(name) = full.strip_prefix("refs/heads/") {
            return name == self.name;
        }
        let of_remote = full.strip_prefix("refs/remotes/");
        of_remote.is_some_and(|of_remote| match self.remotes.is_empty() {
            true => {
                let name = of_remote.split_once('/').map(|(_, name)| name);
                name == Some(&self.name)
            }
            false => self.remotes.iter().any(|remote| {
                let name = of_remote.strip_prefix(remote.as_str());
                name.and_then(|name| name.strip_prefix('/')) == Some(&self.name)
            }),
        })
    }

    /// The full names that it has at the remotes.
    pub(crate) fn at_remotes(&self) -> impl Iterator<Item = String> {
        let of = |remote| format!("refs/remotes/{remote}/{}", self.name);
        self.remotes.iter().map(of)
    }
}

/// By the full names of the branches that have a pull request.
pub(crate) type Bases = Arc<HashMap<String, Base>>;

/// What was told last, for all in the window that ask. None till GitHub's thread has told.
#[derive(Clone, Default)]
pub(crate) struct LastBases(Arc<Mutex<Option<Bases>>>);

impl LastBases {
    pub(crate) fn now(&self) -> Bases {
        self.0.lock().clone().unwrap_or_default()
    }

    /// Those that were kept of another time, if nothing is told yet.
    pub(crate) fn now_or_kept(&self, workspace: &Path) -> Bases {
        self.now_or(|| Self::kept(workspace))
    }

    pub(crate) fn now_or(&self, kept: impl FnOnce() -> Bases) -> Bases {
        let told = self.0.lock().clone();
        told.unwrap_or_else(kept)
    }

    fn kept(workspace: &Path) -> Bases {
        let folder = Directory::cache_directory().map(|of| of.join("github"));
        let Some(folder) = folder.filter(|folder| folder.is_dir()) else {
            return Bases::default();
        };
        kept(&Kept::new(folder), workspace).unwrap_or_else(|err| {
            tracing::debug!("{err:?}");
            Bases::default()
        })
    }

    #[cfg(test)]
    pub(crate) fn put(&self, bases: Bases) {
        *self.0.lock() = Some(bases);
    }

    /// Whether they are others than before.
    pub(super) fn set(&self, told: &[FromGithub], branches: &[OfBranch]) -> bool {
        let bases = Arc::new(bases_from_told(told, branches));
        let before = self.0.lock().replace(bases.clone());
        before.unwrap_or_default() != bases
    }
}

fn bases_from_told(
    told: &[FromGithub],
    branches: &[OfBranch],
) -> HashMap<String, Base> {
    let of = |branch: &OfBranch| {
        let from = told
            .iter()
            .find(|from| from.repository == branch.repository)?;
        let mut all = from.pull_requests.iter();
        let of = all.find(|of| of.number == branch.number)?;
        let base = Base {
            name: of.base.clone(),
            remotes: from.remotes.clone(),
            commit: of.base_commit.clone(),
        };
        Some((branch.branch.clone(), base))
    };
    branches.iter().filter_map(of).collect()
}

pub(super) fn kept(kept: &Kept, workspace: &Path) -> Result<Bases> {
    let (told, matched) = told_before(kept, workspace)?;
    Ok(Arc::new(bases_from_told(&told, &matched)))
}

/// What GitHub said last, and which branches it is of. Without a question to anybody, `ssh`
/// neither.
pub(super) fn told_before(
    kept: &Kept,
    workspace: &Path,
) -> Result<(Vec<FromGithub>, Vec<OfBranch>)> {
    let files = WorkspaceRepository::open(workspace)?;
    let mut ssh = SshHosts::from_known(kept.hosts());
    let found = repositories(&files.repo, &mut ssh)?;
    let branches = branches(&files.repo, &found, &mut ssh)?;
    let told = with_parents(&found, &|found| kept.told(found, &branches));
    let matched = matched(&files.repo, &branches, &told);
    Ok((told, matched))
}
