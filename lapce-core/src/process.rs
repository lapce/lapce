//! Every process that Lapce starts is started here, but those that a library
//! starts by itself.
//!
//! macOS makes a pipe first and marks it to be closed in other programs second.
//! A program that another thread starts in between gets the pipe's end too, and
//! whoever reads the pipe to its end then waits until that program ends, which a
//! language server or a shell may not do for hours. So on macOS one process is
//! started at a time. Only the start is held, never the wait. A start can hang
//! too, where the program or its folder is on a drive that does not answer: the
//! others do not wait for it longer than [`HANGS_AFTER`].

#![allow(clippy::disallowed_methods)]

use std::{
    io::Result,
    process::{Child, Command, ExitStatus, Output, Stdio},
    time::Duration,
};

use parking_lot::{Mutex, MutexGuard};

static STARTING: Mutex<()> = Mutex::new(());

/// Most starts take a few milliseconds.
const HANGS_AFTER: Duration = Duration::from_secs(3);

/// Hold what this gives while a library starts a process by itself, and no
/// longer.
#[must_use]
pub fn starting() -> Option<MutexGuard<'static, ()>> {
    cfg!(target_os = "macos")
        .then(|| STARTING.try_lock_for(HANGS_AFTER))
        .flatten()
}

/// How a [`Command`] is started in place of its own `spawn`, `output` and
/// `status`.
pub trait Start {
    fn start(&mut self) -> Result<Child>;

    /// Waits for the end with an empty input and gives both outputs, whatever
    /// the command had been told about the three.
    fn start_for_output(&mut self) -> Result<Output>;

    fn start_for_status(&mut self) -> Result<ExitStatus>;
}

impl Start for Command {
    fn start(&mut self) -> Result<Child> {
        let _starting = starting();
        self.spawn()
    }

    fn start_for_output(&mut self) -> Result<Output> {
        self.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .start()?
            .wait_with_output()
    }

    fn start_for_status(&mut self) -> Result<ExitStatus> {
        self.start()?.wait()
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::{
        process::{Command, Stdio},
        sync::{Barrier, mpsc},
        time::{Duration, Instant},
    };

    use parking_lot::Mutex;

    use super::{Start, starting};

    /// What waits for the start that hangs then starts all at once.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    #[test]
    fn a_start_that_hangs_does_not_hold_up_the_others() {
        let _alone = ONE_AT_A_TIME.lock();
        let hangs = starting();
        let (sender, ended) = mpsc::channel();
        let other = std::thread::spawn(move || {
            let status = Command::new("/usr/bin/true").start_for_status();
            sender.send(status).unwrap();
        });
        let ended = ended.recv_timeout(Duration::from_secs(10));
        drop(hangs);
        other.join().unwrap();
        assert!(ended.is_ok_and(|status| status.unwrap().success()));
    }

    #[test]
    fn a_process_does_not_wait_for_one_started_beside_it() {
        const ROUNDS: usize = 100;
        const BESIDE: usize = 4;
        const LONG: Duration = Duration::from_secs(5);

        let _alone = ONE_AT_A_TIME.lock();
        for round in 0..ROUNDS {
            let together = Barrier::new(2 * BESIDE);
            let slowest = std::thread::scope(|scope| {
                let long: Vec<_> = (0..BESIDE)
                    .map(|_| {
                        scope.spawn(|| {
                            let mut command = Command::new("/bin/sleep");
                            command
                                .arg(LONG.as_secs().to_string())
                                .stdin(Stdio::piped())
                                .stdout(Stdio::piped())
                                .stderr(Stdio::piped());
                            together.wait();
                            command.start().unwrap()
                        })
                    })
                    .collect();
                let short: Vec<_> = (0..BESIDE)
                    .map(|_| {
                        scope.spawn(|| {
                            let mut command = Command::new("/usr/bin/true");
                            together.wait();
                            let begun = Instant::now();
                            command.start_for_output().unwrap();
                            begun.elapsed()
                        })
                    })
                    .collect();
                let slowest =
                    short.into_iter().map(|short| short.join().unwrap()).max();
                for long in long {
                    let mut long = long.join().unwrap();
                    long.kill().unwrap();
                    long.wait().unwrap();
                }
                slowest.unwrap()
            });
            assert!(
                slowest < LONG - Duration::from_secs(1),
                "round {round}: a process that ends at once was waited for \
                 {slowest:?}, as long as the one beside it ran"
            );
        }
    }
}
