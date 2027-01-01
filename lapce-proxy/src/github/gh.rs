//! GitHub's own program, `gh`, which has the token. Lapce never has it: it asks whether there is one
//! with the output at the null device, and `gh` puts it into the questions by itself.

use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::{ErrorKind, Read, Seek, Write},
    path::Path,
    process::{Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::Result;
use lapce_core::process::Start;
use lapce_rpc::github::{GithubError, clean};
use serde::Deserialize;
use serde_json::Value;

use crate::new_worktree::{of_no_repository, outlive_lapce};

pub(super) const ENDS_AFTER: Duration = Duration::from_secs(20);

/// The first one with `gh auth token`.
const OLDEST: (u32, u32) = (2, 17);

/// Those that make it write more, ask somebody, or go to another host or repository.
const LEFT_OUT: [&str; 7] = [
    "CLICOLOR_FORCE",
    "DEBUG",
    "GH_DEBUG",
    "GH_FORCE_TTY",
    "GH_HOST",
    "GH_PAGER",
    "GH_REPO",
];

/// A token for whatever host that is not GitHub's own.
const FOR_ANY_HOST: [&str; 2] = ["GH_ENTERPRISE_TOKEN", "GITHUB_ENTERPRISE_TOKEN"];

/// Far more than an answer for a hundred branches has.
const BYTES_AT_MOST: u64 = 16 * 1024 * 1024;

pub(super) const GITHUB: &str = "github.com";

pub(super) struct Gh {
    program: OsString,
    ends_after: Duration,
}

impl Default for Gh {
    fn default() -> Self {
        let path = std::env::var_os("PATH").unwrap_or_default();
        // A program that was started from the Finder does not have what `.zshrc` adds to PATH.
        let others = match cfg!(target_os = "macos") {
            true => ["/opt/homebrew/bin/gh", "/usr/local/bin/gh"].as_slice(),
            false => &[],
        };
        Self {
            program: program(&path, others),
            ends_after: ENDS_AFTER,
        }
    }
}

/// The one in `path`, or else one of `others`.
fn program(path: &OsStr, others: &[&str]) -> OsString {
    let is_in_path =
        std::env::split_paths(path).any(|folder| folder.join("gh").is_file());
    let mut others = others.iter().filter(|_| !is_in_path);
    let found = others.find(|other| Path::new(other).is_file());
    found.unwrap_or(&"gh").into()
}

/// What a question came to.
#[derive(Debug, Default, Deserialize)]
pub(super) struct Answer {
    #[serde(default)]
    pub data: Value,
    #[serde(default)]
    pub errors: Vec<AnswerError>,
}

#[derive(Debug, Deserialize)]
pub(super) struct AnswerError {
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub path: Vec<Value>,
}

/// How a program ended, and what it wrote unless that went to the null device.
pub(super) struct Ended {
    status: ExitStatus,
    pub output: Vec<u8>,
    errors: String,
}

pub(super) enum Failed {
    NoProgram,
    TookTooLong,
    WroteTooMuch,
    Other(String),
}

impl From<Failed> for GithubError {
    fn from(failed: Failed) -> Self {
        match failed {
            Failed::NoProgram => Self::NoProgram,
            Failed::TookTooLong => Self::Other("gh did not end.".to_string()),
            Failed::WroteTooMuch => {
                Self::Other("gh writes more than an answer can have.".to_string())
            }
            Failed::Other(words) => Self::Other(clean(&words)),
        }
    }
}

impl Gh {
    #[cfg(test)]
    pub(super) fn of_tests(program: OsString, ends_after: Duration) -> Self {
        Self {
            program,
            ends_after,
        }
    }

    /// As one writes it in a terminal of this machine.
    pub(super) fn program(&self) -> String {
        self.program.to_string_lossy().into_owned()
    }

    fn command(&self, host: &str) -> Command {
        let mut command = Command::new(&self.program);
        of_no_repository(&mut command);
        outlive_lapce(&mut command);
        self.for_host(host, &mut command);
        command
    }

    /// The variables of a command that is `gh` or starts it.
    fn for_host(&self, host: &str, command: &mut Command) {
        for name in LEFT_OUT {
            command.env_remove(name);
        }
        // `gh` has a login by these at each host that somebody has written into a remote, and would
        // send the token there.
        let is_theirs = std::env::var("GH_HOST")
            .is_ok_and(|theirs| theirs.eq_ignore_ascii_case(host));
        if !is_theirs {
            for name in FOR_ANY_HOST {
                command.env_remove(name);
            }
        }
        command
            .env("GH_NO_EXTENSION_UPDATE_NOTIFIER", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("GH_PROMPT_DISABLED", "1")
            .env("NO_COLOR", "1");
    }

    /// Has `git` ask this alone for a login at `host`. What is after a helper in git's config is
    /// told the login that was good, so none of the user's own is there: they would keep the token.
    pub(super) fn sign_git_in(&self, host: &str, git: &mut Command) {
        let program = self.program();
        let program = match cfg!(windows) {
            true => program.replace('\\', "/"),
            false => program,
        };
        let program = program.replace('\'', "'\\''");
        git.args(["-c", "credential.helper="]);
        let helper = format!("credential.helper=!'{program}' auth git-credential");
        git.args(["-c", &helper]);
        self.for_host(host, git);
        // They write what goes over the line.
        let own = git.get_envs().map(|(name, _)| name.to_os_string());
        let names: Vec<_> = own.chain(std::env::vars_os().map(|of| of.0)).collect();
        for name in names {
            let name = name.to_string_lossy();
            if name.starts_with("GIT_TRACE") || name == "GIT_CURL_VERBOSE" {
                git.env_remove(&*name);
            }
        }
    }

    /// Whether somebody is signed in at `host`, which is told without the network.
    pub(super) fn login(&self, host: &str) -> Result<(), GithubError> {
        let mut command = self.command(host);
        command.args(["auth", "token", "--hostname", host]);
        // It writes the token.
        command.stdout(Stdio::null()).stderr(Stdio::null());
        if run(&mut command, "", self.ends_after, &[])?.success() {
            return Ok(());
        }
        let mut command = self.command(host);
        command.arg("--version");
        let ended = run_for_output(&mut command, "", self.ends_after)?;
        let words = String::from_utf8_lossy(&ended.output);
        Err(match parse_version(&words) {
            Some(version) if version < OLDEST => GithubError::TooOld,
            _ => GithubError::NotSignedIn,
        })
    }

    /// Asks `host` one question in GraphQL. What strangers have written is in its input alone.
    pub(super) fn ask(
        &self,
        host: &str,
        question: &Value,
    ) -> Result<Answer, GithubError> {
        let mut command = self.command(host);
        command.args(["api", "graphql", "--hostname", host]).args([
            "--include",
            "--input",
            "-",
        ]);
        let question = question.to_string();
        match run_for_output(&mut command, &question, self.ends_after) {
            Ok(ended) => parse_answer(&ended),
            Err(Failed::TookTooLong) => Err(GithubError::NotReached),
            Err(failed) => Err(failed.into()),
        }
    }
}

/// `outputs`: the files that it writes into.
fn run(
    command: &mut Command,
    input: &str,
    ends_after: Duration,
    outputs: &[&File],
) -> Result<ExitStatus, Failed> {
    let other = |err: std::io::Error| Failed::Other(err.to_string());
    // Files and no pipes: who reads a pipe waits for all who can write into it.
    let mut file = tempfile::tempfile().map_err(other)?;
    file.write_all(input.as_bytes()).map_err(other)?;
    file.rewind().map_err(other)?;
    let started = command.stdin(file).start();
    let mut child = started.map_err(|err| match err.kind() {
        ErrorKind::NotFound => Failed::NoProgram,
        _ => other(err),
    })?;
    let begun = Instant::now();
    loop {
        let status = child.try_wait().map_err(other)?;
        let is_too_much = outputs.iter().any(|output| {
            let about = output.metadata();
            about.is_ok_and(|about| about.len() > BYTES_AT_MOST)
        });
        let failed = match status {
            _ if is_too_much => Failed::WroteTooMuch,
            Some(status) => return Ok(status),
            None if begun.elapsed() >= ends_after => Failed::TookTooLong,
            None => {
                thread::sleep(Duration::from_millis(10));
                continue;
            }
        };
        if status.is_none()
            && let Err(err) = child.kill().and_then(|()| child.wait())
        {
            tracing::error!("{err:?}");
        }
        return Err(failed);
    }
}

pub(super) fn run_for_output(
    command: &mut Command,
    input: &str,
    ends_after: Duration,
) -> Result<Ended, Failed> {
    let other = |err: std::io::Error| Failed::Other(err.to_string());
    let file = || tempfile::tempfile().map_err(other);
    let (mut output, mut errors) = (file()?, file()?);
    command
        .stdout(output.try_clone().map_err(other)?)
        .stderr(errors.try_clone().map_err(other)?);
    let status = run(command, input, ends_after, &[&output, &errors])?;
    let read = |file: &mut File| {
        let mut bytes = Vec::new();
        file.rewind()?;
        file.read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    let errors = read(&mut errors).map_err(other)?;
    Ok(Ended {
        status,
        output: read(&mut output).map_err(other)?,
        errors: String::from_utf8_lossy(&errors).into_owned(),
    })
}

/// Of "gh version 2.17.0 (2022-10-04)".
fn parse_version(words: &str) -> Option<(u32, u32)> {
    let version = words.trim().strip_prefix("gh version ")?;
    let mut parts = version.split(|letter: char| !letter.is_ascii_digit());
    let mut next = || parts.next()?.parse().ok();
    Some((next()?, next()?))
}

/// With what `gh` ends if it takes nobody for signed in, also where it has a token.
const NEEDS_A_LOGIN: i32 = 4;

fn parse_answer(ended: &Ended) -> Result<Answer, GithubError> {
    let output = String::from_utf8_lossy(&ended.output);
    let Some((status, body)) = status_and_body(&output) else {
        let words = ended.errors.trim();
        let is_not_reached = words.contains("error connecting to ")
            || words.starts_with("Post \"")
            || ended.status.success();
        return Err(match words {
            _ if ended.status.code() == Some(NEEDS_A_LOGIN) => {
                GithubError::NotSignedIn
            }
            _ if is_not_reached => GithubError::NotReached,
            "" => GithubError::Other(format!("gh ended with {}.", ended.status)),
            words => GithubError::Other(clean(words)),
        });
    };
    match status {
        200 => serde_json::from_str(body).map_err(|_| GithubError::NotReached),
        401 => Err(GithubError::NotSignedIn),
        status => {
            #[derive(Deserialize)]
            struct Said {
                message: String,
            }
            let said = serde_json::from_str::<Said>(body);
            Err(GithubError::Other(match said {
                Ok(said) => clean(&said.message),
                Err(_) => format!("GitHub answers with HTTP {status}."),
            }))
        }
    }
}

/// Of what `gh api --include` writes.
fn status_and_body(output: &str) -> Option<(u16, &str)> {
    let status = output.strip_prefix("HTTP/")?.split(' ').nth(1)?;
    let status = status.trim_end().get(..3)?.parse().ok()?;
    let body = output.split_once("\r\n\r\n");
    Some((status, body.map_or("", |(_, body)| body)))
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, fs};

    use super::{Gh, parse_version, program};

    #[test]
    fn it_is_looked_for_elsewhere_only_if_it_is_not_in_path() {
        let folder = tempfile::tempdir().unwrap();
        let place = |name: &str| folder.path().join(name).display().to_string();
        let others = [place("none"), place("brewed")];
        let others = others.each_ref().map(String::as_str);
        let path = std::env::join_paths([place("no-folder"), place("")]).unwrap();
        assert_eq!(program(&path, &others), "gh");
        fs::write(place("brewed"), "").unwrap();
        assert_eq!(program(&path, &others), others[1]);
        fs::write(place("gh"), "").unwrap();
        assert_eq!(program(&path, &others), "gh");
    }

    #[test]
    fn it_starts_without_what_would_lead_it_elsewhere() {
        let command = Gh::default().command("git.example.com");
        let envs: HashMap<_, _> = command
            .get_envs()
            .map(|(name, value)| (name.to_str().unwrap(), value))
            .collect();
        for name in [
            "DEBUG",
            "GH_DEBUG",
            "GH_ENTERPRISE_TOKEN",
            "GH_FORCE_TTY",
            "GH_HOST",
            "GH_REPO",
            "GITHUB_ENTERPRISE_TOKEN",
            "GIT_DIR",
            "GIT_WORK_TREE",
        ] {
            assert_eq!(envs.get(name), Some(&None), "{name}");
        }
        for name in ["GH_NO_UPDATE_NOTIFIER", "GH_PROMPT_DISABLED", "NO_COLOR"] {
            assert!(envs[name].is_some(), "{name}");
        }
    }

    #[test]
    fn a_version_is_read() {
        let of = "gh version 2.4.0+dfsg1 (2022-03-23 Ubuntu 2.4.0+dfsg1-2)\n";
        assert_eq!(parse_version(of), Some((2, 4)));
        assert_eq!(
            parse_version("gh version 2.88.1 (2026-03-12)"),
            Some((2, 88))
        );
        assert_eq!(parse_version("hello"), None);
    }
}
