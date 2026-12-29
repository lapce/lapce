//! The signatures of apps, as `codesign` of macOS sees them.

use std::{
    ffi::OsStr,
    path::Path,
    process::{Command, Output},
};

use super::{Failure, place::LONGEST, program};

/// What an app has to meet to be by the same team and of the same identifier as `app`, or `None` if
/// `app` is signed by no team, as one that somebody has built.
pub fn requirement_of(app: &Path) -> Result<Option<String>, Failure> {
    let shown = codesign(&["-d".as_ref(), "-r-".as_ref(), app.as_ref()])?;
    if !shown.status.success() {
        let error = String::from_utf8_lossy(&shown.stderr);
        if error.contains("not signed at all") {
            return Ok(None);
        }
        tracing::error!("{} has no signature to go by: {error}", app.display());
        return Err(Failure::NotReleased);
    }
    let shown = String::from_utf8_lossy(&shown.stdout);
    // One of no team is the checksum of the app itself, or its own certificate.
    let requirement = shown
        .lines()
        .find_map(|line| line.split_once("designated => "))
        .map(|(_, requirement)| requirement.to_string())
        .filter(|requirement| requirement.contains("anchor apple"));
    Ok(requirement)
}

/// Whether the signature of `app` is whole and meets `requirement`.
pub fn is_signed_as(app: &Path, requirement: &str) -> Result<bool, Failure> {
    let verified = codesign(&[
        "--verify".as_ref(),
        "--deep".as_ref(),
        "--strict".as_ref(),
        "-R".as_ref(),
        format!("={requirement}").as_ref(),
        app.as_ref(),
    ])?;
    let is_signed = verified.status.success();
    if !is_signed {
        let error = String::from_utf8_lossy(&verified.stderr);
        tracing::error!("{} is refused: {error}", app.display());
    }
    Ok(is_signed)
}

fn codesign(args: &[&OsStr]) -> Result<Output, Failure> {
    let mut codesign = Command::new("/usr/bin/codesign");
    let output = program::output(codesign.args(args), LONGEST);
    output.map_err(|err| {
        tracing::error!("codesign does not run: {err}");
        Failure::NotReleased
    })
}
