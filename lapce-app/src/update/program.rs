//! Running another program that must come to an end.

use std::{
    io::{Error, ErrorKind, Read, Result as IoResult},
    process::{Command, Output, Stdio},
    sync::{Arc, Mutex, mpsc::channel},
    time::{Duration, Instant},
};

use lapce_core::process::Start as _;

/// So much of what a program says is kept.
const KEPT: usize = 1 << 16;

/// Runs `command` and returns what it says. It is killed if it does not end within `bound`.
pub fn output(command: &mut Command, bound: Duration) -> IoResult<Output> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(
        command,
        windows_sys::Win32::System::Threading::CREATE_NO_WINDOW,
    );
    let started = Instant::now();
    let mut child = loop {
        match command.start() {
            Ok(child) => break child,
            // A process that another thread starts can have the file open for writing until then.
            Err(err)
                if err.kind() == ErrorKind::ExecutableFileBusy
                    && started.elapsed() < Duration::from_secs(5) =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(err) => return Err(err),
        }
    };
    let stdout = said(child.stdout.take().expect("a pipe"));
    let stderr = said(child.stderr.take().expect("a pipe"));
    let status = loop {
        match child.try_wait()? {
            Some(status) => break status,
            None if started.elapsed() < bound => {
                std::thread::sleep(Duration::from_millis(20));
            }
            None => {
                let _ = child.kill();
                // One that hangs in the system itself does not end by that either.
                std::thread::spawn(move || child.wait());
                let name = command.get_program().to_string_lossy();
                return Err(Error::new(
                    ErrorKind::TimedOut,
                    format!("{name} does not come to an end"),
                ));
            }
        }
    };
    Ok(Output {
        status,
        stdout: stdout(),
        stderr: stderr(),
    })
}

/// Reads `pipe` to its end, on a thread: what the program has started can hold it open after it.
fn said(mut pipe: impl Read + Send + 'static) -> impl FnOnce() -> Vec<u8> {
    let kept = Arc::new(Mutex::new(Vec::new()));
    let (sender, ended) = channel::<()>();
    let text = kept.clone();
    std::thread::spawn(move || {
        let _ends = sender;
        let mut part = [0; 4096];
        loop {
            let read = match pipe.read(&mut part) {
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Ok(0) | Err(_) => break,
                Ok(read) => read,
            };
            let mut text = text.lock().unwrap();
            let room = KEPT - text.len();
            text.extend_from_slice(&part[..read.min(room)]);
        }
    });
    move || {
        let _ = ended.recv_timeout(Duration::from_secs(2));
        std::mem::take(&mut kept.lock().unwrap())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn run(script: &str, bound: Duration) -> (IoResult<Output>, Duration) {
        let begun = Instant::now();
        let output = output(Command::new("/bin/sh").args(["-c", script]), bound);
        (output, begun.elapsed())
    }

    const LONG: Duration = Duration::from_secs(60);

    #[test]
    fn what_a_program_says_comes_back_with_how_it_ended() {
        let (output, _) = run("echo one; echo two >&2; exit 3", LONG);
        let output = output.unwrap();
        assert_eq!(output.status.code(), Some(3));
        assert_eq!(output.stdout, b"one\n");
        assert_eq!(output.stderr, b"two\n");
    }

    /// More than a pipe holds.
    #[test]
    fn a_program_that_says_much_ends() {
        let (output, _) = run("head -c 1000000 /dev/zero; echo end >&2", LONG);
        let output = output.unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout.len(), KEPT);
        assert_eq!(output.stderr, b"end\n");
    }

    #[test]
    fn a_program_that_hangs_is_killed_and_named() {
        let folder = tempfile::tempdir().unwrap();
        let after = folder.path().join("after");
        let script = format!("sleep 2; echo > '{}'", after.display());
        let (output, took) = run(&script, Duration::from_millis(300));
        let err = output.unwrap_err();
        assert_eq!(err.kind(), ErrorKind::TimedOut);
        assert_eq!(err.to_string(), "/bin/sh does not come to an end");
        assert!(took < Duration::from_secs(2), "{took:?}");
        std::thread::sleep(Duration::from_secs(3));
        assert!(!after.exists());
    }

    #[test]
    fn what_a_program_leaves_running_is_not_waited_for() {
        let (output, took) = run("sleep 30 & echo said", LONG);
        assert_eq!(output.unwrap().stdout, b"said\n");
        assert!(took < Duration::from_secs(20), "{took:?}");
    }
}
