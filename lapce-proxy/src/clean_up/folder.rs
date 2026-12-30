//! What the folder of a worktree has that would be lost with it.

use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    process::Command,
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
pub(super) const LOOKS: &[&str] = &[
    "-c",
    "status.showUntrackedFiles=all",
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

/// A git that does not write down what it has found out of the files. It can still run a filter that
/// the person has set, as any `git status` does, and that can write.
fn git(folder: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let mut command = Command::new("git");
    of_no_repository(&mut command);
    #[cfg(test)]
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "none");
    let output = command
        .current_dir(folder)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(LOOKS)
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
    /// New or left out, by Finder.
    pub(super) finders: Vec<PathBuf>,
}

pub(super) fn files(folder: &Path) -> Result<Files> {
    let status = [
        "status",
        "--porcelain=v2",
        "-z",
        "--ignored=matching",
        "--ignore-submodules=none",
        "--no-renames",
    ];
    let output = git(folder, &[by_its_cases(folder), &status].concat())?;
    let mut files = Files::default();
    for part in parts(&output) {
        let is_left_out = part.starts_with(b"! ");
        if !is_left_out && !part.starts_with(b"? ") {
            files.not_committed += 1;
            continue;
        }
        let path = &part[2..];
        let path = path_of(path.strip_suffix(b"/").unwrap_or(path));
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
pub(super) fn has_missing_files(folder: &Path) -> Result<bool> {
    let output = git(
        folder,
        &["diff-files", "--name-only", "--diff-filter=D", "-z"],
    )?;
    Ok(!output.is_empty())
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

/// Tracked files that are not the ones of the commit although git has them for unchanged, by the
/// filter that they go through on their way into one. git's own for large files is left out: it
/// keeps each in the clone.
pub(super) fn filtered(folder: &Path) -> Result<Vec<(String, Vec<PathBuf>)>> {
    let config = git(folder, &["config", "-z", "--list"])?;
    let mut filters: Vec<_> = parts(&config)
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
    filters.sort();
    filters.dedup();
    let mut found = Vec::new();
    for filter in filters {
        let its = format!(":(top,attr:filter={filter})");
        let output = git(folder, &["ls-files", "-s", "-z", "--", &its])?;
        let mut names = Vec::new();
        for part in parts(&output) {
            // "100644 <id> 0\t<path>"
            let tab = part.iter().position(|byte| *byte == b'\t');
            let Some(tab) = tab.filter(|_| part.starts_with(b"100")) else {
                continue;
            };
            let about = String::from_utf8_lossy(&part[..tab]);
            let id = about.split(' ').nth(1).unwrap_or_default();
            let path = path_of(&part[tab + 1..]);
            let file = folder.join(&path);
            if !fs::symlink_metadata(&file).is_ok_and(|of| of.is_file()) {
                continue;
            }
            if Oid::hash_file(ObjectType::Blob, &file)?.to_string() != id {
                names.push(path);
            }
        }
        if !names.is_empty() {
            found.push((filter, names));
        }
    }
    Ok(found)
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
        .collect()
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
