//! What an update replaces, and how, on each system.

use std::{
    io::{Error, ErrorKind, Result as IoResult},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use lapce_core::directory::Directory;

use super::{Failure, Folder, Step, program, step};

/// A program of the system that takes longer does not come to an end.
pub const LONGEST: Duration = Duration::from_secs(180);

/// The Lapce that an update replaces.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// The `.app` of macOS.
    App(PathBuf),
    /// The program of Linux, a file alone.
    Program(PathBuf),
    /// The portable program of Windows, which can be renamed while it runs, but not replaced.
    Portable(PathBuf),
    /// The program that the installer of Windows has put there.
    Installed(PathBuf),
}

/// How the new version was put in place.
#[derive(Debug)]
pub enum Put {
    /// The two changed places, or the installer does it later.
    Swapped,
    /// The old one has this name now.
    Renamed(PathBuf),
}

impl Place {
    /// The place of `program`, if it is one that an update can replace.
    pub fn find(program: &Path) -> Result<Place, Failure> {
        if cfg!(target_os = "macos") {
            return Place::app_of(program);
        }
        let program = program.to_path_buf();
        Ok(match (cfg!(windows), cfg!(feature = "portable")) {
            (false, _) => Place::Program(program),
            (true, true) => Place::Portable(program),
            (true, false) => Place::Installed(program),
        })
    }

    fn app_of(program: &Path) -> Result<Place, Failure> {
        let folder = program.parent().unwrap_or(program);
        let app = folder
            .ends_with("Contents/MacOS")
            .then(|| folder.ancestors().nth(2))
            .flatten()
            .filter(|app| app.extension().is_some_and(|ext| ext == "app"));
        app.map(|app| Place::App(app.to_path_buf()))
            .ok_or_else(|| Failure::CantReplace(folder.to_path_buf()))
    }

    fn path(&self) -> &Path {
        match self {
            Place::App(path)
            | Place::Program(path)
            | Place::Portable(path)
            | Place::Installed(path) => path,
        }
    }

    /// The folder that has the app or program.
    fn parent(&self) -> &Path {
        self.path().parent().unwrap_or(self.path())
    }

    /// Where the new version is unpacked: on the volume that it is put on. The installer is no part
    /// of the place, and only an administrator can write there.
    pub fn folder_for_update(&self) -> PathBuf {
        match self {
            Place::Installed(_) => {
                Directory::updates_directory().unwrap_or_else(std::env::temp_dir)
            }
            _ => self.parent().to_path_buf(),
        }
    }

    /// Whether the place can be written, before anything is downloaded for it.
    pub fn look(&self) -> Result<(), Failure> {
        let folders: &[PathBuf] = &match self {
            Place::App(app) => {
                // A disk image is, and so is the place from which macOS runs an app that was opened
                // where it was downloaded.
                #[cfg(target_os = "macos")]
                if is_read_only_volume(app) {
                    return Err(Failure::MoveToApplications);
                }
                // A folder that changes its parent is written too.
                vec![self.parent().into(), app.clone(), app.join("Contents")]
            }
            Place::Program(_) | Place::Portable(_) => vec![self.parent().into()],
            Place::Installed(program) => return no_other_runs(program),
        };
        match folders.iter().all(|folder| can_write(folder)) {
            true => Ok(()),
            false => Err(Failure::CantReplace(self.parent().to_path_buf())),
        }
    }

    /// The file of a release that is for this place.
    pub fn asset(&self) -> String {
        let name = match (self, std::env::consts::ARCH) {
            (Place::App(_), _) => "Lapce-macos.dmg",
            (Place::Program(_), "x86_64") => "lapce-linux-amd64.tar.gz",
            (Place::Program(_), "aarch64") => "lapce-linux-arm64.tar.gz",
            (Place::Program(_), arch) => {
                return format!("lapce-linux-{arch}.tar.gz");
            }
            (Place::Portable(_), _) => "Lapce-windows-portable.zip",
            (Place::Installed(_), _) => "Lapce-windows.msi",
        };
        name.to_string()
    }

    /// Unpacks the file that was downloaded, and returns the new app, program or installer.
    pub fn unpack(
        &self,
        downloaded: &Path,
        folder: &Folder,
    ) -> Result<PathBuf, Failure> {
        let new = match self {
            Place::App(_) => copy_from_image(downloaded, folder, "Lapce.app")?,
            Place::Program(_) => unpack_program(downloaded, folder.path())
                .map_err(Failure::unpacking)?,
            Place::Portable(_) => {
                let unpack = || -> anyhow::Result<()> {
                    let archive = std::fs::File::open(downloaded)?;
                    Ok(zip::ZipArchive::new(archive)?.extract(folder.path())?)
                };
                unpack().map_err(Failure::unpacking)?;
                folder.path().join("lapce.exe")
            }
            Place::Installed(_) => return Ok(downloaded.to_path_buf()),
        };
        let _ = std::fs::remove_file(downloaded);
        Ok(new)
    }

    /// Whether `new` is signed as the app that it replaces, where that is signed by a team.
    pub fn check_signature(&self, new: &Path) -> Result<(), Failure> {
        #[cfg(target_os = "macos")]
        if let Place::App(app) = self
            && let Some(requirement) = super::signature::requirement_of(app)?
            && !super::signature::is_signed_as(new, &requirement)?
        {
            return Err(Failure::NotReleased);
        }
        let _ = new;
        Ok(())
    }

    /// The program of `new`, unless that is an installer.
    pub fn program_in(&self, new: &Path) -> Option<PathBuf> {
        match self {
            Place::App(_) => Some(new.join("Contents/MacOS/lapce")),
            Place::Program(_) | Place::Portable(_) => Some(new.to_path_buf()),
            Place::Installed(_) => None,
        }
    }

    /// Puts `new` in place. After an error the old one is there again.
    pub fn put(&self, new: &Path, folder: &Folder) -> Result<Put, Failure> {
        match self {
            Place::App(app) => {
                match swap(&new.join("Contents"), &app.join("Contents")) {
                    Err(err) if is_no_swap(&err) => self.rename_both(new, folder),
                    // It gives the app a new date, by which macOS reads its version again.
                    swapped => swapped
                        .map(|()| Put::Swapped)
                        .map_err(|err| self.not_put(err)),
                }
            }
            Place::Program(program) => {
                let old = folder.path().join("old-program");
                std::fs::hard_link(program, &old)
                    .or_else(|_| std::fs::copy(program, &old).map(|_| ()))
                    .map_err(|err| self.not_put(err))?;
                step(Step::Noted)?;
                std::fs::rename(new, program).map_err(|err| self.not_put(err))?;
                Ok(Put::Renamed(old))
            }
            Place::Portable(_) => self.rename_both(new, folder),
            Place::Installed(program) => {
                no_other_runs(program)?;
                Ok(Put::Swapped)
            }
        }
    }

    /// Renames the old one to a free name and `new` to the old one's.
    fn rename_both(&self, new: &Path, folder: &Folder) -> Result<Put, Failure> {
        let path = self.path();
        let started = Instant::now();
        let old = loop {
            let old = free_name(path);
            folder
                .note_old(&old, path)
                .map_err(|err| self.not_put(err))?;
            step(Step::Noted)?;
            match std::fs::rename(path, &old) {
                Ok(()) => break old,
                // Another Lapce that updates has it away between its two renames.
                Err(err)
                    if err.kind() == ErrorKind::NotFound
                        && started.elapsed() < Duration::from_secs(2) =>
                {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(err) => return Err(self.not_put(err)),
            }
        };
        let renamed = step(Step::Between).and_then(|()| {
            std::fs::rename(new, path).map_err(|err| self.not_put(err))
        });
        if let Err(err) = renamed {
            if let Err(back) = std::fs::rename(&old, path) {
                tracing::error!("Lapce stays at {}: {back}", old.display());
            }
            return Err(err);
        }
        Ok(Put::Renamed(old))
    }

    /// Puts the old one back after [`put`](Self::put).
    pub fn take_back(&self, put: Put, new: &Path) {
        let back = match (self, put) {
            (Place::App(app), Put::Swapped) => {
                swap(&new.join("Contents"), &app.join("Contents"))
            }
            (Place::App(_) | Place::Portable(_), Put::Renamed(old)) => {
                std::fs::rename(self.path(), new)
                    .and_then(|()| std::fs::rename(old, self.path()))
            }
            (_, Put::Renamed(old)) => std::fs::rename(old, self.path()),
            (_, Put::Swapped) => Ok(()),
        };
        if let Err(err) = back {
            tracing::error!("The old Lapce is not put back: {err}");
        }
    }

    fn not_put(&self, err: Error) -> Failure {
        match err.kind() {
            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => {
                Failure::CantReplace(self.parent().to_path_buf())
            }
            ErrorKind::StorageFull => Failure::NoRoom,
            _ => Failure::NotPut(err),
        }
    }
}

/// `lapce-old.exe` for `lapce.exe`, `Lapce old.app` for `Lapce.app`, or the next that is free:
/// another Lapce can still run the last old one, and a person can have an app of that name.
fn free_name(path: &Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path.extension().unwrap_or_default().to_string_lossy();
    let gap = if ext == "app" { " " } else { "-" };
    let names = (1..).map(|n| match n {
        1 => format!("{stem}{gap}old.{ext}"),
        n => format!("{stem}{gap}old{gap}{n}.{ext}"),
    });
    names
        .map(|name| path.with_file_name(name))
        .find(|path| !path.exists())
        .expect("one of all names")
}

#[cfg(unix)]
fn can_write(folder: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(folder) = std::ffi::CString::new(folder.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `folder` ends with a nul and lives through the call.
    unsafe { libc::access(folder.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
}

/// The attributes of a folder say nothing of who can write in it on Windows.
#[cfg(not(unix))]
fn can_write(folder: &Path) -> bool {
    tempfile::tempfile_in(folder).is_ok()
}

fn unpack_program(archive: &Path, folder: &Path) -> anyhow::Result<PathBuf> {
    let archive = flate2::read::GzDecoder::new(std::fs::File::open(archive)?);
    for entry in tar::Archive::new(archive).entries()? {
        let mut entry = entry?;
        if entry.path()?.ends_with("Lapce/lapce") {
            let new = folder.join("lapce");
            entry.unpack(&new)?;
            return Ok(new);
        }
    }
    Err(anyhow::anyhow!("it has no Lapce/lapce"))
}

/// Copies `name` out of the disk image into `folder`.
fn copy_from_image(
    image: &Path,
    folder: &Folder,
    name: &str,
) -> Result<PathBuf, Failure> {
    let new = folder.path().join(name);
    let mounted = folder.for_image().map_err(Failure::unpacking)?;
    let mut attach = Command::new("/usr/bin/hdiutil");
    attach
        .args([
            "attach",
            "-readonly",
            "-nobrowse",
            "-noautoopen",
            "-mountpoint",
        ])
        .arg(&mounted)
        .arg(image);
    let copied = run(&mut attach, LONGEST).and_then(|()| {
        // It keeps the signature, which is in links and attributes too.
        let mut copy = Command::new("/usr/bin/ditto");
        run(copy.arg(mounted.join(name)).arg(&new), LONGEST)
    });
    let out = folder.take_out_image();
    copied.map_err(|err| match err.to_string() {
        text if text.contains("No space left on device") => Failure::NoRoom,
        _ => Failure::unpacking(err),
    })?;
    out.map_err(Failure::unpacking)?;
    Ok(new)
}

/// Unmounts the disk image at `mounted`, if one is there.
pub fn unmount(mounted: &Path) -> IoResult<()> {
    if !is_mounted(mounted) {
        return Ok(());
    }
    let detach = |options: &[&str]| {
        let mut detach = Command::new("/usr/bin/hdiutil");
        run(detach.arg("detach").arg(mounted).args(options), LONGEST / 6)
    };
    // Something of the system can look at a volume that has just come.
    let mut last = Ok(());
    for (wait, options) in [(0, &[][..]), (300, &[]), (1000, &[]), (0, &["-force"])]
    {
        std::thread::sleep(Duration::from_millis(wait));
        last = detach(options);
        // The volume can be gone with an error for the image behind it.
        if last.is_ok() || !is_mounted(mounted) {
            return Ok(());
        }
    }
    last
}

/// Whether a volume is at `path`: it is on another one than its parent.
fn is_mounted(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let volume = |path: &Path| std::fs::metadata(path).map(|m| m.dev()).ok();
        let own = volume(path);
        own.is_some() && own != path.parent().and_then(volume)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

/// Runs a program of the system, with what it says as the error.
fn run(command: &mut Command, bound: Duration) -> IoResult<()> {
    let output = program::output(command, bound)?;
    match output.status.success() {
        true => Ok(()),
        false => Err(Error::other(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        )),
    }
}

/// Has `one` and `other` change places in one step.
#[cfg(target_os = "macos")]
fn swap(one: &Path, other: &Path) -> IoResult<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let one = CString::new(one.as_os_str().as_bytes())?;
    let other = CString::new(other.as_os_str().as_bytes())?;
    // SAFETY: both end with a nul and live through the call.
    match unsafe {
        libc::renamex_np(one.as_ptr(), other.as_ptr(), libc::RENAME_SWAP)
    } {
        0 => Ok(()),
        _ => Err(Error::last_os_error()),
    }
}

#[cfg(not(target_os = "macos"))]
fn swap(_one: &Path, _other: &Path) -> IoResult<()> {
    Err(ErrorKind::Unsupported.into())
}

/// Whether `err` says that the volume can't swap.
fn is_no_swap(err: &Error) -> bool {
    #[cfg(unix)]
    if matches!(err.raw_os_error(), Some(libc::ENOTSUP | libc::EINVAL)) {
        return true;
    }
    err.kind() == ErrorKind::Unsupported
}

#[cfg(target_os = "macos")]
fn is_read_only_volume(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `path` ends with a nul, and `stat` is filled if the call says so.
    unsafe {
        libc::statfs(path.as_ptr(), stat.as_mut_ptr()) == 0
            && stat.assume_init().f_flags & libc::MNT_RDONLY as u32 != 0
    }
}

/// The installer can't replace a program that runs.
#[cfg(not(windows))]
fn no_other_runs(_program: &Path) -> Result<(), Failure> {
    Ok(())
}

#[cfg(windows)]
fn no_other_runs(program: &Path) -> Result<(), Failure> {
    match super::successor::others_run(program) {
        Ok(false) => Ok(()),
        Ok(true) => Err(Failure::AnotherIsOpen),
        Err(err) => Err(Failure::NotPut(err)),
    }
}

/// `path` as programs of Windows take it: without the prefix that one through no link has.
#[cfg(windows)]
pub fn without_prefix(path: PathBuf) -> PathBuf {
    let is_short = path.as_os_str().len() < 260;
    match path.to_str().and_then(|path| path.strip_prefix(r"\\?\")) {
        Some(short) if is_short && short.as_bytes().get(1) == Some(&b':') => {
            short.into()
        }
        _ => path,
    }
}
