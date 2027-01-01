//! What a piece of work is known by: its changed lines, wherever they are, and its files as they are
//! now.

use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use git2::{Diff, FileMode, Index, ObjectType, Oid, Patch, Repository};
use lapce_rpc::source_control::WorkContent;
use sha2::{Digest, Sha256};

use super::{
    COUNTED_AT_MOST, Change, Count, Kind, Stamp, commit_of, if_there, is_binary,
    is_converted, repository_in, without_cr,
};
use crate::dispatch::{WorkspaceRepository, is_taken_as_unchanged};

/// Stands in each id of lines. Another way to make one takes another.
const VERSION: &str = "2";

/// The content of a larger file is not read: its size stands for it.
pub(super) const LARGEST_HASHED: u64 =
    if cfg!(test) { 3_000_000 } else { 100_000_000 };

const ON_DISK: u32 = 0o100644;
const RUNS_ON_DISK: u32 = 0o100755;
const LINK: u32 = 0o120000;
const REPOSITORY: u32 = 0o160000;

/// git's ids of files on disk. One is worked out again only once its file was written.
#[derive(Default)]
pub(super) struct OnDisk {
    known: HashMap<PathBuf, (Stamp, Oid)>,
    #[cfg(test)]
    pub(super) hashed: usize,
}

impl OnDisk {
    fn id(
        &mut self,
        files: &WorkspaceRepository,
        path: &Path,
        stamp: Stamp,
    ) -> Result<Oid> {
        if let Some((known, id)) = self.known.get(path)
            && *known == stamp
        {
            return Ok(*id);
        }
        #[cfg(test)]
        {
            self.hashed += 1;
        }
        let id = id_on_disk(files, path, stamp)?;
        match stamp.can_mislead() {
            true => self.known.remove(path),
            false => self.known.insert(path.to_path_buf(), (stamp, id)),
        };
        Ok(id)
    }

    fn keep(&mut self, paths: &BTreeSet<PathBuf>) {
        self.known.retain(|path, _| paths.contains(path));
    }
}

/// Puts `part` to what is hashed. Its length is first, or a text could look like the next part.
fn put(hashed: &mut Vec<u8>, part: &[u8]) {
    hashed.extend((part.len() as u64).to_le_bytes());
    hashed.extend(part);
}

/// The whole of it: of a part, somebody could make two pieces of work that have the same.
fn hash_from(hashed: &[u8]) -> String {
    format!("{:x}", Sha256::digest(hashed))
}

fn id_from_size(size: u64) -> Result<Oid> {
    // Not a blob, as a file can have these words.
    Ok(Oid::hash_object(ObjectType::Tag, &size.to_le_bytes())?)
}

/// As git has it, but for one that is too large.
fn id_on_disk(
    files: &WorkspaceRepository,
    path: &Path,
    stamp: Stamp,
) -> Result<Oid> {
    let on_disk = files.path_of(path);
    if stamp.kind.is_symlink() {
        let to = fs::read_link(on_disk)?.into_os_string();
        return Ok(Oid::hash_object(ObjectType::Blob, to.as_encoded_bytes())?);
    }
    if stamp.kind.is_dir() {
        // One without a commit has none.
        return Ok(commit_of(&on_disk)?.unwrap_or(Oid::ZERO_SHA1));
    }
    anyhow::ensure!(stamp.kind.is_file(), "{} is no file", on_disk.display());
    if stamp.len > LARGEST_HASHED {
        return id_from_size(stamp.len);
    }
    if is_converted(&files.repo, path)? {
        let text = fs::read(&on_disk)?;
        let text = match is_binary(&text) {
            true => text,
            false => without_cr(&text),
        };
        return Ok(Oid::hash_object(ObjectType::Blob, &text)?);
    }
    Ok(Oid::hash_file(ObjectType::Blob, on_disk)?)
}

fn id_in_git(repo: &Repository, id: Oid, mode: FileMode) -> Result<Oid> {
    if mode == FileMode::Commit {
        return Ok(id);
    }
    let (size, _) = repo.odb()?.read_header(id)?;
    match size as u64 > LARGEST_HASHED {
        true => id_from_size(size as u64),
        false => Ok(id),
    }
}

/// Of the lines that `patch` takes and adds, in their order, without where they are.
pub(super) fn id_from_patch(patch: &Patch) -> Result<Oid, git2::Error> {
    let mut lines = Vec::new();
    for hunk in 0..patch.num_hunks() {
        for n in 0..patch.num_lines_in_hunk(hunk)? {
            let line = patch.line_in_hunk(hunk, n)?;
            // "<" and ">": a last line without an end.
            if ['+', '-', '<', '>'].contains(&line.origin()) {
                lines.push(line.origin() as u8);
                put(&mut lines, line.content());
            }
        }
    }
    Oid::hash_object(ObjectType::Blob, &lines)
}

/// Whether the folder at `path` is a worktree of the same repository, which is no part of this one.
fn is_worktree_of_it(files: &WorkspaceRepository, path: &Path) -> Result<bool> {
    let real = |repo: &Repository| repo.commondir().canonicalize();
    Ok(match repository_in(&files.path_of(path))? {
        Some(other) => real(&other)? == real(&files.repo)?,
        None => false,
    })
}

/// The files that make up what a piece of work is known by.
pub(super) struct Content<'a> {
    files: &'a WorkspaceRepository,
    on_disk: &'a mut OnDisk,
    lines: Vec<u8>,
    /// Whose ids are to be kept.
    paths: BTreeSet<PathBuf>,
}

impl<'a> Content<'a> {
    pub(super) fn new(
        files: &'a WorkspaceRepository,
        on_disk: &'a mut OnDisk,
    ) -> Self {
        Self {
            files,
            on_disk,
            lines: Vec::new(),
            paths: BTreeSet::new(),
        }
    }

    /// `is_in_git` says whether the index, or the commit that is looked at, has a file at its path.
    pub(super) fn add(
        &mut self,
        change: &Change,
        count: &Count,
        is_in_git: bool,
    ) -> Result<()> {
        let path = change.path();
        if change.is_repository
            && change.old.is_none()
            && !is_in_git
            && is_worktree_of_it(self.files, path)?
        {
            return Ok(());
        }
        let kind = match change.kind {
            Kind::Added => "new",
            Kind::Deleted => "deleted",
            Kind::Modified => "changed",
            Kind::Renamed => "renamed",
        };
        let (by, id) = match count.id_of_lines.filter(|_| !change.is_repository) {
            Some(id) => ("lines", id),
            None => ("content", self.find_id(change)?),
        };
        let old = change.old.as_ref().map(|(old, _)| name_in_git(old));
        let (old_mode, new_mode) = change.modes;
        // One that git does not have yet is a folder on disk.
        let is_new_repository = change.is_repository && change.new.is_some();
        let new_mode = match is_new_repository {
            true => FileMode::Commit,
            false => new_mode,
        };
        let (old_mode, new_mode) = (u32::from(old_mode), u32::from(new_mode));
        let words = format!("{kind} {old_mode:o} {new_mode:o} {by} {id}");
        for part in [
            words.as_bytes(),
            &old.unwrap_or_default(),
            &name_in_git(path),
        ] {
            put(&mut self.lines, part);
        }
        Ok(())
    }

    /// Of the content, for a file without lines to go by: the new one, whatever the base had.
    fn find_id(&mut self, change: &Change) -> Result<Oid> {
        let (old_mode, new_mode) = change.modes;
        let repo = &self.files.repo;
        match (&change.new, change.staged) {
            (Some(_), Some(staged)) => id_in_git(repo, staged, new_mode),
            (Some(new), None) => {
                let stamp = Stamp::read(&self.files.path_of(new));
                let stamp = stamp.context("It is gone since")?;
                self.paths.insert(new.clone());
                self.on_disk.id(self.files, new, stamp)
            }
            (None, _) => {
                let old = change.old.as_ref().context("It has one of the two")?;
                id_in_git(repo, old.1, old_mode)
            }
        }
    }

    /// `state` is that of [`Self::state`].
    pub(super) fn done(self, state: String) -> WorkContent {
        self.on_disk.keep(&self.paths);
        WorkContent {
            lines: format!("{VERSION}-{}", hash_from(&self.lines)),
            state,
        }
    }

    /// The id of the last commit with that of each file that is another than it has. `on_disk` is what
    /// the disk has beside `index`. None for too many files.
    pub(super) fn state(
        &mut self,
        head: Option<Oid>,
        on_disk: Option<(&Index, &Diff)>,
    ) -> Result<Option<String>> {
        let repo = &self.files.repo;
        let mut all = Vec::new();
        put(&mut all, format!("{head:?}").as_bytes());
        if let Some((index, on_disk)) = on_disk {
            let tree = head
                .map(|head| repo.find_commit(head)?.tree())
                .transpose()?;
            let staged =
                repo.diff_tree_to_index(tree.as_ref(), Some(index), None)?;
            let mut paths = BTreeSet::new();
            for delta in staged.deltas().chain(on_disk.deltas()) {
                for file in [delta.old_file(), delta.new_file()] {
                    // That of a repository in this one ends in a slash.
                    let path = file.path().map(|path| path.components().collect());
                    paths.extend::<Option<PathBuf>>(path);
                }
            }
            if paths.len() > COUNTED_AT_MOST {
                return Ok(None);
            }
            let runs = repo.config()?.get_bool("core.fileMode").unwrap_or(true);
            for path in paths {
                let was = tree.as_ref().map(|tree| if_there(tree.get_path(&path)));
                let was = was.transpose()?.flatten();
                let was = was.map(|was| (was.filemode() as u32, was.id()));
                let now = self.now(index, &path, was.is_some(), runs)?;
                if was != now {
                    put(&mut all, format!("{now:?}").as_bytes());
                    put(&mut all, &name_in_git(&path));
                }
            }
        }
        Ok(Some(hash_from(&all)))
    }

    /// The mode and the id that `git add` would give the file at `path`.
    fn now(
        &mut self,
        index: &Index,
        path: &Path,
        is_in_head: bool,
        has_modes: bool,
    ) -> Result<Option<(u32, Oid)>> {
        let staged = index.get_path(path, 0);
        let Some(stamp) = Stamp::read(&self.files.path_of(path)) else {
            let is_kept = is_taken_as_unchanged(index, path);
            return Ok(staged
                .filter(|_| is_kept)
                .map(|staged| (staged.mode, staged.id)));
        };
        if stamp.kind.is_dir() {
            let on_disk = self.files.path_of(path);
            let is_part = repository_in(&on_disk)?.is_some()
                && (is_in_head
                    || staged.is_some()
                    || !is_worktree_of_it(self.files, path)?);
            if !is_part {
                return Ok(None);
            }
            let commit = commit_of(&on_disk)?.unwrap_or(Oid::ZERO_SHA1);
            return Ok(Some((REPOSITORY, commit)));
        }
        self.paths.insert(path.to_path_buf());
        let id = self.on_disk.id(self.files, path, stamp)?;
        let mode = match stamp.runs() {
            _ if stamp.kind.is_symlink() => LINK,
            Some(true) if has_modes => RUNS_ON_DISK,
            Some(false) if has_modes => ON_DISK,
            _ => staged.map_or(ON_DISK, |staged| staged.mode),
        };
        Ok(Some((mode, id)))
    }
}

/// With slashes on Windows too.
fn name_in_git(path: &Path) -> Vec<u8> {
    let names = path.components().map(|name| name.as_os_str());
    let names: Vec<_> = names.map(|name| name.as_encoded_bytes()).collect();
    names.join(&b'/')
}
