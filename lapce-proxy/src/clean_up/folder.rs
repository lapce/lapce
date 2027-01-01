//! What the folder of a worktree has that would be lost with it.

use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
};

use anyhow::{Result, bail};
use git2::{ObjectType, Oid};
use lapce_core::process::Start;
use lapce_rpc::clean_up::Stopped;

use crate::new_worktree::of_no_repository;

/// How a file that says of its folder that all in it can be made again begins, by
/// https://bford.info/cachedir/
const TAG: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";

/// How a file of Finder's begins. It writes one into each folder that is looked at in it.
const FINDERS: &[u8] = b"\0\0\0\x01Bud1";

/// How git looks at a worktree, whatever the person's settings and those of the worktree are: by the
/// others a changed file can be hidden from it, and it would remove that.
const LOOKS: &[&str] = &[
    "-c",
    "status.showUntrackedFiles=all",
    "-c",
    "status.showStash=false",
    "-c",
    "core.checkStat=default",
    "-c",
    "core.trustctime=true",
    // It can be wrong, or start a program that stays in the folder.
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.untrackedCache=false",
];

/// Whether what is in `folder` can be made again.
pub(super) fn is_build_folder(folder: &Path) -> bool {
    fs::symlink_metadata(folder).is_ok_and(|of| of.is_dir())
        && (folder.file_name() == Some("node_modules".as_ref())
            || is_file_with(&folder.join("CACHEDIR.TAG"), TAG))
}

pub(super) fn is_finders(path: &Path) -> bool {
    path.file_name() == Some(".DS_Store".as_ref()) && is_file_with(path, FINDERS)
}

fn is_file_with(path: &Path, begin: &[u8]) -> bool {
    let mut read = vec![0; begin.len()];
    fs::symlink_metadata(path).is_ok_and(|of| of.is_file())
        && File::open(path).is_ok_and(|mut file| file.read_exact(&mut read).is_ok())
        && read == begin
}

/// For what asks git for new files. `core.ignorecase` can be wrong, as in a clone that was copied
/// from another disk: then a new file is hidden by a known one of its name in another case.
pub(super) fn by_its_cases(folder: &Path) -> &'static [&'static str] {
    match fs::symlink_metadata(folder.join(".GIT")) {
        Ok(_) => &[],
        Err(_) => &["-c", "core.ignorecase=false"],
    }
}

/// Where git looks: at this folder, with its own files of the worktree in `own`.
#[derive(Clone, Copy)]
pub(super) struct At<'a> {
    pub(super) own: &'a Path,
    pub(super) folder: &'a Path,
}

impl At<'_> {
    pub(super) fn tell(self, command: &mut Command) {
        command
            .current_dir(self.folder)
            // Else `core.worktree` can lead it to another folder.
            .env("GIT_DIR", self.own)
            .env("GIT_WORK_TREE", ".");
    }
}

/// A git that does not write down what it has found out of the files. It can still run a filter that
/// the person has set, as any `git status` does, and that can write.
fn command(at: At, args: &[&str]) -> Command {
    let mut command = git_program();
    at.tell(&mut command);
    command.env("GIT_OPTIONAL_LOCKS", "0").args(args);
    command
}

/// git by the settings of Lapce, and of no repository yet.
pub(super) fn git_program() -> Command {
    let mut command = Command::new("git");
    of_no_repository(&mut command);
    #[cfg(test)]
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "none");
    command.args(LOOKS);
    // A worktree has a longer path where it waits, and git would not see what is deep in it.
    #[cfg(windows)]
    command.args(["-c", "core.longpaths=true"]);
    command
}

fn git(at: At, args: &[&str]) -> Result<Vec<u8>> {
    let output = command(at, args).start_for_output()?;
    if !output.status.success() {
        let words = String::from_utf8_lossy(&output.stderr);
        bail!("{}", words.trim());
    }
    Ok(output.stdout)
}

/// What `read` makes of the answers to `input`. How git ends is for `read` to see by them.
fn answers<T>(
    at: At,
    args: &[&str],
    input: &[u8],
    read: impl FnOnce(&mut dyn BufRead) -> io::Result<T>,
) -> Result<T> {
    let mut git = command(at, args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .start()?;
    let (asks, answers) = (git.stdin.take(), git.stdout.take());
    let (Some(mut asks), Some(answers)) = (asks, answers) else {
        bail!("git has no input or output");
    };
    let read = thread::scope(|scope| {
        // It fails if git ends before.
        scope.spawn(move || asks.write_all(input));
        read(&mut BufReader::new(answers))
    });
    git.wait()?;
    Ok(read?)
}

fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    #[cfg(unix)]
    {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        OsStr::from_bytes(bytes).into()
    }
    // As the system writes it.
    #[cfg(not(unix))]
    Path::new(&*String::from_utf8_lossy(bytes))
        .components()
        .collect()
}

fn parts(output: &[u8]) -> impl Iterator<Item = &[u8]> {
    output
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
}

#[derive(Default)]
pub(super) struct Files {
    /// How many are changed or new.
    pub(super) not_committed: usize,
    /// What git leaves out, but for build folders: files, and folders as a whole.
    pub(super) left_out: Vec<PathBuf>,
    /// New or left out, by Finder.
    pub(super) finders: Vec<PathBuf>,
}

pub(super) fn files(at: At) -> Result<Files> {
    let folder = at.folder;
    let status = [
        "status",
        "--porcelain=v2",
        "-z",
        "--ignored=matching",
        "--ignore-submodules=none",
        "--no-renames",
    ];
    let output = git(at, &[by_its_cases(folder), &status].concat())?;
    let mut files = Files::default();
    for part in parts(&output) {
        let is_left_out = part.starts_with(b"! ");
        if !is_left_out && !part.starts_with(b"? ") {
            files.not_committed += 1;
            continue;
        }
        let path = &part[2..];
        let path = path_from_bytes(path.strip_suffix(b"/").unwrap_or(path));
        let place = folder.join(&path);
        if is_finders(&place) {
            files.finders.push(path);
        } else if !is_left_out {
            files.not_committed += 1;
        } else if !is_build_folder(&place) {
            files.left_out.push(path);
        }
    }
    Ok(files)
}

/// Whether files that git has in the index are not in the folder. Those that a sparse checkout
/// leaves out do not count.
pub(super) fn has_missing_files(at: At) -> Result<bool> {
    let output = git(at, &["diff-files", "--name-only", "--diff-filter=D", "-z"])?;
    Ok(!output.is_empty())
}

#[derive(Default)]
pub(super) struct Index {
    /// Those whose changes git does not tell of.
    pub(super) skipped: Vec<PathBuf>,
    pub(super) has_submodule: bool,
}

pub(super) fn index(at: At) -> Result<Index> {
    let output = git(at, &["ls-files", "-v", "-s", "-z"])?;
    let mut index = Index::default();
    for part in parts(&output) {
        // "H 100644 <id> 0\t<path>", with a small letter for what is assumed to be unchanged.
        let (&[letter, _, ref mode @ ..], Some(tab)) =
            (part, part.iter().position(|byte| *byte == b'\t'))
        else {
            bail!("git ls-files: {}", String::from_utf8_lossy(part));
        };
        index.has_submodule |= mode.starts_with(b"160000 ");
        let path = path_from_bytes(&part[tab + 1..]);
        // A sparse checkout skips all that it leaves out, which is not there.
        let is_left_out = || fs::symlink_metadata(at.folder.join(&path)).is_err();
        if letter.is_ascii_lowercase() || letter == b'S' && !is_left_out() {
            index.skipped.push(path);
        }
    }
    Ok(index)
}

/// Tracked files that are not the ones of the commit although git has them for unchanged, by the
/// filter that they go through on their way into one. git's own for large files is left out: it
/// keeps each in the clone.
pub(super) fn filtered(at: At) -> Result<BTreeMap<String, Vec<PathBuf>>> {
    let config = git(at, &["config", "-z", "--list"])?;
    let filters: HashSet<_> = parts(&config)
        .filter_map(|set| {
            let set = String::from_utf8_lossy(set);
            let (key, command) = set.split_once('\n')?;
            let name = key.strip_prefix("filter.")?;
            let name = name
                .strip_suffix(".clean")
                .or_else(|| name.strip_suffix(".process"))?;
            (!command.is_empty() && name != "lfs").then(|| name.to_string())
        })
        .collect();
    let mut found = BTreeMap::new();
    if filters.is_empty() {
        return Ok(found);
    }
    let index = git(at, &["ls-files", "-s", "-z"])?;
    // "100644 <id> 0\t<path>"
    let files = parts(&index).filter_map(|part| {
        let tab = part.iter().position(|byte| *byte == b'\t')?;
        let id = part.strip_prefix(b"100")?.get(4..44)?;
        Some((id, &part[tab + 1..]))
    });
    let files: Vec<_> = files.collect();
    let paths: Vec<_> = files.iter().flat_map(|(_, path)| [*path, b"\0"]).collect();
    let args = ["check-attr", "-z", "--stdin", "filter"];
    let attributes = answers(at, &args, &paths.concat(), |answers| {
        let mut all = Vec::new();
        answers.read_to_end(&mut all).map(|_| all)
    })?;
    // "<path>", "filter" and its value.
    let attributes: Vec<_> = attributes.split(|byte| *byte == 0).collect();
    let (attributes, _) = attributes.as_chunks::<3>();
    if attributes.len() != files.len() {
        bail!("git check-attr has not told of all files");
    }
    let mut others = Vec::new();
    for ((id, path), attribute) in files.into_iter().zip(attributes) {
        let filter = String::from_utf8_lossy(attribute[2]);
        let file = at.folder.join(path_from_bytes(path));
        if filters.contains(&*filter)
            && fs::symlink_metadata(&file).is_ok_and(|of| of.is_file())
            && Oid::hash_file(ObjectType::Blob, &file)?
                .to_string()
                .as_bytes()
                != id
        {
            others.push((filter, id, path));
        }
    }
    let as_written: Vec<_> =
        others.iter().map(|(_, id, path)| (*id, *path)).collect();
    let are_as_written = are_as_written(at, &as_written)?;
    for ((filter, _, path), is_as_written) in others.into_iter().zip(are_as_written)
    {
        if !is_as_written {
            let of: &mut Vec<_> = found.entry(filter.into_owned()).or_default();
            of.push(path_from_bytes(path));
        }
    }
    Ok(found)
}

/// Whether each file, by the id that the index has for it and its path, is as git would write it. A
/// filter can make another of it by design, as one that encrypts what is in the commits.
fn are_as_written(at: At, files: &[(&[u8], &[u8])]) -> Result<Vec<bool>> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    // git tells the length that a file has without its filter, so something unknown is asked for
    // after each, to know where it ends.
    const END: &[u8] = b"end-of-the-file";
    let can_be_asked = |path: &[u8]| !path.contains(&b'\n');
    let mut input = Vec::new();
    for (id, path) in files.iter().filter(|(_, path)| can_be_asked(path)) {
        input.extend([id, &b" "[..], path, b"\n", END, b" x\n"].concat());
    }
    let end = [END, b" missing\n"].concat();
    answers(
        at,
        &["cat-file", "--batch", "--filters"],
        &input,
        |answers| {
            let mut are = Vec::new();
            for (_, path) in files {
                if !can_be_asked(path) {
                    are.push(false);
                    continue;
                }
                let mut about = Vec::new();
                answers.read_until(b'\n', &mut about)?;
                let mut text = Vec::new();
                // It ends early where a filter fails.
                while !text.ends_with(&end)
                    && answers.read_until(b'\n', &mut text)? > 0
                {}
                let text = text.strip_suffix(&end[..]);
                let text = text.and_then(|text| text.strip_suffix(b"\n"));
                let file = at.folder.join(path_from_bytes(path));
                are.push(text.is_some_and(|text| {
                    fs::read(file).is_ok_and(|file| file == text)
                }));
            }
            Ok(are)
        },
    )
}

/// The branches that git's own files of a worktree name: the one in hand, and those that what has
/// begun goes back to. Each as it was typed.
pub(super) fn names(own: &Path) -> Vec<String> {
    let read = |file: &str| {
        let text = fs::read_to_string(own.join(file)).ok()?;
        Some(text.trim_end().to_string())
    };
    let head = read("HEAD");
    let head = head.and_then(|head| Some(head.strip_prefix("ref: ")?.to_string()));
    let bisects = read("BISECT_START").map(|short| format!("refs/heads/{short}"));
    let rebases = ["rebase-merge/head-name", "rebase-apply/head-name"].map(read);
    head.into_iter()
        .chain(bisects)
        .chain(rebases.into_iter().flatten())
        .chain(moved_by_a_rebase(own))
        .collect()
}

/// Those that a rebase of another branch takes along, and that it cannot end without.
pub(super) fn moved_by_a_rebase(own: &Path) -> Vec<String> {
    // Each has three lines: its name, and its commit before and after.
    let all = fs::read_to_string(own.join("rebase-merge/update-refs"));
    let all = all.unwrap_or_default();
    all.lines().step_by(3).map(str::to_string).collect()
}

/// What has begun at `branch` and goes back to it as it ends, by git's own files of a worktree.
pub(super) fn goes_back(own: &Path, branch: &str) -> Option<Stopped> {
    let is_in = |file: &str, name: &str| {
        let text = fs::read_to_string(own.join(file));
        text.is_ok_and(|text| text.trim_end() == name)
    };
    let short = branch.strip_prefix("refs/heads/").unwrap_or(branch);
    let is_rebase = is_in("rebase-merge/head-name", branch)
        || is_in("rebase-apply/head-name", branch);
    [
        (is_rebase, Stopped::Rebase),
        (is_in("BISECT_START", short), Stopped::Bisect),
    ]
    .into_iter()
    .find_map(|(is_it, what)| is_it.then_some(what))
}

/// What has begun and not ended, by git's own files of a worktree.
pub(super) fn stopped(own: &Path) -> Option<Stopped> {
    let has = |name: &str| own.join(name).exists();
    if has("rebase-apply") {
        return Some(match has("rebase-apply/applying") {
            true => Stopped::Am,
            false => Stopped::Rebase,
        });
    }
    let todo = fs::read_to_string(own.join("sequencer/todo")).unwrap_or_default();
    let reverts = has("REVERT_HEAD") || todo.starts_with("revert");
    [
        (has("rebase-merge"), Stopped::Rebase),
        (has("MERGE_HEAD"), Stopped::Merge),
        (reverts, Stopped::Revert),
        (
            has("CHERRY_PICK_HEAD") || has("sequencer"),
            Stopped::CherryPick,
        ),
        (has("BISECT_LOG"), Stopped::Bisect),
    ]
    .into_iter()
    .find_map(|(is_it, what)| is_it.then_some(what))
}

/// The folders that others are mounted at, those of the same disk too.
#[cfg(target_os = "linux")]
pub(super) fn disks() -> Vec<PathBuf> {
    let all = fs::read("/proc/self/mountinfo").unwrap_or_default();
    let lines = all.split(|byte| *byte == b'\n');
    let place = |line: &[u8]| {
        let place = line.split(|byte| *byte == b' ').nth(4)?;
        Some(path_from_bytes(&without_octals(place)))
    };
    lines.filter_map(place).collect()
}

#[cfg(not(target_os = "linux"))]
pub(super) fn disks() -> Vec<PathBuf> {
    Vec::new()
}

/// Where the disk is mounted that has `folder`, by the real path. None if that cannot be told.
#[cfg(unix)]
pub(super) fn disk_of(folder: &Path) -> Option<PathBuf> {
    let folder = folder.canonicalize().ok()?;
    let mut ancestors = folder.ancestors();
    ancestors.find(|at| is_mounted(at)).map(Path::to_path_buf)
}

#[cfg(target_os = "linux")]
pub(super) fn is_mounted(at: &Path) -> bool {
    disks().iter().any(|disk| disk == at)
}

/// Not by the number of the disk alone, which can be another one after a restart.
#[cfg(all(unix, not(target_os = "linux")))]
pub(super) fn is_mounted(at: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;

    let disk = |at: &Path| Some(at.metadata().ok()?.dev());
    match at.parent() {
        Some(above) => disk(at).is_some_and(|of| Some(of) != disk(above)),
        None => true,
    }
}

/// A disk can be mounted in a folder too, which is a kind of link.
#[cfg(windows)]
pub(super) fn disk_of(folder: &Path) -> Option<PathBuf> {
    let has_link = folder.ancestors().any(Path::is_symlink);
    let drive = folder.ancestors().last()?;
    (!has_link && drive.has_root()).then(|| drive.to_path_buf())
}

#[cfg(windows)]
pub(super) fn is_mounted(at: &Path) -> bool {
    at.is_dir()
}

/// A space is "\040" there.
#[cfg(target_os = "linux")]
fn without_octals(text: &[u8]) -> Vec<u8> {
    let mut plain = Vec::new();
    let mut left = text;
    while let [first, rest @ ..] = left {
        let digits = rest.get(..3).filter(|_| *first == b'\\');
        let octal = digits
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 8).ok());
        plain.push(octal.unwrap_or(*first));
        left = if octal.is_some() { &rest[3..] } else { rest };
    }
    plain
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    use super::without_octals;
    use super::{disk_of, is_mounted};

    #[test]
    fn a_folder_has_a_disk_that_is_mounted() {
        let folder = tempfile::tempdir().unwrap();
        let disk = disk_of(folder.path()).unwrap();
        assert!(is_mounted(&disk), "{}", disk.display());
        let folder = folder.path().canonicalize().unwrap();
        #[cfg(unix)]
        assert!(folder.starts_with(&disk) && !is_mounted(&folder));
        assert!(!is_mounted(&folder.join("none")));
        assert_eq!(disk_of(&folder.join("none")).is_some(), cfg!(windows));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_disk_in_another_is_the_one_that_counts() {
        let disk = disk_of("/proc/self".as_ref());
        assert_eq!(disk.as_deref(), Some("/proc".as_ref()));
        assert_eq!(disk_of("/".as_ref()).as_deref(), Some("/".as_ref()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_place_of_a_disk_can_have_a_space() {
        let plain =
            |text: &str| String::from_utf8(without_octals(text.as_bytes())).unwrap();
        assert_eq!(plain("/a\\040b/c"), "/a b/c");
        assert_eq!(plain("/a\\134040"), "/a\\040");
        assert_eq!(plain("/a\\0"), "/a\\0");
    }
}
