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
    folder::{self, git_program, is_finders},
    is_checked_out, look,
    note::{Note, Noted, Notes, Step, Tree},
    walk::walk,
};
use crate::{
    dispatch::{WorkspaceRepository, git_message},
    github::Bases,
    new_worktree::{Known, outlive_lapce, real},
    review::all_default_branches,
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
    lock: File,
}

/// Not by closing it alone: a program that is started just now has it too, for a moment.
impl Drop for Cleaner<'_> {
    fn drop(&mut self) {
        if let Err(err) = self.lock.unlock() {
            tracing::error!("{err:?}");
        }
    }
}

/// A git that writes. It goes on if Lapce ends, so that it is not killed halfway with it.
fn git(common: &Path, args: &[&str]) -> Result<()> {
    let mut command = git_program();
    command.current_dir(common).args(args);
    done(command)
}

/// One that writes into a worktree.
fn git_at(at: folder::At, args: &[&str]) -> Result<()> {
    let mut command = git_program();
    at.tell(&mut command);
    command.args(args);
    done(command)
}

fn done(mut command: Command) -> Result<()> {
    outlive_lapce(&mut command);
    let output = command.start_for_output()?;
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

/// git writes the real path of a worktree down as it moves it, and one above it can be a link.
fn is_same(one: &Path, other: &Path) -> bool {
    real(one) == real(other)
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
            lock,
        }))
    }

    /// Writes down what goes, and keeps its commits. Nothing is deleted before both are done.
    pub(super) fn begin(&self, what: &WhatCanGo, to_go: &[ToGo]) -> Result<Note> {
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
                last_at_github: what
                    .work
                    .iter()
                    .find(|work| work.id == *id)
                    .and_then(|work| work.pull_request.as_ref())
                    .map(|of| of.head_commit.clone()),
                is_as_others: to_go.can_go.reasons.contains(&Reason::MergedAsOthers),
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
        noted.piece.left_out = left_out.filter(|left_out| has_more(left_out));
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
        self.remove_branch(note.number, &note.pieces[n])
            .map_err(Why::Failed)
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
        let args = ["worktree", "remove", text_of(&tree.aside)?];
        let args = [folder::by_its_cases(&tree.aside), &args].concat();
        git(&self.common, &args)
    }

    /// Moves what git leaves out from the worktree to its own folder, but for build folders.
    fn take_out(&self, tree: &Tree, shown: &ToGo) -> Result<(), Why> {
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
            for path in files.left_out.into_iter().chain(files.finders) {
                let to = tree.left_out.join(&path);
                // One that has come by the same name since.
                if is_there(&to) && !is_finders(&to) {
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
                && [&tree.place, &tree.aside]
                    .into_iter()
                    .any(|of| is_same(of, &known.folder))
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
        if self.is_in_use(&noted.branch) {
            bail!("It is checked out in another worktree");
        }
        if !self.is_somewhere_else(number, noted)? {
            bail!("Its commits are nowhere else any more");
        }
        let args = ["update-ref", "--no-deref", "-d"];
        let args = [&args[..], &[&noted.branch, &noted.commit]].concat();
        git(&self.common, &args)
    }

    /// If it cannot be, its worktree is made again.
    fn remove_branch(&self, number: u64, noted: &Noted) -> Result<(), String> {
        self.outside.at(At::Unnames);
        let removed = self.unname(number, noted);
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
        let back = self.move_back(noted);
        let aside = noted.tree.as_ref().map(|tree| &tree.aside);
        match (back, aside.filter(|aside| is_there(aside))) {
            (Err(err), Some(aside)) => bail!(
                "{}\nIts worktree is at {} now",
                git_message(&err),
                aside.display()
            ),
            (back, _) => back,
        }
    }

    fn move_back(&self, noted: &Noted) -> Result<()> {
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
        read_index(&tree.place)?;
        put_back(&tree.left_out, &tree.place)
    }

    /// One without files. Nothing is checked out, so that no hook writes into it.
    fn add_worktree(&self, noted: &Noted, tree: &Tree) -> Result<()> {
        let place = text_of(&tree.place)?;
        let args = ["worktree", "add", "-q", "--no-checkout", "--", place];
        let args = [&args[..], &[short_of(&noted.branch)]].concat();
        git(&self.common, &args)?;
        let own = own_of(&tree.place)?;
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
            is_same(&known.folder, &tree.place)
                && is_checked_out(&known.own, &noted.branch)
        });
        let is_whole = begun.is_some_and(|known| known.own.join("index").exists());
        if begun.is_none() {
            self.is_free(tree)?;
            self.add_worktree(noted, tree)?;
        }
        self.outside.at(At::HasAdded);
        if !is_whole {
            read_index(&tree.place)?;
        }
        write_missing_files(&tree.place)?;
        put_back(&tree.left_out, &tree.place)
    }
}

impl Cleaner<'_> {
    /// Makes all again that is gone.
    pub(super) fn undo(&self, number: u64) -> Result<CleanedUp> {
        let mut note = self.note(number)?;
        if note.is_closed {
            bail!("There is nothing to undo any more");
        }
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
        // The commits that only git's logs had led to are kept still, as those are gone.
        note.is_closed = note.pieces.iter().all(|noted| {
            !matches!(noted.piece.how, How::Gone | How::CannotComeBack(_))
                && noted.piece.left_out.is_none()
        });
        if note.is_closed {
            self.notes.write(&note)?;
        }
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
                if let Some(tree) = &noted.tree
                    && is_there(&tree.left_out)
                    && !has_more(&tree.left_out)
                {
                    let _ = fs::remove_dir_all(&tree.left_out);
                    tidy(tree);
                }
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
        Some(match self.remove_branch(note.number, noted) {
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

/// Gives a worktree without an index that of its commit, and writes no file.
fn read_index(worktree: &Path) -> Result<()> {
    let own = own_of(worktree)?;
    let at = folder::At {
        own: &own,
        folder: worktree,
    };
    git_at(at, &["read-tree", "HEAD"])?;
    // Marks what a sparse checkout leaves out, which the first does not.
    git_at(at, &["read-tree", "-m", "-u", "HEAD"])
}

fn own_of(worktree: &Path) -> Result<PathBuf> {
    Ok(Repository::open(worktree)?.path().to_path_buf())
}

/// Writes those from the index that are not there.
fn write_missing_files(worktree: &Path) -> Result<()> {
    let own = own_of(worktree)?;
    let at = folder::At {
        own: &own,
        folder: worktree,
    };
    // git ends with an error if one is there already.
    let written = git_at(at, &["checkout-index", "-a", "-q", "-u"]);
    if folder::has_missing_files(at)? {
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
            true if is_finders(&own) && is_finders(&place) => {
                fs::remove_file(&own).map_err(anyhow::Error::from)
            }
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

#[cfg(test)]
mod tests {
    use std::{
        cell::RefCell,
        collections::{BTreeMap, HashSet},
        fs,
        panic::{AssertUnwindSafe, catch_unwind, panic_any},
        path::{Path, PathBuf},
        rc::Rc,
        time::{Duration, SystemTime},
    };

    use anyhow::{Result, bail};
    use lapce_rpc::{
        clean_up::{
            AppHas, CleanedUp, DoneWork, How, ItsPullRequest, Tick, ToGo, Why,
        },
        github::PullRequestState,
    };

    use super::{At, Cleaner, Outside, is_being_cleaned_up};
    use crate::{
        clean_up::{
            Machine, look,
            tests::{Setup, id, tag},
            walk::walk,
        },
        github::Bases,
        new_worktree::real,
        piece_of_work::tests::contents,
    };

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    const EACH: [At; 13] = [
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
    ];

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
            if !*self.has_trash.borrow() {
                bail!("There is no trash");
            }
            let trash = self.beside("trash");
            fs::create_dir_all(&trash)?;
            Ok(fs::rename(folder, trash.join(folder.file_name().unwrap()))?)
        }

        fn tell(&self, line: &CleanedUp) {
            self.told.borrow_mut().push(line.clone());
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

    struct Test {
        setup: Setup,
        rig: Rig,
    }

    impl Test {
        fn of(setup: Setup) -> Self {
            let rig = Rig {
                root: setup.repo.root.clone(),
                app: RefCell::new(setup.of.app.clone()),
                machine: RefCell::new(setup.machine.clone()),
                now: RefCell::new(setup.now),
                does: RefCell::new(None),
                has_trash: RefCell::new(true),
                told: RefCell::new(Vec::new()),
            };
            Self { setup, rig }
        }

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
            let of = &self.setup.of;
            let machine = &self.setup.machine;
            let found = look(&self.setup.repo.root, of, Bases::default(), machine);
            let shown: Vec<_> = found
                .unwrap()
                .into_iter()
                .map(|can_go| {
                    let folder = can_go.worktree.as_ref();
                    let walked = folder.map(|folder| {
                        walk(folder, self.setup.now, &mut || true).unwrap()
                    });
                    ToGo { can_go, walked }
                })
                .collect();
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

        fn git(&mut self, words: &str) -> String {
            self.setup.repo.git(words)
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
        Test::of(setup)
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
        assert_eq!(line.pieces[0].left_over, None);
        assert!(line.pieces[0].size > 0);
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
        assert!(test.cleaner().undo(line.number).is_err());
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
            let mut test = Test::of(setup);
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
        fs::write(
            &gitdir,
            format!(
                "{file}
"
            ),
        )
        .unwrap();
        fs::write(
            setup.beside("link").join("in/.env"),
            "KEY=1
",
        )
        .unwrap();
        let mut test = Test::of(setup);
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
            fs::write(
                &gitdir,
                format!(
                    "{file}
"
                ),
            )
            .unwrap();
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
            assert!(matches!(hows(&line)[..], [How::Stays(_)]), "{line:?}");
            test.setup.tip(name);
            let own = test.setup.repo.root.join(".git/worktrees/other");
            fs::remove_dir_all(own).unwrap();
            fs::remove_dir_all(test.setup.beside("other")).unwrap();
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
                let is_of_undo = [At::MakesAgain, At::HasAdded].contains(&step);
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
        let is_it = |words: &str| {
            let place = words.strip_prefix("Something else is at ")?;
            Some(real(Path::new(place.strip_suffix(" now")?)))
        };
        assert_eq!(is_it(of_in), Some(real(&folder)), "{of_in}");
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
        assert!(test.cleaner().undo(tip).is_err(), "all of it is back");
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
            let moved = test.rig.moved().map(|moved| moved.join("1"));
            assert_eq!(moved.is_some(), step == At::Removes, "it cannot go back");
            fs::remove_file(test.rig.root.join(".git/worktrees/in/locked")).unwrap();
            if let Some(moved) = moved {
                let (_, place) = words.split_once("Its worktree is at ").unwrap();
                let place = place.strip_suffix(" now").unwrap();
                assert_eq!(real(Path::new(place)), real(&moved));
                let moved = moved.display().to_string();
                test.git(&format!("worktree move {moved} ../in"));
                fs::remove_dir_all(test.rig.moved().unwrap()).unwrap();
                fs::write(test.setup.beside("in/.env"), "KEY=1\n").unwrap();
                fs::create_dir_all(test.setup.beside("in/a/kept/b")).unwrap();
                let c = test.setup.beside("in/a/kept/b/c");
                fs::write(c, "kept\n").unwrap();
            }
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
        let mut shown = test.shown(&["in"]);
        shown[0].can_go.commit = "0123456789012345678901234567890123456789".into();
        assert!(test.cleaner().begin(&test.setup.of, &shown).is_err());
        assert_eq!(test.start(), [], "no note stays");
        let shown = test.shown(&["in"]);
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
    /// Of branches made by chance, all go that can, and Lapce is killed at some step or not. What a
    /// name or a log led to has a name that leads to it, and each file is there or in a commit.
    #[test]
    fn nothing_is_lost_of_any_repository() {
        let (mut gone, mut stay) = (0, 0);
        for seed in 1..=12_u64 {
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
            let mut test = Test::of(setup);
            let commits = test.commits("--all --reflog");
            let files = test.files();
            let names: Vec<_> = (0..6).map(|n| format!("b{n}")).collect();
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
            let step = EACH.get(below(EACH.len() as u64 * 2) as usize);
            if let Some(step) = step {
                test.rig.kill_at(*step);
            }
            let about = format!("{seed}, {step:?}: {done:#?}");
            test.delete_shown(&shown);
            *test.rig.does.borrow_mut() = None;
            let line = test.start().pop().unwrap();
            for how in hows(&line) {
                match how {
                    How::Gone => gone += 1,
                    How::Stays(Why::Ended) => stay += 1,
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
            test.undo(&line);
            check(&mut test);
            assert_eq!(test.files(), files, "{about}");
        }
        assert!(gone > 8 && stay > 1, "{gone} {stay}");
    }
}
