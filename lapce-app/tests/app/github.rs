//! This program as the `gh` of the tests, so that none asks the real GitHub, and when Lapce asks.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

use floem::reactive::{SignalGet, SignalWith};
use lapce_rpc::github::GithubError;
use serde_json::{Value, json};

use crate::{
    branches_panel::{open_panel, work_of_each_kind},
    driver::{Fixture, Lapce},
    review_panel::{rows, start},
    tests::{git_in, pass_time, read_first_tab},
};

/// The folder that a test puts its answers into. Without it nobody is signed in.
pub const ANSWERS: &str = "LAPCE_TEST_GH";

const PROGRAM: &str = if cfg!(windows) { "gh.exe" } else { "gh" };

fn folder() -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("gh")
}

pub fn answers_of(test: &str) -> PathBuf {
    folder().join(test)
}

/// With this program as `gh` before all others.
pub fn path() -> OsString {
    static PATH: OnceLock<OsString> = OnceLock::new();
    let path = PATH.get_or_init(|| {
        let of_this = folder().join(format!("of-{}", std::process::id()));
        std::fs::create_dir_all(&of_this).unwrap();
        let program = of_this.join(PROGRAM);
        let _ = std::fs::remove_file(&program);
        let this = std::env::current_exe().unwrap();
        if std::fs::hard_link(&this, &program).is_err() {
            std::fs::copy(&this, &program).unwrap();
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        let all = std::iter::once(of_this).chain(std::env::split_paths(&path));
        std::env::join_paths(all).unwrap()
    });
    path.clone()
}

/// At the end of a run.
pub fn clean_up() {
    let of_this = folder().join(format!("of-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(of_this);
}

pub fn is_gh() -> bool {
    let name = std::env::args_os().next().unwrap_or_default();
    Path::new(&name).file_stem() == Some("gh".as_ref())
}

pub fn play() -> ! {
    let folder = PathBuf::from(std::env::var_os(ANSWERS).unwrap());
    let words: Vec<_> = std::env::args().skip(1).collect();
    let is_there = folder.exists();
    if is_there {
        let mut calls = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(folder.join("calls"))
            .unwrap();
        std::io::Write::write_all(&mut calls, format!("{}\n", words[0]).as_bytes())
            .unwrap();
    }
    match words[0].as_str() {
        "auth" => std::process::exit(!is_there as i32),
        "--version" => print!("gh version 2.88.1 (2026-03-12)"),
        _ => {
            let question = std::io::read_to_string(std::io::stdin()).unwrap();
            let question: Value = serde_json::from_str(&question).unwrap();
            while folder.join("waits").exists() {
                std::thread::sleep(Duration::from_millis(20));
            }
            let variables = question["variables"].as_object().unwrap();
            let answer = match variables.contains_key("h0") {
                true => {
                    let heads = variables.keys().filter(|of| of.starts_with('h'));
                    let none = heads.map(|of| (of.clone(), json!({ "nodes": [] })));
                    let none: serde_json::Map<_, _> = none.collect();
                    json!({"data": {"repository": none}}).to_string()
                }
                false => std::fs::read_to_string(folder.join("answer")).unwrap(),
            };
            print!("HTTP/2.0 200 OK\nA: b\r\n\r\n{answer}");
        }
    }
    std::process::exit(0);
}

/// The folder of the answers of this test, which has one of a pull request with a check that runs.
fn answers() -> PathBuf {
    let folder = PathBuf::from(std::env::var_os(ANSWERS).unwrap());
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let node = |number: u64, running: usize| {
        let states = json!([{"state": "QUEUED", "count": running}]);
        json!({
            "number": number,
            "url": format!("https://github.com/lapce/lapce/pull/{number}"),
            "title": "A title", "state": "OPEN", "isDraft": false,
            "author": {"login": "me"},
            "headRefName": "review-keys", "headRefOid": "1",
            "headRepository": {"nameWithOwner": "lapce/lapce"},
            "headRepositoryOwner": {"login": "lapce"},
            "baseRefName": "main", "baseRefOid": "2",
            "isCrossRepository": false, "additions": 1, "deletions": 2,
            "updatedAt": "2026-12-29T23:10:05Z",
            "commits": {"nodes": [{"commit": {"statusCheckRollup": {"contexts": {
                "checkRunCountsByState": states,
            }}}}]},
        })
    };
    let answer = |running: usize| {
        json!({"data": {
            "viewer": {"login": "me"},
            "repository": {
                "defaultBranchRef": {"name": "main"},
                "parent": null,
                "open": {"totalCount": 7},
            },
            "own": {"nodes": [node(12, running), node(11, 0)]},
        }})
        .to_string()
    };
    std::fs::write(folder.join("answer"), answer(1)).unwrap();
    std::fs::write(folder.join("done"), answer(0)).unwrap();
    folder
}

fn calls(folder: &Path, of: &str) -> usize {
    let calls = std::fs::read_to_string(folder.join("calls")).unwrap_or_default();
    calls.lines().filter(|call| *call == of).count()
}

fn of_lapce() -> Fixture {
    let fixture = work_of_each_kind();
    let url = "https://github.com/lapce/lapce";
    git_in(fixture.workspace(), &["remote", "add", "origin", url]);
    fixture
}

fn numbers(lapce: &Lapce) -> Vec<u64> {
    read_first_tab(lapce, |tab| {
        let rows = tab.all_work.pull_requests;
        rows.with_untracked(|rows| rows.iter().map(|row| row.id.number).collect())
    })
}

pub fn github_is_asked_only_while_the_panel_is_seen() {
    let folder = answers();
    let mut lapce = start(of_lapce());
    pass_time(&mut lapce, 120_000);
    assert_eq!(calls(&folder, "auth"), 0, "nobody looks");
    std::fs::write(folder.join("waits"), "").unwrap();
    open_panel(&mut lapce);
    lapce.wait_for("the branches, while GitHub is slow", |o| rows(o).len() > 2);
    assert!(numbers(&lapce).is_empty());
    std::fs::remove_file(folder.join("waits")).unwrap();
    lapce.wait_until_app("its answer", |lapce| numbers(lapce) == [12, 11]);
    let about = read_first_tab(&lapce, |tab| tab.all_work.github.get_untracked());
    assert_eq!(about.len(), 1);
    assert_eq!((about[0].open, &about[0].error), (Some(7), &None));
    assert_eq!(calls(&folder, "auth"), 1);

    // A check runs.
    pass_time(&mut lapce, 59_000);
    assert_eq!(calls(&folder, "auth"), 1);
    pass_time(&mut lapce, 1_000);
    lapce.wait_until("again", || calls(&folder, "auth") == 2);
    pass_time(&mut lapce, 60_000);
    lapce.wait_until("and again", || calls(&folder, "auth") == 3);

    let window_has_keys = |lapce: &mut Lapce, has: bool| {
        lapce.with_headless(move |lapce| {
            let window = lapce.app.windows()[0];
            let event = winit::event::WindowEvent::Focused(has);
            lapce.app.send_window_event(window, event);
        });
        lapce.settle();
    };
    window_has_keys(&mut lapce, false);
    pass_time(&mut lapce, 300_000);
    assert_eq!(calls(&folder, "auth"), 3, "another app is in front");
    std::fs::copy(folder.join("done"), folder.join("answer")).unwrap();
    // An answer that is younger than ten seconds would be taken again.
    std::thread::sleep(Duration::from_secs(10));
    window_has_keys(&mut lapce, true);
    lapce.wait_until_app("no check that runs", |lapce| {
        read_first_tab(lapce, |tab| {
            let rows = tab.all_work.pull_requests;
            let running = |rows: &Vec<lapce_app::all_work::PullRequestRow>| {
                rows.iter().map(|row| row.of.checks.running).sum::<usize>()
            };
            rows.with_untracked(running) == 0
        })
    });
    let asked = calls(&folder, "auth");
    pass_time(&mut lapce, 300_000);
    assert_eq!(calls(&folder, "auth"), asked, "no check runs");
}

pub fn a_repository_without_a_remote_does_not_start_gh() {
    let folder = answers();
    let mut lapce = start(work_of_each_kind());
    open_panel(&mut lapce);
    lapce.wait_for("the branches", |o| rows(o).len() > 2);
    // Nothing tells that it was not asked.
    std::thread::sleep(Duration::from_millis(500));
    assert!(!folder.join("calls").exists());
}

pub fn without_a_login_the_list_is_as_before() {
    let mut lapce = start(of_lapce());
    open_panel(&mut lapce);
    lapce.wait_for("the branches", |o| rows(o).len() > 2);
    lapce.wait_until_app("why there are none", |lapce| {
        let github = |tab: &lapce_app::window_tab::WindowTabData| {
            tab.all_work.github.get_untracked()
        };
        let about = read_first_tab(lapce, github);
        about.first().and_then(|of| of.error.clone())
            == Some(GithubError::NotSignedIn)
    });
    assert!(numbers(&lapce).is_empty());
}
