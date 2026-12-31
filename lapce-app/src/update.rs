//! Updating Lapce. The steps here know no window; `restart.rs` asks and tells.
//!
//! The new version is unpacked in a [`Folder`] beside the one that runs, tried there, and put in
//! its place by renaming, so that at each moment one of the two can be started.

use std::{
    ffi::OsString,
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
    time::Duration,
};

use chrono::{DateTime, Local, TimeDelta};
use lapce_core::{directory::Directory, meta};
use reqwest::{
    StatusCode,
    header::{HeaderMap, RETRY_AFTER},
};
use serde::Deserialize;
use sha2::{Digest, Sha256};

mod folder;
mod place;
mod program;
#[cfg(target_os = "macos")]
mod signature;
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

impl ReleaseInfo {
    pub fn is_update_for(&self, current: &str) -> bool {
        if self.tag_name == "nightly" {
            return self.version != current;
        }

        match (
            semver::Version::parse(&self.version),
            semver::Version::parse(current),
        ) {
            (Ok(release), Ok(current)) => release.cmp_precedence(&current).is_gt(),
            _ => false,
        }
    }
}

#[derive(Clone, Deserialize, Debug)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    /// In bytes.
    pub size: u64,
    /// The checksum, as in "sha256:4e40..". Files from before 2025 have none.
    pub digest: Option<String>,
}

pub fn get_latest_release() -> Result<ReleaseInfo, Failure> {
    #[cfg(feature = "test-support")]
    if let Some(url) = testing::release_url() {
        return release_at(&url);
    }
    let url = match meta::RELEASE {
        meta::ReleaseType::Debug => {
            let why = "a debug build has no release".to_string();
            return Err(Failure::NotDownloaded(why));
        }
        meta::ReleaseType::Nightly => {
            "https://api.github.com/repos/lapce/lapce/releases/tags/nightly"
        }
        _ => "https://api.github.com/repos/lapce/lapce/releases/latest",
    };

    release_at(url)
}

fn release_at(url: &str) -> Result<ReleaseInfo, Failure> {
    let answer = lapce_proxy::get_url(url, Some("Lapce"))
        .map_err(|err| Failure::downloading(url, err))?;
    if asked_too_much(answer.status(), answer.headers()) {
        return Err(Failure::TooManyQuestions(free_again(answer.headers())));
    }
    if !answer.status().is_success() {
        return Err(Failure::Refused(answer.status()));
    }
    let answer = answer
        .text()
        .map_err(|err| Failure::downloading(url, err.into()))?;
    let mut release: ReleaseInfo = serde_json::from_str(&answer).map_err(|err| {
        tracing::error!("No release at {url}: {err}");
        Failure::NotDownloaded("GitHub's answer is not a release".to_string())
    })?;

    release.version = match release.tag_name.as_str() {
        "nightly" => format!(
            "{}+Nightly.{}",
            env!("CARGO_PKG_VERSION"),
            release
                .target_commitish
                .get(..7)
                .unwrap_or(&release.target_commitish)
        ),
        _ => release
            .tag_name
            .strip_prefix('v')
            .unwrap_or(&release.tag_name)
            .to_owned(),
    };

    Ok(release)
}

/// Whether GitHub refuses for the number of questions. Without a login it takes 60 an hour from a
/// network, and it may answer 403 for them too.
fn asked_too_much(status: StatusCode, headers: &HeaderMap) -> bool {
    status == StatusCode::TOO_MANY_REQUESTS
        || status == StatusCode::FORBIDDEN
            && (none_left(headers) || headers.contains_key(RETRY_AFTER))
}

fn none_left(headers: &HeaderMap) -> bool {
    headers
        .get("x-ratelimit-remaining")
        .is_some_and(|left| left == "0")
}

/// When GitHub answers this network again.
fn free_again(headers: &HeaderMap) -> Option<DateTime<Local>> {
    let number = |name| headers.get(name)?.to_str().ok()?.parse::<i64>().ok();
    if let Some(seconds) = number(RETRY_AFTER.as_str()) {
        return Local::now().checked_add_signed(TimeDelta::try_seconds(seconds)?);
    }
    // Each answer tells when the hour is over, also while there are questions left.
    let hour_over = none_left(headers).then(|| number("x-ratelimit-reset"))??;
    Some(DateTime::from_timestamp(hour_over, 0)?.with_timezone(&Local))
}

/// Why an update ended, as Lapce says it.
#[derive(Debug, thiserror::Error)]
pub enum Failure {
    #[error("The new version can't be downloaded: {0}.")]
    NotDownloaded(String),
    #[error("The new version can't be downloaded: GitHub answers {0}.")]
    Refused(StatusCode),
    #[error("GitHub takes no more questions from this network {}.", until(.0))]
    TooManyQuestions(Option<DateTime<Local>>),
    #[error("The new version can't be downloaded: the release has no {0}.")]
    NotInRelease(String),
    #[error("Lapce {} is the latest version already.", meta::VERSION)]
    IsLatest,
    #[error("The download is not complete.")]
    NotComplete,
    #[error("GitHub gives no checksum for the new version.")]
    NoChecksum,
    #[error("The download is not the file that Lapce released.")]
    NotReleased,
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

fn until(time: &Option<DateTime<Local>>) -> String {
    match time {
        Some(time) => format!("until {}. Try again then", time.format("%H:%M")),
        None => "for now. Try again later".to_string(),
    }
}

impl Failure {
    /// What nothing came from `url` for.
    fn downloading(url: &str, err: anyhow::Error) -> Failure {
        tracing::error!("No download of {url}: {err:#}");
        Failure::NotDownloaded(err.root_cause().to_string())
    }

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

/// Gets the latest release ready beside the Lapce that runs, which nothing is changed of. `tell`
/// hears which release that is: a nightly's files are replaced under the same names, so it is asked
/// for again right before the download. `known` is what was last heard of it, for a GitHub that
/// refuses to answer.
pub fn get_ready(
    known: Option<ReleaseInfo>,
    tell: impl FnOnce(ReleaseInfo),
) -> Result<Ready, Failure> {
    let Some(running) = RUNNING.get() else {
        return Err(Failure::CantReplace(PathBuf::new()));
    };
    let place = running.place()?;
    place.look()?;
    let (release, refusal) = match (get_latest_release(), known) {
        (
            Err(
                refusal @ (Failure::TooManyQuestions(_)
                | Failure::Refused(StatusCode::FORBIDDEN)),
            ),
            Some(known),
        ) => (known, Some(refusal)),
        (release, _) => (release?, None),
    };
    tell(release.clone());
    if !release.is_update_for(meta::VERSION) {
        return Err(refusal.unwrap_or(Failure::IsLatest));
    }
    let folder = Folder::new(&place.folder_for_update())?;
    let downloaded = download(&release, &place.asset(), folder.path());
    let downloaded = downloaded.map_err(|failure| match (failure, refusal) {
        // The files were replaced since the release was heard of.
        (
            Failure::NotReleased | Failure::NotComplete | Failure::Refused(_),
            Some(refusal),
        ) => refusal,
        (failure, _) => failure,
    })?;
    step(Step::Downloaded)?;
    let new = place.unpack(&downloaded, &folder)?;
    step(Step::Unpacked)?;
    place.check_signature(&new)?;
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
    let updates = Directory::updates_directory();
    if let Ok(place) = running.place() {
        let folder = place.folder_for_update();
        if updates.as_ref() != Some(&folder) {
            folder::clean_up(&folder, &running.program, Duration::ZERO);
        }
        // What versions up to 0.4.6 left.
        if let Place::Portable(program) = &place {
            let _ = std::fs::remove_file(program.with_file_name("lapce.exe.bak"));
        }
    }
    if let Some(updates) = updates {
        // No process holds the installer from the end of the old Lapce until msiexec opens it.
        const TAKEN_SOON: Duration = Duration::from_secs(60 * 60);
        folder::clean_up(&updates, &running.program, TAKEN_SOON);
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

/// Writes the file `name` of `release` into `folder`, if it is the one that GitHub has.
fn download(
    release: &ReleaseInfo,
    name: &str,
    folder: &Path,
) -> Result<PathBuf, Failure> {
    let asset = release.assets.iter().find(|asset| asset.name == name);
    let asset = asset.ok_or_else(|| Failure::NotInRelease(name.to_string()))?;
    let digest = asset.digest.as_deref();
    let expected = digest.and_then(|digest| digest.strip_prefix("sha256:"));
    let expected = expected.ok_or(Failure::NoChecksum)?;
    let url = &asset.browser_download_url;
    let mut response = lapce_proxy::get_url(url, None)
        .map_err(|err| Failure::downloading(url, err))?;
    if !response.status().is_success() {
        return Err(Failure::Refused(response.status()));
    }
    let path = folder.join(name);
    let mut file = std::fs::File::create(&path).map_err(Failure::unpacking)?;
    let mut part = vec![0; 1 << 16];
    let mut sum = Sha256::new();
    let mut size = 0;
    loop {
        let read = response
            .read(&mut part)
            .map_err(|err| Failure::downloading(url, err.into()))?;
        if read == 0 {
            break;
        }
        size += read as u64;
        if size > asset.size {
            return Err(Failure::NotReleased);
        }
        sum.update(&part[..read]);
        file.write_all(&part[..read]).map_err(Failure::unpacking)?;
    }
    if size < asset.size {
        return Err(Failure::NotComplete);
    }
    let sum = format!("{:x}", sum.finalize());
    if !sum.eq_ignore_ascii_case(expected) {
        tracing::error!("{url} has the sha256 {sum}, and not {expected}");
        return Err(Failure::NotReleased);
    }
    Ok(path)
}

/// Runs `program` for its version, which must come within `bound`.
fn try_out(new: &Path, bound: Duration) -> Result<(), Failure> {
    let fails = |why: &dyn std::fmt::Display| {
        tracing::error!("{} does not start: {why}", new.display());
        Failure::DoesNotStart
    };
    let output = program::output(Command::new(new).arg("--version"), bound)
        .map_err(|err| fails(&err))?;
    let answer = String::from_utf8_lossy(&output.stdout);
    let version = answer.lines().next().and_then(|l| l.strip_prefix("Lapce "));
    let is_version =
        version.is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()));
    if !output.status.success() || !is_version {
        return Err(fails(&format!("{}, it says {answer:?}", output.status)));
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

    #[cfg(windows)]
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::RUNNING;
    #[cfg(target_os = "macos")]
    pub use super::signature::{is_signed_as, requirement_of};
    pub use super::{
        Failure, Running, Step,
        folder::Folder,
        place::{Place, Put},
        successor::start_program_when_gone,
    };

    /// The address of the release that a test's Lapce takes for the latest, in the environment.
    pub const RELEASE_VAR: &str = "LAPCE_TEST_RELEASE";

    static RELEASE: OnceLock<String> = OnceLock::new();

    /// Takes what is at `url` for the latest release.
    pub fn release_from(url: String) {
        RELEASE.set(url).expect("set once");
    }

    pub(super) fn release_url() -> Option<String> {
        let url = RELEASE.get().cloned();
        url.or_else(|| std::env::var(RELEASE_VAR).ok())
    }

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

    /// Has PowerShell run as where a policy lets it call no method.
    #[cfg(windows)]
    static LIMITED: AtomicBool = AtomicBool::new(false);

    #[cfg(windows)]
    pub fn limit_powershell(limited: bool) {
        LIMITED.store(limited, Ordering::Relaxed);
    }

    #[cfg(windows)]
    pub(super) fn as_limited(text: &str) -> String {
        let limit = match LIMITED.load(Ordering::Relaxed) {
            true => {
                "$ExecutionContext.SessionState.LanguageMode = 'ConstrainedLanguage'"
            }
            false => "",
        };
        format!("{limit}\n{text}")
    }

    pub fn try_out(
        program: &std::path::Path,
        bound: Duration,
    ) -> Result<(), Failure> {
        super::try_out(program, bound)
    }
}
