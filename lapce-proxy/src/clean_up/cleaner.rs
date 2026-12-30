//! Deletes work that is done, and makes it again. What is only in the clone is kept: the commits by
//! one of Lapce's own, and what git leaves out in a folder beside the worktree. git deletes, not
//! Lapce, and it is never forced to.

use std::{
    collections::HashSet,
    fs::{self, File},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Result, anyhow, bail};
use git2::{Oid, Repository, Signature};
use lapce_core::process::Start;
use lapce_rpc::{
    clean_up::{
        AppHas, CanGo, CleanedUp, How, Piece, Reason, Tick, ToGo, Walked, WhatCanGo,
        Why,
    },
    source_control::WorkId,
};

use super::{
    Machine,
    folder::{self, LOOKS},
    is_checked_out, look,
    note::{Note, Noted, Notes, Step, Tree},
    walk::walk,
};
use crate::{
    dispatch::{WorkspaceRepository, git_message},
    github::Bases,
    new_worktree::{Known, of_no_repository, outlive_lapce, real},
};

/// As long as git keeps in its logs what nothing else leads to.
const KEPT_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Where a commit of Lapce's own keeps those of all that was deleted together.
const UNDO: &str = "refs/lapce/undo/";

/// What does not belong to the clone.
pub(super) trait Outside {
    fn app(&self) -> AppHas;
    fn machine(&self) -> Machine;
    fn now(&self) -> SystemTime;
    fn trash(&self, folder: &Path) -> Result<()>;
    fn tell(&self, line: &CleanedUp);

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
}

/// Works on the notes of one repository, and is alone in that.
pub(super) struct Cleaner<'a> {
    workspace: &'a Path,
    common: PathBuf,
    notes: Notes,
    at_github: Bases,
    outside: &'a dyn Outside,
    _lock: File,
}

/// A git that writes. It goes on if Lapce ends, so that it is not killed halfway with it.
fn git(folder: &Path, args: &[&str]) -> Result<()> {
    let mut command = Command::new("git");
    of_no_repository(&mut command);
    outlive_lapce(&mut command);
    let output = command
        .current_dir(folder)
        .args(LOOKS)
        .args(args)
        .start_for_output()?;
    if !output.status.success() {
        let words = String::from_utf8_lossy(&output.stderr);
        bail!("{}", words.trim());
    }
    Ok(())
}

fn text_of(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| anyhow!("{} is no text", path.display()))
}

fn is_there(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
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
        let notes = Notes::of(data, &common)?;
        let Some(lock) = notes.lock()? else {
            return Ok(None);
        };
        Ok(Some(Self {
            workspace,
            common,
            notes,
            at_github,
            outside,
            _lock: lock,
        }))
    }

    /// Writes down what goes, and keeps its commits. Nothing is deleted before both are done.
    pub(super) fn begin(&self, to_go: &[ToGo]) -> Result<Note> {
        let since = self.outside.now().duration_since(UNIX_EPOCH)?;
        let last = self.notes.all().last().map_or(0, |note| note.number);
        let number = (since.as_millis() as u64).max(last + 1);
        let worktrees = Known::all(&self.common);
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
            let tree = worktree.as_ref().map(|place| {
                let known = worktrees.iter().find(|known| known.folder == *place);
                let known = known.ok_or_else(|| {
                    anyhow!("{} is no worktree any more", place.display())
                })?;
                let above = place.parent().unwrap_or(place);
                let beside = above.join(format!(".lapce-{number}"));
                let n = n + 1;
                anyhow::Ok(Tree {
                    place: place.clone(),
                    aside: beside.join(n.to_string()),
                    left_out: beside.join(format!("{n}-{}", safe(short_of(branch)))),
                    own: known.own.clone(),
                    sparse: None,
                    config: None,
                })
            });
            Ok(Noted {
                piece: Piece {
                    id: id.clone(),
                    worktree: worktree.clone(),
                    size: to_go.walked.as_ref().map_or(0, |walked| walked.size),
                    how: How::Waits,
                    left_out: None,
                    left_over: None,
                },
                branch: branch.clone(),
                commit: commit.clone(),
                step: Step::Waits,
                tree: tree.transpose()?,
            })
        });
        let note = Note {
            number,
            repository: self.common.clone(),
            is_closed: false,
            pieces: noted.collect::<Result<_>>()?,
        };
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
        let tips = note.pieces.iter().map(|noted| Oid::from_str(&noted.commit));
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
            note.pieces[n].piece.how = How::IsGoing;
            self.outside.tell(&note.line());
            let how = self
                .delete(note, n, what, shown)
                .map_or_else(How::Stays, |()| How::Gone);
            self.has_ended(note, n, how);
        }
    }

    fn has_ended(&self, note: &mut Note, n: usize, how: How) {
        let noted = &mut note.pieces[n];
        noted.step = Step::Ended;
        noted.piece.how = how;
        let left_out = noted.tree.as_ref().map(|tree| tree.left_out.clone());
        noted.piece.left_out = left_out.filter(|left_out| is_there(left_out));
        if let Some(tree) = &noted.tree {
            tidy(tree);
        }
        // What is on the disk says as much, to a start that finds the note as it was.
        if let Err(err) = self.notes.write(note) {
            tracing::error!("{err:?}");
        }
        self.outside.tell(&note.line());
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
    ) -> Result<(), Why> {
        if !self.is_as_shown(what, shown, None).map_err(failed)? {
            return Err(Why::ChangedSince);
        }
        self.outside.at(At::Looked);
        if let Some(tree) = &mut note.pieces[n].tree {
            let read = |name: &str| fs::read(tree.own.join(name)).ok();
            (tree.sparse, tree.config) =
                (read("info/sparse-checkout"), read("config.worktree"));
        }
        self.step(note, n, Step::Moves).map_err(failed)?;
        if note.pieces[n].tree.is_some()
            && let Err(why) = self.remove_worktree(note, n, what, shown)
        {
            return Err(match self.go_back(&note.pieces[n]) {
                Ok(()) => why,
                Err(err) => failed(err),
            });
        }
        self.remove_branch(&note.pieces[n]).map_err(Why::Failed)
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
                    if let Ok(rest) = real(path).strip_prefix(&place) {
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
        if now.commit != of.commit || now.worktree.as_ref() != place {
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
        // It can be in a repository, which leaves it out by this.
        let made = fs::create_dir_all(beside)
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
        self.take_out(&tree, shown)?;
        self.outside.at(At::TookOut);
        self.step(note, n, Step::IsRemoved).map_err(failed)?;
        self.outside.at(At::Removes);
        let removed = self.git_removes(&tree);
        self.outside.at(At::HasRemoved);
        // git takes away its entry also where it could not delete all files.
        match (self.has_entry(&note.pieces[n]), is_there(&tree.aside)) {
            (false, false) => Ok(()),
            (false, true) => {
                note.pieces[n].piece.left_over = Some(tree.aside);
                Ok(())
            }
            (true, false) => self.git_removes(&tree).map_err(failed),
            (true, true) => {
                let none = || anyhow!("git has not removed it");
                Err(failed(removed.err().unwrap_or_else(none)))
            }
        }
    }

    fn move_worktree(&self, from: &Path, to: &Path) -> Result<()> {
        let args = ["worktree", "move", text_of(from)?, text_of(to)?];
        git(&self.common, &args)
    }

    fn git_removes(&self, tree: &Tree) -> Result<()> {
        git(&self.common, &["worktree", "remove", text_of(&tree.aside)?])
    }

    /// Moves what git leaves out from the worktree to its own folder, but for build folders.
    fn take_out(&self, tree: &Tree, shown: &ToGo) -> Result<(), Why> {
        let names = shown.can_go.reasons.iter().find_map(|reason| match reason {
            Reason::LeftOut(names) => Some(&names[..]),
            _ => None,
        });
        let names = names.unwrap_or_default();
        loop {
            let files = folder::files(&tree.aside).map_err(failed)?;
            let is_new =
                |path: &PathBuf| !names.contains(&path.display().to_string());
            if files.not_committed > 0 || files.left_out.iter().any(is_new) {
                return Err(Why::ChangedSince);
            }
            if files.left_out.is_empty() {
                return Ok(());
            }
            for path in files.left_out {
                let to = tree.left_out.join(&path);
                // One that has come by the same name since.
                if is_there(&to) {
                    return Err(Why::ChangedSince);
                }
                let above = to.parent().unwrap_or(&tree.left_out);
                let moved = fs::create_dir_all(above)
                    .and_then(|()| fs::rename(tree.aside.join(&path), &to));
                moved.map_err(|err| failed(err.into()))?;
            }
        }
    }

    /// Whether git has the worktree still, before or after it was moved.
    fn has_entry(&self, noted: &Noted) -> bool {
        let Some(tree) = &noted.tree else {
            return false;
        };
        let is_it = |known: &Known| {
            known.own == tree.own
                && [&tree.place, &tree.aside].contains(&&known.folder)
                && is_checked_out(&known.own, &noted.branch)
        };
        Known::all(&self.common).iter().any(is_it)
    }

    /// Where it is checked out, or comes back to.
    fn is_in_use(&self, branch: &str) -> bool {
        let worktrees = Known::all(&self.common).into_iter().map(|of| of.own);
        worktrees.chain([self.common.clone()]).any(|own| {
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

    /// If it cannot be, its worktree is made again.
    fn remove_branch(&self, noted: &Noted) -> Result<(), String> {
        self.outside.at(At::Unnames);
        let removed = match self.is_in_use(&noted.branch) {
            true => Err(anyhow!("It is checked out in another worktree")),
            false => {
                let args = ["update-ref", "--no-deref", "-d"];
                let args = [&args[..], &[&noted.branch, &noted.commit]].concat();
                git(&self.common, &args)
            }
        };
        self.outside.at(At::HasUnnamed);
        let is_gone = self.commit_of(&noted.branch);
        let is_gone = is_gone.is_ok_and(|commit| commit.is_none());
        let words = match removed {
            _ if is_gone => return Ok(()),
            Ok(()) => "git has not deleted the branch".to_string(),
            Err(err) => git_message(&err),
        };
        let Some(tree) = &noted.tree else {
            return Err(words);
        };
        Err(match self.make_worktree(noted, tree) {
            Ok(()) => words,
            Err(err) => format!("{words}\n{}", git_message(&err)),
        })
    }

    /// Puts the worktree back that was moved, with all that was in it.
    fn go_back(&self, noted: &Noted) -> Result<()> {
        let Some(tree) = &noted.tree else {
            return Ok(());
        };
        if !is_there(&tree.aside) {
            if is_there(&tree.place) {
                put_back(&tree.left_out, &tree.place)?;
            }
            return Ok(());
        }
        if !self.has_entry(noted) {
            return self.adopt(noted, tree);
        }
        let file = tree.aside.join(".git");
        if !is_there(&file) {
            fs::write(&file, format!("gitdir: {}\n", text_of(&tree.own)?))?;
        }
        // It has the old place if git was killed as it moved it.
        git(&self.common, &["worktree", "repair", text_of(&tree.aside)?])?;
        if noted.step == Step::IsRemoved {
            write_missing_files(&tree.aside)?;
        }
        put_back(&tree.left_out, &tree.aside)?;
        self.is_free(tree)?;
        self.move_worktree(&tree.aside, &tree.place)
    }

    fn is_free(&self, tree: &Tree) -> Result<()> {
        if is_there(&tree.place) {
            bail!("Something else is at {} now", tree.place.display());
        }
        Ok(())
    }

    /// git has forgotten the worktree that was moved. It gets a new entry, and no file is touched.
    fn adopt(&self, noted: &Noted, tree: &Tree) -> Result<()> {
        self.is_free(tree)?;
        self.add_worktree(noted, tree)?;
        fs::rename(tree.place.join(".git"), tree.aside.join(".git"))?;
        fs::remove_dir(&tree.place)?;
        fs::rename(&tree.aside, &tree.place)?;
        git(&tree.place, &["read-tree", "-m", "HEAD"])?;
        put_back(&tree.left_out, &tree.place)
    }

    /// One without files. Nothing is checked out, so that no hook writes into it.
    fn add_worktree(&self, noted: &Noted, tree: &Tree) -> Result<()> {
        let place = text_of(&tree.place)?;
        let args = ["worktree", "add", "-q", "--no-checkout", "--", place];
        let args = [&args[..], &[short_of(&noted.branch)]].concat();
        git(&self.common, &args)?;
        let own = Repository::open(&tree.place)?.path().to_path_buf();
        if let Some(sparse) = &tree.sparse {
            fs::create_dir_all(own.join("info"))?;
            fs::write(own.join("info/sparse-checkout"), sparse)?;
        }
        if let Some(config) = &tree.config {
            fs::write(own.join("config.worktree"), config)?;
        }
        Ok(())
    }

    /// Makes the worktree from its branch, with what git had left out. It goes on with one that was
    /// begun, and no file that is there is written over.
    fn make_worktree(&self, noted: &Noted, tree: &Tree) -> Result<()> {
        self.outside.at(At::MakesAgain);
        let worktrees = Known::all(&self.common);
        let begun = worktrees.iter().find(|known| {
            known.folder == tree.place && is_checked_out(&known.own, &noted.branch)
        });
        let is_whole = begun.is_some_and(|known| known.own.join("index").exists());
        if begun.is_none() {
            self.is_free(tree)?;
            self.add_worktree(noted, tree)?;
        }
        self.outside.at(At::HasAdded);
        if !is_whole {
            git(&tree.place, &["read-tree", "-m", "HEAD"])?;
        }
        write_missing_files(&tree.place)?;
        put_back(&tree.left_out, &tree.place)
    }
}

impl Cleaner<'_> {
    /// Makes all again that is gone.
    pub(super) fn undo(&self, number: u64) -> Result<CleanedUp> {
        let mut note = self.note(number)?;
        self.settle(&mut note);
        for n in 0..note.pieces.len() {
            let noted = &note.pieces[n];
            if !matches!(noted.piece.how, How::Gone | How::CannotComeBack(_)) {
                continue;
            }
            let how = match self.make_again(noted) {
                Ok(()) => How::CameBack,
                Err(err) => How::CannotComeBack(git_message(&err)),
            };
            self.has_ended(&mut note, n, how);
        }
        self.forget_if_whole(&note)?;
        Ok(note.line())
    }

    fn make_again(&self, noted: &Noted) -> Result<()> {
        let short = short_of(&noted.branch);
        match self.commit_of(&noted.branch)? {
            None => {
                let none = "0".repeat(noted.commit.len());
                let args = ["update-ref", &noted.branch, &noted.commit, &none];
                git(&self.common, &args)?;
            }
            // By an undo that did not end.
            Some(commit) if commit == noted.commit => {}
            Some(_) => bail!("There is another branch {short} now"),
        }
        match &noted.tree {
            Some(tree) => self.make_worktree(noted, tree),
            None => Ok(()),
        }
    }

    /// Nothing is kept for what is there again.
    fn forget_if_whole(&self, note: &Note) -> Result<()> {
        let is_whole = |noted: &Noted| {
            !matches!(noted.piece.how, How::Gone | How::CannotComeBack(_))
                && noted.piece.left_out.is_none()
        };
        if note.pieces.iter().all(is_whole) {
            self.forget(note)?;
        }
        Ok(())
    }

    fn forget(&self, note: &Note) -> Result<()> {
        let repo = Repository::open(&self.common)?;
        match repo.find_reference(&format!("{UNDO}{}", note.number)) {
            Ok(mut kept) => kept.delete()?,
            Err(err) if err.code() == git2::ErrorCode::NotFound => {}
            Err(err) => return Err(err.into()),
        }
        self.notes.remove(note.number)
    }

    /// What git had left out goes to the trash, and there is no undo from then on. The commits stay
    /// until their time is over.
    pub(super) fn close(&self, number: u64) -> Result<CleanedUp> {
        let mut note = self.note(number)?;
        self.settle(&mut note);
        for noted in &mut note.pieces {
            let Some(left_out) = &noted.piece.left_out else {
                continue;
            };
            match self.outside.trash(left_out) {
                Ok(()) => noted.piece.left_out = None,
                Err(err) => tracing::error!("{}: {err:?}", left_out.display()),
            }
            noted.tree.as_ref().inspect(|tree| tidy(tree));
        }
        note.is_closed = true;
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
            git(
                &self.common,
                &["config", "--local", "--remove-section", &section],
            )?;
        }
        Ok(())
    }

    fn note(&self, number: u64) -> Result<Note> {
        let all = self.notes.all();
        let note = all.into_iter().find(|note| note.number == number);
        note.ok_or_else(|| anyhow!("Nothing is known of it any more"))
    }

    /// Brings to an end what was not, and lets go of what has been kept for long enough. Gives the
    /// lines that a person has not closed.
    pub(super) fn start(&self) -> Vec<CleanedUp> {
        let mut open = Vec::new();
        for mut note in self.notes.all() {
            self.settle(&mut note);
            let made = UNIX_EPOCH + Duration::from_millis(note.number);
            let age = self.outside.now().duration_since(made);
            let line = note.line();
            if !line.is_going_on() && age.is_ok_and(|age| age > KEPT_FOR) {
                let ended = self.close(note.number).and_then(|line| {
                    let is_all = line.pieces.iter().all(|of| of.left_out.is_none());
                    if is_all { self.forget(&note) } else { Ok(()) }
                });
                if let Err(err) = ended {
                    tracing::error!("{err:?}");
                }
            } else if !note.is_closed {
                open.push(line);
            }
        }
        open
    }

    /// Goes by what is there, and not by how far the note says it came.
    fn settle(&self, note: &mut Note) {
        for n in 0..note.pieces.len() {
            let noted = &mut note.pieces[n];
            let how = match noted.step {
                Step::Ended => continue,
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
    }

    /// None if its disk is not there now.
    fn settle_one(&self, note: &mut Note, n: usize) -> Option<How> {
        let noted = &note.pieces[n];
        if let Some(tree) = &noted.tree {
            if !tree.place.parent().is_some_and(Path::is_dir) {
                return None;
            }
            let is_removed = noted.step == Step::IsRemoved;
            let (has_entry, is_aside) =
                (self.has_entry(noted), is_there(&tree.aside));
            let is_moved_back = !is_aside && is_there(&tree.place);
            if !is_removed || is_moved_back || has_entry && is_aside {
                let back = self.go_back(noted);
                let lost = !is_there(&tree.place);
                return Some(How::Stays(match back {
                    Ok(()) if lost => {
                        failed(anyhow!("{} is gone", tree.place.display()))
                    }
                    Ok(()) => Why::Ended,
                    Err(err) => failed(err),
                }));
            }
            if has_entry && let Err(err) = self.git_removes(tree) {
                tracing::error!("{err:?}");
            }
            if is_aside {
                let aside = tree.aside.clone();
                note.pieces[n].piece.left_over = Some(aside);
            }
        }
        let noted = &note.pieces[n];
        Some(match self.remove_branch(noted) {
            Ok(()) => How::Gone,
            Err(words) => How::Stays(Why::Failed(words)),
        })
    }
}

/// The folder of git, which all worktrees of a clone share.
pub(super) fn common_of(workspace: &Path) -> Result<PathBuf> {
    let repo = WorkspaceRepository::of(workspace)?.repo;
    Ok(repo.commondir().canonicalize()?)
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
    for noted in &note.pieces {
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
    for noted in &note.pieces {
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

/// Writes those from the index that are not there.
fn write_missing_files(worktree: &Path) -> Result<()> {
    // git ends with an error if one is there already.
    let written = git(worktree, &["checkout-index", "-a", "-q", "-u"]);
    if folder::has_missing_files(worktree)? {
        return Err(written
            .err()
            .unwrap_or_else(|| anyhow!("git has not written all files")));
    }
    Ok(())
}

/// Moves all that is in `from` into `to`, and nothing over what is there.
fn put_back(from: &Path, to: &Path) -> Result<()> {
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
            false => fs::rename(&own, &place).map_err(anyhow::Error::from),
            true if is_folder(&own) && is_folder(&place) => put_back(&own, &place),
            true => Err(anyhow!(
                "Something else is at {} now, and what was there is at {}",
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
        None => Ok(fs::remove_dir(from)?),
    }
}

/// Takes away what Lapce has made beside a worktree, if nothing is in it any more.
fn tidy(tree: &Tree) {
    let beside = tree.beside();
    let _ = fs::remove_dir(&tree.left_out);
    let entries = fs::read_dir(beside).into_iter().flatten().flatten();
    let mut names = entries.map(|entry| entry.file_name());
    if names.all(|name| name == ".gitignore") {
        let _ = fs::remove_file(beside.join(".gitignore"));
        let _ = fs::remove_dir(beside);
    }
}

/// Whether work is deleted just now that has `folder` for its worktree, or for where that is
/// meanwhile, or that has it in there.
pub(crate) fn is_being_cleaned_up(data: &Path, folder: &Path) -> bool {
    let folder = real(folder);
    let is_in = |tree: &Tree| {
        [&tree.place, &tree.aside]
            .into_iter()
            .any(|of| folder.starts_with(real(of)))
    };
    Notes::everywhere(data).iter().any(|note| {
        note.pieces.iter().any(|noted| {
            noted.step != Step::Ended && noted.tree.as_ref().is_some_and(is_in)
        })
    })
}
