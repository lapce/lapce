//! Updating Lapce. The steps here know no window; `restart.rs` asks and tells.
//!
//! The new version is unpacked in a [`Folder`] beside the one that runs, tried there, and put in
//! its place by renaming, so that at each moment one of the two can be started.

use std::{
    ffi::OsString,
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow};
use lapce_core::{directory::Directory, meta};
use serde::Deserialize;

mod folder;
mod place;
mod successor;

use folder::Folder;
use place::Place;

#[derive(Clone, Deserialize, Debug)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub target_commitish: String,
    pub assets: Vec<ReleaseAsset>,
    #[serde(skip)]
    pub version: String,
}

#[derive(Clone, Deserialize, Debug)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
}

pub fn get_latest_release() -> Result<ReleaseInfo> {
    #[cfg(feature = "test-support")]
    if let Ok(url) = std::env::var(testing::RELEASE_VAR) {
        return release_at(&url);
    }
    let url = match meta::RELEASE {
        meta::ReleaseType::Debug => {
            return Err(anyhow!("no release for debug"));
        }
        meta::ReleaseType::Nightly => {
            "https://api.github.com/repos/lapce/lapce/releases/tags/nightly"
        }
        _ => "https://api.github.com/repos/lapce/lapce/releases/latest",
    };

    release_at(url)
}

fn release_at(url: &str) -> Result<ReleaseInfo> {
    let resp = lapce_proxy::get_url(url, Some("Lapce"))?;
    if !resp.status().is_success() {
        return Err(anyhow!("get release info failed {}", resp.text()?));
    }
    let mut release: ReleaseInfo = serde_json::from_str(&resp.text()?)?;

    release.version = match release.tag_name.as_str() {
        "nightly" => format!(
            "{}+Nightly.{}",
            env!("CARGO_PKG_VERSION"),
            &release.target_commitish[..7]
        ),
        _ => release
            .tag_name
            .strip_prefix('v')
            .unwrap_or(&release.tag_name)
            .to_owned(),
    };

    Ok(release)
}

/// Why an update ended, as Lapce says it.
#[derive(Debug, thiserror::Error)]
pub enum Failure {
    #[error("The new version can't be downloaded: {0}.")]
    NotDownloaded(String),
    #[error("The new version can't be downloaded: GitHub answers {0}.")]
    Refused(reqwest::StatusCode),
    #[error("The new version can't be downloaded: the release has no {0}.")]
    NotInRelease(String),
    #[error("The new version can't be unpacked: there is no room on the disk.")]
    NoRoom,
    #[error("The new version can't be unpacked: {0}.")]
    NotUnpacked(String),
    #[error("The new version does not start on this computer.")]
    DoesNotStart,
    #[error("Lapce can't replace itself in {}. Update it the way it was installed.", .0.display())]
    CantReplace(PathBuf),
    #[error("Move Lapce to Applications first.")]
    MoveToApplications,
    #[error("Close the other Lapce first.")]
    AnotherIsOpen,
    #[error("The new version can't be put in place: {0}.")]
    NotPut(std::io::Error),
    #[error("The new version can't be started: {0}.")]
    NoSuccessor(std::io::Error),
}

impl Failure {
    /// What a file of the new version could not be written for.
    fn unpacking(err: impl Into<anyhow::Error>) -> Failure {
        let err = err.into();
        let is_full = err.chain().any(|cause| {
            let cause = cause.downcast_ref::<std::io::Error>();
            cause.is_some_and(|err| err.kind() == ErrorKind::StorageFull)
        });
        match is_full {
            true => Failure::NoRoom,
            false => Failure::NotUnpacked(format!("{err:#}")),
        }
    }
}

/// The Lapce that runs, as it was when it started: a program that was replaced since has another
/// path, or none.
#[derive(Clone, Debug)]
pub struct Running {
    /// Its program, through no link.
    pub program: PathBuf,
    /// The arguments that say which Lapce it is.
    pub args: Vec<OsString>,
}

static RUNNING: OnceLock<Running> = OnceLock::new();

impl Running {
    /// Notes which Lapce this process is. Call it before anything else can replace the program or
    /// change the current folder.
    pub fn note(offline: bool, disable_plugins: bool, plugin_paths: &[PathBuf]) {
        let program = std::env::current_exe().and_then(std::fs::canonicalize);
        #[cfg(windows)]
        let program = program.map(place::without_prefix);
        let program = match program {
            Ok(program) => program,
            Err(err) => {
                tracing::error!("Lapce does not know its program: {err}");
                return;
            }
        };
        let mut args = Vec::new();
        let whole = |path: &Path| {
            std::path::absolute(path)
                .unwrap_or_else(|_| path.to_path_buf())
                .into_os_string()
        };
        if let Some(profile) = Directory::profile_dir() {
            args.extend(["--profile-dir".into(), whole(&profile)]);
        }
        if offline {
            args.push("--offline".into());
        }
        if disable_plugins {
            args.push("--disable-plugins".into());
        }
        for path in plugin_paths {
            args.extend(["--plugin-path".into(), whole(path)]);
        }
        let _ = RUNNING.set(Running { program, args });
    }

    fn place(&self) -> Result<Place, Failure> {
        #[cfg(feature = "test-support")]
        if let Some(place) = testing::PLACE.get() {
            return Ok(place.clone());
        }
        Place::of(&self.program)
    }
}

/// How long the new version may take to say its version. A system can look long at a program that
/// it has never seen.
const TRIAL: Duration = Duration::from_secs(60);

/// A new version that is unpacked and starts here. Dropped, it is deleted.
pub struct Ready {
    place: Place,
    folder: Folder,
    /// The new app, program or installer.
    new: PathBuf,
    args: Vec<OsString>,
}

/// Gets `release` ready beside the Lapce that runs, which nothing is changed of.
pub fn get_ready(release: &ReleaseInfo) -> Result<Ready, Failure> {
    let Some(running) = RUNNING.get() else {
        return Err(Failure::CantReplace(PathBuf::new()));
    };
    let place = running.place()?;
    place.look()?;
    let folder = Folder::new(&place.folder_for_update())?;
    let downloaded = download(release, &place.asset(), folder.path())?;
    step(Step::Downloaded)?;
    let new = place.unpack(&downloaded, &folder)?;
    step(Step::Unpacked)?;
    if let Some(program) = place.program_in(&new) {
        try_out(&program, TRIAL)?;
    }
    step(Step::Tried)?;
    Ok(Ready {
        place,
        folder,
        new,
        args: running.args.clone(),
    })
}

impl Ready {
    /// Puts the new version in place, and has it started once this process is gone. After an error
    /// the Lapce that runs is in its place again.
    pub fn replace(self) -> Result<(), Failure> {
        let put = self.place.put(&self.new, &self.folder)?;
        let started = step(Step::Put).and_then(|()| {
            successor::start_when_gone(
                std::process::id(),
                &self.place,
                &self.new,
                &self.args,
            )
            .map_err(Failure::NoSuccessor)
        });
        if let Err(err) = started {
            self.place.take_back(put, &self.new);
            return Err(err);
        }
        // The folder has what the new one deletes, and is held till this process ends.
        std::mem::forget(self);
        Ok(())
    }
}

/// Deletes what updates have left, once this Lapce has shown that it starts.
pub fn clean_up() {
    let Some(running) = RUNNING.get() else {
        return;
    };
    if let Ok(place) = running.place() {
        folder::clean_up(&place.folder_for_update(), &running.program);
        // What versions up to 0.4.6 left.
        if let Place::Portable(program) = &place {
            let _ = std::fs::remove_file(program.with_file_name("lapce.exe.bak"));
        }
    }
    if let Some(updates) = Directory::updates_directory() {
        folder::clean_up(&updates, &running.program);
        for entry in std::fs::read_dir(&updates).into_iter().flatten().flatten() {
            if folder::is_one(&entry.path()) {
                continue;
            }
            let _ = match entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                true => std::fs::remove_dir_all(entry.path()),
                false => std::fs::remove_file(entry.path()),
            };
        }
    }
}

/// Writes the file `name` of `release` into `folder`.
fn download(
    release: &ReleaseInfo,
    name: &str,
    folder: &Path,
) -> Result<PathBuf, Failure> {
    let asset = release.assets.iter().find(|asset| asset.name == name);
    let asset = asset.ok_or_else(|| Failure::NotInRelease(name.to_string()))?;
    let not_downloaded = |err: anyhow::Error| {
        tracing::error!("No download of {}: {err:#}", asset.browser_download_url);
        Failure::NotDownloaded(err.root_cause().to_string())
    };
    let mut response = lapce_proxy::get_url(&asset.browser_download_url, None)
        .map_err(not_downloaded)?;
    if !response.status().is_success() {
        return Err(Failure::Refused(response.status()));
    }
    let path = folder.join(name);
    let mut file = std::fs::File::create(&path).map_err(Failure::unpacking)?;
    let mut part = vec![0; 1 << 16];
    loop {
        let read = response
            .read(&mut part)
            .map_err(|err| not_downloaded(err.into()))?;
        if read == 0 {
            return Ok(path);
        }
        file.write_all(&part[..read]).map_err(Failure::unpacking)?;
    }
}

/// Runs `program` for its version, which must come within `bound`.
fn try_out(program: &Path, bound: Duration) -> Result<(), Failure> {
    let fails = |why: &dyn std::fmt::Display| {
        tracing::error!("{} does not start: {why}", program.display());
        Failure::DoesNotStart
    };
    let started = Instant::now();
    let mut command = Command::new(program);
    command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(
        &mut command,
        windows_sys::Win32::System::Threading::CREATE_NO_WINDOW,
    );
    let mut child = loop {
        match command.spawn() {
            Ok(child) => break child,
            // A process that another thread starts can have the file open for writing until then.
            Err(err)
                if err.kind() == ErrorKind::ExecutableFileBusy
                    && started.elapsed() < Duration::from_secs(5) =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(err) => return Err(fails(&err)),
        }
    };
    // On a thread, as what the program has started can hold the pipe open after it.
    let mut output = child.stdout.take().expect("a pipe");
    let (sender, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = vec![0; 256];
        let mut read = 0;
        while read < text.len() && !text[..read].contains(&b'\n') {
            match output.read(&mut text[read..]) {
                Ok(n) if n > 0 => read += n,
                _ => break,
            }
        }
        let _ = sender.send(String::from_utf8_lossy(&text[..read]).into_owned());
    });
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < bound => {
                std::thread::sleep(Duration::from_millis(20));
            }
            waited => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(fails(&format!("no end after {bound:?}: {waited:?}")));
            }
        }
    };
    let answer = answer
        .recv_timeout(Duration::from_secs(5))
        .unwrap_or_default();
    let version = answer.trim_end().strip_prefix("Lapce ");
    let is_version =
        version.is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()));
    if !status.success() || !is_version {
        return Err(fails(&format!("{status}, it says {answer:?}")));
    }
    Ok(())
}

/// The moments between which an update can be cut off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Downloaded,
    Unpacked,
    Tried,
    /// What will be the old one has its second name, or the name that it gets is noted.
    Noted,
    /// The old one is away and the new one not yet there.
    Between,
    Put,
}

#[cfg(not(feature = "test-support"))]
fn step(_step: Step) -> Result<(), Failure> {
    Ok(())
}

#[cfg(feature = "test-support")]
use testing::step;

#[cfg(feature = "test-support")]
pub mod testing {
    use std::{
        ffi::OsString,
        path::PathBuf,
        sync::{Mutex, OnceLock},
        time::Duration,
    };

    use super::RUNNING;
    pub use super::{
        Failure, Running, Step,
        folder::Folder,
        place::{Place, Put},
        successor::start_program_when_gone,
    };

    /// The address of the release that a test's Lapce takes for the latest, in the environment.
    pub const RELEASE_VAR: &str = "LAPCE_TEST_RELEASE";

    pub(super) static PLACE: OnceLock<Place> = OnceLock::new();

    /// Has the update end at `step`: with an error, or with this process if `kills`.
    static ENDS_AT: Mutex<Option<(Step, bool)>> = Mutex::new(None);

    pub fn end_at(step: Step, kills: bool) {
        *ENDS_AT.lock().unwrap() = Some((step, kills));
    }

    pub(super) fn step(step: Step) -> Result<(), Failure> {
        match *ENDS_AT.lock().unwrap() {
            Some((at, true)) if at == step => std::process::abort(),
            Some((at, false)) if at == step => {
                Err(Failure::NotPut(std::io::Error::other("a test's failure")))
            }
            _ => Ok(()),
        }
    }

    /// The program and the arguments that were noted for a restart.
    pub fn running() -> Vec<String> {
        let running = RUNNING.get().expect("noted");
        let text = |text: &std::ffi::OsStr| text.to_str().unwrap().to_string();
        let program = text(running.program.as_os_str());
        let args = running.args.iter().map(|arg| text(arg));
        std::iter::once(program).chain(args).collect()
    }

    /// Takes `program` with `args` for the Lapce that runs, and `place` for where it is if that is
    /// given.
    pub fn run_as(program: PathBuf, place: Option<Place>, args: Vec<OsString>) {
        if let Some(place) = place {
            PLACE.set(place).expect("set once");
        }
        RUNNING.set(Running { program, args }).expect("set once");
    }

    pub fn try_out(
        program: &std::path::Path,
        bound: Duration,
    ) -> Result<(), Failure> {
        super::try_out(program, bound)
    }
}
