//! Deletes work that is done, and makes it again. What is only in the clone is kept: the commits by
//! one of Lapce's own, and what git leaves out in a folder beside the worktree. git deletes, not
//! Lapce, and it is never forced to.

use std::{
    collections::HashSet,
    ffi::OsStr,
    fs::{self, File},
    io::ErrorKind,
    path::{Component, MAIN_SEPARATOR, Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Result, anyhow, bail};
use git2::{Oid, Repository, Signature};
use lapce_core::process::Start;
use lapce_rpc::{
    clean_up::{
        AppHas, CanGo, CleanedUp, How, Piece, Reason, Tick, ToGo, Unread, Walked,
        WhatCanGo, Why,
    },
    source_control::WorkId,
};

use super::{
    Machine,
    folder::{self, git_program, is_finders},
    is_checked_out, look,
    note::{Above, Note, Noted, Notes, Step, Tree, patiently, rename},
    walk::walk,
};
use crate::{
    dispatch::{WorkspaceRepository, git_message},
    github::Bases,
    new_worktree::{Known, canonical, outlive_lapce, real},
    review::all_default_branches,
};

/// As long as git keeps in its logs what nothing else leads to.
const KEPT_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Where a commit of Lapce's own keeps those of all that was deleted together.
const UNDO: &str = "refs/lapce/undo/";

/// In git's own folder of a worktree that Lapce moves, and of one that it makes again. By them it is
/// known as ours, whatever stands at its place and whichever branch it is on by now.
const MOVES: &str = "lapce-moves";
const MAKES: &str = "lapce-makes";

const CHECKED_OUT: &str = "It is checked out in another worktree";

/// What does not belong to the clone.
pub(super) trait Outside {
    fn app(&self) -> AppHas;
    fn machine(&self) -> Machine;
    fn now(&self) -> SystemTime;
    fn trash(&self, folder: &Path) -> Result<()>;
    fn tell(&self, line: &CleanedUp);

    fn disk_of(&self, folder: &Path) -> Option<PathBuf> {
        folder::disk_of(folder)
    }

    fn is_mounted(&self, disk: &Path) -> bool {
        folder::is_mounted(disk)
    }

    /// Tests end it there, as if Lapce was killed, or change something.
    fn at(&self, _: At) {}
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum At {
    Noted,
    Kept,
    Looked,
    Moves,
    HasMoved,
    LookedAgain,
    TookOut,
    Removes,
    HasRemoved,
    Unnames,
    HasUnnamed,
    MakesAgain,
    HasAdded,
    HasIndex,
    HasFiles,
    IsMadeAgain,
    Adopts,
    HasAdopted,
    HasLinked,
    GoesBack,
    HasGoneBack,
}

/// Works on the notes of one repository, and is alone in that.
pub(super) struct Cleaner<'a> {
    workspace: &'a Path,
    common: PathBuf,
    notes: Notes,
    at_github: Bases,
    outside: &'a dyn Outside,
    lock: File,
}

/// Not by closing it alone: a program that is started just now has it too, for a moment.
#[cfg(unix)]
impl Drop for Cleaner<'_> {
    fn drop(&mut self) {
        if let Err(err) = self.lock.unlock() {
            tracing::error!("{err:?}");
        }
    }
}

fn text_from_path(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| anyhow!("{} is no text", path.display()))
}

fn is_there(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// git writes the real path of a worktree down as it moves it, and one above it can be a link.
fn is_same(one: &Path, other: &Path) -> bool {
    real(one) == real(other)
}

/// What of `path` is below `above`. Both can be of what is not there now, and then a name is in the
/// case in which it was typed: one that differs by that alone is taken for the same.
fn below(path: &Path, above: &Path) -> Option<PathBuf> {
    let mut parts = path.components();
    let is_same = |of: Component, by: Component| {
        let lower = |of: Component| of.as_os_str().to_string_lossy().to_lowercase();
        of == by || lower(of) == lower(by)
    };
    for part in above.components() {
        parts.next().filter(|of| is_same(*of, part))?;
    }
    Some(parts.as_path().to_path_buf())
}

/// git's own folder of the worktree that stands there, by the worktree itself.
fn own_by(worktree: &Path) -> Option<PathBuf> {
    let file = fs::read_to_string(worktree.join(".git")).ok()?;
    Some(worktree.join(file.strip_prefix("gitdir: ")?.trim_end()))
}

fn is_linked(worktree: &Path, own: &Path) -> bool {
    own_by(worktree).is_some_and(|by_it| is_same(&by_it, own))
}

fn link(worktree: &Path, own: &Path) -> Result<()> {
    if !is_linked(worktree, own) {
        let line = format!("gitdir: {}\n", text_from_path(own)?);
        fs::write(worktree.join(".git"), line)?;
    }
    Ok(())
}

impl Noted {
    /// Whether the worktree waits beside its place, and is not what git left of one that it deleted.
    fn is_aside(&self) -> bool {
        let tree = self.tree.as_ref();
        self.piece.left_over.is_none()
            && tree.is_some_and(|tree| is_there(&tree.aside))
    }
}

/// The folder in which the worktree was, or comes back to.
fn has_folder(tree: &Tree) -> bool {
    tree.place.parent().is_some_and(Path::is_dir)
}

/// For the person alone. The one above has to be there: it can be where a disk is mounted.
#[cfg_attr(not(unix), allow(unused_mut))]
fn make_private_folder(folder: &Path) -> std::io::Result<()> {
    let mut maker = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut maker, 0o700);
    match maker.create(folder) {
        Err(err) if err.kind() == ErrorKind::AlreadyExists && folder.is_dir() => {
            Ok(())
        }
        made => made,
    }
}

#[cfg(unix)]
fn mode_of(folder: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;

    Some(folder.metadata().ok()?.permissions().mode() & 0o7777)
}

#[cfg(unix)]
fn set_mode(folder: &Path, mode: Option<u32>) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    if mode == mode_of(folder) {
        return Ok(());
    }
    mode.map_or(Ok(()), |mode| {
        fs::set_permissions(folder, fs::Permissions::from_mode(mode))
    })
}

#[cfg(not(unix))]
fn mode_of(_: &Path) -> Option<u32> {
    None
}

#[cfg(not(unix))]
fn set_mode(_: &Path, _: Option<u32>) -> std::io::Result<()> {
    Ok(())
}

fn short_of(branch: &str) -> &str {
    branch.strip_prefix("refs/heads/").unwrap_or(branch)
}

/// `name` as every system can have it in the name of a folder.
fn safe(name: &str) -> String {
    let safe = |letter: char| match letter {
        '.' | '_' => letter,
        _ if letter.is_alphanumeric() => letter,
        _ => '-',
    };
    let name: String = name.chars().map(safe).take(40).collect();
    name.trim_end_matches('.').to_string()
}

impl<'a> Cleaner<'a> {
    /// None if another one is at it.
    pub(super) fn new(
        workspace: &'a Path,
        data: &Path,
        at_github: Bases,
        outside: &'a dyn Outside,
    ) -> Result<Option<Self>> {
        let common = common_of(workspace)?;
        let notes = Notes::open(data, &common)?;
        let Some(lock) = notes.lock()? else {
            return Ok(None);
        };
        Ok(Some(Self {
            workspace,
            common,
            notes,
            at_github,
            outside,
            lock,
        }))
    }

    /// Writes down what goes, and keeps its commits. Nothing is deleted before both are done.
    pub(super) fn begin(&self, what: &WhatCanGo, to_go: &[ToGo]) -> Result<Note> {
        let since = self.outside.now().duration_since(UNIX_EPOCH)?;
        let number = (since.as_millis() as u64).max(self.notes.last() + 1);
        let worktrees = Known::all(&self.common);
        let repo = Repository::open(&self.common)?;
        let noted = to_go.iter().enumerate().map(|(n, to_go)| {
            let CanGo {
                id,
                commit,
                worktree,
                ..
            } = &to_go.can_go;
            let WorkId::Branch(branch) = id else {
                bail!("There is no branch");
            };
            let known = |place: &PathBuf| {
                worktrees.iter().find(|known| known.folder == *place)
            };
            let commit_is_there = Oid::from_str(commit)
                .is_ok_and(|commit| repo.find_commit(commit).is_ok());
            let is_no_more = !commit_is_there
                || worktree
                    .as_ref()
                    .is_some_and(|place| known(place).is_none());
            let tree = worktree.as_ref().and_then(|place| {
                let known = known(place)?;
                let above = place.parent().unwrap_or(place);
                let beside = above.join(format!(".lapce-{number}"));
                let n = n + 1;
                Some(Tree {
                    place: place.clone(),
                    aside: beside.join(n.to_string()),
                    left_out: beside.join(format!("{n}-{}", safe(short_of(branch)))),
                    own: known.own.clone(),
                    sparse: None,
                    config: None,
                    mode: None,
                    above: self.outside.disk_of(above).map(|disk| Above {
                        folder: real(above),
                        disk,
                    }),
                })
            });
            let (how, step) = match is_no_more {
                true => (How::Stays(Why::ChangedSince), Step::Ended),
                false => (How::Waits, Step::Waits),
            };
            Ok(Noted {
                piece: Piece {
                    id: id.clone(),
                    worktree: worktree.clone(),
                    size: to_go.walked.as_ref().map_or(0, |walked| walked.size),
                    how,
                    left_out: None,
                    left_out_names: Vec::new(),
                    waits_in: None,
                    left_over: None,
                },
                branch: branch.clone(),
                commit: commit.clone(),
                last_at_github: what
                    .work
                    .iter()
                    .find(|work| work.id == *id)
                    .and_then(|work| work.pull_request.as_ref())
                    .map(|of| of.head_commit.clone()),
                is_as_others: to_go.can_go.reasons.contains(&Reason::MergedAsOthers),
                step,
                waits: false,
                has_left_out: false,
                is_removed: false,
                tree,
            })
        });
        let note = Note {
            number,
            repository: self.common.clone(),
            is_closed: false,
            changes: 0,
            pieces: noted.collect::<Result<_>>()?,
        };
        self.notes.write_folders(&note)?;
        self.notes.write(&note)?;
        self.outside.at(At::Noted);
        if let Err(err) = self.keep(&note) {
            self.notes.remove(number)?;
            return Err(err);
        }
        self.outside.at(At::Kept);
        Ok(note)
    }

    /// Makes the commit that has all of them for its parents.
    fn keep(&self, note: &Note) -> Result<()> {
        let repo = Repository::open(&self.common)?;
        let tips = note.at_work().map(|noted| Oid::from_str(&noted.commit));
        let mut parents: Vec<Oid> = tips.collect::<Result<_, _>>()?;
        parents.extend(only_in_logs(&repo, note)?);
        let mut seen = HashSet::new();
        parents.retain(|id| seen.insert(*id));
        let parents = parents.into_iter().map(|id| repo.find_commit(id));
        let parents: Vec<_> = parents.collect::<Result<_, _>>()?;
        let until = chrono::DateTime::<chrono::Local>::from(
            UNIX_EPOCH + Duration::from_millis(note.number) + KEPT_FOR,
        );
        let until = until.format("%-d %B");
        let words = format!("Kept by Lapce until {until}, Clean Up\n");
        let time = git2::Time::new((note.number / 1_000) as i64, 0);
        let lapce = Signature::new("Lapce", "lapce@localhost", &time)?;
        let tree = repo.find_tree(repo.treebuilder(None)?.write()?)?;
        let parents: Vec<_> = parents.iter().collect();
        let name = format!("{UNDO}{}", note.number);
        repo.commit(Some(&name), &lapce, &lapce, &words, &tree, &parents)?;
        Ok(())
    }

    /// Deletes one after the other. One that stays stops no other.
    pub(super) fn run(&self, note: &mut Note, what: &WhatCanGo, to_go: &[ToGo]) {
        for (n, shown) in to_go.iter().enumerate() {
            if note.pieces[n].step == Step::Ended {
                continue;
            }
            note.pieces[n].piece.how = How::IsGoing;
            note.changes += 1;
            self.outside.tell(&note.line());
            let how = self.delete(note, n, what, shown);
            self.has_ended(note, n, how);
        }
    }

    fn has_ended(&self, note: &mut Note, n: usize, how: How) {
        note.changes += 1;
        let noted = &mut note.pieces[n];
        noted.step = Step::Ended;
        noted.piece.how = how;
        self.looks_beside(noted);
        // What is on the disk says as much, to a start that finds the note as it was.
        match self.notes.write(note) {
            Ok(()) => self.tidy(&note.pieces[n], note.is_closed),
            Err(err) => tracing::error!("{err:?}"),
        }
        self.outside.tell(&note.line());
    }

    /// Writes down what waits beside its place, and gives whether that is another than was known. What
    /// was known of a disk stays while that is away.
    fn looks_beside(&self, noted: &mut Noted) -> bool {
        let Some(tree) = noted.tree.clone() else {
            return false;
        };
        if self.is_away(&tree) {
            // Of one that git had removed, what waits is only what it had left out.
            let cannot = matches!(noted.piece.how, How::CannotComeBack(_));
            let is_told = noted.piece.waits_in.is_some() || noted.is_removed;
            if !cannot || !noted.waits || is_told {
                return false;
            }
            noted.piece.waits_in = Some(tree.aside);
            return true;
        }
        let is_aside = noted.is_aside();
        let has_left_out = has_more(&tree.left_out);
        // It can have gone away as it was looked at.
        if self.is_away(&tree) {
            return false;
        }
        if has_left_out {
            // Some can be back, and one can have been moved out twice.
            let names = &mut noted.piece.left_out_names;
            names.sort();
            names.dedup();
            // Nobody finds a file by its name where that is no text.
            names.retain(|name| {
                name.contains(char::REPLACEMENT_CHARACTER)
                    || is_there(&tree.left_out.join(name))
            });
        }
        // What is left out of a worktree that waits as well is not for the trash.
        let left_out = (!is_aside && has_left_out).then_some(tree.left_out);
        let waits = has_left_out || is_aside;
        let waits_in = is_aside.then_some(tree.aside);
        let now = (waits, left_out, waits_in);
        let piece = &mut noted.piece;
        let is_other = (noted.waits, &piece.left_out, &piece.waits_in)
            != (now.0, &now.1, &now.2);
        (noted.waits, piece.left_out, piece.waits_in) = now;
        is_other
    }

    /// Takes away what Lapce has made for it, if nothing is in it and nothing goes by it any more.
    fn tidy(&self, noted: &Noted, is_closed: bool) {
        let (Some(tree), false) = (&noted.tree, noted.can_come_back_later()) else {
            return;
        };
        let can_be_undone = noted.piece.how == How::Gone && !is_closed;
        if !can_be_undone {
            self.unmark(tree, &[MOVES, MAKES]);
            tidy(tree);
            return;
        }
        // An undo that was killed goes on by the other mark, and by the folder from which it took
        // all that git had left out.
        self.unmark(tree, &[MOVES]);
        if !noted.has_left_out {
            tidy(tree);
        }
    }

    fn unmark(&self, tree: &Tree, names: &[&str]) {
        for name in names {
            if let Some(known) = self.marked(name, tree) {
                let _ = remove_file(&known.own.join(name));
            }
        }
    }

    fn step(&self, note: &mut Note, n: usize, step: Step) -> Result<()> {
        note.pieces[n].step = step;
        self.notes.write(note)
    }

    fn delete(
        &self,
        note: &mut Note,
        n: usize,
        what: &WhatCanGo,
        shown: &ToGo,
    ) -> How {
        match self.begin_one(note, n, what, shown) {
            Ok(()) => {}
            Err(why) => return How::Stays(why),
        }
        if note.pieces[n].tree.is_some()
            && let Err(why) = self.remove_worktree(note, n, what, shown)
        {
            return self.stays(&note.pieces[n], why);
        }
        self.remove_branch(note.number, &note.pieces[n])
    }

    /// Changes nothing of the worktree.
    fn begin_one(
        &self,
        note: &mut Note,
        n: usize,
        what: &WhatCanGo,
        shown: &ToGo,
    ) -> Result<(), Why> {
        if !self.is_as_shown(what, shown, None).map_err(failed)? {
            return Err(Why::ChangedSince);
        }
        self.outside.at(At::Looked);
        if let Some(tree) = &mut note.pieces[n].tree {
            let read = |name: &str| fs::read(tree.own.join(name)).ok();
            (tree.sparse, tree.config) =
                (read("info/sparse-checkout"), read("config.worktree"));
            tree.mode = mode_of(&tree.place);
            mark(&tree.own, MOVES, tree).map_err(failed)?;
            // Until a look at its disk says that nothing does.
            note.pieces[n].waits = true;
        }
        self.step(note, n, Step::Moves).map_err(failed)
    }

    /// Puts it back, and says that it stays only if all of it is there again.
    fn stays(&self, noted: &Noted, why: Why) -> How {
        let words = match self.go_back(noted) {
            Ok(()) if self.is_back(noted) => return How::Stays(why),
            Ok(()) => format!("{} is not there any more", short_of(&noted.branch)),
            Err(err) => git_message(&err),
        };
        How::CannotComeBack(match why {
            Why::Failed(first) if !words.contains(&first) => {
                format!("{words}\n{first}")
            }
            _ => words,
        })
    }

    /// Whether the branch is there, and its worktree by what git and the worktree itself say, with
    /// what git had left out.
    fn is_back(&self, noted: &Noted) -> bool {
        let has_branch = self.commit_of(&noted.branch);
        let has_branch = has_branch.is_ok_and(|commit| commit.is_some());
        has_branch
            && noted.tree.as_ref().is_none_or(|tree| {
                let ours = [MOVES, MAKES].iter().filter_map(|name| {
                    let known = self.marked(name, tree)?;
                    // One that was moved can have been switched. One that is made is as it was.
                    let is_on_it =
                        *name == MOVES || is_checked_out(&known.own, &noted.branch);
                    let is_at_it = is_same(&known.folder, &tree.place);
                    (is_on_it && is_at_it).then_some(known)
                });
                ours.into_iter().any(|of| is_linked(&tree.place, &of.own))
                    && !has_more(&tree.left_out)
            })
    }

    /// Whether what stands against it is nothing but what a person was shown. `tree` is for one that
    /// was moved.
    fn is_as_shown(
        &self,
        what: &WhatCanGo,
        shown: &ToGo,
        tree: Option<&Tree>,
    ) -> Result<bool> {
        let mut app = self.outside.app();
        if let Some(tree) = tree {
            let place = real(&tree.place);
            for paths in [&mut app.open, &mut app.not_saved, &mut app.messages] {
                for path in paths {
                    if let Some(rest) = below(&real(path), &place) {
                        *path = tree.aside.join(rest);
                    }
                }
            }
        }
        let of = &shown.can_go;
        let work = what.work.iter().filter(|work| work.id == of.id).cloned();
        let what = WhatCanGo {
            work: work.collect(),
            bases: what.bases.clone(),
            app,
        };
        let machine = self.outside.machine();
        let found = look(self.workspace, &what, self.at_github.clone(), &machine)?;
        let Some(now) = found.into_iter().next() else {
            return Ok(false);
        };
        let place = tree.map(|tree| &tree.aside).or(of.worktree.as_ref());
        let is_its = match (&now.worktree, place) {
            (Some(now), Some(place)) => is_same(now, place),
            (now, place) => now.is_none() && place.is_none(),
        };
        if now.commit != of.commit || !is_its {
            return Ok(false);
        }
        let folder = now.worktree.as_ref().filter(|folder| folder.exists());
        let walked =
            folder.and_then(|folder| walk(folder, self.outside.now(), &mut || true));
        Ok(is_no_more(shown, &now, walked.as_ref()))
    }

    fn remove_worktree(
        &self,
        note: &mut Note,
        n: usize,
        what: &WhatCanGo,
        shown: &ToGo,
    ) -> Result<(), Why> {
        let noted = &note.pieces[n];
        let tree = noted.tree.clone().expect("it has one");
        let beside = tree.beside();
        self.has_its_folder(&tree).map_err(failed)?;
        // It can be in a repository, which leaves it out by this.
        let made = make_private_folder(beside)
            .and_then(|()| fs::write(beside.join(".gitignore"), "*\n"));
        made.map_err(|err| failed(err.into()))?;
        self.outside.at(At::Moves);
        self.move_worktree(&tree.place, &tree.aside)
            .map_err(failed)?;
        self.outside.at(At::HasMoved);
        if !self.is_as_shown(what, shown, Some(&tree)).map_err(failed)? {
            return Err(Why::ChangedSince);
        }
        self.outside.at(At::LookedAgain);
        self.take_out(note, n, &tree, shown)?;
        self.outside.at(At::TookOut);
        note.pieces[n].is_removed = true;
        self.step(note, n, Step::IsRemoved).map_err(failed)?;
        self.outside.at(At::Removes);
        // git would delete what it leaves out, and commits that no branch has.
        self.take_out(note, n, &tree, shown)?;
        let noted = &note.pieces[n];
        let commit = self.commit_of(&noted.branch).map_err(failed)?;
        if commit.as_ref() != Some(&noted.commit)
            || !is_checked_out(&tree.own, &noted.branch)
        {
            return Err(Why::ChangedSince);
        }
        let removed = self.git_removes(&tree, &tree.aside);
        self.outside.at(At::HasRemoved);
        // git takes away its entry also where it could not delete all files.
        match (self.marked(MOVES, &tree).is_some(), is_there(&tree.aside)) {
            (false, false) => Ok(()),
            (false, true) => {
                note.pieces[n].piece.left_over = Some(tree.aside);
                Ok(())
            }
            (true, false) => self.git_removes(&tree, &tree.aside).map_err(failed),
            (true, true) => {
                let none = || anyhow!("git has not removed it");
                Err(failed(removed.err().unwrap_or_else(none)))
            }
        }
    }

    fn move_worktree(&self, from: &Path, to: &Path) -> Result<()> {
        self.git(&[
            "worktree",
            "move",
            text_from_path(from)?,
            text_from_path(to)?,
        ])
    }

    fn git_removes(&self, tree: &Tree, folder: &Path) -> Result<()> {
        remove_own(tree, folder, |folder| {
            let args = ["worktree", "remove", text_from_path(folder)?];
            self.git(&[folder::by_its_cases(folder), &args].concat())
        })
    }

    /// Moves what git leaves out from the worktree to its own folder, but for build folders.
    fn take_out(
        &self,
        note: &mut Note,
        n: usize,
        tree: &Tree,
        shown: &ToGo,
    ) -> Result<(), Why> {
        let names = shown.can_go.reasons.iter().find_map(|reason| match reason {
            Reason::LeftOut(names) => Some(&names[..]),
            _ => None,
        });
        let names = names.unwrap_or_default();
        loop {
            let at = folder::At {
                own: &tree.own,
                folder: &tree.aside,
            };
            let files = folder::files(at).map_err(failed)?;
            let is_new =
                |path: &PathBuf| !names.contains(&path.display().to_string());
            if files.not_committed > 0 || files.left_out.iter().any(is_new) {
                return Err(Why::ChangedSince);
            }
            if files.left_out.is_empty() && files.finders.is_empty() {
                return Ok(());
            }
            if !note.pieces[n].has_left_out {
                make_private_folder(&tree.left_out)
                    .map_err(|err| failed(err.into()))?;
                note.pieces[n].has_left_out = true;
            }
            let names = files.left_out.iter().map(|of| of.display().to_string());
            note.pieces[n].piece.left_out_names.extend(names);
            self.notes.write(note).map_err(failed)?;
            for path in files.left_out.into_iter().chain(files.finders) {
                let to = tree.left_out.join(&path);
                // One that has come by the same name since.
                if is_there(&to) && !is_finders(&to) {
                    return Err(Why::ChangedSince);
                }
                let moved = make_as_there(&tree.aside, &tree.left_out, &path)
                    .and_then(|()| rename(&tree.aside.join(&path), &to));
                moved.map_err(|err| failed(err.into()))?;
            }
        }
    }

    /// Whether the disk that it was on is not there now. The folder where that is mounted can be
    /// there without it, and a person can have deleted the folder while the disk is there.
    fn is_away(&self, tree: &Tree) -> bool {
        let Some(above) = &tree.above else {
            return !has_folder(tree);
        };
        if !self.outside.is_mounted(&above.disk) {
            return !is_there(tree.beside());
        }
        let folder = above.folder.symlink_metadata();
        let is_deleted = folder.is_err_and(|err| err.kind() == ErrorKind::NotFound);
        !has_folder(tree) && !is_deleted
    }

    /// git would make the folders above it, and on another disk.
    fn has_its_folder(&self, tree: &Tree) -> Result<()> {
        if !has_folder(tree) {
            let above = tree.place.parent().unwrap_or(&tree.place);
            bail!("{} is not there now", above.display());
        }
        if self.is_away(tree) {
            bail!(on_no_disk(tree));
        }
        Ok(())
    }

    /// The worktree of git that has this mark for `tree`.
    fn marked(&self, name: &str, tree: &Tree) -> Option<Known> {
        let its = |known: &Known| {
            let mark = fs::read(known.own.join(name));
            mark.is_ok_and(|mark| mark == tree.aside.as_os_str().as_encoded_bytes())
        };
        Known::all(&self.common).into_iter().find(its)
    }

    /// Whether the worktree that was moved is there still, there or at its place, and none of what
    /// git left of one that it deleted.
    fn is_moved(&self, noted: &Noted) -> bool {
        noted.tree.as_ref().is_some_and(|tree| {
            noted.is_aside()
                || self
                    .marked(MOVES, tree)
                    .is_some_and(|known| is_linked(&tree.place, &known.own))
        })
    }

    /// A git that writes. It goes on if Lapce ends, so that it is not killed halfway with it, and
    /// has the lock for its input: so nobody else works on the notes until it has ended too.
    fn done(&self, mut command: Command) -> Result<()> {
        outlive_lapce(&mut command);
        let output = command
            .stdin(self.lock.try_clone()?)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .start()?
            .wait_with_output()?;
        if !output.status.success() {
            let words = String::from_utf8_lossy(&output.stderr);
            bail!("{}", words.trim());
        }
        Ok(())
    }

    fn git(&self, args: &[&str]) -> Result<()> {
        let mut command = git_program();
        command.current_dir(&self.common).args(args);
        self.done(command)
    }

    /// One that writes into a worktree.
    fn git_at(&self, at: folder::At, args: &[&str]) -> Result<()> {
        let mut command = git_program();
        at.tell(&mut command);
        command.args(args);
        self.done(command)
    }

    /// Whether another worktree than `its` has it checked out, or comes back to it.
    fn is_in_use(&self, branch: &str, its: Option<&Path>) -> bool {
        let worktrees = Known::all(&self.common).into_iter().map(|of| of.own);
        let mut others = worktrees
            .chain([self.common.clone()])
            .filter(|own| its.is_none_or(|its| !is_same(own, its)));
        others.any(|own| {
            is_checked_out(&own, branch) || folder::goes_back(&own, branch).is_some()
        })
    }

    fn commit_of(&self, branch: &str) -> Result<Option<String>> {
        let repo = Repository::open(&self.common)?;
        let found = match repo.find_reference(branch) {
            Ok(found) => Some(found.peel_to_commit()?.id().to_string()),
            Err(err) if err.code() == git2::ErrorCode::NotFound => None,
            Err(err) => return Err(err.into()),
        };
        Ok(found)
    }

    /// Whether the commits of the branch are where they were found to be, and kept by Lapce too. By the
    /// history alone, so that a mistake in what is told of the branch loses none.
    fn is_somewhere_else(&self, number: u64, noted: &Noted) -> Result<bool> {
        let repo = Repository::open(&self.common)?;
        let tip = Oid::from_str(&noted.commit)?;
        let has = |last: Oid| {
            last == tip || repo.graph_descendant_of(last, tip).unwrap_or(false)
        };
        let kept = repo.refname_to_id(&format!("{UNDO}{number}"));
        if !kept.is_ok_and(has) {
            return Ok(false);
        }
        let at_github = noted.last_at_github.as_deref().map(Oid::from_str);
        Ok(noted.is_as_others
            || matches!(at_github, Some(Ok(last)) if has(last))
            || all_default_branches(&repo)?
                .iter()
                .any(|(name, _, last)| *name != noted.branch && has(*last)))
    }

    fn unname(&self, number: u64, noted: &Noted) -> Result<()> {
        if self.is_in_use(&noted.branch, None) {
            bail!(CHECKED_OUT);
        }
        if !self.is_somewhere_else(number, noted)? {
            bail!("Its commits are nowhere else any more");
        }
        let args = ["update-ref", "--no-deref", "-d"];
        let args = [&args[..], &[&noted.branch, &noted.commit]].concat();
        self.git(&args)
    }

    /// If it cannot be, its worktree is made again.
    fn remove_branch(&self, number: u64, noted: &Noted) -> How {
        self.outside.at(At::Unnames);
        let removed = self.unname(number, noted);
        self.outside.at(At::HasUnnamed);
        let is_gone = self.commit_of(&noted.branch);
        let is_gone = is_gone.is_ok_and(|commit| commit.is_none());
        let words = match removed {
            _ if is_gone => return How::Gone,
            Ok(()) => "git has not deleted the branch".to_string(),
            Err(err) => git_message(&err),
        };
        let made = match &noted.tree {
            Some(tree) => self.make_worktree(noted, tree),
            None => Ok(()),
        };
        match made {
            Ok(()) if self.is_back(noted) => How::Stays(Why::Failed(words)),
            Ok(()) => How::CannotComeBack(words),
            Err(err) => {
                How::CannotComeBack(format!("{}\n{words}", git_message(&err)))
            }
        }
    }

    /// Puts the worktree back that was moved, with all that was in it.
    fn go_back(&self, noted: &Noted) -> Result<()> {
        let Some(tree) = &noted.tree else {
            return Ok(());
        };
        self.move_back(noted, tree).map_err(|err| {
            let mut words = git_message(&err);
            let mut add = |what: &str, folder: &Path| {
                let folder = folder.display().to_string();
                let inside = format!("{folder}{MAIN_SEPARATOR}");
                let is_told =
                    |line: &str| line.ends_with(&folder) || line.contains(&inside);
                if !words.lines().any(is_told) {
                    words += &format!("\n{what} {folder}");
                }
            };
            if is_there(&tree.aside) {
                add("Its worktree is at", &tree.aside);
            }
            if has_more(&tree.left_out) {
                add("What git left out of it is at", &tree.left_out);
            }
            anyhow!(words)
        })
    }

    /// It goes by what is there, so that it can go on with one that was begun.
    fn move_back(&self, noted: &Noted, tree: &Tree) -> Result<()> {
        self.has_its_folder(tree)?;
        let known = self.marked(MOVES, tree);
        if !is_there(&tree.aside) {
            is_not_elsewhere(known.as_ref(), tree)?;
            let ours = known.filter(|known| is_linked(&tree.place, &known.own));
            let Some(known) = ours else {
                self.is_free(tree)?;
                bail!("{} is gone", tree.place.display());
            };
            self.tell_git(tree, &known.own)?;
            return put_all_back(noted, tree);
        }
        let own = match known.filter(|_| !is_there(&tree.anew().join(".git"))) {
            Some(known) => known.own,
            None => self.adopt(noted, tree)?,
        };
        link(&tree.aside, &own)?;
        if !own.join("index").exists() {
            self.read_index(&own, &tree.aside)?;
        }
        if noted.is_removed {
            self.write_missing_files(&own, &tree.aside)?;
        }
        // One that has a new file by its name stays beside, and the others are at their place.
        let is_all_back = put_all_back(noted, tree);
        self.is_free(tree)?;
        self.outside.at(At::GoesBack);
        rename(&tree.aside, &tree.place)?;
        self.outside.at(At::HasGoneBack);
        self.tell_git(tree, &own).or_else(|err| {
            // Where git takes it to be, so that it does not forget it.
            rename(&tree.place, &tree.aside)?;
            Err(err)
        })?;
        match is_all_back {
            Ok(()) => Ok(()),
            // The words tell of the place where it is now.
            Err(_) => put_all_back(noted, tree),
        }
    }

    /// Has git know that the worktree is at its place, if it does not yet.
    fn tell_git(&self, tree: &Tree, own: &Path) -> Result<()> {
        link(&tree.place, own)?;
        let is_known = || {
            Known::all(&self.common)
                .iter()
                .any(|of| is_same(&of.own, own) && is_same(&of.folder, &tree.place))
        };
        if is_known() {
            return Ok(());
        }
        let told = self.git(&["worktree", "repair", text_from_path(&tree.place)?]);
        if is_known() {
            return Ok(());
        }
        told?;
        bail!("git does not find {}", tree.place.display())
    }

    fn is_free(&self, tree: &Tree) -> Result<()> {
        if !is_there(&tree.place) {
            return Ok(());
        }
        let mut words = format!("{} is there again", tree.place.display());
        let waits = [
            ("Its worktree waits", &tree.aside, is_there(&tree.aside)),
            (
                "What git left out of it is",
                &tree.left_out,
                has_more(&tree.left_out),
            ),
        ];
        for (what, folder, does_wait) in waits {
            if does_wait {
                words += &format!("\n{what} in {}", folder.display());
            }
        }
        bail!(words)
    }

    /// git has forgotten the worktree that was moved. It gets a new entry, and no file is touched.
    fn adopt(&self, noted: &Noted, tree: &Tree) -> Result<PathBuf> {
        self.outside.at(At::Adopts);
        let anew = tree.anew();
        let own = match own_by(&anew) {
            Some(own) => own,
            None => self.add_worktree(noted, &anew)?,
        };
        self.check_out(noted, &own, &anew)?;
        set_up(&own, tree)?;
        mark(&own, MOVES, tree)?;
        self.outside.at(At::HasAdopted);
        rename(&anew.join(".git"), &tree.aside.join(".git"))?;
        self.outside.at(At::HasLinked);
        // It is empty now, and `tidy` tries again.
        let _ = remove_own(tree, &anew, remove_dir);
        Ok(own)
    }

    /// One without files. Nothing is checked out, so that no hook writes into it. It is on no branch
    /// yet, as git takes some names of a branch for something else.
    fn add_worktree(&self, noted: &Noted, folder: &Path) -> Result<PathBuf> {
        if self.is_in_use(&noted.branch, None) {
            bail!(CHECKED_OUT);
        }
        let place = text_from_path(folder)?;
        let args = ["worktree", "add", "-q", "--no-checkout", "--detach", "--"];
        self.git(&[&args[..], &[place, &noted.commit]].concat())?;
        own_by(folder).ok_or_else(|| anyhow!("git has not made {place}"))
    }

    /// Has it on its branch, and changes no file.
    fn check_out(&self, noted: &Noted, own: &Path, folder: &Path) -> Result<()> {
        if is_checked_out(own, &noted.branch) {
            return Ok(());
        }
        if self.is_in_use(&noted.branch, Some(own)) {
            bail!(CHECKED_OUT);
        }
        let at = folder::At { own, folder };
        self.git_at(at, &["symbolic-ref", "HEAD", &noted.branch])
    }

    /// Makes the worktree from its branch, with what git had left out. It goes on with one that was
    /// begun, and no file that is there is written over.
    fn make_worktree(&self, noted: &Noted, tree: &Tree) -> Result<()> {
        self.has_its_folder(tree)?;
        self.outside.at(At::MakesAgain);
        // One that was added, and not marked yet.
        let its = |known: &Known| {
            let head = fs::read_to_string(known.own.join("HEAD"));
            is_same(&known.folder, &tree.place)
                && (is_linked(&tree.place, &known.own) || !is_there(&tree.place))
                && (is_checked_out(&known.own, &noted.branch)
                    || head.is_ok_and(|head| head.trim_end() == noted.commit))
                && !known.is_locked()
                && !known.own.join("index").exists()
        };
        let begun = self
            .marked(MAKES, tree)
            .or_else(|| self.marked(MOVES, tree).filter(|of| !is_beside(of, tree)))
            .or_else(|| Known::all(&self.common).into_iter().find(its));
        is_not_elsewhere(begun.as_ref(), tree)?;
        let own = match begun {
            Some(known) => {
                if !is_linked(&tree.place, &known.own) {
                    self.is_free(tree)?;
                    fs::create_dir(&tree.place)?;
                    link(&tree.place, &known.own)?;
                }
                known.own
            }
            None => {
                self.is_free(tree)?;
                if let Some(known) = self.marked(MOVES, tree) {
                    self.git_removes(tree, &known.folder)?;
                }
                self.add_worktree(noted, &tree.place)?
            }
        };
        self.outside.at(At::HasAdded);
        set_mode(&tree.place, tree.mode)?;
        mark(&own, MAKES, tree)?;
        if !own.join("index").exists() {
            self.check_out(noted, &own, &tree.place)?;
            set_up(&own, tree)?;
            self.read_index(&own, &tree.place)?;
        } else if !is_checked_out(&own, &noted.branch) {
            bail!("{} is on another branch now", tree.place.display());
        }
        self.outside.at(At::HasIndex);
        self.write_missing_files(&own, &tree.place)?;
        self.outside.at(At::HasFiles);
        put_all_back(noted, tree)?;
        self.outside.at(At::IsMadeAgain);
        Ok(())
    }

    /// Gives a worktree without an index that of its commit, and writes no file.
    fn read_index(&self, own: &Path, folder: &Path) -> Result<()> {
        let at = folder::At { own, folder };
        self.git_at(at, &["read-tree", "HEAD"])?;
        // Marks what a sparse checkout leaves out, which the first does not.
        self.git_at(at, &["read-tree", "-m", "-u", "HEAD"])
    }

    /// Writes those from the index that are not there.
    fn write_missing_files(&self, own: &Path, folder: &Path) -> Result<()> {
        let at = folder::At { own, folder };
        // git ends with an error if one is there already.
        let written = self.git_at(at, &["checkout-index", "-a", "-q", "-u"]);
        if folder::has_missing_files(at)? {
            return Err(written
                .err()
                .unwrap_or_else(|| anyhow!("git has not written all files")));
        }
        Ok(())
    }
}

impl Cleaner<'_> {
    /// Makes all again that is gone.
    pub(super) fn undo(&self, number: u64) -> Result<CleanedUp> {
        let mut note = self.note(number)?;
        let is_back =
            |of: &Noted| matches!(of.piece.how, How::CameBack | How::Stays(_));
        if note.is_closed {
            // Whoever asked for it got no answer.
            let is_undone = note.pieces.iter().all(is_back)
                && note.pieces.iter().any(|of| of.piece.how == How::CameBack);
            if is_undone {
                return Ok(note.line());
            }
            bail!("There is nothing to undo any more");
        }
        self.settle(&mut note);
        for n in 0..note.pieces.len() {
            let noted = &note.pieces[n];
            if !matches!(noted.piece.how, How::Gone | How::CannotComeBack(_)) {
                continue;
            }
            let how = match self.make_again(noted) {
                Ok(()) if self.is_back(noted) => How::CameBack,
                Ok(()) => How::CannotComeBack("It is not there".to_string()),
                Err(err) => How::CannotComeBack(git_message(&err)),
            };
            self.has_ended(&mut note, n, how);
        }
        // The commits that only git's logs had led to are kept still, as those are gone.
        note.is_closed = note.pieces.iter().all(is_back);
        if note.is_closed {
            self.notes.write(&note)?;
        }
        Ok(note.line())
    }

    fn make_again(&self, noted: &Noted) -> Result<()> {
        let short = short_of(&noted.branch);
        if noted.tree.as_ref().is_some_and(|tree| self.is_away(tree)) {
            bail!(NO_DISK);
        }
        let is_moved = self.is_moved(noted);
        match self.commit_of(&noted.branch)? {
            None => {
                let none = "0".repeat(noted.commit.len());
                let args = ["update-ref", &noted.branch, &noted.commit, &none];
                self.git(&args)?;
            }
            // By an undo that did not end, or it was never deleted.
            Some(commit) if commit == noted.commit || is_moved => {}
            Some(_) => bail!("There is another branch {short} now"),
        }
        match &noted.tree {
            Some(_) if is_moved => self.go_back(noted),
            Some(tree) => self.make_worktree(noted, tree),
            None => Ok(()),
        }
    }

    fn forget(&self, number: u64) -> Result<()> {
        let repo = Repository::open(&self.common)?;
        match repo.find_reference(&format!("{UNDO}{number}")) {
            Ok(mut kept) => kept.delete()?,
            Err(err) if err.code() == git2::ErrorCode::NotFound => {}
            Err(err) => return Err(err.into()),
        }
        self.notes.remove(number)
    }

    /// What git had left out goes to the trash, and there is no undo from then on. The commits stay
    /// until their time is over.
    pub(super) fn close(&self, number: u64) -> Result<CleanedUp> {
        if self.notes.unread(number).is_some() {
            self.notes.put_away(number)?;
            return Ok(CleanedUp {
                number,
                changes: 0,
                pieces: Vec::new(),
                unread: None,
            });
        }
        let mut note = self.note(number)?;
        self.settle(&mut note);
        self.go_back_at_last(&mut note);
        for noted in &note.pieces {
            let Some(tree) = &noted.tree else {
                continue;
            };
            if noted.step != Step::Ended || noted.waits && self.is_away(tree) {
                bail!(on_no_disk(tree));
            }
            if noted.is_aside() {
                // No line would tell of it any more.
                match &noted.piece.how {
                    How::CannotComeBack(words) => bail!("{words}"),
                    _ => bail!("Its worktree waits in {}", tree.aside.display()),
                }
            }
        }
        for noted in &mut note.pieces {
            let Some(tree) = &noted.tree else {
                continue;
            };
            if let Some(left_out) = &noted.piece.left_out {
                match is_there(left_out) {
                    true => match remove_own(tree, left_out, |left_out| {
                        self.outside.trash(left_out)
                    }) {
                        Ok(()) => noted.piece.left_out = None,
                        Err(_) if self.is_away(tree) => bail!(on_no_disk(tree)),
                        Err(err) => {
                            tracing::error!("{}: {err:?}", left_out.display());
                        }
                    },
                    false if self.is_away(tree) => bail!(on_no_disk(tree)),
                    false => noted.piece.left_out = None,
                }
            } else if is_there(&tree.left_out) && !has_more(&tree.left_out) {
                let _ = remove_own(tree, &tree.left_out, |left_out| {
                    Ok(fs::remove_dir_all(left_out)?)
                });
            }
            self.unmark(tree, &[MOVES, MAKES]);
            tidy(tree);
        }
        note.is_closed = true;
        note.changes += 1;
        self.notes.write(&note)?;
        for noted in &note.pieces {
            if noted.piece.how == How::Gone
                && self.commit_of(&noted.branch)?.is_none()
                && let Err(err) = self.forget_config(short_of(&noted.branch))
            {
                tracing::error!("{}: {err:?}", noted.branch);
            }
        }
        Ok(note.line())
    }

    fn forget_config(&self, short: &str) -> Result<()> {
        let config = Repository::open(&self.common)?.config()?.snapshot()?;
        let section = format!("branch.{short}");
        let mut has_any = false;
        config.entries(None)?.for_each(|entry| {
            has_any |= entry.name().is_ok_and(|name| {
                let key = name.strip_prefix(&section);
                key.and_then(|key| key.strip_prefix('.'))
                    .is_some_and(|key| !key.contains('.'))
            });
        })?;
        if has_any {
            self.git(&["config", "--local", "--remove-section", &section])?;
        }
        Ok(())
    }

    fn note(&self, number: u64) -> Result<Note> {
        let all = self.notes.all();
        let note = all.into_iter().find(|note| note.number == number);
        if let Some(why) = self.notes.unread(number) {
            bail!("Its record can't be read: {why}");
        }
        note.ok_or_else(|| anyhow!("Nothing is known of it any more"))
    }

    /// Brings to an end what was not, and lets go of what has been kept for long enough. Gives the
    /// lines that a person has not closed.
    pub(super) fn start(&self) -> Vec<CleanedUp> {
        let mut open = Vec::new();
        for mut note in self.notes.all() {
            self.settle(&mut note);
            self.go_back_at_last(&mut note);
            for noted in &note.pieces {
                self.tidy(noted, note.is_closed);
            }
            let line = note.line();
            // One that no line tells of any more would be lost to the person.
            let waits = |of: &Noted| {
                let is_away =
                    of.tree.as_ref().is_some_and(|tree| self.is_away(tree));
                self.is_moved(of) || is_away && of.waits
            };
            let is_told = !note.is_closed && note.pieces.iter().any(waits);
            if !line.is_going_on() && !is_told && self.is_old(note.number) {
                let ended = self.close(note.number).and_then(|line| {
                    let is_all = line.pieces.iter().all(|of| of.left_out.is_none());
                    if is_all {
                        self.forget(note.number)
                    } else {
                        Ok(())
                    }
                });
                if let Err(err) = ended {
                    tracing::error!("{err:?}");
                }
            } else if !note.is_closed {
                open.push(line);
            }
        }
        let unread = self.notes.all_unread().into_iter();
        open.extend(unread.map(|(number, record, why)| CleanedUp {
            number,
            changes: 0,
            pieces: Vec::new(),
            unread: Some(Unread {
                why,
                record,
                commits: format!("{UNDO}{number}"),
                folders: self.folders_of(number),
            }),
        }));
        for number in self.notes.put_away_ones() {
            if self.is_old(number)
                && let Err(err) = self.forget(number)
            {
                tracing::error!("{err:?}");
            }
        }
        open
    }

    /// What could not at its time, as something was in the way. If that still is, the line says what it
    /// is by now.
    fn go_back_at_last(&self, note: &mut Note) {
        if note.is_closed {
            return;
        }
        let is_undone = note.pieces.iter().any(|of| of.piece.how == How::CameBack);
        for n in 0..note.pieces.len() {
            let noted = &note.pieces[n];
            let How::CannotComeBack(before) = &noted.piece.how else {
                continue;
            };
            let is_away = noted.tree.as_ref().is_some_and(|tree| self.is_away(tree));
            let how = match self.is_moved(noted) {
                _ if is_away && noted.waits => How::CannotComeBack(NO_DISK.into()),
                // Its disk is there again, and only an undo makes it.
                false if before == NO_DISK && !is_away => {
                    match self.commit_of(&noted.branch) {
                        Ok(None) => How::Gone,
                        _ => How::CannotComeBack(IS_REMOVED.into()),
                    }
                }
                false => continue,
                true => match self.go_back(noted) {
                    Ok(()) if !self.is_back(noted) => continue,
                    Ok(()) if is_undone => How::CameBack,
                    Ok(()) => How::Stays(Why::IsBack),
                    Err(err) => {
                        let words = git_message(&err);
                        // What had failed first can stand under it.
                        if before.starts_with(&words) {
                            continue;
                        }
                        How::CannotComeBack(words)
                    }
                },
            };
            if noted.piece.how != how {
                self.has_ended(note, n, how);
            }
        }
    }

    fn is_old(&self, number: u64) -> bool {
        let made = UNIX_EPOCH + Duration::from_millis(number);
        let age = self.outside.now().duration_since(made);
        age.is_ok_and(|age| age > KEPT_FOR)
    }

    fn folders_of(&self, number: u64) -> Vec<PathBuf> {
        let folders = self.notes.folders(number).into_iter();
        folders.filter(|folder| is_there(folder)).collect()
    }

    /// Goes by what is there, and not by how far the note says it came.
    fn settle(&self, note: &mut Note) {
        let mut is_other = false;
        for n in 0..note.pieces.len() {
            let noted = &mut note.pieces[n];
            let how = match noted.step {
                Step::Ended => {
                    is_other |= self.looks_beside(noted);
                    continue;
                }
                Step::Waits => Some(How::Stays(Why::Ended)),
                Step::Moves | Step::IsRemoved => {
                    noted.piece.how = How::IsGoing;
                    self.settle_one(note, n)
                }
            };
            if let Some(how) = how {
                self.has_ended(note, n, how);
            }
        }
        if is_other {
            note.changes += 1;
            if let Err(err) = self.notes.write(note) {
                tracing::error!("{err:?}");
            }
        }
    }

    /// None if its disk is not there now.
    fn settle_one(&self, note: &mut Note, n: usize) -> Option<How> {
        let noted = &note.pieces[n];
        if let Some(tree) = &noted.tree {
            if self.is_away(tree) {
                return None;
            }
            let known = self.marked(MOVES, tree);
            let is_aside = is_there(&tree.aside);
            let is_at_its_place = known
                .as_ref()
                .is_some_and(|known| is_linked(&tree.place, &known.own));
            let is_whole = is_at_its_place || is_aside && known.is_some();
            if noted.step == Step::Moves || is_whole {
                return Some(self.stays(noted, Why::Ended));
            }
            if known.is_some()
                && let Err(err) = self.git_removes(tree, &tree.aside)
            {
                tracing::error!("{err:?}");
            }
            if is_aside {
                let aside = tree.aside.clone();
                note.pieces[n].piece.left_over = Some(aside);
            }
        }
        Some(self.remove_branch(note.number, &note.pieces[n]))
    }
}

fn remove_dir(folder: &Path) -> Result<()> {
    Ok(patiently(|| fs::remove_dir(folder))?)
}

fn remove_file(file: &Path) -> Result<()> {
    Ok(patiently(|| fs::remove_file(file))?)
}

/// The only way by which Lapce deletes, itself or by git: nothing but what is in the folder that it
/// has made beside the worktree. So a worktree that a person has is never deleted, whatever marks it.
fn remove_own(
    tree: &Tree,
    path: &Path,
    by: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    let beside = tree.beside();
    let (above, name) = (beside.parent(), beside.file_name());
    let is_own = |parent: &Path, above: &Path, name: &OsStr| {
        let is_of_lapce = name.to_string_lossy().starts_with(".lapce-");
        // A link in it can lead to another folder.
        is_of_lapce
            && !path.components().any(|part| part == Component::ParentDir)
            && (path == beside || real(parent).starts_with(real(above).join(name)))
    };
    match (path.parent(), above, name, path.file_name()) {
        (Some(parent), Some(above), Some(name), Some(_))
            if is_own(parent, above, name) =>
        {
            by(path)
        }
        _ => bail!("{} is not for Lapce to delete", path.display()),
    }
}

/// The folder of git, which all worktrees of a clone share.
pub(super) fn common_of(workspace: &Path) -> Result<PathBuf> {
    let repo = WorkspaceRepository::open(workspace)?.repo;
    Ok(canonical(repo.commondir())?)
}

fn failed(err: anyhow::Error) -> Why {
    Why::Failed(git_message(&err))
}

/// Whether nothing stands against it that a person was not shown.
fn is_no_more(shown: &ToGo, now: &CanGo, walked: Option<&Walked>) -> bool {
    let known = shown.can_go.against(shown.walked.as_ref());
    let is_known = |reason: &Reason| match reason {
        Reason::LeftOut(names) => known.iter().any(|known| match known {
            Reason::LeftOut(known) => names.iter().all(|name| known.contains(name)),
            _ => false,
        }),
        reason => known.contains(&reason),
    };
    now.tick(walked).is_some_and(|tick| tick != Tick::Never)
        && now.against(walked).into_iter().all(is_known)
}

/// The commits that only the logs of these branches and of their worktrees lead to, without those
/// that others of them have.
fn only_in_logs(repo: &Repository, note: &Note) -> Result<Vec<Oid>> {
    let common = repo.commondir();
    let mut found = HashSet::new();
    for noted in note.at_work() {
        found.extend(ids_in(&common.join("logs").join(&noted.branch)));
        if let Some(tree) = &noted.tree {
            // git deletes all of it with the worktree: its logs, and names that it alone has.
            for name in ["logs", "refs", "ORIG_HEAD", "HEAD"] {
                let files = walkdir::WalkDir::new(tree.own.join(name));
                for file in files.into_iter().flatten() {
                    found.extend(ids_in(file.path()));
                }
            }
        }
    }
    let mut walk = repo.revwalk()?;
    for id in found.iter().filter(|id| repo.find_commit(**id).is_ok()) {
        walk.push(*id)?;
    }
    for noted in note.at_work() {
        walk.hide(Oid::from_str(&noted.commit)?)?;
    }
    for name in repo.references()? {
        let name = name?;
        let is_kept = !name.name_bytes().starts_with(b"refs/lapce/");
        if is_kept && let Ok(commit) = name.peel_to_commit() {
            walk.hide(commit.id())?;
        }
    }
    let only: Vec<_> = walk.collect::<Result<_, _>>()?;
    let mut last: HashSet<_> = only.iter().copied().collect();
    for id in &only {
        for parent in repo.find_commit(*id)?.parent_ids() {
            last.remove(&parent);
        }
    }
    Ok(only.into_iter().filter(|id| last.contains(id)).collect())
}

/// Every word of a file that can be the id of a commit.
fn ids_in(file: &Path) -> Vec<Oid> {
    let text = fs::read(file).unwrap_or_default();
    let words = text.split(|byte| byte.is_ascii_whitespace());
    let ids = words.filter(|word| word.len() == 40);
    ids.filter_map(|word| Oid::from_str(str::from_utf8(word).ok()?).ok())
        .collect()
}

fn mark(own: &Path, name: &str, tree: &Tree) -> Result<()> {
    Ok(fs::write(
        own.join(name),
        tree.aside.as_os_str().as_encoded_bytes(),
    )?)
}

/// The settings that the worktree had by itself.
fn set_up(own: &Path, tree: &Tree) -> Result<()> {
    if let Some(sparse) = &tree.sparse {
        fs::create_dir_all(own.join("info"))?;
        fs::write(own.join("info/sparse-checkout"), sparse)?;
    }
    if let Some(config) = &tree.config {
        fs::write(own.join("config.worktree"), config)?;
    }
    Ok(())
}

const NO_DISK: &str = "its disk is not there";
const IS_REMOVED: &str = "its worktree is deleted already";

fn on_no_disk(tree: &Tree) -> String {
    format!(
        "{} is on a disk that is not there now",
        tree.place.display()
    )
}

/// Whether git looks for it where Lapce has moved it to.
fn is_beside(known: &Known, tree: &Tree) -> bool {
    real(&known.folder).starts_with(real(tree.beside()))
}

/// A person can have moved it, and it is theirs then.
fn is_not_elsewhere(known: Option<&Known>, tree: &Tree) -> Result<()> {
    if let Some(known) = known
        && !is_beside(known, tree)
        && !is_same(&known.folder, &tree.place)
    {
        bail!("Its worktree is at {} now", known.folder.display());
    }
    Ok(())
}

/// Makes the folders above `path` in `to`, for whom they are in `from`.
fn make_as_there(from: &Path, to: &Path, path: &Path) -> std::io::Result<()> {
    let above = path.parent().unwrap_or(Path::new(""));
    let mut made = PathBuf::new();
    for name in above.components() {
        made.push(name);
        if !to.join(&made).is_dir() {
            fs::create_dir(to.join(&made))?;
            set_mode(&to.join(&made), mode_of(&from.join(&made)))?;
        }
    }
    Ok(())
}

/// The folder where it waited stays, until the note says that all is back: by that it is known from
/// one that a person has deleted.
fn put_all_back(noted: &Noted, tree: &Tree) -> Result<()> {
    if noted.has_left_out && !is_there(&tree.left_out) {
        bail!(
            "What git had left out is not at {} any more",
            tree.left_out.display()
        );
    }
    let to = match noted.is_aside() {
        true => &tree.aside,
        false => &tree.place,
    };
    put_back(tree, &tree.left_out, to)
}

/// Moves all that is in `from` into `to`, and nothing over what is there.
fn put_back(tree: &Tree, from: &Path, to: &Path) -> Result<()> {
    let Ok(entries) = fs::read_dir(from) else {
        return Ok(());
    };
    let mut stays = None;
    for entry in entries {
        let entry = entry?;
        let (own, place) = (entry.path(), to.join(entry.file_name()));
        let is_folder = |path: &Path| {
            path.symlink_metadata()
                .is_ok_and(|of| of.file_type().is_dir())
        };
        let put = match is_there(&place) {
            false => rename(&own, &place).map_err(anyhow::Error::from),
            true if is_folder(&own) && is_folder(&place) => {
                let mode = mode_of(&own);
                put_back(tree, &own, &place).and_then(|()| {
                    set_mode(&place, mode)?;
                    remove_own(tree, &own, remove_dir)
                })
            }
            true if is_finders(&own) && is_finders(&place) => {
                remove_own(tree, &own, remove_file)
            }
            true => Err(anyhow!(
                "{} is there again\nWhat was there is at {}",
                place.display(),
                own.display()
            )),
        };
        if let Err(err) = put {
            stays.get_or_insert(err);
        }
    }
    match stays {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

/// Whether there is anything in it but what Finder writes.
fn has_more(folder: &Path) -> bool {
    let mut all = walkdir::WalkDir::new(folder).into_iter();
    is_there(folder)
        && all.any(|entry| match entry {
            Ok(entry) => !entry.file_type().is_dir() && !is_finders(entry.path()),
            Err(_) => true,
        })
}

/// Takes away what Lapce has made beside a worktree, if nothing is in it any more.
fn tidy(tree: &Tree) {
    let remove = |folder: &Path| {
        // Not if there is anything in it.
        let _ = remove_own(tree, folder, remove_dir);
    };
    let (beside, anew) = (tree.beside(), tree.anew());
    remove(&tree.left_out);
    remove(&anew);
    if let Some(above) = anew.parent() {
        remove(above);
    }
    let is_own = |path: &PathBuf| {
        path.file_name() == Some(".gitignore".as_ref()) || is_finders(path)
    };
    let entries = fs::read_dir(beside).into_iter().flatten().flatten();
    let all: Vec<_> = entries.map(|entry| entry.path()).collect();
    if all.iter().all(is_own) {
        for path in all {
            let _ = remove_own(tree, &path, remove_file);
        }
        remove(beside);
    }
}

/// Whether work is deleted just now that has `folder` for its worktree, or for where that is
/// meanwhile, or that has it in there.
pub(crate) fn is_being_cleaned_up(data: &Path, folder: &Path) -> bool {
    let folder = real(folder);
    let is_in = |tree: &Tree| {
        [&tree.place, &tree.aside]
            .into_iter()
            .any(|of| below(&folder, &real(of)).is_some())
    };
    Notes::everywhere(data).iter().any(|note| {
        note.pieces.iter().any(|noted| {
            noted.step != Step::Ended && noted.tree.as_ref().is_some_and(is_in)
        })
    })
}

#[cfg(test)]
mod tests {
    use std::{
        cell::{Cell, RefCell},
        collections::{BTreeMap, HashSet},
        fs,
        panic::{AssertUnwindSafe, catch_unwind, panic_any},
        path::{Path, PathBuf},
        process::{Command, Stdio},
        rc::Rc,
        sync::atomic::{AtomicUsize, Ordering},
        thread,
        time::{Duration, Instant, SystemTime},
    };

    use anyhow::{Result, bail};
    use lapce_core::process::Start;
    use lapce_rpc::{
        clean_up::{
            AppHas, CleanedUp, DoneWork, How, ItsPullRequest, Tick, ToGo, WhatCanGo,
            Why,
        },
        github::PullRequestState,
    };

    use super::{
        At, Cleaner, Outside, is_being_cleaned_up, patiently, remove_own, rename,
    };
    use crate::{
        clean_up::{
            Machine, look,
            programs::Programs,
            tests::{Setup, id, tag},
            walk::walk,
        },
        dispatch::git_without_upkeep,
        github::Bases,
        new_worktree::real,
        piece_of_work::tests::contents,
    };

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    const EACH: [At; 16] = [
        At::Noted,
        At::Kept,
        At::Looked,
        At::Moves,
        At::HasMoved,
        At::LookedAgain,
        At::TookOut,
        At::Removes,
        At::HasRemoved,
        At::Unnames,
        At::HasUnnamed,
        At::MakesAgain,
        At::HasAdded,
        At::HasIndex,
        At::HasFiles,
        At::IsMadeAgain,
    ];

    /// Those of [`EACH`] that an undo comes by.
    const OF_UNDO: usize = 11;

    struct Killed;

    type Does = Box<dyn Fn(&Rig)>;

    /// The machine, with what a test does to it at one step.
    struct Rig {
        root: PathBuf,
        app: RefCell<AppHas>,
        machine: RefCell<Machine>,
        now: RefCell<SystemTime>,
        does: RefCell<Option<(At, Does)>>,
        has_trash: RefCell<bool>,
        told: RefCell<Vec<CleanedUp>>,
        /// Where a disk is mounted while that is there. None is known of all else.
        disk: Option<PathBuf>,
        is_off: Cell<bool>,
        /// Whether that disk goes away as something is moved to the trash.
        goes_at_trash: Cell<bool>,
    }

    impl Outside for Rig {
        fn app(&self) -> AppHas {
            self.app.borrow().clone()
        }

        fn machine(&self) -> Machine {
            self.machine.borrow().clone()
        }

        fn now(&self) -> SystemTime {
            *self.now.borrow()
        }

        fn trash(&self, folder: &Path) -> Result<()> {
            if self.goes_at_trash.get() {
                fs::rename(self.beside("disk"), self.beside("away"))?;
            }
            if !*self.has_trash.borrow() || self.goes_at_trash.get() {
                bail!("There is no trash");
            }
            let trash = self.beside("trash");
            fs::create_dir_all(&trash)?;
            Ok(fs::rename(folder, trash.join(folder.file_name().unwrap()))?)
        }

        fn tell(&self, line: &CleanedUp) {
            self.told.borrow_mut().push(line.clone());
        }

        fn disk_of(&self, folder: &Path) -> Option<PathBuf> {
            self.disk
                .clone()
                .filter(|disk| real(folder).starts_with(disk))
        }

        fn is_mounted(&self, disk: &Path) -> bool {
            let is_it = self.disk.as_deref() == Some(disk) && disk.exists();
            is_it && !self.is_off.get()
        }

        fn at(&self, at: At) {
            let its = self.does.borrow().as_ref().is_some_and(|(of, _)| *of == at);
            if its {
                let does = self.does.borrow_mut().take();
                does.unwrap().1(self);
            }
        }
    }

    impl Rig {
        fn at_root(root: PathBuf) -> Self {
            let app = AppHas {
                has_trash: true,
                ..AppHas::default()
            };
            Self {
                root,
                app: RefCell::new(app),
                machine: RefCell::new(Machine {
                    programs: Programs::default(),
                    disks: Vec::new(),
                }),
                now: RefCell::new(SystemTime::now() + DAY * 2),
                does: RefCell::new(None),
                has_trash: RefCell::new(true),
                told: RefCell::new(Vec::new()),
                disk: None,
                is_off: Cell::new(false),
                goes_at_trash: Cell::new(false),
            }
        }

        fn git(&self, args: &[&str]) {
            let mut git = git_without_upkeep();
            // As each other git of the tests, or one ends lines otherwise than the next.
            git.env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "none")
                .current_dir(&self.root)
                .args(args);
            let done = git.start_for_output().unwrap();
            assert!(done.status.success(), "{args:?}: {done:?}");
        }

        fn beside(&self, name: &str) -> PathBuf {
            self.root.with_file_name(name)
        }

        fn data(&self) -> PathBuf {
            self.beside("data")
        }

        /// The one folder of Lapce beside the worktrees.
        fn moved(&self) -> Option<PathBuf> {
            let all = fs::read_dir(self.root.parent().unwrap()).unwrap();
            let mut all = all.map(|entry| entry.unwrap()).filter(|entry| {
                entry.file_name().to_string_lossy().starts_with(".lapce-")
            });
            let one = all.next().map(|entry| entry.path());
            assert!(all.next().is_none());
            one
        }

        fn at(&self, at: At, does: impl Fn(&Rig) + 'static) {
            *self.does.borrow_mut() = Some((at, Box::new(does)));
        }

        fn kill_at(&self, at: At) {
            self.at(at, |_| panic_any(Killed));
        }
    }

    fn shown_of(rig: &Rig, of: &WhatCanGo) -> Vec<ToGo> {
        let (machine, now) = (rig.machine(), rig.now());
        let found = look(&rig.root, of, Bases::default(), &machine).unwrap();
        let shown = found.into_iter().map(|can_go| {
            let folder = can_go.worktree.as_ref();
            let walked =
                folder.map(|folder| walk(folder, now, &mut || true).unwrap());
            ToGo { can_go, walked }
        });
        shown.collect()
    }

    struct Test {
        setup: Setup,
        rig: Rig,
    }

    impl From<Setup> for Test {
        fn from(setup: Setup) -> Self {
            let rig = Rig::at_root(setup.repo.root.clone());
            Self { setup, rig }
        }
    }

    impl Test {
        fn cleaner(&self) -> Cleaner<'_> {
            let root = &self.setup.repo.root;
            let data = self.rig.data();
            let cleaner = Cleaner::new(root, &data, Bases::default(), &self.rig);
            cleaner.unwrap().expect("nobody else is at it")
        }

        /// Those that a person could tick, as they are shown.
        fn shown(&mut self, branches: &[&str]) -> Vec<ToGo> {
            self.shown_as(branches, |_| None)
        }

        fn shown_as(
            &mut self,
            branches: &[&str],
            pull_request: impl Fn(&str) -> Option<ItsPullRequest>,
        ) -> Vec<ToGo> {
            let done = |branch: &&str| DoneWork {
                id: id(branch),
                pull_request: pull_request(branch),
            };
            self.setup.of.work = branches.iter().map(done).collect();
            let shown = shown_of(&self.rig, &self.setup.of);
            assert_eq!(shown.len(), branches.len());
            shown
        }

        /// None if it was killed.
        fn delete_shown(&self, shown: &[ToGo]) -> Option<CleanedUp> {
            let deletes = || {
                let cleaner = self.cleaner();
                let mut note = cleaner.begin(&self.setup.of, shown).unwrap();
                cleaner.run(&mut note, &self.setup.of, shown);
                note.line()
            };
            match catch_unwind(AssertUnwindSafe(deletes)) {
                Ok(line) => Some(line),
                Err(why) if why.is::<Killed>() => None,
                Err(why) => std::panic::resume_unwind(why),
            }
        }

        fn delete(&mut self, branches: &[&str]) -> CleanedUp {
            let shown = self.shown(branches);
            self.delete_shown(&shown).expect("it was not killed")
        }

        fn start(&self) -> Vec<CleanedUp> {
            self.cleaner().start()
        }

        fn undo(&self, line: &CleanedUp) -> CleanedUp {
            self.cleaner().undo(line.number).unwrap()
        }

        #[track_caller]
        fn git(&mut self, words: &str) -> String {
            let root = self.setup.repo.root.clone();
            let (is_ok, told) = self.setup.repo.run(&root, words);
            if !is_ok {
                let place = self.setup.beside("in");
                let is = ["status --porcelain=v2", "diff --stat"]
                    .map(|words| self.setup.repo.run(&place, words).1);
                panic!("git {words}: {told}\nat {}: {is:?}", place.display());
            }
            told
        }

        /// All but what git writes for itself and Lapce for the notes.
        fn files(&self) -> BTreeMap<PathBuf, Vec<u8>> {
            let above = self.setup.repo.root.parent().unwrap();
            let all = walkdir::WalkDir::new(above).into_iter();
            let all = all.filter_entry(|entry| {
                let name = entry.file_name();
                name != ".git" && name != "data" && name != "target"
            });
            all.map(|entry| entry.unwrap())
                .filter(|entry| !entry.file_type().is_dir())
                .map(|entry| {
                    let name = entry.path().strip_prefix(above).unwrap();
                    let text = match fs::read_link(entry.path()) {
                        Ok(to) => to.display().to_string().into_bytes(),
                        Err(_) => fs::read(entry.path()).unwrap(),
                    };
                    (name.to_path_buf(), text)
                })
                .collect()
        }

        /// Only a line that is open can tell of what is in a folder of Lapce.
        #[track_caller]
        fn nothing_waits_untold(&self, about: &str) {
            let open = self.start();
            let is_of_lapce = |name: &PathBuf| {
                let names = name.iter().map(|of| of.to_string_lossy());
                names.into_iter().any(|of| of.starts_with(".lapce-"))
            };
            let files = self.files().into_keys();
            let waits: Vec<_> = files
                .filter(is_of_lapce)
                .filter(|name| !name.ends_with(".gitignore"))
                .collect();
            assert!(waits.is_empty() || !open.is_empty(), "{about}: {waits:?}");
        }

        fn all_refs(&mut self) -> String {
            self.git("for-each-ref --format=%(refname)=%(objectname)")
        }

        /// Without that of Lapce.
        fn refs(&mut self) -> String {
            let all = self.all_refs();
            let own = all.lines().filter(|of| !of.starts_with("refs/lapce/"));
            own.collect::<Vec<_>>().join("\n")
        }

        /// All that a name or a log leads to.
        fn commits(&mut self, args: &str) -> HashSet<String> {
            let all = self.git(&format!("rev-list {args}"));
            all.lines().map(str::to_string).collect()
        }
    }

    fn hows(line: &CleanedUp) -> Vec<&How> {
        line.pieces.iter().map(|piece| &piece.how).collect()
    }

    /// "in" is merged and has a worktree with what git leaves out, a build folder and a commit that
    /// was taken back. "bare" is merged and has none.
    fn two() -> Test {
        let mut setup = Setup::new();
        setup.merged("bare");
        setup.repo.git("worktree remove ../bare");
        let folder = setup.merged("in");
        fs::write(folder.join("lost.txt"), "lost\n").unwrap();
        setup.repo.git_in(&folder, "add -A");
        setup.repo.git_in(&folder, "commit -q -m lost");
        setup.repo.git_in(&folder, "reset -q --hard HEAD~1");
        fs::write(folder.join(".env"), "KEY=1\n").unwrap();
        for name in ["a/kept/b", "target/debug"] {
            fs::create_dir_all(folder.join(name)).unwrap();
        }
        fs::write(folder.join("a/kept/b/c"), "kept\n").unwrap();
        fs::write(folder.join("target/debug/x"), "built\n").unwrap();
        tag(&folder.join("target"));
        setup.repo.git("config branch.in.remote origin");
        setup.repo.git("config branch.in.x.remote origin");
        Test::from(setup)
    }

    #[test]
    fn what_goes_can_come_back() {
        let mut test = two();
        let (files, refs) = (test.files(), test.refs());
        let commits = test.commits("--all --reflog");
        let line = test.delete(&["in", "bare"]);
        assert_eq!(hows(&line), [&How::Gone, &How::Gone]);
        let folder = test.setup.beside("in");
        assert!(!folder.exists());
        assert!(!test.setup.repo.root.join(".git/worktrees/in").exists());
        let branches = test.git("branch --format=%(refname:short)");
        assert_eq!(branches.trim(), "main");
        // What only git's logs had is kept by a name too.
        let name = format!("refs/lapce/undo/{}", line.number);
        assert!(commits.is_subset(&test.commits("--all")));
        let about = test.git(&format!("log -1 --format=%an:%s {name}"));
        assert!(about.starts_with("Lapce:Kept by Lapce until "), "{about}");

        let beside = test.rig.moved().unwrap();
        let left_out = beside.join("1-in");
        let told = line.pieces[0].left_out.as_ref().unwrap();
        assert_eq!(real(told), real(&left_out));
        let mut names = line.pieces[0].left_out_names.clone();
        names.sort();
        let kept = Path::new("a").join("kept").display().to_string();
        assert_eq!(names[..], [".env".to_string(), kept], "{names:?}");
        assert_eq!(line.pieces[0].left_over, None);
        assert!(line.pieces[0].size > 0);
        let told = test.rig.told.borrow();
        assert!(
            told.iter()
                .map(|line| line.changes)
                .is_sorted_by(|a, b| a < b)
        );
        assert_eq!(told.last(), Some(&line));
        drop(told);
        assert_eq!(
            fs::read_to_string(left_out.join(".env")).unwrap(),
            "KEY=1\n"
        );
        let kept = left_out.join("a/kept/b/c");
        assert_eq!(fs::read_to_string(kept).unwrap(), "kept\n");
        assert!(!left_out.join("target").exists());
        // A start goes on telling of it, and deletes nothing.
        let before = contents(&beside);
        assert_eq!(test.start(), std::slice::from_ref(&line));
        assert_eq!(contents(&beside), before);

        let line = test.undo(&line);
        assert_eq!(hows(&line), [&How::CameBack, &How::CameBack]);
        assert_eq!(line.pieces[0].left_out, None);
        assert_eq!(test.files(), files);
        assert_eq!(test.refs(), refs);
        // The logs of both are gone.
        assert!(commits.is_subset(&test.commits("--all")));
        let status = test.setup.repo.git_in(&folder, "status --porcelain -b");
        assert!(status.starts_with("## in") && status.lines().count() == 1);
        assert_eq!(test.rig.moved(), None);
        assert_eq!(test.start(), []);
        // Who has not heard of it asks again.
        assert_eq!(test.undo(&line), line);
        test.cleaner().close(line.number).unwrap();
        // It can go again.
        let line = test.delete(&["in"]);
        assert_eq!(hows(&line), [&How::Gone]);
    }

    #[test]
    fn what_git_left_out_goes_to_the_trash_with_the_line() {
        let mut test = two();
        let line = test.delete(&["in"]);
        *test.rig.has_trash.borrow_mut() = false;
        let closed = test.cleaner().close(line.number).unwrap();
        let left_out = closed.pieces[0].left_out.clone().unwrap();
        assert!(left_out.join(".env").exists());
        assert_eq!(test.start(), []);
        *test.rig.has_trash.borrow_mut() = true;
        let closed = test.cleaner().close(line.number).unwrap();
        assert_eq!(closed.pieces[0].left_out, None);
        assert!(test.rig.beside("trash/1-in/.env").exists());
        assert_eq!(test.rig.moved(), None);
        let config = test.git("config --local --get-regexp ^branch");
        assert_eq!(config.trim(), "branch.in.x.remote origin");
        // The commits stay for as long as git keeps its logs.
        let name = format!("refs/lapce/undo/{}", line.number);
        *test.rig.now.borrow_mut() += DAY * 29;
        test.start();
        assert!(test.all_refs().contains(&name));
        *test.rig.now.borrow_mut() += DAY * 2;
        test.start();
        assert!(!test.all_refs().contains("refs/lapce"));
        assert!(test.cleaner().undo(line.number).is_err());
    }

    #[test]
    fn a_line_that_nobody_closes_ends_after_thirty_days() {
        let mut test = two();
        test.delete(&["in"]);
        *test.rig.now.borrow_mut() += DAY * 31;
        assert_eq!(test.start(), []);
        assert!(test.rig.beside("trash/1-in/.env").exists());
        assert!(!test.all_refs().contains("refs/lapce"));
        assert_eq!(test.rig.moved(), None);
    }

    /// Each at the steps before which it has to be seen.
    #[test]
    fn what_changes_meanwhile_stays_as_it_is() {
        let write = |name: &'static str| {
            move |folder: &Path| fs::write(folder.join(name), "new\n").unwrap()
        };
        type Changes = Rc<dyn Fn(&Rig, &Path)>;
        let all: Vec<(&str, &[At], Changes)> = vec![
            (
                "a file",
                &[At::Kept, At::HasMoved, At::LookedAgain, At::TookOut],
                Rc::new(move |_, folder| write("new.txt")(folder)),
            ),
            (
                "a changed file",
                &[At::Kept, At::HasMoved, At::LookedAgain, At::TookOut],
                Rc::new(move |_, folder| write("config.toml")(folder)),
            ),
            (
                "one that git leaves out",
                &[At::Kept, At::HasMoved, At::LookedAgain],
                Rc::new(move |_, folder| write("kept")(folder)),
            ),
            (
                "a text",
                &[At::Kept, At::HasMoved],
                Rc::new(|rig, _| {
                    let file = rig.beside("in").join("config.toml");
                    rig.app.borrow_mut().not_saved.push(file);
                }),
            ),
            (
                "a window tab",
                &[At::Kept, At::HasMoved],
                Rc::new(|rig, _| {
                    let folder = rig.beside("in");
                    rig.app.borrow_mut().open.push(folder);
                }),
            ),
            (
                "a program",
                &[At::Kept, At::HasMoved],
                Rc::new(|rig, folder| {
                    let folder = folder.canonicalize().unwrap();
                    #[cfg(unix)]
                    rig.machine.borrow_mut().programs.run(&folder, "cargo");
                    #[cfg(not(unix))]
                    let _ = (rig, folder);
                }),
            ),
            (
                "a repository",
                &[At::Kept, At::HasMoved],
                Rc::new(|_, folder| {
                    fs::create_dir(folder.join("target/.git")).unwrap();
                }),
            ),
        ];
        for (what, steps, changes) in all {
            // Windows does not tell in which folder a program runs.
            if what == "a program" && cfg!(not(unix)) {
                continue;
            }
            for step in steps {
                let mut test = two();
                let shown = test.shown(&["in", "bare"]);
                let changes = changes.clone();
                let changes = Rc::new(move |rig: &Rig| {
                    let moved = rig.moved().map(|moved| moved.join("1"));
                    let moved = moved.filter(|moved| moved.exists());
                    changes(rig, &moved.unwrap_or_else(|| rig.beside("in")));
                });
                // What is there then, but for the folder that it is in.
                let mut other = two();
                changes(&other.rig);
                let files = other.files();
                let refs = |test: &mut Test| {
                    let refs = test.git("for-each-ref --format=%(refname)");
                    let refs = refs.lines().filter(|of| !of.contains("undo"));
                    refs.map(str::to_string).collect::<Vec<_>>()
                };
                test.rig.at(*step, move |rig| changes(rig));
                let line = test.delete_shown(&shown).unwrap();
                let How::Stays(why) = &line.pieces[0].how else {
                    panic!("{what} at {step:?}: {line:?}");
                };
                if *step != At::TookOut {
                    assert_eq!(*why, Why::ChangedSince, "{what} at {step:?}");
                }
                assert_eq!(line.pieces[1].how, How::Gone, "the other goes");
                assert_eq!(test.files(), files, "{what} at {step:?}");
                let mut left = refs(&mut other);
                left.retain(|of| of != "refs/heads/bare");
                assert_eq!(refs(&mut test), left);
                let folder = test.setup.beside("in");
                let on = test.setup.repo.git_in(&folder, "branch --show-current");
                assert_eq!(on.trim(), "in");
            }
        }
    }

    #[test]
    fn a_branch_that_has_moved_on_stays() {
        for step in [At::Kept, At::Looked, At::HasMoved, At::Unnames] {
            for branch in ["in", "bare"] {
                if branch == "bare" && step == At::HasMoved {
                    continue;
                }
                let mut test = two();
                let files = test.files();
                let moves = format!("refs/heads/{branch}");
                test.rig.at(step, move |rig| {
                    let repo = git2::Repository::open(&rig.root).unwrap();
                    let main = repo.revparse_single("main").unwrap().id();
                    repo.reference(&moves, main, true, "").unwrap();
                });
                let line = test.delete(&[branch]);
                let stays = matches!(line.pieces[0].how, How::Stays(_));
                assert!(stays, "{branch} at {step:?}: {line:?}");
                let [main, tip] = ["main", branch].map(|of| test.setup.tip(of));
                assert_eq!(tip, main);
                if branch == "in" {
                    assert!(test.setup.beside("in/.env").exists());
                }
                assert!(files.keys().all(|of| test.files().contains_key(of)));
            }
        }
    }

    /// Whatever was found out of it before.
    #[test]
    fn a_branch_goes_only_while_something_else_has_its_commits() {
        fn sets_back(rig: &Rig) {
            let repo = git2::Repository::open(&rig.root).unwrap();
            let main = repo.revparse_single("main~2").unwrap().id();
            repo.reference("refs/heads/main", main, true, "").unwrap();
        }
        fn forgets(rig: &Rig) {
            let repo = git2::Repository::open(&rig.root).unwrap();
            for name in repo.references_glob("refs/lapce/*").unwrap() {
                name.unwrap().delete().unwrap();
            }
        }
        for changes in [sets_back, forgets] {
            for is_killed in [false, true] {
                let mut test = two();
                test.git("checkout -q --detach");
                let (files, tip) = (test.files(), test.setup.tip("in"));
                let shown = test.shown(&["in"]);
                test.rig.at(At::Unnames, move |rig| {
                    changes(rig);
                    if is_killed {
                        panic_any(Killed);
                    }
                });
                let line = test.delete_shown(&shown);
                assert_eq!(line.is_none(), is_killed);
                let line = line.unwrap_or_else(|| test.start().remove(0));
                assert!(matches!(hows(&line)[..], [How::Stays(_)]), "{line:?}");
                assert_eq!(test.setup.tip("in"), tip);
                assert_eq!(test.files(), files);
            }
        }
    }

    /// The commits of the first are at GitHub alone, and those of the second in the default branch as
    /// others.
    #[test]
    fn what_came_in_as_other_commits_can_go_and_come_back() {
        for is_killed in [false, true] {
            let mut setup = Setup::new();
            for name in ["squashed", "copied"] {
                setup.branch(name);
            }
            setup.repo.git("cherry-pick -x copied");
            let head_commit = setup.tip("squashed");
            let mut test = Test::from(setup);
            let (files, refs) = (test.files(), test.refs());
            let mut shown = test.shown_as(&["squashed", "copied"], |name| {
                (name == "squashed").then(|| ItsPullRequest {
                    number: 7,
                    state: PullRequestState::Merged,
                    head_commit: head_commit.clone(),
                })
            });
            if is_killed {
                shown.reverse();
                test.rig.kill_at(At::Unnames);
            }
            let line = test.delete_shown(&shown);
            let line = line.unwrap_or_else(|| test.start().remove(0));
            let gone = hows(&line).iter().filter(|how| ***how == How::Gone).count();
            assert_eq!(gone, if is_killed { 1 } else { 2 }, "{line:?}");
            test.undo(&line);
            assert_eq!((test.files(), test.refs()), (files, refs));
        }
    }

    #[test]
    fn what_only_a_worktree_leads_to_is_kept() {
        let mut test = two();
        let folder = test.setup.beside("in");
        let own = test.setup.repo.root.join(".git/worktrees/in");
        let mut commit = |name: &str| {
            let repo = &mut test.setup.repo;
            repo.git_in(&folder, "checkout -q --detach in");
            repo.git_in(&folder, &format!("commit -q --allow-empty -m {name}"));
            repo.git_in(&folder, "rev-parse HEAD")
        };
        let of_log = commit("log");
        let of_name = commit("name");
        let of_last = commit("last");
        let repo = &mut test.setup.repo;
        repo.git_in(&folder, &format!("update-ref refs/worktree/mine {of_name}"));
        repo.git_in(&folder, "checkout -q in");
        fs::write(own.join("ORIG_HEAD"), format!("{of_last}\n")).unwrap();
        let log = fs::read_to_string(own.join("logs/HEAD")).unwrap();
        let left = log
            .lines()
            .filter(|line| !line.contains(&of_name) && !line.contains(&of_last));
        let left: String = left.map(|line| format!("{line}\n")).collect();
        assert!(left.contains(&of_log));
        fs::write(own.join("logs/HEAD"), left).unwrap();
        let line = test.delete(&["in"]);
        assert_eq!(hows(&line), [&How::Gone]);
        let kept = test.commits("--all");
        for (commit, name) in [(of_log, "log"), (of_name, "name"), (of_last, "last")]
        {
            assert!(kept.contains(&commit), "{name}");
        }
    }

    /// The commit of an earlier one goes before that of this one.
    #[test]
    fn each_keeps_what_it_deletes_for_its_own_time() {
        let mut test = two();
        let folder = test.setup.beside("in");
        let lost = test.git("rev-parse in@{1}");
        let first = test.delete(&["in"]);
        assert_eq!(hows(&test.undo(&first)), [&How::CameBack]);
        for to in [&lost[..], "HEAD~1"] {
            let reset = format!("reset -q --hard {to}");
            test.setup.repo.git_in(&folder, &reset);
        }
        *test.rig.now.borrow_mut() += DAY * 20;
        let second = test.delete(&["in"]);
        assert_eq!(hows(&second), [&How::Gone]);
        *test.rig.now.borrow_mut() += DAY * 15;
        test.start();
        assert!(!test.all_refs().contains(&first.number.to_string()));
        assert!(test.commits("--all").contains(&lost));
    }

    #[test]
    fn a_worktree_by_a_link_stays_and_one_below_a_link_goes() {
        let mut setup = Setup::new();
        fs::create_dir(setup.beside("real")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(setup.beside("real"), setup.beside("link"))
            .unwrap();
        #[cfg(windows)]
        fs::create_dir(setup.beside("link")).unwrap();
        let folder = setup.merged("in");
        setup.repo.git("worktree move ../in ../link/in");
        // git writes the real path down, and a person can have the other.
        let file = setup.beside("link").join("in/.git").display().to_string();
        let gitdir = setup.repo.root.join(".git/worktrees/in/gitdir");
        fs::write(&gitdir, format!("{file}\n")).unwrap();
        fs::write(setup.beside("link").join("in/.env"), "KEY=1\n").unwrap();
        let mut test = Test::from(setup);
        let files = test.files();
        let line = test.delete(&["in"]);
        assert_eq!(hows(&line), [&How::Gone]);
        assert!(!test.setup.beside("real/in").exists());
        assert_eq!(hows(&test.undo(&line)), [&How::CameBack]);
        assert_eq!(test.files(), files);

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(test.setup.beside("real/in"), &folder)
                .unwrap();
            let file = folder.join(".git").display().to_string();
            fs::write(&gitdir, format!("{file}\n")).unwrap();
            let told = test.setup.told("in", None);
            assert_eq!(told.0, Tick::Never);
            assert_eq!(told.1[0], "its folder is a link");
        }
        let _ = folder;
    }

    #[test]
    fn a_folder_of_lapce_is_nothing_new_to_git() {
        let mut test = two();
        test.git("worktree move ../in ./its");
        // By a rule that holds for the top of a worktree alone.
        let root = test.setup.repo.root.clone();
        fs::write(root.join(".git/info/exclude"), "/secret\n").unwrap();
        fs::write(root.join("its/secret"), "KEY=1\n").unwrap();
        let line = test.delete(&["in"]);
        assert_eq!(hows(&line), [&How::Gone]);
        let beside = format!(".lapce-{}", line.number);
        assert!(test.setup.repo.root.join(beside).exists());
        assert_eq!(test.git("status --porcelain"), "");
        assert_eq!(hows(&test.undo(&line)), [&How::CameBack]);
        assert_eq!(test.git("status --porcelain"), "?? its/");
    }

    #[test]
    fn a_branch_that_comes_into_use_stays() {
        let mut test = two();
        let shown = test.shown(&["bare"]);
        test.rig.at(At::Kept, |rig| {
            rig.app.borrow_mut().shown.push(id("bare"));
        });
        let line = test.delete_shown(&shown).unwrap();
        assert_eq!(hows(&line), [&How::Stays(Why::ChangedSince)]);
        test.rig.app.borrow_mut().shown.clear();
        for name in ["in", "bare"] {
            let shown = test.shown(&[name]);
            test.rig.at(At::Unnames, move |rig| {
                // As git makes one, by its files alone.
                let own = rig.root.join(".git/worktrees/other");
                fs::create_dir_all(&own).unwrap();
                fs::create_dir_all(rig.beside("other")).unwrap();
                let file = rig.beside("other").join(".git");
                fs::write(&file, format!("gitdir: {}\n", own.display())).unwrap();
                fs::write(own.join("gitdir"), format!("{}\n", file.display()))
                    .unwrap();
                fs::write(own.join("commondir"), "../..\n").unwrap();
                let head = format!("ref: refs/heads/{name}\n");
                fs::write(own.join("HEAD"), head).unwrap();
            });
            let line = test.delete_shown(&shown).unwrap();
            match name {
                // git lets no other have it, so its own worktree cannot be made again yet.
                "in" => assert!(cannot_come_back(&line, 0).contains("checked out")),
                _ => assert!(matches!(hows(&line)[..], [How::Stays(_)])),
            }
            test.setup.tip(name);
            let own = test.setup.repo.root.join(".git/worktrees/other");
            fs::remove_dir_all(own).unwrap();
            fs::remove_dir_all(test.setup.beside("other")).unwrap();
            if name == "in" {
                assert_eq!(hows(&test.undo(&line)), [&How::CameBack]);
            }
        }
    }

    #[test]
    fn a_disk_that_is_away_is_waited_for() {
        let mut test = two();
        let [disk, away] = ["disk", "away"].map(|name| test.setup.beside(name));
        fs::create_dir(&disk).unwrap();
        test.git("worktree move ../in ../disk/in");
        let (files, refs) = (test.files(), test.refs());
        let shown = test.shown(&["in"]);
        test.rig.kill_at(At::TookOut);
        assert_eq!(test.delete_shown(&shown), None);
        fs::rename(&disk, &away).unwrap();
        for _ in 0..2 {
            assert!(test.start().remove(0).is_going_on());
        }
        fs::rename(&away, &disk).unwrap();
        assert_eq!(hows(&test.start()[0]), [&How::Stays(Why::Ended)]);
        assert_eq!((test.files(), test.refs()), (files, refs));
    }

    #[test]
    fn a_kill_at_any_step_loses_nothing() {
        for step in EACH {
            for order in [["in", "bare"], ["bare", "in"]] {
                let mut test = two();
                let (files, refs) = (test.files(), test.refs());
                let commits = test.commits("--all --reflog");
                let shown = test.shown(&order);
                test.rig.kill_at(step);
                let ended = test.delete_shown(&shown);
                let is_of_undo = EACH[OF_UNDO..].contains(&step);
                assert_eq!(ended.is_some(), is_of_undo, "{step:?}");
                test.rig.told.borrow_mut().clear();
                let line = test.start().remove(0);
                assert!(!line.is_going_on(), "{step:?}: {line:?}");
                let reached = test.commits("--all --reflog");
                assert!(commits.is_subset(&reached), "{step:?}");
                for piece in &line.pieces {
                    let id = &piece.id;
                    assert!(
                        [How::Gone, How::Stays(Why::Ended)].contains(&piece.how),
                        "{step:?}: {piece:?}"
                    );
                    let is_there = piece.how != How::Gone;
                    if let Some(folder) = &piece.worktree {
                        assert_eq!(folder.exists(), is_there, "{step:?}");
                        assert_eq!(piece.left_out.is_some(), !is_there);
                    }
                    let name = match id {
                        lapce_rpc::source_control::WorkId::Branch(name) => name,
                        _ => unreachable!(),
                    };
                    let has = refs.contains(name) && test.refs().contains(name);
                    assert_eq!(has, is_there, "{step:?}: {piece:?}");
                }
                assert_eq!(test.start(), std::slice::from_ref(&line));
                // An undo that is killed is gone on with by the next.
                if is_of_undo {
                    test.rig.kill_at(step);
                    let undo = || test.undo(&line);
                    assert!(catch_unwind(AssertUnwindSafe(undo)).is_err());
                    test.start();
                }
                let undone = test.undo(&line);
                let is_back = |how: &&How| {
                    [How::CameBack, How::Stays(Why::Ended)].contains(how)
                };
                assert!(hows(&undone).iter().all(is_back), "{undone:?}");
                assert_eq!(test.files(), files, "{step:?}");
                assert_eq!(test.refs(), refs, "{step:?}");
                assert_eq!(test.rig.moved(), None);
                let folder = test.setup.beside("in");
                let status = test.setup.repo.git_in(&folder, "status --porcelain");
                assert_eq!(status, "", "{step:?}");
            }
        }
    }

    /// Where git itself is killed, and is asked to forget what it does not find.
    #[test]
    fn a_kill_within_git_loses_nothing() {
        let moves = |rig: &Rig| {
            let to = rig.moved().unwrap().join("1");
            fs::rename(rig.beside("in"), to).unwrap();
        };
        let forgets = |rig: &Rig| {
            let entry = rig.root.join(".git/worktrees/in");
            fs::remove_dir_all(entry).unwrap();
        };
        let deletes = |rig: &Rig| {
            let folder = rig.moved().unwrap().join("1");
            for name in [".git", "config.toml", "target/debug/x"] {
                fs::remove_file(folder.join(name)).unwrap();
            }
        };
        type Broken = (&'static str, At, Vec<fn(&Rig)>, How);
        let all: [Broken; 5] = [
            ("move", At::Moves, vec![moves], How::Stays(Why::Ended)),
            (
                "move and prune",
                At::Moves,
                vec![moves, forgets],
                How::Stays(Why::Ended),
            ),
            (
                "moved and prune",
                At::TookOut,
                vec![forgets],
                How::Stays(Why::Ended),
            ),
            ("delete", At::Removes, vec![deletes], How::Stays(Why::Ended)),
            (
                "delete and the entry",
                At::Removes,
                vec![deletes, forgets],
                How::Gone,
            ),
        ];
        for (what, step, does, how) in all {
            let mut test = two();
            let (files, refs) = (test.files(), test.refs());
            let shown = test.shown(&["in"]);
            test.rig.at(step, move |rig| {
                for does in &does {
                    does(rig);
                }
                panic_any(Killed);
            });
            assert_eq!(test.delete_shown(&shown), None);
            let line = test.start().remove(0);
            assert_eq!(hows(&line), [&how], "{what}");
            if how == How::Gone {
                let left = line.pieces[0].left_over.clone().unwrap();
                assert!(left.join("in.txt").exists(), "told where it is");
                fs::remove_dir_all(left).unwrap();
                let undone = test.undo(&line);
                assert_eq!(hows(&undone), [&How::CameBack], "{what}");
            } else {
                let built = test.setup.beside("in/target/CACHEDIR.TAG");
                assert!(built.exists(), "{what}");
                // By what the worktree itself says, as for a person in it.
                let folder = test.setup.beside("in");
                let status = test.setup.repo.git_in(&folder, "status --porcelain");
                assert_eq!(status, "", "{what}");
                let link = fs::read_to_string(folder.join(".git")).unwrap();
                assert!(!link.contains('?'), "{what}: {link}");
            }
            assert_eq!(test.files(), files, "{what}");
            assert_eq!(test.refs(), refs, "{what}");
            let folder = test.setup.beside("in");
            let status = test.setup.repo.git_in(&folder, "status --porcelain");
            assert_eq!(status, "", "{what}");
        }
    }
    #[test]
    fn what_finder_writes_goes_along_and_comes_back() {
        let finders = b"\0\0\0\x01Bud1\0\0\x10\0";
        let write = move |folder: &Path| {
            for name in [".DS_Store", "a/.DS_Store"] {
                fs::create_dir_all(folder.join("a")).unwrap();
                fs::write(folder.join(name), finders).unwrap();
            }
        };
        let mut test = two();
        test.setup.merged("other");
        for name in ["in", "other"] {
            write(&test.setup.beside(name));
        }
        let files = test.files();
        let line = test.delete(&["in", "other"]);
        assert_eq!(hows(&line), [&How::Gone, &How::Gone]);
        assert!(line.pieces[0].left_out.is_some());
        assert_eq!(line.pieces[1].left_out, None, "nothing to be told of");
        // It writes some anew as one looks.
        test.rig
            .at(At::HasAdded, move |rig| write(&rig.beside("in")));
        let undone = test.undo(&line);
        assert_eq!(hows(&undone), [&How::CameBack, &How::CameBack]);
        assert_eq!(test.files(), files);
        assert_eq!(test.rig.moved(), None);
        // Without a trash too.
        let line = test.delete(&["other"]);
        *test.rig.has_trash.borrow_mut() = false;
        test.cleaner().close(line.number).unwrap();
        assert_eq!(test.rig.moved(), None);
    }

    #[test]
    fn a_new_file_by_a_known_name_in_another_case_is_not_deleted() {
        let mut test = two();
        test.git("config core.ignorecase true");
        let shown = test.shown(&["in"]);
        test.rig.at(At::TookOut, |rig| {
            let folder = rig.moved().unwrap().join("1");
            fs::write(folder.join("Config.toml"), "mine\n").unwrap();
        });
        let line = test.delete_shown(&shown).unwrap();
        assert!(matches!(hows(&line)[..], [How::Stays(_)]), "{line:?}");
        let file = test.setup.beside("in/Config.toml");
        assert_eq!(fs::read_to_string(file).unwrap(), "mine\n");
    }

    #[cfg(unix)]
    #[test]
    fn what_cannot_be_deleted_is_told_and_comes_back() {
        use std::os::unix::fs::PermissionsExt;

        // SAFETY: it has no conditions.
        if unsafe { libc::getuid() } == 0 {
            // Root can delete all.
            return;
        }
        let mut test = two();
        let files = test.files();
        let mode = |folder: &Path, mode: u32| {
            let mode = fs::Permissions::from_mode(mode);
            fs::set_permissions(folder, mode).unwrap();
        };
        let shown = test.shown(&["in"]);
        test.rig.at(At::Removes, move |rig| {
            mode(&rig.moved().unwrap().join("1/target/debug"), 0o500);
        });
        let line = test.delete_shown(&shown).unwrap();
        assert_eq!(hows(&line), [&How::Gone]);
        let left = line.pieces[0].left_over.clone().unwrap();
        assert!(left.join("target/debug/x").exists());
        assert_eq!(test.start(), std::slice::from_ref(&line));
        let undone = test.undo(&line);
        assert_eq!(hows(&undone), [&How::CameBack]);
        assert_eq!(undone.pieces[0].left_over.as_ref(), Some(&left));
        mode(&left.join("target/debug"), 0o700);
        fs::remove_dir_all(test.rig.moved().unwrap()).unwrap();
        assert_eq!(test.files(), files);
    }

    #[test]
    fn what_took_the_place_meanwhile_is_not_touched() {
        let mut test = two();
        let line = test.delete(&["in", "bare"]);
        let folder = test.setup.beside("in");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("theirs"), "x").unwrap();
        test.git("branch bare main");
        let theirs = test.setup.tip("main");
        let undone = test.undo(&line);
        let [How::CannotComeBack(of_in), How::CannotComeBack(of_bare)] =
            &hows(&undone)[..]
        else {
            panic!("{undone:?}");
        };
        let (first, more) = of_in.split_once('\n').unwrap();
        let place = first.strip_suffix(" is there again").unwrap();
        assert_eq!(real(Path::new(place)), real(&folder));
        let waits = undone.pieces[0].left_out.as_ref().unwrap();
        let waits = format!("What git left out of it is in {}", waits.display());
        assert_eq!(more, waits);
        assert_eq!(of_bare, "There is another branch bare now");
        assert_eq!(test.setup.tip("bare"), theirs);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        let left_out = undone.pieces[0].left_out.clone().unwrap();
        assert!(left_out.join(".env").exists(), "the line says where");

        // The same again, once there is room.
        fs::remove_dir_all(&folder).unwrap();
        let undone = test.undo(&line);
        assert_eq!(*hows(&undone)[0], How::CameBack);
        assert!(folder.join(".env").exists());
        assert_eq!(test.start().len(), 1, "bare is not back");
        let tip = undone.number;
        test.git("branch -D bare");
        let undone = test.undo(&line);
        assert_eq!(hows(&undone), [&How::CameBack, &How::CameBack]);
        let again = test.cleaner().undo(tip).unwrap();
        assert_eq!(hows(&again), [&How::CameBack, &How::CameBack]);
    }

    #[test]
    fn a_file_that_came_by_the_name_of_one_left_out_stays() {
        let mut test = two();
        let line = test.delete(&["in"]);
        let folder = test.setup.beside("in");
        test.rig.at(At::HasAdded, |rig| {
            fs::create_dir_all(rig.beside("in").join("a/kept/b")).unwrap();
            fs::write(rig.beside("in/a/kept/b/c"), "theirs").unwrap();
        });
        let undone = test.undo(&line);
        assert!(matches!(hows(&undone)[..], [How::CannotComeBack(_)]));
        let c = fs::read_to_string(folder.join("a/kept/b/c")).unwrap();
        assert_eq!(c, "theirs");
        let left_out = undone.pieces[0].left_out.clone().unwrap();
        let c = fs::read_to_string(left_out.join("a/kept/b/c")).unwrap();
        assert_eq!(c, "kept\n");
        assert!(folder.join(".env").exists(), "the others are back");
    }

    #[test]
    fn git_that_refuses_changes_nothing() {
        let mut test = two();
        let (files, refs) = (test.files(), test.refs());
        let hooks = test.setup.repo.root.join(".git/hooks");
        fs::create_dir_all(&hooks).unwrap();
        let shown = test.shown(&["in"]);
        let stays = |test: &Test| {
            let line = test.delete_shown(&shown).unwrap();
            let How::Stays(Why::Failed(words)) = &line.pieces[0].how else {
                panic!("{line:?}");
            };
            words.clone()
        };
        // It is locked just before git moves it, or removes it, or was changed by then.
        for step in [At::Moves, At::Removes] {
            test.rig.at(step, |rig| {
                fs::write(rig.root.join(".git/worktrees/in/locked"), "").unwrap();
            });
            let words = stays(&test);
            assert!(words.contains("locked"), "{words}");
            assert_eq!(test.rig.moved(), None);
            fs::remove_file(test.rig.root.join(".git/worktrees/in/locked")).unwrap();
            assert_eq!(test.files(), files);
        }
        #[cfg(unix)]
        {
            let hook = hooks.join("reference-transaction");
            let words = "#!/bin/sh\nread old new name\n\
                         case \"$new $name\" in 0*refs/heads/in) exit 1 ;; esac\n";
            fs::write(&hook, words).unwrap();
            let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
            fs::set_permissions(&hook, mode).unwrap();
            assert!(stays(&test).contains("hook"));
            let mut left = test.files();
            left.retain(|name, _| !name.starts_with("trash"));
            assert_eq!(left, files);
            fs::remove_file(&hook).unwrap();
        }
        assert_eq!(test.refs(), refs);
    }

    #[test]
    fn nothing_begins_without_a_note_or_a_commit() {
        let mut test = two();
        let (files, refs) = (test.files(), test.refs());
        let shown = test.shown(&["in"]);
        let in_the_way = test.setup.repo.root.join(".git/refs/lapce");
        fs::write(&in_the_way, "").unwrap();
        assert!(test.cleaner().begin(&test.setup.of, &shown).is_err());
        fs::remove_file(in_the_way).unwrap();
        assert_eq!(test.start(), [], "no note stays");
        let shown = test.shown(&["in"]);
        // Windows deletes no folder in which the lock is open.
        if cfg!(windows) {
            return;
        }
        let cleaner = test.cleaner();
        fs::remove_dir_all(test.rig.data()).unwrap();
        fs::write(test.rig.data(), "a file").unwrap();
        assert!(cleaner.begin(&test.setup.of, &shown).is_err());
        drop(cleaner);
        fs::remove_file(test.rig.data()).unwrap();
        // Or none later, as on a full disk.
        let line = {
            let cleaner = test.cleaner();
            let mut note = cleaner.begin(&test.setup.of, &shown).unwrap();
            let data = test.rig.data();
            fs::remove_dir_all(&data).unwrap();
            fs::write(&data, "a file").unwrap();
            cleaner.run(&mut note, &test.setup.of, &shown);
            note.line()
        };
        assert!(matches!(hows(&line)[..], [How::Stays(Why::Failed(_))]));
        assert_eq!(test.files(), files);
        assert_eq!(test.refs(), refs);
    }

    #[test]
    fn what_is_open_in_another_case_is_in_the_worktree() {
        let mut test = two();
        let shown = test.shown(&["in"]);
        test.rig.at(At::HasMoved, |rig| {
            let file = rig.beside("In").join("config.toml");
            rig.app.borrow_mut().not_saved.push(file);
        });
        let line = test.delete_shown(&shown).unwrap();
        assert_eq!(hows(&line), [&How::Stays(Why::ChangedSince)]);
    }

    #[test]
    fn one_alone_works_on_a_repository() {
        let mut test = two();
        let data = test.rig.data();
        let shown = test.shown(&["in"]);
        let [folder, main] = ["in", "main"].map(|of| test.setup.beside(of));
        let is_it = |folder: &Path| is_being_cleaned_up(&data, folder);
        assert!(!is_it(&folder));
        let cleaner = test.cleaner();
        let root = &test.setup.repo.root;
        let other = Cleaner::new(root, &data, Bases::default(), &test.rig);
        assert!(other.unwrap().is_none());
        assert!(!is_it(&folder));
        let mut note = cleaner.begin(&test.setup.of, &shown).unwrap();
        assert!(is_it(&folder) && is_it(&folder.join("a")) && !is_it(&main));
        let is_moved = Rc::new(RefCell::new(false));
        let told = is_moved.clone();
        test.rig.at(At::LookedAgain, move |rig| {
            let (data, moved) = (rig.data(), rig.moved().unwrap().join("1"));
            let both = [rig.beside("in"), moved];
            let is_it = |of: &PathBuf| is_being_cleaned_up(&data, of);
            *told.borrow_mut() = both.iter().all(is_it);
        });
        cleaner.run(&mut note, &test.setup.of, &shown);
        assert!(*is_moved.borrow());
        assert!(!is_it(&folder), "it is gone");
        drop(cleaner);
        assert!(test.start()[0].pieces[0].how == How::Gone);
    }

    #[test]
    fn a_sparse_worktree_with_its_own_settings_comes_back_as_one() {
        let mut test = two();
        let folder = test.setup.beside("in");
        let set = "sparse-checkout set --no-cone /in.txt /.gitignore";
        test.setup.repo.git_in(&folder, set);
        test.setup
            .repo
            .git_in(&folder, "config --worktree its.own yes");
        assert!(!folder.join("config.toml").exists());
        let files = test.files();
        for step in [None, Some(At::HasMoved)] {
            let shown = test.shown(&["in"]);
            if let Some(step) = step {
                // git has lost it.
                test.rig.at(step, |rig| {
                    let entry = rig.root.join(".git/worktrees/in");
                    fs::remove_dir_all(entry).unwrap();
                    panic_any(Killed);
                });
                assert_eq!(test.delete_shown(&shown), None);
                let how = test.start().pop().unwrap().pieces.remove(0).how;
                assert_eq!(how, How::Stays(Why::Ended));
            } else {
                let line = test.delete_shown(&shown).unwrap();
                assert_eq!(hows(&line), [&How::Gone]);
                assert_eq!(hows(&test.undo(&line)), [&How::CameBack]);
            }
            assert_eq!(test.files(), files, "{step:?}");
            let mut git = |words: &str| {
                let told = test.setup.repo.git_in(&folder, words);
                told.trim().to_string()
            };
            assert_eq!(git("status --porcelain"), "", "{step:?}");
            assert_eq!(git("config its.own"), "yes");
            assert_eq!(git("sparse-checkout list"), "/in.txt\n/.gitignore");
        }
    }

    #[cfg(unix)]
    #[test]
    fn what_a_link_leads_to_is_not_touched() {
        use std::os::unix::fs::symlink;

        let mut test = two();
        let folder = test.setup.beside("in");
        let out = test.setup.beside("out");
        fs::create_dir(&out).unwrap();
        fs::write(out.join("theirs"), "x").unwrap();
        // git has the first, leaves out the second, and does not look into the third.
        symlink(&out, folder.join("known")).unwrap();
        test.setup.repo.git_in(&folder, "add known");
        test.setup.repo.git_in(&folder, "commit -q -m link");
        test.setup.merge("in");
        fs::remove_file(folder.join(".env")).unwrap();
        symlink(&out, folder.join(".env")).unwrap();
        symlink(&out, folder.join("target/link")).unwrap();
        let before = contents(&out);
        let line = test.delete(&["in"]);
        assert_eq!(hows(&line), [&How::Gone]);
        assert_eq!(contents(&out), before);
        assert_eq!(hows(&test.undo(&line)), [&How::CameBack]);
        assert_eq!(contents(&out), before);
        for name in ["known", ".env"] {
            assert_eq!(fs::read_link(folder.join(name)).unwrap(), out, "{name}");
        }
    }

    #[test]
    fn no_other_folder_is_written_into_for_a_worktree() {
        let mut test = two();
        let folder = test.setup.beside("in");
        let copy = test.setup.beside("copy");
        fs::create_dir(&copy).unwrap();
        let to = copy.display().to_string().replace('\\', "/");
        test.git("config extensions.worktreeConfig true");
        let set = format!("config --worktree core.worktree {to}");
        test.setup.repo.git_in(&folder, &set);
        let files = test.files();
        let line = test.delete(&["in"]);
        assert_eq!(hows(&line), [&How::Gone]);
        assert_eq!(hows(&test.undo(&line)), [&How::CameBack]);
        assert_eq!(test.files(), files);
        assert_eq!(fs::read_dir(&copy).unwrap().count(), 0);
    }

    #[test]
    fn a_name_is_only_a_name_as_it_goes() {
        for branch in ["a/b", "a", "héé", "x.lock.y"] {
            let mut test = two();
            test.git(&format!("branch -m in {branch}"));
            test.git("worktree move ../in ../-f");
            let folder = test.setup.beside("-f");
            let odd: &[&str] = if cfg!(unix) {
                &["-f", "a b", "a\nb", "! x", "\u{202e}x"]
            } else {
                &["-f", "a b", "! x"]
            };
            fs::create_dir(folder.join("node_modules")).unwrap();
            fs::write(folder.join(".gitignore"), "target\n.env\nkept\n").unwrap();
            for name in odd {
                fs::create_dir_all(folder.join("kept").join(name)).unwrap();
                fs::write(folder.join("kept").join(name).join("x"), *name).unwrap();
            }
            test.setup.repo.git_in(&folder, "commit -q -a -m odd");
            test.git(&format!("merge -q --no-ff --no-edit {branch}"));
            let files = test.files();
            let line = test.delete(&[branch]);
            assert_eq!(hows(&line), [&How::Gone], "{line:?}");
            let left_out = line.pieces[0].left_out.as_ref().unwrap();
            let name = left_out.file_name().unwrap().to_str().unwrap();
            assert!(!name.contains(['/', ' ', '~']), "{name}");
            assert_eq!(hows(&test.undo(&line)), [&How::CameBack]);
            assert_eq!(test.files(), files);
        }
    }

    /// Runs only where the next test starts it, as a Lapce that can be killed.
    #[test]
    fn a_lapce_of_its_own() {
        let Some(root) = std::env::var_os("LAPCE_TEST_CLEANS_UP") else {
            return;
        };
        let rig = Rig::at_root(PathBuf::from(root));
        let of = WhatCanGo {
            work: vec![DoneWork {
                id: id("in"),
                pull_request: None,
            }],
            app: rig.app(),
            ..WhatCanGo::default()
        };
        let shown = shown_of(&rig, &of);
        let cleaner =
            Cleaner::new(&rig.root, &rig.data(), Bases::default(), &rig).unwrap();
        let cleaner = cleaner.unwrap();
        let mut note = cleaner.begin(&of, &shown).unwrap();
        cleaner.run(&mut note, &of, &shown);
    }

    /// It goes on when Lapce is killed, and a start that puts things back would work against it.
    #[test]
    fn git_that_goes_on_after_lapce_keeps_a_start_out() {
        let mut test = two();
        let (files, refs) = (test.files(), test.refs());
        let hooks = test.setup.repo.root.join(".git/hooks");
        fs::create_dir_all(&hooks).unwrap();
        let hook = hooks.join("reference-transaction");
        // It leaves a program behind too, for which nobody should wait.
        let words = "#!/bin/sh\n\
                     test \"$1\" = prepared || exit 0\n\
                     grep -q refs/heads/in || exit 0\n\
                     sleep 240 >/dev/null 2>&1 &\n\
                     echo $! > ../../left\n\
                     touch ../../waits\n\
                     n=0\n\
                     until test -e ../../goes || test $n -gt 1200; do\n\
                     sleep 0.05; n=$((n + 1)); done\n";
        fs::write(&hook, words).unwrap();
        #[cfg(unix)]
        {
            let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
            fs::set_permissions(&hook, mode).unwrap();
        }
        let mut lapce = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "clean_up::cleaner::tests::a_lapce_of_its_own"])
            .env("LAPCE_TEST_CLEANS_UP", &test.setup.repo.root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .start()
            .unwrap();
        let waits_for = |is_it: &dyn Fn() -> bool| {
            let begun = Instant::now();
            while !is_it() {
                assert!(begun.elapsed() < Duration::from_secs(180));
                thread::sleep(Duration::from_millis(20));
            }
        };
        waits_for(&|| test.setup.beside("waits").exists());
        lapce.kill().unwrap();
        lapce.wait().unwrap();
        let another = || {
            let root = &test.setup.repo.root;
            Cleaner::new(root, &test.rig.data(), Bases::default(), &test.rig)
                .unwrap()
        };
        let is_kept_out = another().is_none();
        fs::write(test.setup.beside("goes"), "").unwrap();
        assert!(is_kept_out);
        waits_for(&|| another().is_some());
        let left = fs::read_to_string(test.setup.beside("left")).unwrap();
        #[cfg(unix)]
        // SAFETY: it is the number of what the hook has started, which nobody has waited for.
        assert_eq!(unsafe { libc::kill(left.trim().parse().unwrap(), 9) }, 0);
        let _ = left;
        fs::remove_file(&hook).unwrap();
        let line = test.start().remove(0);
        assert_eq!(hows(&line), [&How::Gone]);
        assert_eq!(hows(&test.undo(&line)), [&How::CameBack]);
        for name in ["left", "waits", "goes"] {
            fs::remove_file(test.setup.beside(name)).unwrap();
        }
        assert_eq!((test.files(), test.refs()), (files, refs));
    }

    #[track_caller]
    fn cannot_come_back(line: &CleanedUp, n: usize) -> &str {
        match &line.pieces[n].how {
            How::CannotComeBack(words) => words,
            how => panic!("{how:?}"),
        }
    }

    #[test]
    fn what_stands_at_the_old_place_is_not_taken_for_ours() {
        let steps = [
            At::HasMoved,
            At::TookOut,
            At::Removes,
            At::HasRemoved,
            At::Unnames,
            At::HasUnnamed,
        ];
        for step in steps {
            for is_worktree in [false, true] {
                for is_killed in [false, true] {
                    let about = format!("{step:?} {is_worktree} {is_killed}");
                    let mut test = two();
                    test.git("branch other main");
                    let (files, refs) = (test.files(), test.refs());
                    let shown = test.shown(&["in"]);
                    test.rig.at(step, move |rig| {
                        if is_worktree {
                            rig.git(&["worktree", "add", "-q", "../in", "other"]);
                        } else {
                            fs::create_dir(rig.beside("in")).unwrap();
                            fs::write(rig.beside("in/theirs"), "x").unwrap();
                        }
                        if is_killed {
                            panic_any(Killed);
                        }
                    });
                    let folder = test.setup.beside("in");
                    let line = test.delete_shown(&shown);
                    let line = line.unwrap_or_else(|| test.start().remove(0));
                    let theirs = contents(&folder);
                    for name in [".env", "a", "target"] {
                        assert!(!folder.join(name).exists(), "{about}: {name}");
                    }
                    let is_removed =
                        ![At::HasMoved, At::TookOut, At::Removes].contains(&step);
                    match is_removed || !is_killed {
                        true => assert_eq!(line.pieces[0].how, How::Gone, "{about}"),
                        false => {
                            let words = cannot_come_back(&line, 0);
                            assert!(
                                words.contains("in is there again\n"),
                                "{about}"
                            );
                        }
                    }
                    let undone = test.undo(&line);
                    cannot_come_back(&undone, 0);
                    assert_eq!(contents(&folder), theirs, "{about}");
                    if is_worktree {
                        test.git("worktree remove ../in");
                    } else {
                        fs::remove_dir_all(&folder).unwrap();
                    }
                    let undone = test.undo(&line);
                    assert_eq!(hows(&undone), [&How::CameBack], "{about}");
                    let mut left = test.files();
                    left.retain(|name, _| !name.starts_with("in/target"));
                    let mut files = files;
                    files.retain(|name, _| !name.starts_with("in/target"));
                    assert_eq!(left, files, "{about}");
                    assert_eq!(test.refs(), refs, "{about}");
                    assert_eq!(test.rig.moved(), None, "{about}");
                    let status =
                        test.setup.repo.git_in(&folder, "status --porcelain -b");
                    assert!(status.starts_with("## in"), "{about}: {status}");
                }
            }
        }
    }

    #[test]
    fn what_can_neither_go_nor_be_made_again_comes_back_by_undo() {
        for is_killed in [false, true] {
            let mut test = two();
            let (mut files, refs) = (test.files(), test.refs());
            let shown = test.shown(&["in"]);
            test.rig.at(At::Unnames, move |rig| {
                let git = rig.root.join(".git");
                fs::write(git.join("refs/heads/in.lock"), "").unwrap();
                let _ = fs::remove_dir(git.join("worktrees"));
                fs::write(git.join("worktrees"), "").unwrap();
                if is_killed {
                    panic_any(Killed);
                }
            });
            let line = test.delete_shown(&shown);
            let line = line.unwrap_or_else(|| test.start().remove(0));
            assert!(cannot_come_back(&line, 0).contains("in.lock"), "{line:?}");
            assert!(line.pieces[0].left_out.is_some());
            cannot_come_back(&test.undo(&line), 0);
            let git = test.setup.repo.root.join(".git");
            fs::remove_file(git.join("refs/heads/in.lock")).unwrap();
            fs::remove_file(git.join("worktrees")).unwrap();
            assert_eq!(hows(&test.undo(&line)), [&How::CameBack]);
            files.retain(|name, _| !name.starts_with("in/target"));
            assert_eq!((test.files(), test.refs()), (files, refs));
        }
    }

    /// As a person that is not root, for whom git's folder can be read alone.
    #[cfg(unix)]
    #[test]
    fn a_git_that_cannot_be_written_loses_nothing() {
        // SAFETY: it has no conditions.
        if unsafe { libc::getuid() } == 0 {
            return;
        }
        let steps = &EACH[1..OF_UNDO];
        for step in steps {
            for is_killed in [false, true] {
                let about = format!("{step:?} {is_killed}");
                let mut test = two();
                let (files, refs) = (test.files(), test.refs());
                let shown = test.shown(&["in"]);
                test.rig.at(*step, move |rig| {
                    can_be_written(&rig.root.join(".git"), false);
                    if is_killed {
                        panic_any(Killed);
                    }
                });
                let line = test.delete_shown(&shown);
                let line = line.unwrap_or_else(|| test.start().remove(0));
                let folder = test.setup.beside("in");
                let is_there = folder.join(".env").exists();
                match line.pieces[0].how {
                    How::Stays(_) => assert!(is_there, "{about}"),
                    How::CannotComeBack(_) | How::Gone => {
                        assert!(!is_there, "{about}")
                    }
                    _ => panic!("{about}: {line:?}"),
                }
                can_be_written(&test.setup.repo.root.join(".git"), true);
                if !is_there {
                    let undone = test.undo(&line);
                    assert_eq!(hows(&undone), [&How::CameBack], "{about}");
                }
                let mut left = test.files();
                left.retain(|name, _| !name.starts_with("in/target"));
                let mut files = files;
                files.retain(|name, _| !name.starts_with("in/target"));
                assert_eq!((left, test.refs()), (files, refs), "{about}");
                assert_eq!(test.rig.moved(), None, "{about}");
            }
        }
    }

    #[cfg(unix)]
    fn can_be_written(folder: &Path, can: bool) {
        use std::os::unix::fs::PermissionsExt;

        for entry in walkdir::WalkDir::new(folder).contents_first(!can) {
            let entry = entry.unwrap();
            let mode = entry.metadata().unwrap().permissions().mode();
            let mode = if can { mode | 0o200 } else { mode & !0o222 };
            let mode = fs::Permissions::from_mode(mode);
            fs::set_permissions(entry.path(), mode).unwrap();
        }
    }

    #[test]
    fn one_that_is_gone_since_the_look_stops_no_other() {
        let mut test = two();
        test.setup.merged("other");
        let shown = test.shown(&["other", "in", "bare"]);
        test.git("worktree remove ../other");
        let line = test.delete_shown(&shown).unwrap();
        let stays = How::Stays(Why::ChangedSince);
        assert_eq!(hows(&line), [&stays, &How::Gone, &How::Gone]);
        let undone = test.undo(&line);
        assert_eq!(hows(&undone), [&stays, &How::CameBack, &How::CameBack]);
    }

    #[cfg(unix)]
    #[test]
    fn what_others_cannot_read_they_cannot_read_later() {
        use std::os::unix::fs::PermissionsExt;

        let mut test = two();
        let folder = test.setup.beside("in");
        fs::write(folder.join("a/known"), "x\n").unwrap();
        test.setup.repo.git_in(&folder, "add a/known");
        test.setup.repo.git_in(&folder, "commit -q -m known");
        test.setup.merge("in");
        let private = [folder.clone(), folder.join("a"), folder.join("a/kept")];
        for folder in &private {
            fs::set_permissions(folder, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let mode = |folder: &Path| {
            fs::metadata(folder).unwrap().permissions().mode() & 0o777
        };
        let line = test.delete(&["in"]);
        assert_eq!(hows(&line), [&How::Gone]);
        assert_eq!(mode(&test.rig.moved().unwrap()), 0o700);
        assert_eq!(hows(&test.undo(&line)), [&How::CameBack]);
        for folder in &private {
            assert_eq!(mode(folder), 0o700, "{}", folder.display());
        }
    }

    #[test]
    fn what_a_person_deleted_beside_it_is_told() {
        for is_undone in [false, true] {
            let mut test = two();
            let line = test.delete(&["in"]);
            let beside = test.rig.moved().unwrap();
            fs::remove_dir_all(&beside).unwrap();
            if is_undone {
                for _ in 0..2 {
                    let undone = test.undo(&line);
                    let words = cannot_come_back(&undone, 0);
                    let name = beside.join("1-in");
                    let name = name.file_name().unwrap().to_str().unwrap();
                    assert!(words.contains(name), "{words}");
                }
                assert!(test.setup.beside("in/in.txt").exists(), "all else is");
            }
            *test.rig.has_trash.borrow_mut() = false;
            let closed = test.cleaner().close(line.number).unwrap();
            assert_eq!(closed.pieces[0].left_out, None);
            *test.rig.now.borrow_mut() += DAY * 31;
            assert_eq!(test.start(), []);
            assert!(!test.all_refs().contains("refs/lapce"), "it has an end");
        }
    }

    #[test]
    fn what_a_person_has_moved_is_theirs() {
        let mut test = two();
        let line = test.delete(&["in"]);
        fs::remove_dir_all(test.rig.moved().unwrap()).unwrap();
        cannot_come_back(&test.undo(&line), 0);
        let [place, mine] = ["in", "mine"].map(|name| test.setup.beside(name));
        fs::write(place.join(".env"), "KEY=2\n").unwrap();
        test.git("worktree move ../in ../mine");
        let files = contents(&mine);
        let undone = test.undo(&line);
        let words = cannot_come_back(&undone, 0);
        let says_where = |words: &str| {
            let place = words.strip_prefix("Its worktree is at ")?;
            Some(real(Path::new(place.strip_suffix(" now")?)))
        };
        assert_eq!(says_where(words), Some(real(&mine)), "{words}");
        test.start();
        assert_eq!(contents(&mine), files);
        test.cleaner().close(line.number).unwrap();
        assert_eq!(contents(&mine), files);
        assert!(!place.exists());
    }

    #[test]
    fn nothing_is_removed_but_what_is_in_the_folder_of_lapce() {
        let mut test = two();
        let shown = test.shown(&["in"]);
        let cleaner = test.cleaner();
        let note = cleaner.begin(&test.setup.of, &shown).unwrap();
        let tree = note.pieces[0].tree.clone().unwrap();
        let is_removed = |path: &Path| {
            let is_asked = RefCell::new(false);
            let by = |_: &Path| {
                *is_asked.borrow_mut() = true;
                Ok(())
            };
            let removed = remove_own(&tree, path, by);
            assert_eq!(removed.is_ok(), *is_asked.borrow());
            removed.is_ok()
        };
        let beside = tree.beside().to_path_buf();
        fs::create_dir(&beside).unwrap();
        for own in [&beside, &tree.aside, &tree.left_out.join("a/b")] {
            assert!(is_removed(own), "{}", own.display());
        }
        let above = beside.parent().unwrap();
        for other in [
            &tree.place,
            above,
            &above.join(".lapce-1/1"),
            &beside.join("../in"),
            &beside.join("1/../../in"),
        ] {
            assert!(!is_removed(other), "{}", other.display());
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&tree.place, beside.join("link")).unwrap();
            assert!(is_removed(&beside.join("link")), "the link itself");
            assert!(!is_removed(&beside.join("link/a")));
            fs::remove_dir_all(&beside).unwrap();
            std::os::unix::fs::symlink(&tree.place, &beside).unwrap();
            assert!(!is_removed(&beside.join("a")));
        }
    }

    #[test]
    fn a_disk_that_is_away_is_no_folder_that_was_deleted() {
        for is_undone in [false, true] {
            let mut test = two();
            let [disk, away] = ["disk", "away"].map(|name| test.setup.beside(name));
            fs::create_dir(&disk).unwrap();
            test.git("worktree move ../in ../disk/in");
            test.rig.disk = Some(real(&disk));
            let mut files = test.files();
            let refs = test.refs();
            let line = test.delete(&["in"]);
            let left_out = line.pieces[0].left_out.clone();
            assert!(left_out.is_some());
            fs::rename(&disk, &away).unwrap();
            if is_undone {
                let undone = test.undo(&line);
                assert_eq!(cannot_come_back(&undone, 0), super::NO_DISK);
                assert_eq!(undone.pieces[0].left_out, left_out);
            }
            let closed = test.cleaner().close(line.number);
            assert!(closed.unwrap_err().to_string().contains("on a disk"));
            *test.rig.now.borrow_mut() += DAY * 31;
            for _ in 0..2 {
                assert_eq!(test.start()[0].pieces[0].left_out, left_out);
            }
            assert!(test.all_refs().contains("refs/lapce"));
            fs::rename(&away, &disk).unwrap();
            if is_undone {
                assert_eq!(hows(&test.undo(&line)), [&How::CameBack]);
                files.retain(|name, _| !name.starts_with("disk/in/target"));
                assert_eq!((test.files(), test.refs()), (files, refs));
            } else {
                assert_eq!(test.start(), []);
                assert!(test.rig.beside("trash/1-in/.env").exists());
            }
        }
    }

    /// As one that is mounted by the system at a folder which is always there.
    #[test]
    fn a_disk_that_leaves_an_empty_folder_is_away() {
        for step in [None, Some(At::TookOut)] {
            let mut test = two();
            let [disk, away] = ["disk", "away"].map(|name| test.setup.beside(name));
            fs::create_dir(&disk).unwrap();
            test.git("worktree move ../in ../disk/in");
            test.rig.disk = Some(real(&disk));
            let (mut files, refs) = (test.files(), test.refs());
            let shown = test.shown(&["in"]);
            if let Some(step) = step {
                test.rig.kill_at(step);
            }
            let line = test.delete_shown(&shown);
            fs::rename(&disk, &away).unwrap();
            fs::create_dir(&disk).unwrap();
            test.rig.is_off.set(true);
            *test.rig.now.borrow_mut() += DAY * 31;
            let told = test.start().remove(0);
            assert_eq!(told.is_going_on(), step.is_some(), "{told:?}");
            if let Some(line) = &line {
                assert_eq!(told.pieces[0].left_out, line.pieces[0].left_out);
                let undone = test.undo(line);
                assert_eq!(cannot_come_back(&undone, 0), super::NO_DISK);
                assert_eq!(undone.pieces[0].left_out, line.pieces[0].left_out);
            }
            assert!(test.cleaner().close(told.number).is_err());
            assert_eq!(fs::read_dir(&disk).unwrap().count(), 0);
            fs::remove_dir(&disk).unwrap();
            fs::rename(&away, &disk).unwrap();
            test.rig.is_off.set(false);
            if let Some(line) = &line {
                assert_eq!(hows(&test.undo(line)), [&How::CameBack]);
                files.retain(|name, _| !name.starts_with("disk/in/target"));
            } else {
                test.start();
            }
            assert_eq!((test.files(), test.refs()), (files, refs));
        }
    }

    /// While Lapce goes on. Nothing of a person is in a folder of Lapce once no line tells of it.
    #[test]
    fn a_disk_that_goes_away_meanwhile_keeps_its_line() {
        for step in &EACH[2..OF_UNDO] {
            for is_emptied in [false, true] {
                for is_undone in [false, true] {
                    a_line_waits_for_its_disk(*step, is_emptied, is_undone);
                }
            }
        }
    }

    fn a_line_waits_for_its_disk(step: At, is_emptied: bool, is_undone: bool) {
        let about = format!("{step:?} {is_emptied} {is_undone}");
        let mut test = two();
        let [disk, away] = ["disk", "away"].map(|name| test.setup.beside(name));
        fs::create_dir(&disk).unwrap();
        test.git("worktree move ../in ../disk/in");
        test.rig.disk = Some(real(&disk));
        let (mut files, refs) = (test.files(), test.refs());
        files.retain(|name, _| !name.starts_with("disk/in/target"));
        let shown = test.shown(&["in"]);
        test.rig.at(step, move |rig| {
            fs::rename(rig.beside("disk"), rig.beside("away")).unwrap();
            if is_emptied {
                fs::create_dir(rig.beside("disk")).unwrap();
                rig.is_off.set(true);
            }
        });
        let line = test.delete_shown(&shown).unwrap();
        assert!(test.cleaner().close(line.number).is_err(), "{about}");
        *test.rig.now.borrow_mut() += DAY * 31;
        assert_eq!(test.start().len(), 1, "{about}");
        if is_emptied {
            assert_eq!(fs::read_dir(&disk).unwrap().count(), 0, "{about}");
            fs::remove_dir(&disk).unwrap();
        }
        assert!(!disk.exists(), "{about}");
        fs::rename(&away, &disk).unwrap();
        test.rig.is_off.set(false);
        if is_undone {
            let undone = test.undo(&line);
            assert!(
                matches!(hows(&undone)[..], [How::CameBack | How::Stays(_)]),
                "{about}: {undone:?}"
            );
            assert_eq!((test.files(), test.refs()), (files, refs), "{about}");
        } else if test.cleaner().close(line.number).is_ok() {
            let env = ["disk/in", "trash/1-in"].map(|of| test.setup.beside(of));
            assert!(env.iter().any(|of| of.join(".env").exists()), "{about}");
        } else {
            assert_eq!(test.start().len(), 1, "{about}");
        }
        test.nothing_waits_untold(&about);
    }

    /// "in" as the only one on a disk.
    fn one_on_a_disk() -> Test {
        let mut test = two();
        let disk = test.setup.beside("disk");
        fs::create_dir(&disk).unwrap();
        test.git("worktree move ../in ../disk/in");
        test.rig.disk = Some(real(&disk));
        test
    }

    #[test]
    fn a_deleted_one_is_gone_again_once_its_disk_is_there() {
        let mut test = one_on_a_disk();
        let [disk, away] = ["disk", "away"].map(|name| test.setup.beside(name));
        let (mut files, refs) = (test.files(), test.refs());
        let gone = test.delete(&["in"]);
        assert_eq!(hows(&gone), [&How::Gone]);
        assert!(gone.pieces[0].left_out.is_some());
        fs::rename(&disk, &away).unwrap();
        let undone = test.undo(&gone);
        for line in [undone, test.start().remove(0)] {
            assert_eq!(cannot_come_back(&line, 0), super::NO_DISK);
            assert_eq!(line.pieces[0].waits_in, None, "git had removed it");
        }
        fs::rename(&away, &disk).unwrap();
        let line = test.start().remove(0);
        assert_eq!(hows(&line), [&How::Gone]);
        assert_eq!(line.pieces[0].left_out, gone.pieces[0].left_out);
        assert_eq!(hows(&test.undo(&line)), [&How::CameBack]);
        files.retain(|name, _| !name.starts_with("disk/in/target"));
        assert_eq!((test.files(), test.refs()), (files, refs));
    }

    /// One whose branch could not be deleted, and has no worktree by then.
    #[test]
    fn what_only_an_undo_makes_again_is_told_once_its_disk_is_there() {
        let mut test = one_on_a_disk();
        let [disk, away] = ["disk", "away"].map(|name| test.setup.beside(name));
        let (mut files, refs) = (test.files(), test.refs());
        let shown = test.shown(&["in"]);
        test.rig.at(At::Unnames, |rig| {
            fs::rename(rig.beside("disk"), rig.beside("away")).unwrap();
            let lock = rig.root.join(".git/refs/heads/in.lock");
            fs::write(lock, "").unwrap();
        });
        let line = test.delete_shown(&shown).unwrap();
        cannot_come_back(&line, 0);
        assert_eq!(cannot_come_back(&test.start()[0], 0), super::NO_DISK);
        fs::rename(&away, &disk).unwrap();
        let line = test.start().remove(0);
        assert_eq!(cannot_come_back(&line, 0), super::IS_REMOVED);
        assert_eq!(test.start(), std::slice::from_ref(&line));
        let lock = test.setup.repo.root.join(".git/refs/heads/in.lock");
        fs::remove_file(lock).unwrap();
        assert_eq!(hows(&test.undo(&line)), [&How::CameBack]);
        files.retain(|name, _| !name.starts_with("disk/in/target"));
        assert_eq!((test.files(), test.refs()), (files, refs));
    }

    #[test]
    fn why_it_did_not_go_stays_under_what_is_in_the_way() {
        let mut test = two();
        let shown = test.shown(&["in"]);
        test.rig.at(At::LookedAgain, |rig| {
            // No folder can be made for what git leaves out.
            fs::write(rig.moved().unwrap().join("1-in"), "").unwrap();
            fs::create_dir(rig.beside("in")).unwrap();
        });
        let line = test.delete_shown(&shown).unwrap();
        let words = cannot_come_back(&line, 0);
        assert!(words.contains(" is there again\n"), "{words}");
        assert_eq!(test.start(), std::slice::from_ref(&line));
    }

    fn takes_its_branch(rig: &Rig) {
        let repo = git2::Repository::open(&rig.root).unwrap();
        let mut branch = repo.find_reference("refs/heads/in").unwrap();
        branch.delete().unwrap();
    }

    fn leaves_a_file(rig: &Rig) {
        let left_out = rig.moved().unwrap().join("1-in");
        fs::create_dir_all(&left_out).unwrap();
        fs::write(left_out.join("late"), "late\n").unwrap();
    }

    fn takes_what_git_has(rig: &Rig) {
        let own = rig.root.join(".git/worktrees/in");
        fs::rename(own, rig.beside("own")).unwrap();
    }

    /// Something takes a part of it between the last step and the look at it.
    #[test]
    fn it_is_back_only_if_all_of_it_is() {
        type Takes = fn(&Rig);
        let all: [(&str, Takes, &[At]); 3] = [
            (
                "branch",
                takes_its_branch,
                &[At::HasGoneBack, At::IsMadeAgain],
            ),
            ("file", leaves_a_file, &[At::HasGoneBack, At::IsMadeAgain]),
            ("worktree", takes_what_git_has, &[At::IsMadeAgain]),
        ];
        for (what, takes, steps) in all {
            for step in steps {
                let about = format!("{what} at {step:?}");
                let mut test = two();
                let (mut files, refs) = (test.files(), test.refs());
                let shown = test.shown(&["in"]);
                let line = if *step == At::HasGoneBack {
                    test.rig.at(At::HasMoved, move |rig| {
                        let folder = rig.moved().unwrap().join("1");
                        fs::write(folder.join("new.txt"), "new\n").unwrap();
                        rig.at(At::HasGoneBack, takes);
                    });
                    files.insert("in/new.txt".into(), "new\n".into());
                    test.delete_shown(&shown).unwrap()
                } else {
                    let gone = test.delete_shown(&shown).unwrap();
                    files.retain(|name, _| !name.starts_with("in/target"));
                    test.rig.at(*step, takes);
                    test.undo(&gone)
                };
                assert!(test.rig.does.borrow().is_none(), "{about}");
                let is_told = matches!(hows(&line)[..], [How::CannotComeBack(words)] if words.contains("not there"));
                assert!(is_told, "{about}: {line:?}");
                match what {
                    "file" => {
                        files.insert("in/late".into(), "late\n".into());
                    }
                    "worktree" => {
                        let own = test.setup.repo.root.join(".git/worktrees/in");
                        fs::rename(test.setup.beside("own"), own).unwrap();
                    }
                    _ => {}
                }
                assert_eq!(hows(&test.undo(&line)), [&How::CameBack], "{about}");
                assert_eq!((test.files(), test.refs()), (files, refs), "{about}");
                assert_eq!(test.rig.moved(), None, "{about}");
            }
        }
    }

    /// By a program that goes on in the folder after it was moved. No file tells of either.
    #[test]
    fn a_commit_or_a_switch_at_the_last_moment_is_seen() {
        for is_commit in [false, true] {
            let mut test = two();
            test.git("branch other in");
            let (files, before) = (test.files(), test.setup.tip("in"));
            let shown = test.shown(&["in"]);
            test.rig.at(At::Removes, move |rig| {
                let folder = rig.moved().unwrap().join("1");
                let at = ["-C", folder.to_str().unwrap()];
                let does: &[&str] = match is_commit {
                    true => &[
                        "-c",
                        "user.name=a",
                        "-c",
                        "user.email=a@b",
                        "commit",
                        "-q",
                        "--allow-empty",
                        "-m",
                        "late",
                    ],
                    false => &["switch", "-q", "other"],
                };
                rig.git(&[&at, does].concat());
            });
            let line = test.delete_shown(&shown).unwrap();
            assert_eq!(hows(&line), [&How::Stays(Why::ChangedSince)]);
            assert_eq!(test.files(), files);
            assert_eq!(test.setup.tip("in") != before, is_commit);
            let folder = test.setup.beside("in");
            let on = test.setup.repo.git_in(&folder, "branch --show-current");
            assert_eq!(on, if is_commit { "in" } else { "other" });
        }
    }

    /// There is nothing else against either, before and after.
    #[test]
    fn another_commit_or_worktree_than_was_shown_is_seen() {
        let mut test = two();
        let first = test.setup.tip("bare");
        test.git("worktree add -q ../bare bare");
        let folder = test.setup.beside("bare");
        test.setup
            .repo
            .git_in(&folder, "commit -q --allow-empty -m more");
        test.git("worktree remove ../bare");
        test.setup.merge("bare");
        let refs = test.refs();
        let shown = test.shown(&["bare"]);
        let to = first.trim().to_string();
        test.rig.at(At::Kept, move |rig| {
            rig.git(&["update-ref", "refs/heads/bare", &to]);
        });
        let line = test.delete_shown(&shown).unwrap();
        assert_eq!(hows(&line), [&How::Stays(Why::ChangedSince)]);
        assert_eq!(test.setup.tip("bare"), first);
        assert_ne!(test.refs(), refs);

        let shown = test.shown(&["in"]);
        test.rig.at(At::Kept, |rig| {
            rig.git(&["worktree", "move", "../in", "../elsewhere"]);
        });
        let line = test.delete_shown(&shown).unwrap();
        assert_eq!(hows(&line), [&How::Stays(Why::ChangedSince)]);
        assert!(test.setup.beside("elsewhere/.env").exists());
    }

    #[test]
    fn what_the_trash_did_not_take_is_not_forgotten() {
        let mut test = two();
        let line = test.delete(&["in"]);
        let left_out = line.pieces[0].left_out.clone().unwrap();
        *test.rig.has_trash.borrow_mut() = false;
        *test.rig.now.borrow_mut() += DAY * 31;
        for _ in 0..2 {
            test.start();
            assert!(left_out.join(".env").exists());
            assert!(test.all_refs().contains("refs/lapce"));
        }
        *test.rig.has_trash.borrow_mut() = true;
        test.start();
        assert!(test.rig.beside("trash/1-in/.env").exists());
        assert!(!test.all_refs().contains("refs/lapce"));
        assert_eq!(test.rig.moved(), None);
    }

    #[test]
    fn the_commits_of_a_note_that_cannot_be_read_stay_for_thirty_days() {
        let mut test = two();
        let line = test.delete(&["in"]);
        let folder = fs::read_dir(test.rig.data().join("clean-up")).unwrap();
        let folder = folder.map(|entry| entry.unwrap().path()).next().unwrap();
        fs::write(folder.join(format!("{}.json", line.number)), "{").unwrap();
        test.cleaner().close(line.number).unwrap();
        for days in [0, 29] {
            *test.rig.now.borrow_mut() += DAY * days;
            assert_eq!(test.start(), []);
            assert!(test.all_refs().contains("refs/lapce"), "{days}");
        }
        *test.rig.now.borrow_mut() += DAY * 2;
        assert_eq!(test.start(), []);
        assert!(!test.all_refs().contains("refs/lapce"));
    }

    /// A person has made it again, and works on it there.
    #[test]
    fn an_undo_leaves_a_branch_to_the_worktree_that_has_it() {
        for is_killed in [false, true] {
            let mut test = two();
            let (mut files, refs) = (test.files(), test.refs());
            files.retain(|name, _| !name.starts_with("in/target"));
            let tip = test.setup.tip("in");
            let line = test.delete(&["in"]);
            if is_killed {
                test.rig.kill_at(At::HasAdded);
                let undo = || test.undo(&line);
                assert!(catch_unwind(AssertUnwindSafe(undo)).is_err());
            } else {
                test.git(&format!("branch in {}", tip.trim()));
            }
            test.git("worktree add -q ../other in");
            let before = (test.files(), test.git("worktree list"));
            let undone = test.undo(&line);
            assert_eq!(cannot_come_back(&undone, 0), super::CHECKED_OUT);
            let after = (test.files(), test.git("worktree list"));
            assert_eq!(after, before, "{is_killed}");
            test.git("worktree remove ../other");
            assert_eq!(hows(&test.undo(&line)), [&How::CameBack]);
            assert_eq!((test.files(), test.refs()), (files, refs));
        }
    }

    #[test]
    fn a_branch_that_is_rebased_elsewhere_stays() {
        let mut test = two();
        let refs = test.refs();
        let shown = test.shown(&["bare"]);
        test.rig.at(At::Unnames, |rig| {
            let args = ["worktree", "add", "-q", "--detach", "../other", "bare"];
            rig.git(&args);
            let rebase = rig.root.join(".git/worktrees/other/rebase-merge");
            fs::create_dir(&rebase).unwrap();
            fs::write(rebase.join("head-name"), "refs/heads/bare\n").unwrap();
        });
        let line = test.delete_shown(&shown).unwrap();
        let why = Why::Failed(super::CHECKED_OUT.to_string());
        assert_eq!(hows(&line), [&How::Stays(why)]);
        assert_eq!(test.refs(), refs);
    }

    #[test]
    fn two_that_wait_each_go_back_to_their_own_place() {
        for order in [[0, 1], [1, 0]] {
            let mut test = two();
            let folder = test.setup.merged("too");
            fs::write(folder.join(".env"), "KEY=2\n").unwrap();
            let (files, refs) = (test.files(), test.refs());
            let mut lines = Vec::new();
            for name in ["in", "too"] {
                let shown = test.shown(&[name]);
                test.rig.at(At::HasMoved, move |rig| {
                    fs::create_dir(rig.beside(name)).unwrap();
                    rig.app.borrow_mut().shown.push(id(name));
                });
                let line = test.delete_shown(&shown).unwrap();
                cannot_come_back(&line, 0);
                lines.push(line);
            }
            for n in order {
                let (name, line) = (["in", "too"][n], &lines[n]);
                fs::remove_dir(test.setup.beside(name)).unwrap();
                assert_eq!(hows(&test.undo(line)), [&How::CameBack], "{name}");
            }
            assert_eq!((test.files(), test.refs()), (files, refs));
            for name in ["in", "too"] {
                let folder = test.setup.beside(name);
                let on = test.setup.repo.git_in(&folder, "branch --show-current");
                assert_eq!(on.trim(), name);
            }
        }
    }

    #[test]
    fn what_a_disk_had_is_known_as_it_goes_away_again() {
        let mut test = one_on_a_disk();
        let [disk, away] = ["disk", "away"].map(|name| test.setup.beside(name));
        let shown = test.shown(&["in"]);
        test.rig.at(At::HasUnnamed, |rig| {
            fs::rename(rig.beside("disk"), rig.beside("away")).unwrap();
        });
        let line = test.delete_shown(&shown).unwrap();
        assert_eq!(line.pieces[0].left_out, None);
        fs::rename(&away, &disk).unwrap();
        let line = test.start().remove(0);
        assert!(line.pieces[0].left_out.is_some());
        fs::rename(&disk, &away).unwrap();
        assert_eq!(test.start(), std::slice::from_ref(&line));
        fs::rename(&away, &disk).unwrap();
        test.rig.goes_at_trash.set(true);
        assert!(test.cleaner().close(line.number).is_err());
        test.rig.goes_at_trash.set(false);
        assert_eq!(test.start(), std::slice::from_ref(&line));
        fs::rename(&away, &disk).unwrap();
        test.cleaner().close(line.number).unwrap();
        assert!(test.setup.beside("trash/1-in/.env").exists());
    }

    #[test]
    fn a_worktree_that_waits_on_a_disk_keeps_its_line_without_it() {
        for has_left_out in [false, true] {
            let mut test = one_on_a_disk();
            let [disk, away] = ["disk", "away"].map(|name| test.setup.beside(name));
            let shown = test.shown(&["in"]);
            test.rig.at(At::TookOut, move |rig| {
                fs::write(rig.beside("disk/in"), "").unwrap();
                let entries = fs::read_dir(rig.beside("disk")).unwrap();
                for entry in entries.map(|entry| entry.unwrap().path()) {
                    if entry.join("1").is_dir() {
                        fs::write(entry.join("1/new.txt"), "new\n").unwrap();
                    }
                }
                if has_left_out {
                    // git forgets it, and has its branch in another one.
                    fs::remove_dir_all(rig.root.join(".git/worktrees/in")).unwrap();
                    rig.git(&["worktree", "add", "-q", "../other", "in"]);
                }
            });
            let line = test.delete_shown(&shown).unwrap();
            cannot_come_back(&line, 0);
            assert_eq!(line.pieces[0].left_out, None, "that is not for the trash");
            fs::rename(&disk, &away).unwrap();
            assert!(test.cleaner().close(line.number).is_err());
            *test.rig.now.borrow_mut() += DAY * 31;
            let without = test.start();
            assert_eq!(without.len(), 1);
            assert_eq!(cannot_come_back(&without[0], 0), super::NO_DISK);
            let waits_in = &line.pieces[0].waits_in;
            assert!(waits_in.is_some());
            assert_eq!(&without[0].pieces[0].waits_in, waits_in);
            assert_eq!(test.start(), without, "it is no news");
            fs::rename(&away, &disk).unwrap();
            let with = test.start().remove(0);
            assert_ne!(cannot_come_back(&with, 0), super::NO_DISK);
            assert_eq!(&with.pieces[0].waits_in, waits_in);
            assert!(test.cleaner().close(line.number).is_err());
            test.nothing_waits_untold("");
        }
    }

    /// A person who does not need it deletes it, and can close the line.
    #[test]
    fn what_waited_and_was_deleted_holds_no_line() {
        let mut test = two();
        let shown = test.shown(&["in"]);
        test.rig.at(At::TookOut, |rig| {
            fs::create_dir(rig.beside("in")).unwrap();
            fs::write(rig.moved().unwrap().join("1/new.txt"), "new\n").unwrap();
        });
        let line = test.delete_shown(&shown).unwrap();
        assert!(line.pieces[0].waits_in.is_some());
        fs::remove_dir_all(test.rig.moved().unwrap()).unwrap();
        let line = test.start().remove(0);
        assert_eq!(line.pieces[0].waits_in, None);
        test.cleaner().close(line.number).unwrap();
        assert!(test.start().is_empty());
    }

    /// After an undo it comes back too, and does not only stay.
    #[test]
    fn one_that_waits_comes_back_with_the_others_once_there_is_room() {
        for is_undone in [false, true] {
            let mut test = two();
            let shown = test.shown(&["bare", "in"]);
            test.rig.at(At::TookOut, |rig| {
                fs::create_dir(rig.beside("in")).unwrap();
                fs::write(rig.moved().unwrap().join("2/new.txt"), "new\n").unwrap();
            });
            let line = test.delete_shown(&shown).unwrap();
            if is_undone {
                test.undo(&line);
            }
            fs::remove_dir(test.setup.beside("in")).unwrap();
            let line = test.start().remove(0);
            let expected = match is_undone {
                false => [&How::Gone, &How::Stays(Why::IsBack)],
                true => [&How::CameBack, &How::CameBack],
            };
            assert_eq!(hows(&line), expected);
            assert!(test.setup.beside("in/new.txt").exists());
            test.cleaner().close(line.number).unwrap();
        }
    }

    /// The line says where the worktree waits, and once it is closed nothing says so.
    #[test]
    fn a_worktree_that_waits_is_told_once_and_keeps_its_line() {
        let mut test = two();
        let files = test.files();
        let shown = test.shown(&["in"]);
        test.rig.at(At::TookOut, |rig| {
            fs::create_dir(rig.beside("in")).unwrap();
            fs::write(rig.moved().unwrap().join("1/new.txt"), "new\n").unwrap();
        });
        let line = test.delete_shown(&shown).unwrap();
        let aside = test.rig.moved().unwrap().join("1");
        let place = test.setup.beside("in");
        let said = |line: &CleanedUp| {
            let words = cannot_come_back(line, 0).to_string();
            let (first, second) = words.split_once('\n').unwrap();
            let at = first.strip_suffix(" is there again").unwrap();
            assert_eq!(real(Path::new(at)), real(&place), "{words}");
            let at = second.strip_prefix("Its worktree waits in ").unwrap();
            assert_eq!(real(Path::new(at)), real(&aside), "{words}");
            let waits_in = line.pieces[0].waits_in.as_ref().unwrap();
            assert_eq!(real(waits_in), real(&aside));
        };
        said(&line);
        said(&test.undo(&line));
        let closed = test.cleaner().close(line.number);
        let words = closed.unwrap_err().to_string();
        assert!(words.contains("Its worktree waits in "), "{words}");
        said(&test.start()[0]);
        fs::remove_dir(&place).unwrap();
        let closed = test.cleaner().close(line.number).unwrap();
        assert_eq!(hows(&closed), [&How::Stays(Why::IsBack)]);
        assert_eq!(closed.pieces[0].waits_in, None);
        test.nothing_waits_untold("");
        fs::remove_file(place.join("new.txt")).unwrap();
        assert_eq!(test.files(), files);
    }

    #[test]
    fn a_folder_that_was_deleted_with_all_in_it_ends_the_line() {
        for is_undone in [false, true] {
            for is_killed in [false, true] {
                let about = format!("{is_undone} {is_killed}");
                let mut test = two();
                let [disk, above] =
                    ["disk", "disk/a"].map(|name| test.setup.beside(name));
                fs::create_dir_all(&above).unwrap();
                test.git("worktree move ../in ../disk/a/in");
                test.rig.disk = Some(real(&disk));
                let shown = test.shown(&["in"]);
                if is_killed {
                    test.rig.kill_at(At::TookOut);
                }
                let line = test.delete_shown(&shown);
                fs::remove_dir_all(&above).unwrap();
                let told = test.start().remove(0);
                assert!(!told.is_going_on(), "{about}: {told:?}");
                let line = line.unwrap_or(told);
                if is_undone {
                    let undone = test.undo(&line);
                    let words = cannot_come_back(&undone, 0);
                    assert!(words.ends_with("is not there now"), "{about}: {words}");
                    assert_eq!(undone.pieces[0].left_out, None, "{about}");
                }
                let closed = test.cleaner().close(line.number).unwrap();
                assert_eq!(closed.pieces[0].left_out, None, "{about}");
                assert_eq!(test.start(), [], "{about}");
                *test.rig.now.borrow_mut() += DAY * 31;
                test.start();
                assert!(!test.all_refs().contains("refs/lapce"), "{about}");
            }
        }
    }

    /// git takes the short name of such a branch for an option, or for something else.
    #[test]
    fn a_branch_by_any_name_is_checked_out_again() {
        for name in ["-x", "--detach", "HEAD", "main~1", "refs/heads/in"] {
            // git makes none by such a name, and works with one that it finds.
            let is_name =
                git2::Reference::is_valid_name(&format!("refs/heads/{name}"));
            if !is_name {
                continue;
            }
            let mut test = two();
            test.git("config core.warnAmbiguousRefs false");
            let folder = test.setup.beside("in");
            let full = format!("refs/heads/{name}");
            test.git(&format!("update-ref {full} in"));
            test.setup
                .repo
                .git_in(&folder, &format!("symbolic-ref HEAD {full}"));
            let (files, refs) = (test.files(), test.refs());
            for step in [None, Some(At::HasMoved)] {
                let shown = test.shown(&[name]);
                if step.is_some() {
                    // git forgets it, and it gets a new entry.
                    test.rig.at(At::HasMoved, |rig| {
                        let entry = rig.root.join(".git/worktrees/in");
                        fs::remove_dir_all(entry).unwrap();
                    });
                }
                let line = test.delete_shown(&shown).unwrap();
                match step {
                    None => {
                        assert_eq!(hows(&line), [&How::Gone], "{name}");
                        let undone = test.undo(&line);
                        assert_eq!(hows(&undone), [&How::CameBack], "{name}");
                    }
                    Some(_) => {
                        assert!(
                            matches!(hows(&line)[..], [How::Stays(_)]),
                            "{name}: {line:?}"
                        )
                    }
                }
                let on = test.setup.repo.git_in(&folder, "symbolic-ref HEAD");
                assert_eq!(on, full, "{name}");
                assert_eq!(
                    (test.files(), test.refs()),
                    (files.clone(), refs.clone())
                );
                let status = test.setup.repo.git_in(&folder, "status --porcelain");
                assert_eq!(status, "", "{name}");
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_name_that_is_no_text_is_told_of_too() {
        use std::os::unix::ffi::OsStrExt;

        let mut test = two();
        let name = std::ffi::OsStr::from_bytes(b"k\xffy.env");
        let folder = test.setup.beside("in");
        fs::write(folder.join(name), "KEY=1\n").unwrap();
        fs::write(folder.join(".gitignore"), "target\n.env\nkept\n*.env\n").unwrap();
        test.setup.repo.git_in(&folder, "commit -q -a -m ignored");
        test.setup.merge("in");
        let line = test.delete(&["in"]);
        assert_eq!(hows(&line), [&How::Gone]);
        let names = &line.pieces[0].left_out_names;
        assert!(names.contains(&"k\u{fffd}y.env".to_string()), "{names:?}");
        assert_eq!(hows(&test.undo(&line)), [&How::CameBack]);
        assert!(folder.join(name).exists());
    }

    /// The worktree is not kept from its place by one file.
    #[test]
    fn a_file_written_anew_keeps_only_the_old_one_beside() {
        for step in [At::TookOut, At::Removes] {
            for (is_killed, is_closed) in
                [(false, false), (true, false), (false, true), (true, true)]
            {
                let mut test = two();
                let shown = test.shown(&["in"]);
                test.rig.at(step, move |rig| {
                    let file = rig.moved().unwrap().join("1/.env");
                    fs::write(file, "KEY=2\n").unwrap();
                    if is_killed {
                        panic_any(Killed);
                    }
                });
                let line = test.delete_shown(&shown);
                let line = line.unwrap_or_else(|| test.start().remove(0));
                let about = format!("{step:?} {is_killed}: {line:?}");
                let words = cannot_come_back(&line, 0);
                let folder = test.setup.beside("in");
                let old = test.rig.moved().unwrap().join("1-in/.env");
                let again = Path::new("in").join(".env");
                let again = format!("{} is there again", again.display());
                assert!(words.contains(&again), "{about}");
                assert!(
                    words.contains(&real(&old).display().to_string()),
                    "{about}"
                );
                let read = |file: &Path| fs::read_to_string(file).unwrap();
                assert_eq!(read(&folder.join(".env")), "KEY=2\n", "{about}");
                assert_eq!(read(&old), "KEY=1\n", "{about}");
                assert!(folder.join("a/kept/b/c").exists(), "{about}");
                assert!(folder.join("target/debug/x").exists(), "{about}");
                let status = test.setup.repo.git_in(&folder, "status --porcelain");
                assert_eq!(status, "", "{about}");
                let names = &line.pieces[0].left_out_names;
                assert_eq!(*names, [".env"], "the others are back: {about}");
                if is_closed {
                    test.cleaner().close(line.number).unwrap();
                    let trash = test.setup.beside("trash/1-in/.env");
                    assert_eq!(read(&trash), "KEY=1\n", "{about}");
                    assert_eq!(read(&folder.join(".env")), "KEY=2\n", "{about}");
                    test.nothing_waits_untold(&about);
                    continue;
                }
                fs::remove_file(folder.join(".env")).unwrap();
                assert_eq!(hows(&test.undo(&line)), [&How::CameBack], "{about}");
                assert_eq!(read(&folder.join(".env")), "KEY=1\n", "{about}");
                assert_eq!(test.rig.moved(), None, "{about}");
            }
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum BetweenUndos {
        Nothing,
        /// By git, or with a program that git knows nothing of.
        Moves,
        MovesByHand,
        DeletesIt,
        DeletesWhatIsBeside,
        Switches,
        Writes,
    }

    impl BetweenUndos {
        const ALL: [Self; 7] = [
            Self::Nothing,
            Self::Moves,
            Self::MovesByHand,
            Self::DeletesIt,
            Self::DeletesWhatIsBeside,
            Self::Switches,
            Self::Writes,
        ];

        /// Whether it could. What a person has written is in a file that git leaves out, so that
        /// git would delete it without a question.
        fn happens(self, test: &mut Test) -> bool {
            let [place, mine] = ["in", "mine"].map(|name| test.setup.beside(name));
            let beside = test.rig.moved();
            let is_there = place.join(".git").exists();
            if ![Self::Nothing, Self::DeletesWhatIsBeside].contains(&self) {
                if !is_there {
                    return false;
                }
                fs::create_dir_all(place.join("b")).unwrap();
                fs::write(place.join("b/.env"), "mine\n").unwrap();
            }
            match self {
                Self::Nothing | Self::Writes => {}
                Self::Moves => {
                    test.git("worktree move ../in ../mine");
                }
                Self::MovesByHand => rename(&place, &mine).unwrap(),
                Self::DeletesIt => {
                    patiently(|| fs::remove_dir_all(&place)).unwrap();
                }
                Self::DeletesWhatIsBeside => match beside {
                    Some(beside) => {
                        patiently(|| fs::remove_dir_all(&beside)).unwrap();
                    }
                    None => return false,
                },
                Self::Switches => {
                    test.setup
                        .repo
                        .git_in(&place, "symbolic-ref HEAD refs/heads/other");
                }
            }
            true
        }
    }

    #[test]
    fn what_the_line_says_of_an_undo_is_so() {
        for step in &EACH[OF_UNDO..] {
            for between in BetweenUndos::ALL {
                for has_start in [false, true] {
                    what_is_said_of_an_undo_is_so(*step, between, has_start);
                }
            }
        }
    }

    fn what_is_said_of_an_undo_is_so(
        step: At,
        between: BetweenUndos,
        has_start: bool,
    ) {
        use BetweenUndos::*;

        let about = format!("{step:?}, {between:?}, {has_start}");
        let mut test = two();
        test.git("branch other in");
        let (mut files, refs) = (test.files(), test.refs());
        files.retain(|name, _| !name.starts_with("in/target"));
        let commits = test.commits("--all --reflog");
        let line = test.delete(&["in"]);
        test.rig.kill_at(step);
        let undo = || test.undo(&line);
        assert!(catch_unwind(AssertUnwindSafe(undo)).is_err());
        if has_start {
            assert_eq!(hows(&test.start()[0]), [&How::Gone], "{about}");
        }
        if !between.happens(&mut test) {
            return;
        }
        let [place, mine] = ["in", "mine"].map(|name| test.setup.beside(name));
        let moved = [Moves, MovesByHand].contains(&between);
        let theirs = moved.then(|| contents(&mine));
        for _ in 0..2 {
            if has_start {
                test.start();
            }
            let undone = test.undo(&line);
            if let Some(theirs) = &theirs {
                assert_eq!(contents(&mine), *theirs, "{about}");
            }
            if between == Writes {
                assert!(place.join("b/.env").exists(), "{about}");
            }
            assert!(
                commits.is_subset(&test.commits("--all --reflog")),
                "{about}"
            );
            let is_back = undone.pieces[0].how == How::CameBack;
            match between {
                Nothing | MovesByHand | DeletesIt | Writes => {
                    let is_all_back = is_back || between == DeletesIt;
                    assert!(is_all_back, "{about}: {undone:?}");
                }
                // It had no mark yet, and was on no branch: another one is made.
                Moves if step == At::HasAdded => assert!(is_back, "{about}"),
                Moves => {
                    let words = cannot_come_back(&undone, 0);
                    assert!(words.contains("mine now"), "{about}: {words}");
                }
                Switches => assert!(!is_back, "{about}: {undone:?}"),
                DeletesWhatIsBeside => {
                    let words = cannot_come_back(&undone, 0);
                    assert!(words.contains("1-in"), "{about}: {words}");
                }
            }
            if is_back {
                let on = test.setup.repo.git_in(&place, "branch --show-current");
                assert_eq!(on, "in", "{about}");
                let status = test.setup.repo.git_in(&place, "status --porcelain");
                assert_eq!(status, "", "{about}");
                break;
            }
        }
        if between == Nothing {
            assert_eq!((test.files(), test.refs()), (files, refs), "{about}");
        }
        if [Nothing, MovesByHand, Writes].contains(&between) {
            assert_eq!(test.rig.moved(), None, "{about}");
        }
    }

    #[test]
    fn an_undo_does_not_end_the_line_of_one_that_waits_for_its_disk() {
        let mut test = two();
        let [disk, away] = ["disk", "away"].map(|name| test.setup.beside(name));
        fs::create_dir(&disk).unwrap();
        test.git("worktree move ../in ../disk/in");
        let (files, refs) = (test.files(), test.refs());
        let shown = test.shown(&["bare", "in"]);
        test.rig.kill_at(At::TookOut);
        assert_eq!(test.delete_shown(&shown), None);
        fs::rename(&disk, &away).unwrap();
        let line = test.start().remove(0);
        let undone = test.undo(&line);
        assert_eq!(hows(&undone), [&How::CameBack, &How::IsGoing]);
        assert!(test.cleaner().close(line.number).is_err());
        fs::rename(&away, &disk).unwrap();
        let line = test.start().remove(0);
        assert_eq!(hows(&line), [&How::CameBack, &How::Stays(Why::Ended)]);
        assert_eq!((test.files(), test.refs()), (files, refs));
    }

    /// As git for Windows ends them unless it is told otherwise.
    #[test]
    fn the_ends_of_the_lines_come_back_as_git_had_written_them() {
        let steps = EACH.iter().map(Some).chain([None]);
        for (n, step) in steps.enumerate() {
            let about = format!("{step:?}");
            let mut test = two();
            let folder = test.setup.beside("in");
            test.git("config core.autocrlf true");
            for name in test.setup.repo.git_in(&folder, "ls-files").lines() {
                fs::remove_file(folder.join(name)).unwrap();
            }
            test.setup.repo.git_in(&folder, "checkout -q .");
            let its = PathBuf::from("in/in.txt");
            let (mut files, refs) = (test.files(), test.refs());
            assert!(files[&its].contains(&b'\r'), "{:?}", files[&its]);
            files.retain(|name, _| !name.starts_with("in/target"));
            let shown = test.shown(&["in"]);
            let line = match step {
                Some(step) if n < OF_UNDO => {
                    test.rig.kill_at(*step);
                    let line = test.delete_shown(&shown);
                    line.or_else(|| test.start().pop())
                }
                _ => test.delete_shown(&shown),
            };
            if let Some(step) = step.filter(|_| n >= OF_UNDO) {
                test.rig.kill_at(*step);
                let line = line.as_ref().unwrap();
                let undo = AssertUnwindSafe(|| test.undo(line));
                let _ = catch_unwind(undo);
            }
            if let Some(line) = &line
                && hows(line) == [&How::Gone]
            {
                test.undo(line);
            }
            let mut now = test.files();
            now.retain(|name, _| !name.starts_with("in/target"));
            assert_eq!(now, files, "{about}");
            assert_eq!(test.refs(), refs, "{about}");
            let status = test.setup.repo.git_in(&folder, "status --porcelain=v2");
            assert_eq!(status, "", "{about}");
        }
    }

    #[test]
    fn a_move_that_git_did_not_write_down_needs_no_git() {
        let mut test = two();
        let (files, refs) = (test.files(), test.refs());
        let shown = test.shown(&["in"]);
        test.rig.at(At::Moves, |rig| {
            let to = rig.moved().unwrap().join("1");
            fs::rename(rig.beside("in"), to).unwrap();
            let own = rig.root.join(".git/worktrees/in");
            fs::write(own.join("locked"), "").unwrap();
            panic_any(Killed);
        });
        assert_eq!(test.delete_shown(&shown), None);
        assert_eq!(hows(&test.start()[0]), [&How::Stays(Why::Ended)]);
        assert_eq!((test.files(), test.refs()), (files, refs));
        assert_eq!(test.rig.moved(), None);
    }

    #[test]
    fn a_moved_worktree_that_was_switched_is_still_ours() {
        for step in [At::Moves, At::HasMoved, At::TookOut, At::Removes] {
            for is_killed in [false, true] {
                let about = format!("{step:?} {is_killed}");
                let mut test = two();
                test.git("branch other in");
                let (mut files, refs) = (test.files(), test.refs());
                files.insert("in/new.txt".into(), "new\n".into());
                let shown = test.shown(&["in"]);
                test.rig.at(step, move |rig| {
                    let head = rig.root.join(".git/worktrees/in/HEAD");
                    fs::write(head, "ref: refs/heads/other\n").unwrap();
                    let moved = rig.moved().unwrap().join("1");
                    let folder = match moved.exists() {
                        true => moved,
                        false => rig.beside("in"),
                    };
                    fs::write(folder.join("new.txt"), "new\n").unwrap();
                    if is_killed {
                        panic_any(Killed);
                    }
                });
                let line = test.delete_shown(&shown);
                let line = line.unwrap_or_else(|| test.start().remove(0));
                assert!(matches!(hows(&line)[..], [How::Stays(_)]), "{line:?}");
                assert_eq!((test.files(), test.refs()), (files, refs), "{about}");
                let folder = test.setup.beside("in");
                let on = test.setup.repo.git_in(&folder, "branch --show-current");
                assert_eq!(on, "other", "{about}");
                let all = test.git("worktree list --porcelain");
                assert_eq!(all.matches("worktree ").count(), 2, "{about}: {all}");
            }
        }
    }

    /// Something took its place, or its folder cannot be moved for a while.
    #[test]
    fn what_could_not_go_back_goes_back_by_an_undo_or_the_next_start() {
        for is_by_undo in [false, true] {
            for is_locked in [false, true] {
                // Root can move all.
                if is_locked && !can_be_locked() {
                    continue;
                }
                let about = format!("{is_by_undo} {is_locked}");
                let mut test = two();
                let (mut files, refs) = (test.files(), test.refs());
                files.insert("in/new.txt".into(), "new\n".into());
                let shown = test.shown(&["in"]);
                test.rig.at(At::HasMoved, move |rig| {
                    let beside = rig.moved().unwrap();
                    fs::write(beside.join("1/new.txt"), "new\n").unwrap();
                    match is_locked {
                        true => lock(&beside, true),
                        false => fs::create_dir(rig.beside("in")).unwrap(),
                    }
                });
                let line = test.delete_shown(&shown).unwrap();
                let number = line.number;
                let beside = test.rig.moved().unwrap();
                let place = real(&beside.join("1")).display().to_string();
                for line in [line, test.start().remove(0)] {
                    let words = cannot_come_back(&line, 0);
                    assert!(words.contains(&place), "{about}: {words}");
                    assert_eq!(line.pieces[0].left_out, None, "{about}");
                }
                match is_locked {
                    true => lock(&beside, false),
                    false => fs::remove_dir(test.setup.beside("in")).unwrap(),
                }
                let (line, how) = match is_by_undo {
                    true => (test.cleaner().undo(number).unwrap(), How::CameBack),
                    false => (test.start().remove(0), How::Stays(Why::IsBack)),
                };
                assert_eq!(hows(&line), [&how], "{about}");
                assert_eq!((test.files(), test.refs()), (files, refs), "{about}");
                assert_eq!(test.rig.moved(), None, "{about}");
            }
        }
    }

    #[test]
    fn what_fails_twice_by_the_same_is_said_once() {
        // Root can move all.
        if !can_be_locked() {
            return;
        }
        let mut test = two();
        let shown = test.shown(&["in"]);
        test.rig
            .at(At::LookedAgain, |rig| lock(&rig.moved().unwrap(), true));
        let line = test.delete_shown(&shown).unwrap();
        lock(&test.rig.moved().unwrap(), false);
        let words = cannot_come_back(&line, 0);
        let first = words.lines().next().unwrap();
        assert_eq!(words.matches(first).count(), 1, "{words}");
        assert_eq!(hows(&test.undo(&line)), [&How::CameBack]);
    }

    #[cfg(unix)]
    fn can_be_locked() -> bool {
        // SAFETY: it has no conditions.
        unsafe { libc::getuid() != 0 }
    }

    #[cfg(not(unix))]
    fn can_be_locked() -> bool {
        false
    }

    #[cfg(unix)]
    fn lock(folder: &Path, is_locked: bool) {
        let mode = if is_locked { 0o500 } else { 0o700 };
        let mode = std::os::unix::fs::PermissionsExt::from_mode(mode);
        fs::set_permissions(folder, mode).unwrap();
    }

    #[cfg(not(unix))]
    fn lock(_: &Path, _: bool) {}

    #[test]
    fn what_finder_writes_beside_the_worktrees_keeps_no_folder() {
        for is_undone in [false, true] {
            let mut test = two();
            let line = test.delete(&["in"]);
            let file = test.rig.moved().unwrap().join(".DS_Store");
            fs::write(file, b"\0\0\0\x01Bud1\0\0\x10\0").unwrap();
            match is_undone {
                true => test.undo(&line),
                false => test.cleaner().close(line.number).unwrap(),
            };
            assert_eq!(test.rig.moved(), None);
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Meanwhile {
        Nothing,
        /// A folder at the old place, or another worktree.
        Folder,
        Worktree,
        /// Of the worktree itself, wherever it is.
        Forgets,
        Locks,
        Switches,
        Writes,
        WritesLeftOut,
        Commits,
    }

    impl Meanwhile {
        const ALL: [Self; 9] = [
            Self::Nothing,
            Self::Folder,
            Self::Worktree,
            Self::Forgets,
            Self::Locks,
            Self::Switches,
            Self::Writes,
            Self::WritesLeftOut,
            Self::Commits,
        ];

        /// Whether it could.
        fn happens(self, rig: &Rig) -> bool {
            let place = rig.beside("in");
            let own = rig.root.join(".git/worktrees/in");
            let aside = rig.moved().map(|moved| moved.join("1"));
            let aside = aside.filter(|aside| aside.exists());
            let folder = aside.clone().unwrap_or_else(|| place.clone());
            let is_there = folder.exists() && own.exists();
            match self {
                Self::Nothing => {}
                Self::Folder | Self::Worktree if place.exists() => return false,
                Self::Folder => {
                    fs::create_dir(&place).unwrap();
                    fs::write(place.join("theirs"), "theirs\n").unwrap();
                }
                Self::Worktree => {
                    rig.git(&["worktree", "add", "-q", "../in", "other"]);
                }
                Self::Forgets if aside.is_none() || !is_there => return false,
                _ if !is_there => return false,
                Self::Forgets => fs::remove_dir_all(own).unwrap(),
                Self::Locks => fs::write(own.join("locked"), "").unwrap(),
                Self::Switches => {
                    fs::write(own.join("HEAD"), "ref: refs/heads/other\n").unwrap();
                }
                Self::Writes => {
                    fs::write(folder.join("mine.txt"), "mine\n").unwrap();
                }
                Self::WritesLeftOut => {
                    fs::create_dir_all(folder.join("b")).unwrap();
                    fs::write(folder.join("b/.env"), "mine\n").unwrap();
                }
                Self::Commits => {
                    let folder = folder.display().to_string();
                    let commit = "-c user.name=x -c user.email=x@example.invalid \
                                  commit -q --allow-empty -m mine";
                    let args = ["-C", &folder].into_iter();
                    let args: Vec<_> = args.chain(commit.split(' ')).collect();
                    rig.git(
                        &args
                            .into_iter()
                            .filter(|of| !of.is_empty())
                            .collect::<Vec<_>>(),
                    );
                }
            }
            true
        }

        fn is_over(self, test: &mut Test) {
            let place = test.setup.beside("in");
            match self {
                Self::Folder if place.join("theirs").exists() => {
                    assert_eq!(fs::read_dir(&place).unwrap().count(), 1);
                    fs::remove_dir_all(place).unwrap();
                }
                Self::Worktree => {
                    test.git("worktree remove ../in");
                }
                Self::Locks => {
                    let own = test.setup.repo.root.join(".git/worktrees/in/locked");
                    let _ = fs::remove_file(own);
                }
                _ => {}
            }
        }
    }

    /// Whatever comes at whichever step, and Lapce is killed there or not, and killed again as it
    /// puts things back: each commit and each file is somewhere, what the line says is so, and an
    /// undo brings back all of it once nothing is in its way.
    #[test]
    fn what_the_line_says_is_so() {
        let again = [
            None,
            Some(At::GoesBack),
            Some(At::HasGoneBack),
            Some(At::Adopts),
            Some(At::HasAdopted),
            Some(At::HasLinked),
        ];
        let mut cases = Vec::new();
        for step in &EACH[1..OF_UNDO] {
            for meanwhile in Meanwhile::ALL {
                cases.push((*step, meanwhile, false, None));
                let is_of_git =
                    [Meanwhile::Nothing, Meanwhile::Forgets].contains(&meanwhile);
                let again = if is_of_git { &again[..] } else { &again[..1] };
                for again in again {
                    cases.push((*step, meanwhile, true, *again));
                }
            }
        }
        let next = AtomicUsize::new(0);
        thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    while let Some(case) =
                        cases.get(next.fetch_add(1, Ordering::Relaxed))
                    {
                        what_is_said_is_so(*case);
                    }
                });
            }
        });
    }

    fn what_is_said_is_so(
        (step, meanwhile, is_killed, again): (At, Meanwhile, bool, Option<At>),
    ) {
        let about = format!("{step:?}, {meanwhile:?}, {is_killed}, {again:?}");
        let mut test = two();
        test.git("branch other in");
        let (mut files, refs) = (test.files(), test.refs());
        let commits = test.commits("--all --reflog");
        let shown = test.shown(&["in"]);
        let has_happened = Rc::new(RefCell::new(false));
        let has = has_happened.clone();
        test.rig.at(step, move |rig| {
            *has.borrow_mut() = meanwhile.happens(rig);
            if is_killed {
                panic_any(Killed);
            }
        });
        let line = test.delete_shown(&shown);
        if !*has_happened.borrow() {
            return;
        }
        let line = line.unwrap_or_else(|| {
            if let Some(again) = again {
                test.rig.kill_at(again);
                let _ = catch_unwind(AssertUnwindSafe(|| test.start()));
                *test.rig.does.borrow_mut() = None;
            }
            test.start().remove(0)
        });
        match meanwhile {
            Meanwhile::Writes => {
                files.insert("in/mine.txt".into(), "mine\n".into());
            }
            Meanwhile::WritesLeftOut => {
                files.insert("in/b/.env".into(), "mine\n".into());
            }
            _ => {}
        }
        let is_so = |test: &mut Test, line: &CleanedUp| {
            let left = test.commits("--all --reflog");
            assert!(commits.is_subset(&left), "{about}");
            let mine = test.git("log --all --format=%s").contains("mine");
            assert_eq!(mine, meanwhile == Meanwhile::Commits, "{about}");
            let there = test.files();
            let piece = &line.pieces[0];
            let place = test.setup.beside("in");
            let refs = test.refs();
            let has_branch = refs.contains("refs/heads/in=");
            for (name, text) in &files {
                let is_it = name.starts_with("in") && !name.starts_with("in/target");
                // git has those that are in a commit.
                let is_known = ["in/in.txt", "in/config.toml", "in/.gitignore"];
                if is_it && !is_known.iter().any(|of| name == Path::new(of)) {
                    let end = name.strip_prefix("in").unwrap();
                    let is_there = |(at, of): (&PathBuf, &Vec<u8>)| {
                        at.ends_with(end) && of == text
                    };
                    assert!(
                        there.iter().any(is_there),
                        "{name:?} {about}: {line:?}"
                    );
                }
            }
            match &piece.how {
                How::Gone => {
                    assert!(!has_branch, "{about}");
                    let left_out = piece.left_out.as_ref().expect(&about);
                    assert!(left_out.join(".env").exists(), "{about}");
                    false
                }
                How::Stays(_) | How::CameBack => {
                    assert!(has_branch, "{about}");
                    assert!(place.join(".env").exists(), "{about}: {line:?}");
                    assert!(place.join("in.txt").exists(), "{about}");
                    assert_eq!(piece.left_out, None, "{about}");
                    if let Some(left_over) = &piece.left_over {
                        fs::remove_dir_all(left_over.parent().unwrap()).unwrap();
                    }
                    assert_eq!(test.rig.moved(), None, "{about}");
                    let on = test.setup.repo.git_in(&place, "branch --show-current");
                    let on_other = meanwhile == Meanwhile::Switches
                        && matches!(piece.how, How::Stays(_));
                    assert_eq!(on, if on_other { "other" } else { "in" }, "{about}");
                    let all = test.git("worktree list --porcelain");
                    let count = all.matches("worktree ").count();
                    assert_eq!(count, 2, "{about}: {all}");
                    assert!(!all.contains("prunable"), "{about}: {all}");
                    true
                }
                How::CannotComeBack(words) => {
                    assert!(!words.is_empty(), "{about}");
                    false
                }
                how => panic!("{how:?} {about}"),
            }
        };
        let stays = is_so(&mut test, &line);
        if !stays {
            let undone = test.undo(&line);
            let is_back = is_so(&mut test, &undone);
            meanwhile.is_over(&mut test);
            if !is_back {
                let undone = test.undo(&line);
                assert!(is_so(&mut test, &undone), "{about}: {undone:?}");
            }
        } else {
            meanwhile.is_over(&mut test);
        }
        let mut left = test.files();
        if !stays {
            for all in [&mut left, &mut files] {
                all.retain(|name, _| !name.starts_with("in/target"));
            }
        }
        assert_eq!(left, files, "{about}");
        if meanwhile != Meanwhile::Commits {
            assert_eq!(test.refs(), refs, "{about}");
        }
    }

    #[test]
    fn a_note_that_cannot_be_read_is_told_of_until_it_is_closed() {
        let mut test = two();
        // No other worktree leads to the folder that it was in.
        let disk = test.setup.beside("disk");
        fs::create_dir(&disk).unwrap();
        test.git("worktree move ../in ../disk/in");
        let line = test.delete(&["in"]);
        let folder = fs::read_dir(test.rig.data().join("clean-up")).unwrap();
        let folder = folder.map(|entry| entry.unwrap().path()).next().unwrap();
        fs::write(folder.join(format!("{}.json", line.number)), "{").unwrap();
        let beside = disk.join(format!(".lapce-{}", line.number));
        *test.rig.now.borrow_mut() += DAY * 31;
        for _ in 0..2 {
            let told = test.start();
            assert_eq!(told.len(), 1);
            assert_eq!(
                (told[0].number, &told[0].pieces[..]),
                (line.number, &[][..])
            );
            let words = told[0].unread.as_ref().unwrap();
            assert_eq!(words.folders.len(), 1);
            assert_eq!(real(&words.folders[0]), real(&beside));
            assert_eq!(words.commits, format!("refs/lapce/undo/{}", line.number));
            assert!(words.record.is_file() && !words.why.is_empty());
            assert!(test.all_refs().contains("refs/lapce"));
        }
        assert!(test.cleaner().undo(line.number).is_err());
        test.cleaner().close(line.number).unwrap();
        assert!(beside.join("1-in/.env").exists());
        assert_eq!(test.start(), []);
        assert!(!test.all_refs().contains("refs/lapce"));
        // The next one has another number.
        assert!(test.delete(&["bare"]).number > line.number);
    }

    /// Of branches made by chance, all go that can, and Lapce is killed at some step or not, or their
    /// disk goes away. What a name or a log led to has a name that leads to it, each file is there or
    /// in a commit, and none is in a folder of Lapce once the line is gone.
    #[test]
    fn nothing_is_lost_of_any_repository() {
        let (mut gone, mut stay, mut closes) = (0, 0, 0);
        for seed in 1..=20_u64 {
            let has_disk = seed > 12;
            let mut random = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut below = move |n: u64| {
                random ^= random << 13;
                random ^= random >> 7;
                random ^= random << 17;
                random % n
            };
            let mut setup = Setup::new();
            let mut done = Vec::new();
            for n in 0..6 {
                let name = format!("b{n}");
                let folder = setup.branch(&name);
                let write = |file: &str, what: &str| {
                    let file = folder.join(file);
                    fs::create_dir_all(file.parent().unwrap()).unwrap();
                    fs::write(file, format!("{what} of {n} in {seed}\n")).unwrap();
                };
                if below(3) == 0 {
                    write("lost.txt", "a commit in the log alone");
                    setup.repo.git_in(&folder, "add -A");
                    setup.repo.git_in(&folder, "commit -q -m lost");
                    setup.repo.git_in(&folder, "reset -q --hard HEAD~1");
                    done.push(format!("{name} was reset"));
                }
                match below(4) {
                    0 => setup.repo.git(&format!("cherry-pick {name}")),
                    1 if n > 0 => {
                        let other = format!("b{}", below(n));
                        let words = format!("merge -q --no-ff --no-edit {other}");
                        setup.repo.git_in(&folder, &words);
                        done.push(format!("{name} has {other}"));
                        String::new()
                    }
                    2 => String::new(),
                    _ => setup
                        .repo
                        .git(&format!("merge -q --no-ff --no-edit {name}")),
                };
                for _ in 0..below(4) {
                    let does = below(9);
                    done.push(format!("{name}: {does}"));
                    match does {
                        0 => write(".env", "left out"),
                        1 => write("a/kept/b", "left out as a folder"),
                        2 => write("new.txt", "new"),
                        3 => write("config.toml", "changed"),
                        4 => {
                            setup.repo.git("config status.showUntrackedFiles no");
                            write("hidden.txt", "hidden");
                        }
                        5 => {
                            write("target/x", "built");
                            tag(&folder.join("target"));
                            let clone = folder.join("target/clone");
                            if below(3) == 0 && !clone.exists() {
                                let to =
                                    format!("clone -q . ../{name}/target/clone");
                                setup.repo.git(&to);
                            }
                        }
                        6 => {
                            let begin = "-c sequence.editor=true rebase -q -i \
                                         --exec false HEAD~1";
                            setup.repo.run(&folder, begin);
                        }
                        7 => {
                            let set = "sparse-checkout set --no-cone /*.txt";
                            setup.repo.run(&folder, set);
                        }
                        _ => {
                            let to = format!("worktree remove ../{name}");
                            if setup.repo.run(&setup.repo.root.clone(), &to).0 {
                                break;
                            }
                        }
                    }
                }
            }
            let mut test = Test::from(setup);
            let names: Vec<_> = (0..6).map(|n| format!("b{n}")).collect();
            let [disk, away] = ["disk", "away"].map(|name| test.setup.beside(name));
            if has_disk {
                fs::create_dir(&disk).unwrap();
                test.rig.disk = Some(real(&disk));
                for name in &names {
                    if test.setup.beside(name).exists() {
                        test.git(&format!("worktree move ../{name} ../disk/{name}"));
                    }
                }
            }
            let commits = test.commits("--all --reflog");
            let files = test.files();
            let work = names.iter().map(|name| DoneWork {
                id: id(name),
                pull_request: None,
            });
            test.setup.of.work = work.collect();
            let (of, machine) = (&test.setup.of, &test.setup.machine);
            let root = &test.setup.repo.root;
            let found = look(root, of, Bases::default(), machine).unwrap();
            let now = test.setup.now;
            let shown = found.into_iter().filter_map(|can_go| {
                let folder = can_go.worktree.as_ref();
                let walked =
                    folder.map(|folder| walk(folder, now, &mut || true).unwrap());
                let tick = can_go.tick(walked.as_ref()).unwrap();
                (tick != Tick::Never).then_some(ToGo { can_go, walked })
            });
            let shown: Vec<_> = shown.collect();
            let steps = &EACH[..OF_UNDO + 2];
            let step = steps.get(below(steps.len() as u64 * 2) as usize);
            // As it goes for one, and then for all that come after that.
            let at_disk = &EACH[2..OF_UNDO];
            let at_disk = at_disk[below(at_disk.len() as u64) as usize];
            let step = step.filter(|_| !has_disk);
            if let Some(step) = step {
                test.rig.kill_at(*step);
            } else if has_disk {
                test.rig.at(at_disk, |rig| {
                    fs::rename(rig.beside("disk"), rig.beside("away")).unwrap();
                });
            }
            let about = format!("{seed}, {step:?} {at_disk:?}: {done:#?}");
            let line = test.delete_shown(&shown);
            *test.rig.does.borrow_mut() = None;
            if away.exists() {
                let line = line.unwrap();
                let is_closed = test.cleaner().close(line.number).is_ok();
                if !is_closed {
                    *test.rig.now.borrow_mut() += DAY * 31;
                    assert_eq!(test.start().len(), 1, "{about}");
                    *test.rig.now.borrow_mut() -= DAY * 31;
                }
                fs::rename(&away, &disk).unwrap();
                // Nothing of those that had ended waited there.
                if is_closed {
                    test.nothing_waits_untold(&about);
                    continue;
                }
            }
            let line = test.start().pop().unwrap();
            for how in hows(&line) {
                match how {
                    How::Gone => gone += 1,
                    How::Stays(Why::Ended) => stay += 1,
                    How::Stays(_) | How::CannotComeBack(_) if has_disk => {}
                    _ => panic!("{how:?} in {about}"),
                }
            }
            let check = |test: &mut Test| {
                let left = test.commits("--all --reflog");
                assert!(commits.is_subset(&left), "{about}");
                let objects = test.git("rev-list --all --reflog --objects");
                let objects: HashSet<_> = objects
                    .lines()
                    .filter_map(|line| line.split(' ').next())
                    .collect();
                let there = test.files();
                for (name, text) in &files {
                    let blob = git2::ObjectType::Blob;
                    let id = git2::Oid::hash_object(blob, text).unwrap();
                    let is_there = there.values().any(|of| of == text)
                        || objects.contains(&id.to_string()[..]);
                    assert!(is_there, "{} in {about}", name.display());
                }
            };
            check(&mut test);
            if has_disk {
                let is_undone = below(3) == 0;
                if is_undone {
                    let _ = test.cleaner().undo(line.number);
                    assert_eq!(test.files(), files, "{about}");
                }
                let closed = test.cleaner().close(line.number);
                closes += usize::from(!is_undone && closed.is_ok());
                test.nothing_waits_untold(&about);
                check(&mut test);
                continue;
            }
            let of_undo = &EACH[OF_UNDO..];
            if let Some(step) = of_undo.get(below(10) as usize) {
                test.rig.kill_at(*step);
                let undo = AssertUnwindSafe(|| test.undo(&line));
                let _ = catch_unwind(undo);
                *test.rig.does.borrow_mut() = None;
                test.start();
                check(&mut test);
            }
            // A person takes some of those that are made for their own.
            let is_moved = seed % 2 == 0;
            let mut theirs = Vec::new();
            for name in names.iter().filter(|_| is_moved) {
                let folder = test.setup.beside(name);
                let to = test.setup.beside(&format!("mine-{name}"));
                if !folder.join(".git").exists() {
                    continue;
                }
                fs::write(folder.join(".env"), format!("mine of {name}\n")).unwrap();
                let git = format!("worktree move ../{name} ../mine-{name}");
                if test.setup.repo.run(&test.setup.repo.root.clone(), &git).0 {
                    theirs.push((contents(&to), to));
                }
            }
            for _ in 0..2 {
                // With all in its place it ends, and there is none for a second one.
                let _ = test.cleaner().undo(line.number);
                test.start();
                for (before, folder) in &theirs {
                    assert_eq!(contents(folder), *before, "{about}");
                }
            }
            if !is_moved {
                check(&mut test);
                assert_eq!(test.files(), files, "{about}");
            }
            let _ = test.cleaner().close(line.number);
            test.nothing_waits_untold(&about);
        }
        let about = format!("{gone} {stay} {closes}");
        assert!(gone > 8 && stay > 1 && closes > 1, "{about}");
    }
}
