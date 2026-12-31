//! Lapce's integration tests, each in its own process: see [`driver`] for writing one.
//!
//! ```text
//! cargo test -p lapce-app --features test-support --test app
//! ```
//!
//! With `--features test-support,automation` and `LAPCE_TEST_BACKEND=window`, the same tests
//! drive the Lapce binary in a real window instead; that needs a display.

mod brackets;
mod branch_search;
mod branches_panel;
mod breakpoints;
mod caret;
mod changes;
mod clean_up;
mod closing_tabs;
mod comment_box;
mod comment_list;
mod comment_rows;
mod commit_box;
mod diff;
mod drag_selection;
mod driver;
mod edit_menu;
mod extension_search;
mod find_bar;
mod first_line;
mod github;
mod github_note;
mod github_worktree;
mod given;
mod input_method;
mod kept_places;
mod kept_texts;
mod language_server;
mod line_comment;
mod line_errors;
mod marks;
mod marks_in_the_list;
mod new_worktree;
mod no_folder;
mod quit;
mod restarting;
mod review;
mod review_comments;
mod review_files;
mod review_keys;
mod review_marks;
mod review_on;
mod review_panel;
mod review_tree;
#[cfg(unix)]
mod send_comments;
mod settings_list;
mod source_control;
mod tab_names;
mod terminal;
mod tests;
mod title_name;
mod told_of_changes;
mod typed_shortcut;
mod unified;
mod unsaved_diff;
mod updating;
mod work_signs;
mod wrapped;

use std::{
    io::Read,
    process::{Command, Stdio},
    sync::{Mutex, mpsc},
    time::{Duration, Instant},
};

use lapce_core::process::Start as _;

/// One test: a name, its body, and where it runs.
pub struct Test {
    pub name: &'static str,
    pub body: fn(),
    pub kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Runs in both backends.
    Both,
    /// Reads Lapce's own state, so runs headless only.
    HeadlessOnly,
    /// Starts or watches Lapce's process, so runs in the window backend only.
    WindowOnly,
    /// Run only by another test, which checks how it fails; never listed or run on its own.
    Inner,
}

impl Test {
    pub const fn both(name: &'static str, body: fn()) -> Test {
        Test {
            name,
            body,
            kind: Kind::Both,
        }
    }

    pub const fn headless_only(name: &'static str, body: fn()) -> Test {
        Test {
            name,
            body,
            kind: Kind::HeadlessOnly,
        }
    }

    pub const fn window_only(name: &'static str, body: fn()) -> Test {
        Test {
            name,
            body,
            kind: Kind::WindowOnly,
        }
    }

    pub const fn inner(name: &'static str, body: fn()) -> Test {
        Test {
            name,
            body,
            kind: Kind::Inner,
        }
    }
}

/// How long one test's process may run before it and every process it started are killed.
const PROCESS_BOUND: Duration = Duration::from_secs(240);

/// Set in a test's own process to the test it runs.
const RUN_ONE: &str = "LAPCE_TEST_RUN";

fn main() {
    if github::is_gh() {
        github::play();
    }
    let mut args = std::env::args().skip(1);
    let first = args.next();
    if first.as_deref() == Some(language_server::SERVE) {
        let script = args.next().expect("the script's path");
        language_server::serve(std::path::Path::new(&script));
    }
    #[cfg(unix)]
    if first.as_deref() == Some(send_comments::AGENT) {
        let out = args.next().expect("the path of what it gets");
        send_comments::agent(std::path::Path::new(&out));
    }
    if let Ok(name) = std::env::var(RUN_ONE) {
        let test = tests::ALL
            .iter()
            .find(|test| test.name == name)
            .unwrap_or_else(|| panic!("no test named {name}"));
        driver::run_in_this_process(test);
    }

    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().any(|a| a == name);
    let exact = flag("--exact");
    let nocapture = flag("--nocapture");
    let filters: Vec<&String> = args
        .iter()
        .enumerate()
        .filter(|(i, a)| {
            !a.starts_with('-')
                && args.get(i.wrapping_sub(1)).is_none_or(|before| {
                    !["--format", "--test-threads", "--skip"]
                        .contains(&before.as_str())
                })
        })
        .map(|(_, a)| a)
        .collect();
    let skips: Vec<&str> = args
        .iter()
        .enumerate()
        .filter_map(|(i, a)| match a.strip_prefix("--skip=") {
            Some(value) => Some(value),
            None if a == "--skip" => args.get(i + 1).map(String::as_str),
            None => None,
        })
        .collect();
    let matches = |name: &str, pattern: &str| {
        if exact {
            name == pattern
        } else {
            name.contains(pattern)
        }
    };
    let backend = driver::Backend::from_env();
    let selected: Vec<&Test> = tests::ALL
        .iter()
        .filter(|test| test.kind != Kind::Inner)
        .filter(|test| {
            filters.is_empty() || filters.iter().any(|f| matches(test.name, f))
        })
        .filter(|test| !skips.iter().any(|skip| matches(test.name, skip)))
        .collect();

    if flag("--list") {
        // Every test is listed as run; a test the backend cannot run says so when it runs.
        if !flag("--ignored") {
            for test in &selected {
                println!("{}: test", test.name);
            }
        }
        return;
    }
    if flag("--ignored") {
        println!("\ntest result: ok. 0 passed; 0 failed; 0 ignored");
        return;
    }

    let threads = args
        .iter()
        .position(|a| a == "--test-threads")
        .and_then(|i| args.get(i + 1)?.parse().ok())
        .unwrap_or_else(|| {
            std::thread::available_parallelism().map_or(1, |n| n.get())
        });
    println!("\nrunning {} tests", selected.len());
    let queue = Mutex::new(selected.into_iter());
    let failed = Mutex::new(Vec::new());
    let (passed, skipped) = (Mutex::new(0), Mutex::new(0));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let Some(test) = queue.lock().unwrap().next() else {
                        return;
                    };
                    if test.kind == Kind::HeadlessOnly
                        && backend == driver::Backend::Window
                    {
                        println!(
                            "test {} ... ignored, reads Lapce's state",
                            test.name
                        );
                        *skipped.lock().unwrap() += 1;
                        continue;
                    }
                    if test.kind == Kind::WindowOnly
                        && backend == driver::Backend::Headless
                    {
                        println!(
                            "test {} ... ignored, drives the Lapce binary",
                            test.name
                        );
                        *skipped.lock().unwrap() += 1;
                        continue;
                    }
                    let outcome = run_in_child(test.name);
                    match outcome {
                        Ok(output) => {
                            if nocapture {
                                print!("{output}");
                            }
                            println!("test {} ... ok", test.name);
                            *passed.lock().unwrap() += 1;
                        }
                        Err(output) => {
                            println!("test {} ... FAILED\n{output}", test.name);
                            failed.lock().unwrap().push(test.name);
                        }
                    }
                }
            });
        }
    });
    github::clean_up();
    let failed = failed.into_inner().unwrap();
    let (passed, skipped) =
        (passed.into_inner().unwrap(), skipped.into_inner().unwrap());
    println!(
        "\ntest result: {}. {passed} passed; {} failed; {skipped} ignored",
        if failed.is_empty() { "ok" } else { "FAILED" },
        failed.len()
    );
    if !failed.is_empty() {
        println!("failures: {}", failed.join(", "));
        std::process::exit(101);
    }
}

/// Runs `name` in a new process of this binary, in a process group of its own, and kills the
/// group when the test ends or at [`PROCESS_BOUND`]. Returns the process's output.
pub fn run_in_child(name: &str) -> Result<String, String> {
    run_in_child_with(name, &[])
}

/// [`run_in_child`], with `env` set for the test's process.
pub fn run_in_child_with(
    name: &str,
    env: &[(&str, &str)],
) -> Result<String, String> {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .envs(env.iter().copied())
        .env(RUN_ONE, name)
        .env("PATH", github::path())
        .env(github::ANSWERS, github::answers_of(name))
        .env("FLOEM_RUN_TRACES_LABEL", name)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.start().expect("the test's process starts");
    let output = collect_output(&mut child);
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if started.elapsed() >= PROCESS_BOUND {
            kill_tree(child.id());
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    kill_group(&mut child);
    let output = output.recv().unwrap_or_default();
    match status {
        Some(status) if status.success() => Ok(output),
        Some(status) => {
            Err(format!("{output}\nthe test's process ended with {status}"))
        }
        None => Err(format!(
            "{output}\nthe test's process was killed at {PROCESS_BOUND:?}"
        )),
    }
}

/// The child's standard output and error, read on threads so neither pipe fills.
fn collect_output(child: &mut std::process::Child) -> mpsc::Receiver<String> {
    let (sender, receiver) = mpsc::channel();
    let mut out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    std::thread::spawn(move || {
        let err = std::thread::spawn(move || {
            let mut text = String::new();
            let _ = err.read_to_string(&mut text);
            text
        });
        let mut text = String::new();
        let _ = out.read_to_string(&mut text);
        text.push_str(&err.join().unwrap_or_default());
        let _ = sender.send(text);
    });
    receiver
}

/// The processes descended from `pid`, children first, as `ps` lists them now.
#[cfg(unix)]
pub fn descendants(pid: u32) -> Vec<u32> {
    let pairs = processes();
    let mut found = Vec::new();
    let mut parents = vec![pid];
    while let Some(parent) = parents.pop() {
        for &(child, _) in pairs.iter().filter(|(_, ppid)| *ppid == parent) {
            found.push(child);
            parents.push(child);
        }
    }
    found
}

/// Every process but the `ps` that lists them, with its parent.
#[cfg(unix)]
pub fn processes() -> Vec<(u32, u32)> {
    let ps = Command::new("ps")
        .args(["-A", "-o", "pid=,ppid="])
        .stdout(Stdio::piped())
        .start()
        .expect("ps runs");
    let ps_pid = ps.id();
    let listed = ps.wait_with_output().expect("ps runs");
    String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            Some((fields.next()?.parse().ok()?, fields.next()?.parse().ok()?))
        })
        .filter(|(pid, _)| *pid != ps_pid)
        .collect()
}

/// Kills `pid`'s descendants: a terminal's shell starts a session of its own, so it leaves the
/// test's process group, and once the test's process ends it is no longer its descendant.
pub fn kill_tree(pid: u32) {
    #[cfg(unix)]
    for descendant in descendants(pid) {
        // SAFETY: kill only sends a signal, to a pid `ps` listed as a descendant just now.
        unsafe {
            libc::kill(descendant as libc::pid_t, libc::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    let _ = pid;
}

/// Kills the test's process and every process in its group: the shells and the Lapce binary it
/// started.
fn kill_group(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        // SAFETY: kill only sends a signal. The group's id is the child's pid, from
        // `process_group(0)`; the system keeps that id from a new process while any process of
        // the group lives, so the id can name another process only once this group is empty.
        unsafe {
            libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}
