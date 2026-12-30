//! What the folder of a worktree has that would be lost with it.

use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime},
};

use anyhow::{Result, bail};
use lapce_core::process::Start;
use lapce_rpc::clean_up::Stopped;
use walkdir::WalkDir;

use crate::new_worktree::of_no_repository;

/// How a file that says of its folder that all in it can be made again begins, by
/// https://bford.info/cachedir/
const TAG: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Whether what is in `folder` can be made again.
fn is_build_folder(folder: &Path) -> bool {
    let is = |path: &Path, is_it: fn(&fs::Metadata) -> bool| {
        fs::symlink_metadata(path).is_ok_and(|of| is_it(&of))
    };
    if !is(folder, fs::Metadata::is_dir) {
        return false;
    }
    let tag = folder.join("CACHEDIR.TAG");
    let begins_so = || {
        let mut begin = [0; TAG.len()];
        let read = File::open(&tag).and_then(|mut tag| tag.read_exact(&mut begin));
        read.is_ok() && begin == TAG
    };
    folder.file_name() == Some("node_modules".as_ref())
        || is(&tag, fs::Metadata::is_file) && begins_so()
}

/// A git that writes nothing, not even what it has found out of the files.
fn git(folder: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let mut command = Command::new("git");
    of_no_repository(&mut command);
    let output = command
        .current_dir(folder)
        .env("GIT_OPTIONAL_LOCKS", "0")
        // These can be wrong, or start a program that stays in the folder.
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.untrackedCache=false",
        ])
        .args(args)
        .start_for_output()?;
    if !output.status.success() {
        let words = String::from_utf8_lossy(&output.stderr);
        bail!("{}", words.trim());
    }
    Ok(output.stdout)
}

fn path_of(bytes: &[u8]) -> PathBuf {
    #[cfg(unix)]
    {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        OsStr::from_bytes(bytes).into()
    }
    #[cfg(not(unix))]
    String::from_utf8_lossy(bytes).into_owned().into()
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
}

pub(super) fn files(folder: &Path) -> Result<Files> {
    let output = git(
        folder,
        &[
            "status",
            "--porcelain=v2",
            "-z",
            "--untracked-files=all",
            "--ignored=matching",
            "--ignore-submodules=none",
            "--no-renames",
        ],
    )?;
    let mut files = Files::default();
    for part in parts(&output) {
        let Some(path) = part.strip_prefix(b"! ") else {
            files.not_committed += 1;
            continue;
        };
        let path = path_of(path.strip_suffix(b"/").unwrap_or(path));
        if !is_build_folder(&folder.join(&path)) {
            files.left_out.push(path);
        }
    }
    Ok(files)
}

#[derive(Default)]
pub(super) struct Index {
    /// Those whose changes git does not tell of.
    pub(super) skipped: Vec<PathBuf>,
    pub(super) has_submodule: bool,
}

pub(super) fn index(folder: &Path) -> Result<Index> {
    let output = git(folder, &["ls-files", "-v", "-s", "-z"])?;
    let mut index = Index::default();
    for part in parts(&output) {
        // "H 100644 <id> 0\t<path>", with a small letter for what is assumed to be unchanged.
        let (&[letter, _, ref mode @ ..], Some(tab)) =
            (part, part.iter().position(|byte| *byte == b'\t'))
        else {
            bail!("git ls-files: {}", String::from_utf8_lossy(part));
        };
        index.has_submodule |= mode.starts_with(b"160000 ");
        let path = path_of(&part[tab + 1..]);
        // A sparse checkout skips all that it leaves out, which is not there.
        let is_left_out = || fs::symlink_metadata(folder.join(&path)).is_err();
        if letter.is_ascii_lowercase() || letter == b'S' && !is_left_out() {
            index.skipped.push(path);
        }
    }
    Ok(index)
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

/// Whether anything in it but build files was written in the day before `now`.
pub(super) fn has_changed(folder: &Path, now: SystemTime) -> bool {
    let is_looked_at = |entry: &walkdir::DirEntry| {
        entry.file_name() != ".git"
            && !(entry.file_type().is_dir() && is_build_folder(entry.path()))
    };
    let all = WalkDir::new(folder).into_iter().filter_entry(is_looked_at);
    all.flatten().any(|entry| {
        let written = entry.metadata().ok().and_then(|of| of.modified().ok());
        written.is_some_and(|at| now.duration_since(at).is_ok_and(|ago| ago < DAY))
            || written.is_some_and(|at| at > now)
    })
}

/// The folders that other disks are mounted at.
#[cfg(target_os = "linux")]
pub(super) fn disks() -> Vec<PathBuf> {
    let all = fs::read("/proc/self/mountinfo").unwrap_or_default();
    let lines = all.split(|byte| *byte == b'\n');
    let place = |line: &[u8]| {
        let place = line.split(|byte| *byte == b' ').nth(4)?;
        Some(path_of(&without_octals(place)))
    };
    lines.filter_map(place).collect()
}

#[cfg(not(target_os = "linux"))]
pub(super) fn disks() -> Vec<PathBuf> {
    Vec::new()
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

/// Whether what git leaves out can go to a trash. On Linux the first file that goes there makes it,
/// on a server too, where nobody would look into it.
pub(super) fn has_trash() -> bool {
    if !cfg!(target_os = "linux") {
        return true;
    }
    let data = std::env::var_os("XDG_DATA_HOME").filter(|of| !of.is_empty());
    let home =
        || Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share"));
    let data = data.map(PathBuf::from).or_else(home);
    data.is_some_and(|data| data.join("Trash").is_dir())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::without_octals;

    #[test]
    fn the_place_of_a_disk_can_have_a_space() {
        let plain =
            |text: &str| String::from_utf8(without_octals(text.as_bytes())).unwrap();
        assert_eq!(plain("/a\\040b/c"), "/a b/c");
        assert_eq!(plain("/a\\134040"), "/a\\040");
        assert_eq!(plain("/a\\0"), "/a\\0");
    }
}
