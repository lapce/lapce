//! New worktrees for branches. git's own command makes them, so that its hooks and filters run.

use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Seek},
    path::{Component, Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow, bail};
use git2::Repository;
use lapce_core::directory::Directory;
#[cfg(unix)]
use lapce_core::process::Start;
use lapce_rpc::{
    github::clean,
    source_control::{
        MadeWorktree, NewWorktree, NotMade, PlaceOfWorktree, WorktreeOf,
    },
};

#[cfg(windows)]
use windows_sys::Win32::System::Threading::{
    CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW,
};

#[cfg(windows)]
use crate::job::Job;
use crate::{
    dispatch::{WorkspaceRepository, git_message},
    github,
};

/// Where the worktrees go unless a setting has another folder.
const FOLDER: &str = "../{repository}.worktrees";

/// The variables that tell git of a repository, by `git rev-parse --local-env-vars`. They are set
/// where git has started Lapce, as its editor.
const OF_A_REPOSITORY: [&str; 16] = [
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_CONFIG",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_PARAMETERS",
    "GIT_DIR",
    "GIT_GRAFT_FILE",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_INTERNAL_SUPER_PREFIX",
    "GIT_NO_REPLACE_OBJECTS",
    "GIT_OBJECT_DIRECTORY",
    "GIT_PREFIX",
    "GIT_REPLACE_REF_BASE",
    "GIT_SHALLOW_FILE",
    "GIT_WORK_TREE",
];

/// The most of git's words that are told, from their end.
const WORDS_AT_MOST: usize = 2_000;

/// The place of a new worktree. `setting` is a folder as a person wrote it, or nothing.
pub(crate) fn place(
    workspace: &Path,
    of: &WorktreeOf,
    setting: &str,
) -> Result<PlaceOfWorktree> {
    let new = match of {
        WorktreeOf::Branch(branch) => place_of_branch(workspace, branch, setting),
        WorktreeOf::PullRequest(to, pr) => {
            let files = WorkspaceRepository::open(workspace)?;
            if let Some(folder) = github::worktree_of(&files.repo, to, pr)? {
                return Ok(PlaceOfWorktree::There(folder));
            }
            let branch = github::branch_for(&files.repo, pr)?;
            place_of_branch(workspace, &branch, setting)
        }
    };
    new.map(PlaceOfWorktree::New)
}

fn place_of_branch(
    workspace: &Path,
    branch: &str,
    setting: &str,
) -> Result<NewWorktree> {
    let files = WorkspaceRepository::open(workspace)?;
    let within = folder_of_worktrees(&files, setting)?;
    let short = short_of(branch)?;
    let folder = within.join(short);
    is_in_no_other(&folder, &within)?;
    Ok(NewWorktree {
        branch: branch.to_string(),
        // Anybody can have named the branch of a pull request.
        shown: shown(&within.join(clean(short))),
        folder,
        within,
    })
}

/// Makes it, and waits for git however long that takes.
pub(crate) fn make(
    workspace: &Path,
    of: &WorktreeOf,
    new: &NewWorktree,
) -> Result<MadeWorktree, NotMade> {
    let git = || Command::new("git");
    let not_made = |err| NotMade {
        words: git_message(&err),
        sign_in_at: None,
    };
    let files = WorkspaceRepository::open(workspace).map_err(not_made)?;
    let fetched = match of {
        WorktreeOf::Branch(_) => None,
        WorktreeOf::PullRequest(repository, pr) => {
            let fetched =
                github::fetch(&git, &files.repo, repository, pr, &new.branch)?;
            Some(fetched)
        }
    };
    let made = make_with(git(), workspace, new).map_err(not_made);
    if made.is_err()
        && let Some(fetched) = fetched
    {
        fetched.take_back();
    }
    made
}

/// An error is for a person to read.
fn make_with(
    mut command: Command,
    workspace: &Path,
    new: &NewWorktree,
) -> Result<MadeWorktree> {
    let files = WorkspaceRepository::open(workspace)?;
    let branch = &*new.branch;
    let short = short_of(branch)?;
    is_in_no_other(&new.folder, &new.within)?;
    let common = files.repo.commondir();
    command
        .current_dir(files.path_of(Path::new("")))
        .args(["worktree", "add", "-q"]);
    if is_in_the_way_of_none_but_removed(&files.repo, branch, new) {
        command.arg("-f");
    }
    command.arg("--").arg(&new.folder).arg(short);

    let missing: Vec<_> = new
        .folder
        .ancestors()
        .take_while(|folder| fs::symlink_metadata(folder).is_err())
        .collect();
    // Only those that are empty go.
    let clean_up = || {
        for folder in &missing {
            if fs::remove_dir(folder).is_err() && folder.exists() {
                break;
            }
        }
    };
    // git knows a worktree that was removed again only if what is above it is there. Else it has
    // two for one folder, and later takes the new one away as the second.
    if let Some(above) = new.folder.parent()
        && let Err(err) = fs::create_dir_all(above)
    {
        clean_up();
        let is_link_to_none = |path: &&Path| path.is_symlink() && !path.exists();
        match above.ancestors().find(is_link_to_none) {
            Some(link) => {
                bail!("{} is a link to a folder that is not there.", shown(link))
            }
            None => bail!("{}: {err}", shown(above)),
        }
    }
    let (status, words) = match run_git(&mut command, None) {
        Ok(Some(ended)) => ended,
        Ok(None) => bail!("git has stopped."),
        Err(err) => {
            clean_up();
            return Err(err);
        }
    };
    if is_whole(common, branch, &new.folder, status.success()) {
        let words = (!status.success() && !words.is_empty()).then_some(words);
        return Ok(MadeWorktree {
            folder: new.folder.clone(),
            words,
        });
    }
    clean_up();
    match words.is_empty() {
        true => bail!("git ended with {status}."),
        false => bail!(words),
    }
}

/// Waits for it, and gives what it wrote, from its end. None if it wrote nothing new for as long as
/// `stalls_after`: it is ended then, with all that it has started.
pub(crate) fn run_git(
    command: &mut Command,
    stalls_after: Option<Duration>,
) -> Result<Option<(ExitStatus, String)>> {
    // Nobody is there to answer, neither at a terminal nor in a window of its own. On Windows ssh
    // would ask at the hidden console of git, so it is to ask a program, and there is none.
    let ask_by_program = if cfg!(windows) { "force" } else { "never" };
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "")
        .env("GCM_INTERACTIVE", "never")
        .env("SSH_ASKPASS_REQUIRE", ask_by_program)
        .env("SSH_ASKPASS", "lapce-has-nobody-to-ask");
    of_no_repository(command);
    // Not a pipe: writing into one that nobody reads any more would end git.
    let mut words = tempfile::tempfile()?;
    command
        .stdin(Stdio::null())
        .stdout(words.try_clone()?)
        .stderr(words.try_clone()?);
    let mut git = match WithAll::start(command) {
        Ok(git) => git,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            bail!("Lapce needs the git command for this, and there is none.")
        }
        Err(err) => return Err(err.into()),
    };
    let status = match stalls_after {
        None => git.program.wait()?,
        Some(limit) => {
            let mut written = 0;
            let mut since = Instant::now();
            loop {
                if let Some(status) = git.program.try_wait()? {
                    break status;
                }
                let length = words.metadata()?.len();
                if length != written {
                    (written, since) = (length, Instant::now());
                } else if since.elapsed() >= limit {
                    git.end();
                    return Ok(None);
                }
                thread::sleep(Duration::from_millis(50));
            }
        }
    };
    Ok(Some((status, last_of(&mut words, stalls_after.is_some())?)))
}

/// A program that outlives Lapce, and that can be ended with all that it has started.
struct WithAll {
    program: Child,
    #[cfg(windows)]
    job: Job,
}

impl WithAll {
    #[cfg(unix)]
    fn start(command: &mut Command) -> io::Result<Self> {
        outlive_lapce(command);
        let program = command.start()?;
        Ok(Self { program })
    }

    #[cfg(windows)]
    fn start(command: &mut Command) -> io::Result<Self> {
        let (program, job) = Job::start(command, OUTLIVES_LAPCE)?;
        Ok(Self { program, job })
    }

    fn end(mut self) {
        #[cfg(unix)]
        {
            let group = -(self.program.id() as i32);
            // SAFETY: it has no conditions. The group is still that of the program, which is not
            // waited for yet.
            unsafe { libc::kill(group, libc::SIGTERM) };
            // git takes away the files that it had begun.
            thread::sleep(Duration::from_secs(1));
            // SAFETY: as above.
            unsafe { libc::kill(group, libc::SIGKILL) };
        }
        #[cfg(windows)]
        {
            if let Err(err) = self.job.end() {
                tracing::error!("{err:?}");
            }
            // It can be outside of the job.
            let _ = self.program.kill();
        }
        if let Err(err) = self.program.wait() {
            tracing::error!("{err:?}");
        }
    }
}

/// Takes from it what tells git of a repository.
pub(crate) fn of_no_repository(command: &mut Command) {
    for name in OF_A_REPOSITORY {
        command.env_remove(name);
    }
}

fn short_of(branch: &str) -> Result<&str> {
    let short = branch.strip_prefix("refs/heads/");
    let short = short.ok_or_else(|| anyhow!("{branch} is no branch"))?;
    if short.starts_with('-') {
        bail!(
            "git can't make a worktree for a branch whose name begins with a dash."
        );
    }
    Ok(short)
}

fn folder_of_worktrees(
    files: &WorkspaceRepository,
    setting: &str,
) -> Result<PathBuf> {
    let repo = &files.repo;
    let main = match repo.is_worktree() {
        false => Some(files.path_of(Path::new(""))),
        true => {
            let main = Repository::open(repo.commondir())?;
            main.workdir().map(Path::to_path_buf)
        }
    };
    let is_bare = main.is_none();
    let main = main.unwrap_or_else(|| repo.commondir().to_path_buf());
    // Without a slash at the end.
    let main: PathBuf = main.components().collect();
    let above = main.parent().unwrap_or(&main);
    let name = main.file_name().unwrap_or_default().to_string_lossy();
    let setting = setting.trim();
    if is_bare && setting.is_empty() && name.starts_with('.') {
        return Ok(above.to_path_buf());
    }
    let name = match is_bare {
        true => name.strip_suffix(".git").unwrap_or(&name),
        false => &name,
    };
    let folder = if setting.is_empty() { FOLDER } else { setting };
    let folder = folder.replace("{repository}", name);
    let home =
        || Directory::home_dir().ok_or_else(|| anyhow!("There is no home folder"));
    let folder = match folder.strip_prefix('~') {
        Some("") => home()?,
        Some(rest) if rest.starts_with(['/', std::path::MAIN_SEPARATOR]) => {
            home()?.join(&rest[1..])
        }
        _ => main.join(folder),
    };
    Ok(plain(&folder))
}

/// Without the "..", each of which takes away what a person sees before it.
fn plain(path: &Path) -> PathBuf {
    let mut plain = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                plain.pop();
            }
            part => plain.push(part),
        }
    }
    plain
}

fn shown(folder: &Path) -> String {
    let home = Directory::home_dir();
    let in_home =
        home.and_then(|home| folder.strip_prefix(home).ok().map(PathBuf::from));
    let shown = match in_home {
        Some(rest) => Path::new("~").join(rest),
        None => folder.to_path_buf(),
    };
    shown.display().to_string()
}

/// A worktree within another one would be among the changes of that.
fn is_in_no_other(folder: &Path, within: &Path) -> Result<()> {
    let above = folder.ancestors().skip(1);
    let mut between = above.take_while(|above| *above != within);
    match between.find(|above| above.join(".git").exists()) {
        Some(other) => bail!(
            "{} is a worktree, and the new one would be within it.",
            shown(other)
        ),
        None => Ok(()),
    }
}

/// What git keeps of a worktree beside it.
pub(crate) struct Known {
    /// Its folder in the one of the repository.
    pub(crate) own: PathBuf,
    pub(crate) folder: PathBuf,
}

impl Known {
    pub(crate) fn all(common: &Path) -> Vec<Self> {
        let entries = fs::read_dir(common.join("worktrees")).into_iter().flatten();
        let own = entries.flatten().map(|entry| entry.path());
        own.filter_map(|own| {
            let file = fs::read_to_string(own.join("gitdir")).ok()?;
            // It can be told from here.
            let folder = plain(&own.join(file.trim_end())).parent()?.to_path_buf();
            Some(Self { own, folder })
        })
        .collect()
    }

    pub(crate) fn is_locked(&self) -> bool {
        is_locked(&self.own)
    }

    /// Whether what stands at its place is this worktree still. It can have been moved by hand, and
    /// something else put there.
    pub(crate) fn is_there(&self) -> bool {
        Repository::open(&self.folder)
            .is_ok_and(|found| real(found.path()) == real(&self.own))
    }
}

fn is_locked(own: &Path) -> bool {
    own.join("locked").exists()
}

/// Whether git has not written all files yet of the worktree whose own files are in `own`. It locks
/// one that it makes, and writes the index after the files.
pub(crate) fn is_being_made(own: &Path) -> bool {
    is_locked(own) && !own.join("index").exists()
}

/// Whether the branch is checked out where git's own files are in `own`, or is rebased there.
pub(crate) fn holds(own: &Path, branch: &str) -> bool {
    held(own).any(|held| held == branch)
}

fn held(own: &Path) -> impl Iterator<Item = String> + use<> {
    let files = [
        ("HEAD", "ref: "),
        ("rebase-merge/head-name", ""),
        ("rebase-apply/head-name", ""),
    ];
    let texts = files.map(|(file, before)| {
        let text = fs::read_to_string(own.join(file)).ok()?;
        Some(text.trim_end().strip_prefix(before)?.to_string())
    });
    texts.into_iter().flatten()
}

/// The branches that a worktree which is there has checked out, or rebases.
pub(crate) fn checked_out(repo: &Repository) -> HashSet<String> {
    let common = repo.commondir();
    let all = Known::all(common).into_iter();
    let there = all.filter(|known| known.folder.is_dir());
    let main = has_main_worktree(common).then(|| common.to_path_buf());
    let own = there.map(|known| known.own).chain(main);
    own.flat_map(|own| held(&own)).collect()
}

fn has_main_worktree(common: &Path) -> bool {
    Repository::open(common).is_ok_and(|main| !main.is_bare())
}

/// Whether git would refuse because of worktrees whose folders somebody has removed, and of nothing
/// else. To force it also overrides a branch that is in use, and one can be on a drive that is not
/// there now. Of two that git has for the place it would put the new one in for one, and take it away
/// later as the second.
fn is_in_the_way_of_none_but_removed(
    repo: &Repository,
    branch: &str,
    new: &NewWorktree,
) -> bool {
    let common = repo.commondir();
    if holds(common, branch) && has_main_worktree(common) {
        return false;
    }
    let place = real(&new.folder);
    let within = real(&new.within);
    let known = Known::all(common);
    let at_the_place = known.iter().filter(|known| real(&known.folder) == place);
    if at_the_place.count() > 1 {
        return false;
    }
    let mut in_the_way = known
        .iter()
        .filter(|known| holds(&known.own, branch) || real(&known.folder) == place)
        .peekable();
    in_the_way.peek().is_some()
        && in_the_way.all(|known| {
            let folder = real(&known.folder);
            // The folder of all worktrees is removed as a whole too.
            let above = match folder.starts_with(&within) {
                true => within.parent(),
                false => folder.parent(),
            };
            !known.is_locked()
                && fs::symlink_metadata(&folder)
                    .is_err_and(|err| err.kind() == io::ErrorKind::NotFound)
                && above.is_some_and(Path::is_dir)
        })
}

/// Whether the worktree is there as git makes it. It is locked till it has all of its files, and a
/// hook can have switched the branch since.
fn is_whole(common: &Path, branch: &str, folder: &Path, has_made_it: bool) -> bool {
    let place = real(folder);
    folder.join(".git").exists()
        && Known::all(common).iter().any(|known| {
            real(&known.folder) == place
                && !known.is_locked()
                && (has_made_it || holds(&known.own, branch))
        })
}

/// The real path, as other programs take it: git finds no repository by the one that Windows gives,
/// `\\?\C:\`.
pub(crate) fn canonical(path: &Path) -> io::Result<PathBuf> {
    let real = path.canonicalize()?;
    #[cfg(windows)]
    if let Some(plain) = real.to_str().and_then(not_verbatim) {
        return Ok(plain.into());
    }
    Ok(real)
}

/// By <https://learn.microsoft.com/windows/win32/fileio/naming-a-file>. A volume without a letter has
/// no other name.
#[cfg(any(windows, test))]
fn not_verbatim(path: &str) -> Option<String> {
    let path = path.strip_prefix(r"\\?\")?;
    if let Some(share) = path.strip_prefix(r"UNC\") {
        return Some(format!(r"\\{share}"));
    }
    path.get(1..3)
        .is_some_and(|drive| drive == r":\")
        .then(|| path.to_string())
}

/// By the real path of as much of it as is there.
pub(crate) fn real(path: &Path) -> PathBuf {
    for above in path.ancestors() {
        if let Ok(real) = canonical(above) {
            let rest = path.strip_prefix(above).unwrap_or(Path::new(""));
            return real.join(rest).components().collect();
        }
    }
    path.to_path_buf()
}

/// Whether it tells how far git is, in whatever language, or that ssh has nobody to ask.
fn says_nothing(line: &str) -> bool {
    let line = line.strip_prefix("remote: ").unwrap_or(line);
    let is_count = |(before, after): (&str, &str)| {
        let of = after.split_once(')').and_then(|(of, _)| of.split_once('/'));
        let is_number = |text: &str| text.parse::<usize>().is_ok();
        before.ends_with(|last: char| last.is_ascii_digit())
            && of.is_some_and(|(a, b)| is_number(a) && is_number(b))
    };
    line.split_once("% (").is_some_and(is_count)
        || line.starts_with("Enumerating objects: ")
        || line.starts_with("Total ") && line.contains(" (delta ")
        || line.starts_with("ssh_askpass: ")
        || line.starts_with("CreateProcessW failed ")
}

/// The end of what it wrote. Of a fetch without what says nothing to a person.
fn last_of(file: &mut File, is_of_fetch: bool) -> Result<String> {
    file.rewind()?;
    let mut words = Vec::new();
    file.read_to_end(&mut words)?;
    let words = String::from_utf8_lossy(&words);
    // What is after the last return of a line is what is seen of it.
    let seen = |line: &str| {
        line.trim_end()
            .rsplit('\r')
            .next()
            .unwrap_or("")
            .to_string()
    };
    let words = words.lines().map(seen);
    let words = words.filter(|line| !(is_of_fetch && says_nothing(line)));
    let words = words.collect::<Vec<_>>().join("\n");
    let words = words.trim();
    let mut start = words.len().saturating_sub(WORDS_AT_MOST);
    while !words.is_char_boundary(start) {
        start += 1;
    }
    Ok(words[start..].to_string())
}

/// It gets no signal that is sent as Lapce or the terminal around it ends, and has no terminal.
#[cfg(unix)]
pub(crate) fn outlive_lapce(command: &mut Command) {
    use std::os::unix::process::CommandExt;

    // SAFETY: `setsid` is safe to call between fork and exec, and it touches no memory.
    unsafe {
        command.pre_exec(|| match libc::setsid() {
            -1 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        });
    }
}

#[cfg(windows)]
const OUTLIVES_LAPCE: u32 = CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW;

#[cfg(windows)]
pub(crate) fn outlive_lapce(command: &mut Command) {
    use std::os::windows::process::CommandExt;

    command.creation_flags(OUTLIVES_LAPCE);
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::{Path, PathBuf},
        process::Command,
        thread,
        time::Duration,
    };

    use anyhow::Result;
    use git2::Repository;
    use lapce_rpc::source_control::MadeWorktree;

    #[cfg(unix)]
    use super::is_in_the_way_of_none_but_removed;
    use super::{Known, make_with, place_of_branch, real};
    use crate::piece_of_work::tests::{Repo, contents};

    fn command() -> Command {
        let mut command = Command::new("git");
        command
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "none");
        command
    }

    fn full(branch: &str) -> String {
        format!("refs/heads/{branch}")
    }

    fn make(workspace: &Path, branch: &str) -> Result<MadeWorktree> {
        let new = place_of_branch(workspace, &full(branch), "")?;
        make_with(command(), workspace, &new)
    }

    /// The branches "low" and "feat/x", and a file in the last commit.
    fn repo() -> Repo {
        let mut repo = Repo::new();
        repo.commit_file("text\n");
        repo.git("branch low");
        repo.git("branch feat/x");
        repo
    }

    fn beside(repo: &Repo, name: &str) -> PathBuf {
        repo.root.parent().unwrap().join(name)
    }

    /// It is on its branch, with all of its files.
    #[track_caller]
    fn assert_made(repo: &mut Repo, folder: &Path, branch: &str) {
        assert_eq!(fs::read_to_string(folder.join("a.txt")).unwrap(), "text\n");
        let place = real(folder);
        let folder = folder.to_path_buf();
        assert_eq!(repo.git_in(&folder, "symbolic-ref HEAD"), full(branch));
        assert_eq!(repo.git_in(&folder, "status --porcelain"), "");
        // git takes one of two entries for one folder away, and with it what is staged there.
        let git = Repository::open(&folder).unwrap();
        let known = Known::all(git.commondir());
        let of_it = known.iter().filter(|of| real(&of.folder) == place);
        assert_eq!(of_it.count(), 1);
        repo.git("gc -q --prune=now");
        assert_eq!(repo.git_in(&folder, "status --porcelain"), "");
    }

    #[test]
    fn a_real_path_is_one_that_git_takes() {
        let plain = super::not_verbatim;
        assert_eq!(plain(r"\\?\C:\a b\c").as_deref(), Some(r"C:\a b\c"));
        assert_eq!(plain(r"\\?\UNC\one\two\c").as_deref(), Some(r"\\one\two\c"));
        assert_eq!(plain(r"\\?\Volume{4c1b}\a"), None);
        assert_eq!(plain(r"C:\a"), None);
        assert_eq!(plain(r"\\?\é"), None);
        let folder = tempfile::tempdir().unwrap();
        for path in [folder.path().to_path_buf(), folder.path().join("none")] {
            let real = super::real(&path);
            assert!(!real.display().to_string().contains('?'), "{real:?}");
        }
    }

    #[test]
    fn a_branch_whose_name_begins_with_a_dash_is_no_option_of_git() {
        let mut repo = repo();
        let main = repo.git("rev-parse main");
        repo.git("checkout -q low");
        repo.commit();
        for name in ["-Bmain", "--detach", "-"] {
            repo.git(&format!("update-ref refs/heads/{name} main~1"));
            let place = place_of_branch(&repo.root, &full(name), "");
            let made = make(&repo.root, name);
            assert_eq!(repo.git("rev-parse main"), main, "{name} has moved main");
            let made = made.map(|made| made.folder);
            let [place, made] = [place.map(|new| new.folder), made]
                .map(|of| of.unwrap_err().to_string());
            assert_eq!(place, made);
            assert!(place.contains("begins with a dash"), "{place}");
        }
        assert_eq!(repo.git("worktree list").lines().count(), 1);
    }

    #[test]
    fn a_name_that_turns_the_text_around_is_shown_without_that() {
        let repo = repo();
        let new = place_of_branch(&repo.root, &full("a\u{202e}b"), "").unwrap();
        assert!(new.folder.ends_with("a\u{202e}b"));
        assert!(new.shown.ends_with("ab"), "{}", new.shown);
    }

    #[test]
    fn how_far_git_is_belongs_to_no_error() {
        let mut file = tempfile::tempfile().unwrap();
        let words = "remote: Enumerating objects: 5, done.\n\
                     remote: Counting objects:  20% (1/5)\r\
                     remote: Counting objects: 100% (5/5), done.\n\
                     Empfange Objekte:  40% (2/5)\rEmpfange Objekte: 80% (4/5)\n\
                     remote: Total 5 (delta 0), reused 0\n\
                     ssh_askpass: exec(nobody): No such file or directory\r\n\
                     Host key verification failed.\n\
                     remote: Total loss, 5% (or more)\n";
        std::io::Write::write_all(&mut file, words.as_bytes()).unwrap();
        let told = super::last_of(&mut file, true).unwrap();
        let left = "Host key verification failed.\nremote: Total loss, 5% (or more)";
        assert_eq!(told, left);
        // Those of a person's hook are all told.
        let told = super::last_of(&mut file, false).unwrap();
        assert!(told.starts_with("remote: Enumerating"), "{told}");
        assert_eq!(told.lines().count(), 7, "{told}");
    }

    #[test]
    fn a_worktree_is_beside_the_main_folder_by_its_branch() {
        let mut repo = repo();
        let within = beside(&repo, "repo.worktrees");
        let made = make(&repo.root, "low").unwrap();
        assert_eq!((&made.folder, &made.words), (&within.join("low"), &None));
        assert_made(&mut repo, &made.folder, "low");
        // As a person sees it in a worktree.
        let other = make(&made.folder, "feat/x").unwrap().folder;
        assert_eq!(other.canonicalize().unwrap(), {
            within.join("feat/x").canonicalize().unwrap()
        });
        assert_made(&mut repo, &other, "feat/x");
        let taken = make(&repo.root, "main").unwrap_err().to_string();
        assert!(taken.contains("main"), "{taken}");
        assert!(!within.join("main").exists());
    }

    #[test]
    fn a_setting_has_another_folder() {
        let repo = repo();
        let of = |setting: &str| {
            place_of_branch(&repo.root, &full("low"), setting).unwrap()
        };
        let home = lapce_core::directory::Directory::home_dir().unwrap();
        for (setting, folder) in [
            ("", beside(&repo, "repo.worktrees")),
            ("  ", beside(&repo, "repo.worktrees")),
            ("../all", beside(&repo, "all")),
            (".trees", repo.root.join(".trees")),
            ("~/trees/{repository}", home.join("trees").join("repo")),
            ("~", home.clone()),
        ] {
            let new = of(setting);
            assert_eq!(new.within, folder, "{setting:?}");
            assert_eq!(new.folder, folder.join("low"));
        }
        let trees = Path::new("~").join("trees").join("low");
        assert_eq!(of("~/trees").shown, trees.display().to_string());
        let far = beside(&repo, "far");
        assert_eq!(of(far.to_str().unwrap()).within, far);
    }

    #[test]
    fn a_bare_clone_has_them_beside_it() {
        let mut repo = repo();
        for (bare, within) in [
            ("clone.git", "clone.worktrees"),
            ("clone", "clone.worktrees"),
            ("all/.bare", "all"),
        ] {
            let from = repo.root.display().to_string();
            let folder = beside(&repo, bare);
            repo.git(&format!("clone -q --bare {from} {}", folder.display()));
            let first =
                beside(&repo, &format!("first-of-{}", bare.replace('/', "-")));
            repo.git_in(
                &folder,
                &format!("worktree add -q {} main", first.display()),
            );
            let made = make(&first, "low").unwrap().folder;
            let real = |path: &Path| path.canonicalize().unwrap();
            assert_eq!(real(&made), real(&beside(&repo, within)).join("low"));
            assert_made(&mut repo, &made, "low");
            if within != "all" {
                fs::remove_dir_all(beside(&repo, within)).unwrap();
            }
        }
    }

    #[test]
    fn a_place_that_is_taken_is_left_as_it_is() {
        let repo = repo();
        let within = beside(&repo, "repo.worktrees");
        fs::create_dir(&within).unwrap();
        fs::write(within.join("low"), "a file\n").unwrap();
        fs::write(within.join("feat"), "one above\n").unwrap();
        let before = contents(&within);
        for branch in ["low", "feat/x"] {
            let words = make(&repo.root, branch).unwrap_err().to_string();
            assert!(!words.is_empty());
            assert_eq!(contents(&within), before, "{branch}: {words}");
        }
        fs::remove_file(within.join("low")).unwrap();
        fs::create_dir(within.join("low")).unwrap();
        fs::write(within.join("low/own"), "own\n").unwrap();
        let before = contents(&within);
        make(&repo.root, "low").unwrap_err();
        assert_eq!(contents(&within), before);
        // An empty one is none that anybody misses.
        fs::remove_file(within.join("low/own")).unwrap();
        make(&repo.root, "low").unwrap();
    }

    #[test]
    fn none_is_made_within_another() {
        let mut repo = repo();
        let low = make(&repo.root, "low").unwrap().folder;
        repo.git_in(&low, "checkout -q -b other");
        repo.git("branch -D low");
        repo.git("branch low/x");
        let words = make(&repo.root, "low/x").unwrap_err().to_string();
        let end = "low is a worktree, and the new one would be within it.";
        assert!(words.ends_with(end), "{words}");
        assert!(!low.join("x").exists());
        // Nor in the place of one that is on another branch by now.
        repo.git("branch -D low/x");
        repo.git("branch low");
        make(&repo.root, "low").unwrap_err();
        assert_made(&mut repo, &low, "other");
    }

    #[test]
    fn what_git_made_on_the_way_goes_again() {
        let mut repo = repo();
        repo.write(".gitattributes", "b.txt filter=bad\n");
        repo.write("b.txt", "text\n");
        repo.git("add -A");
        repo.commit();
        repo.git("branch -f feat/x");
        repo.git("config filter.bad.smudge false");
        repo.git("config filter.bad.required true");
        let words = make(&repo.root, "feat/x").unwrap_err().to_string();
        assert!(words.contains("bad"), "{words}");
        assert!(!beside(&repo, "repo.worktrees").exists());
        // The folders that were there stay.
        fs::create_dir(beside(&repo, "repo.worktrees")).unwrap();
        make(&repo.root, "feat/x").unwrap_err();
        assert_eq!(contents(&beside(&repo, "repo.worktrees")).len(), 0);
        repo.git("config filter.bad.smudge cat");
        make(&repo.root, "feat/x").unwrap();
    }

    fn write_hook(repo: &Repo, text: &str) {
        let hook = repo.root.join(".git/hooks/post-checkout");
        fs::create_dir_all(hook.parent().unwrap()).unwrap();
        fs::write(&hook, format!("#!/bin/sh\n{text}\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let all = fs::Permissions::from_mode(0o755);
            fs::set_permissions(&hook, all).unwrap();
        }
    }

    #[test]
    fn one_whose_hook_failed_is_there() {
        let mut repo = repo();
        write_hook(&repo, "echo all is lost; exit 3");
        let made = make(&repo.root, "low").unwrap();
        assert_eq!(made.words.as_deref(), Some("all is lost"));
        assert_made(&mut repo, &made.folder, "low");
        write_hook(&repo, "echo all is well");
        assert_eq!(make(&repo.root, "feat/x").unwrap().words, None);
    }

    #[test]
    fn one_whose_folder_was_removed_is_made_anew() {
        let mut repo = repo();
        let within = beside(&repo, "repo.worktrees");
        let made = make(&repo.root, "low").unwrap().folder;
        fs::remove_dir_all(&made).unwrap();
        make(&repo.root, "low").unwrap();
        // All of them.
        make(&repo.root, "feat/x").unwrap();
        fs::remove_dir_all(&within).unwrap();
        let made = ["low", "feat/x"].map(|branch| make(&repo.root, branch).unwrap());
        for (made, branch) in made.iter().zip(["low", "feat/x"]) {
            assert_made(&mut repo, &made.folder, branch);
        }
        // What is above it in that folder.
        fs::remove_dir_all(within.join("feat")).unwrap();
        let made = make(&repo.root, "feat/x").unwrap().folder;
        assert_made(&mut repo, &made, "feat/x");
        // One that was elsewhere.
        repo.git("branch far");
        let far = beside(&repo, "far");
        repo.git("worktree add -q ../far far");
        fs::remove_dir_all(&far).unwrap();
        let made = make(&repo.root, "far").unwrap().folder;
        assert_eq!(made, within.join("far"));
        assert_made(&mut repo, &made, "far");
    }

    #[test]
    fn one_whose_place_another_branch_had_is_made() {
        let mut repo = repo();
        let made = make(&repo.root, "low").unwrap().folder;
        repo.git_in(&made, "switch -q -c other");
        fs::remove_dir_all(&made).unwrap();
        let made = make(&repo.root, "low").unwrap().folder;
        assert_made(&mut repo, &made, "low");
    }

    #[test]
    fn one_that_was_removed_while_it_was_rebased_is_made_anew() {
        for file in ["rebase-merge/head-name", "rebase-apply/head-name"] {
            let mut repo = repo();
            repo.git("worktree add -q --detach ../far low");
            let file = repo.root.join(".git/worktrees/far").join(file);
            fs::create_dir(file.parent().unwrap()).unwrap();
            fs::write(file, "refs/heads/low\n").unwrap();
            fs::remove_dir_all(beside(&repo, "far")).unwrap();
            let made = make(&repo.root, "low").unwrap().folder;
            assert_made(&mut repo, &made, "low");
        }
    }

    /// Each way in which the folder can have been removed, with what is staged in the new one kept.
    #[test]
    fn one_whose_folder_was_removed_outlives_a_clean_up() {
        for branch in ["low", "feat/x"] {
            for setting in ["", ".trees", "../trees"] {
                for above in 0..3 {
                    let mut repo = repo();
                    let new =
                        place_of_branch(&repo.root, &full(branch), setting).unwrap();
                    let make = |repo: &Repo| make_with(command(), &repo.root, &new);
                    let made = make(&repo).unwrap().folder;
                    let removed = made.ancestors().nth(above).unwrap();
                    if real(&repo.root).starts_with(real(removed)) {
                        continue;
                    }
                    fs::remove_dir_all(removed).unwrap();
                    let folder = make(&repo).unwrap().folder;
                    assert_made(&mut repo, &folder, branch);
                    fs::write(folder.join("staged"), "x").unwrap();
                    repo.git_in(&folder, "add staged");
                    repo.git("worktree prune");
                    repo.git("gc -q --prune=now");
                    let staged = repo.git_in(&folder, "diff --cached --name-only");
                    assert_eq!(staged, "staged");
                }
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_place_by_a_link_is_the_one_that_the_link_is_to() {
        for branch in ["low", "feat/x"] {
            let mut repo = repo();
            let (link, behind) = (beside(&repo, "link"), beside(&repo, "behind"));
            fs::create_dir(&behind).unwrap();
            std::os::unix::fs::symlink(&behind, &link).unwrap();
            let make = |repo: &Repo, setting: &str| {
                let new = place_of_branch(&repo.root, &full(branch), setting)?;
                make_with(command(), &repo.root, &new)
            };
            make(&repo, "../link").unwrap();
            fs::remove_dir_all(&behind).unwrap();
            let words = make(&repo, "../link").unwrap_err().to_string();
            assert!(
                words.ends_with("link to a folder that is not there."),
                "{words}"
            );
            assert!(!behind.exists());
            let made = make(&repo, "../behind").unwrap().folder;
            assert_made(&mut repo, &made, branch);
            fs::remove_dir_all(behind.join(branch)).unwrap();
            let made = make(&repo, "../link").unwrap().folder;
            assert_made(&mut repo, &made, branch);
        }
    }

    /// git finds one of the two to put the new one in its place, and takes that away later as the
    /// second for one folder.
    #[test]
    fn none_is_forced_where_git_has_two_for_the_place() {
        let mut repo = repo();
        let within = beside(&repo, "repo.worktrees");
        for _ in 0..2 {
            repo.git("worktree add -q -f ../repo.worktrees/low low");
            fs::remove_dir_all(&within).unwrap();
        }
        assert_eq!(Known::all(&repo.root.join(".git")).len(), 2);
        let words = make(&repo.root, "low").unwrap_err().to_string();
        assert!(words.contains("already registered"), "{words}");
        assert!(!within.exists());
        repo.git("worktree prune");
        let made = make(&repo.root, "low").unwrap().folder;
        assert_made(&mut repo, &made, "low");
    }

    /// The signals that end Lapce or its terminal are sent to all of a session or a group.
    #[cfg(target_os = "linux")]
    #[test]
    fn git_has_a_session_of_its_own() {
        let repo = repo();
        write_hook(&repo, "cut -d' ' -f6 /proc/$$/stat; exit 1");
        let words = make(&repo.root, "low").unwrap().words.unwrap();
        // SAFETY: it reads a number of this process.
        let own = unsafe { libc::getsid(0) };
        assert_ne!(words.parse::<i32>().unwrap(), own);
    }

    #[test]
    fn a_branch_that_is_in_use_or_on_a_drive_that_is_away_stays_there() {
        let mut repo = repo();
        repo.git("worktree add -q ../far low");
        let refused = |repo: &Repo| {
            let words = make(&repo.root, "low").unwrap_err().to_string();
            assert!(words.contains("low"), "{words}");
            assert!(!beside(repo, "repo.worktrees").exists());
        };
        refused(&repo);
        repo.git("worktree lock ../far");
        fs::remove_dir_all(beside(&repo, "far")).unwrap();
        refused(&repo);
        repo.git("worktree unlock ../far");
        fs::create_dir(beside(&repo, "drive")).unwrap();
        repo.git("worktree prune");
        repo.git("worktree add -q ../drive/far low");
        fs::remove_dir_all(beside(&repo, "drive")).unwrap();
        refused(&repo);
        // One is removed, and the main folder has the branch.
        fs::create_dir(beside(&repo, "drive")).unwrap();
        repo.git("symbolic-ref HEAD refs/heads/low");
        refused(&repo);
    }

    /// As one in a folder that a person may not read, which is there.
    #[cfg(unix)]
    #[test]
    fn one_whose_folder_cannot_be_looked_at_is_not_removed() {
        let mut repo = repo();
        let within = beside(&repo, "repo.worktrees");
        repo.git("worktree add -q ../repo.worktrees/far/low low");
        fs::remove_dir_all(within.join("far")).unwrap();
        let new = place_of_branch(&repo.root, &full("low"), "").unwrap();
        let git = Repository::open(&repo.root).unwrap();
        let is_removed =
            || is_in_the_way_of_none_but_removed(&git, &full("low"), &new);
        assert!(is_removed());
        fs::write(within.join("far"), "").unwrap();
        assert!(!is_removed());
    }

    #[test]
    fn a_repository_that_the_environment_names_is_not_meant() {
        let mut repo = repo();
        let mut other = Repo::new();
        other.git("branch low");
        let before = contents(&other.root);
        let new = place_of_branch(&repo.root, &full("low"), "").unwrap();
        let mut command = command();
        let git = other.root.join(".git");
        command
            .env("GIT_INDEX_FILE", git.join("index"))
            .env("GIT_WORK_TREE", &other.root)
            .env("GIT_DIR", &git);
        let made = make_with(command, &repo.root, &new).unwrap();
        assert_made(&mut repo, &made.folder, "low");
        assert_eq!(contents(&other.root), before);
    }

    #[test]
    fn without_git_it_says_so() {
        let repo = repo();
        let new = place_of_branch(&repo.root, &full("low"), "").unwrap();
        let none = Command::new("no-git-by-this-name");
        let err = make_with(none, &repo.root, &new).unwrap_err();
        let words = "Lapce needs the git command for this, and there is none.";
        assert_eq!(err.to_string(), words);
        assert!(!new.within.exists());
    }

    #[test]
    fn one_that_is_still_being_made_is_not_there_yet() {
        let mut repo = repo();
        repo.write(".gitattributes", "b.txt filter=slow\n");
        repo.write("b.txt", "text\n");
        repo.git("add -A");
        repo.commit();
        repo.git("branch -f low");
        let goes_on = beside(&repo, "goes-on");
        let config = repo.root.join(".git/config");
        let mut text = fs::read_to_string(&config).unwrap();
        let path = goes_on.display().to_string().replace('\\', "/");
        text += &format!(
            "[filter \"slow\"]\n\
             smudge = \"until test -e '{path}'; do sleep 0.02; done; cat\"\n"
        );
        fs::write(&config, text).unwrap();
        let folder = beside(&repo, "repo.worktrees").join("low");
        let made = thread::scope(|scope| {
            let first = scope.spawn(|| make(&repo.root, "low"));
            while !folder.join(".git").exists() {
                assert!(!first.is_finished());
                thread::sleep(Duration::from_millis(10));
            }
            let second = make(&repo.root, "low");
            let is_kept = folder.exists() && !first.is_finished();
            // Before anything can fail, as the first one waits for it.
            fs::write(&goes_on, "").unwrap();
            let first = first.join().unwrap();
            second.unwrap_err();
            assert!(is_kept);
            first
        });
        assert_made(&mut repo, &made.unwrap().folder, "low");
    }
}
