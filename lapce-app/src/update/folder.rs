//! The folder that an update has beside the Lapce that it replaces.

use std::{
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
    time::Duration,
};

use super::Failure;

const PREFIX: &str = ".lapce-update-";
/// Held by the process whose folder it is.
const LOCK: &str = "lock";
/// Names the old app or program that was put beside the new one, and the new one, on a line each.
const OLD: &str = "old";
/// Names the folder where the disk image is while it is copied from.
const IMAGE: &str = "image";

/// A hidden folder for the files of one update. Dropped, it is deleted.
pub struct Folder {
    path: PathBuf,
    lock: Option<File>,
}

impl Folder {
    pub fn new(beside: &Path) -> Result<Folder, Failure> {
        let failed = |err: std::io::Error| match err.kind() {
            std::io::ErrorKind::PermissionDenied
            | std::io::ErrorKind::ReadOnlyFilesystem => {
                Failure::CantReplace(beside.to_path_buf())
            }
            _ => Failure::unpacking(err),
        };
        let mut tries = 0;
        loop {
            let made = tempfile::Builder::new().prefix(PREFIX).tempdir_in(beside);
            let path = made.map_err(failed)?.into_path();
            match lock_new(&path) {
                Ok(Some(lock)) => {
                    let lock = Some(lock);
                    return Ok(Folder { path, lock });
                }
                // Another Lapce that clears up can take a folder before it is locked.
                Ok(None) if tries < 10 => tries += 1,
                Ok(None) => return Err(Failure::CantReplace(beside.to_path_buf())),
                Err(err) => {
                    let _ = std::fs::remove_dir_all(&path);
                    return Err(failed(err));
                }
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// A folder for a disk image, in the system's one for passing files: not every volume lets an
    /// image be mounted in it. It is noted here, so that who clears up takes the image out.
    pub fn for_image(&self) -> std::io::Result<PathBuf> {
        let made = tempfile::Builder::new().prefix(PREFIX).tempdir()?;
        let path = made
            .path()
            .to_str()
            .ok_or(std::io::ErrorKind::InvalidFilename)?;
        std::fs::write(self.path.join(IMAGE), path)?;
        Ok(made.into_path())
    }

    /// Takes the disk image out.
    pub fn take_out_image(&self) -> std::io::Result<()> {
        take_out_image(&self.path)
    }

    /// Notes that `old` will be the name of what `new` is the name of now. Both are beside this
    /// folder.
    pub fn note_old(&self, old: &Path, new: &Path) -> std::io::Result<()> {
        let name = |path: &Path| {
            let name = path.file_name().unwrap_or_default();
            name.to_str().map(str::to_string).ok_or_else(|| {
                std::io::Error::other(format!("{} is no text", path.display()))
            })
        };
        let names = format!("{}\n{}\n", name(old)?, name(new)?);
        std::fs::write(self.path.join(OLD), names)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        delete(&self.path, self.lock.take());
    }
}

fn lock_new(folder: &Path) -> std::io::Result<Option<File>> {
    let path = folder.join(LOCK);
    let made = OpenOptions::new().write(true).create_new(true).open(&path);
    let lock = match made {
        Ok(lock) => lock,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    match lock.try_lock() {
        Ok(()) => Ok(path.exists().then_some(lock)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(err)) => Err(err),
    }
}

/// Whether an update made the folder at `path`.
pub fn is_one(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().starts_with(PREFIX)
}

/// Deletes the folders of updates in `beside` that no process holds, with the old app or program
/// that each names. `running` is the program of this process. What is younger than `keep` stays.
pub fn clean_up(beside: &Path, running: &Path, keep: Duration) {
    for entry in std::fs::read_dir(beside).into_iter().flatten().flatten() {
        let folder = entry.path();
        // A link would have what it leads to deleted.
        let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if !is_folder || !is_one(&folder) || is_younger(&folder, keep) {
            continue;
        }
        let lock = match OpenOptions::new().write(true).open(folder.join(LOCK)) {
            Ok(lock) if lock.try_lock().is_ok() => Some(lock),
            // One that is being made has no lock yet, and starts again if it is gone.
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            _ => continue,
        };
        if delete_old(&folder, beside, running) {
            delete(&folder, lock);
        }
    }
}

/// Whether something was put into `folder` within `age`.
fn is_younger(folder: &Path, age: Duration) -> bool {
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut dates = files.filter_map(|file| file.metadata().ok()?.modified().ok());
    dates.any(|date| date.elapsed().is_ok_and(|elapsed| elapsed < age))
}

/// Deletes the old app or program that `folder` names. False if it has to stay for now: this
/// process or another one runs it, or it is all there is.
fn delete_old(folder: &Path, beside: &Path, running: &Path) -> bool {
    let Ok(names) = std::fs::read_to_string(folder.join(OLD)) else {
        return true;
    };
    let Some((old, new)) = names.trim_end().split_once('\n') else {
        // Cut off as it was written, so nothing has that name yet.
        return true;
    };
    let is_name = |name: &str| Path::new(name).file_name() == Some(name.as_ref());
    if !is_name(old) || !is_name(new) {
        return true;
    }
    let (old, new) = (beside.join(old), beside.join(new));
    if !old.exists() {
        return true;
    }
    if !new.exists() || running.starts_with(&old) {
        return false;
    }
    let deleted = match old.is_dir() {
        true => std::fs::remove_dir_all(&old),
        false => std::fs::remove_file(&old),
    };
    if let Err(err) = &deleted {
        tracing::info!("{} stays for now: {err}", old.display());
    }
    deleted.is_ok()
}

fn take_out_image(folder: &Path) -> std::io::Result<()> {
    let note = folder.join(IMAGE);
    let Ok(path) = std::fs::read_to_string(&note) else {
        return Ok(());
    };
    let mounted = Path::new(&path);
    if is_one(mounted) && mounted.exists() {
        super::place::unmount(mounted)?;
        // It is empty, or something else is there.
        match std::fs::remove_dir(mounted) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            removed => removed?,
        }
    }
    std::fs::remove_file(note)
}

/// Deletes `folder`, its lock last, unless its disk image can't be taken out.
fn delete(folder: &Path, lock: Option<File>) {
    if let Err(err) = take_out_image(folder) {
        tracing::error!("{} stays: {err}", folder.display());
        return;
    }
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.file_name() == LOCK {
            continue;
        }
        let path = entry.path();
        let deleted = match entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            true => std::fs::remove_dir_all(&path),
            false => std::fs::remove_file(&path),
        };
        match deleted {
            Ok(()) => {}
            // On a volume without attributes their files go with the file that they are of.
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                tracing::info!("{} stays for now: {err}", path.display());
                return;
            }
        }
    }
    // Windows deletes no file that is open.
    drop(lock);
    let _ = std::fs::remove_file(folder.join(LOCK));
    if let Err(err) = std::fs::remove_dir(folder) {
        tracing::info!("{} stays for now: {err}", folder.display());
    }
}
