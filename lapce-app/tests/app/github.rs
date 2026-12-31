//! This program as the `gh` of the tests, so that none asks the real GitHub, and when Lapce asks.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

use floem::reactive::{SignalGet, SignalWith};
use lapce_app::all_work::WorkRow;
use lapce_core::process::Start as _;
use lapce_rpc::github::GithubError;
use serde_json::{Value, json};

use crate::{
    branches_panel::{
        KEYS, LOOSE, WORK, commit, menu_of, open_panel, wait_for_rows,
        work_of_each_kind,
    },
    driver::{Fixture, Lapce, bounds, has_node, subtree},
    review_panel::{rows, set_panel_width, start},
    tests::{git_in, move_pointer, pass_time, read_first_tab},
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
        let path = std::env::var_os("PATH").unwrap_or_default();
        let is_there = std::env::split_paths(&path)
            .next()
            .is_some_and(|first| first.starts_with(folder()));
        if is_there {
            return path;
        }
        let of_this = folder().join(format!("of-{}", std::process::id()));
        std::fs::create_dir_all(&of_this).unwrap();
        let this = std::env::current_exe().unwrap();
        let program = of_this.join(PROGRAM);
        let _ = std::fs::remove_file(&program);
        if std::fs::hard_link(&this, &program).is_err() {
            std::fs::copy(&this, &program).unwrap();
        }
        // Else a test that opens a page would open the browser of the one who runs it.
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::PermissionsExt;

            let browser = of_this.join("xdg-open");
            let text = "#!/bin/sh\nprintf %s \"$1\" > \"$LAPCE_TEST_GH/opening\" &&\n\
                        mv \"$LAPCE_TEST_GH/opening\" \"$LAPCE_TEST_GH/opened\"\nexit 0\n";
            std::fs::write(&browser, text).unwrap();
            let mode = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(&browser, mode).unwrap();
        }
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
        "auth" if words[1] == "login" => sign_in(&folder, &words),
        "auth" => {
            let is_in = is_there && !folder.join("signed-out").exists();
            std::process::exit(!is_in as i32)
        }
        "--version" => print!("gh version 2.88.1 (2026-03-12)"),
        _ => {
            let question = std::io::read_to_string(std::io::stdin()).unwrap();
            let question: Value = serde_json::from_str(&question).unwrap();
            while folder.join("waits").exists() {
                std::thread::sleep(Duration::from_millis(20));
            }
            if folder.join("unreached").exists() {
                eprintln!("error connecting to api.github.com");
                std::process::exit(1);
            }
            let variables = question["variables"].as_object().unwrap();
            if let Some(after) = variables.get("after") {
                let pages = std::fs::read_to_string(folder.join("pages")).unwrap();
                let pages: Value = serde_json::from_str(&pages).unwrap();
                let page = &pages[after.as_str().unwrap_or("first")];
                let asked = folder.join(format!(
                    "asked-{}",
                    page["next"].as_str().unwrap_or("last")
                ));
                std::fs::write(asked, "").unwrap();
                let open = json!({
                    "nodes": page["nodes"],
                    "pageInfo": {
                        "endCursor": page["next"],
                        "hasNextPage": !page["next"].is_null(),
                    },
                });
                let answer = json!({"data": {"repository": {"open": open}}});
                print!("HTTP/2.0 200 OK\nA: b\r\n\r\n{answer}");
                std::process::exit(0);
            }
            let answer = match variables.contains_key("h0") {
                true => {
                    let known = std::fs::read_to_string(folder.join("heads"));
                    let known = known.unwrap_or_else(|_| "{}".to_string());
                    let known: Value = serde_json::from_str(&known).unwrap();
                    let heads =
                        variables.iter().filter(|(of, _)| of.starts_with('h'));
                    let all = heads.map(|(of, head)| {
                        let answer = match head {
                            Value::String(name) => match &known[name] {
                                Value::Null => json!({ "nodes": [] }),
                                node => json!({ "nodes": [node] }),
                            },
                            number => {
                                let mut all = known.as_object().unwrap().values();
                                let node = all.find(|of| of["number"] == *number);
                                node.unwrap().clone()
                            }
                        };
                        (of.clone(), answer)
                    });
                    let all: serde_json::Map<_, _> = all.collect();
                    json!({"data": {"repository": all}}).to_string()
                }
                false => std::fs::read_to_string(folder.join("answer")).unwrap(),
            };
            print!("HTTP/2.0 200 OK\nA: b\r\n\r\n{answer}");
        }
    }
    std::process::exit(0);
}

/// Plays `gh auth login`, which ends once `login-waits` has gone, with what `login-ends` has.
fn sign_in(folder: &Path, words: &[String]) -> ! {
    std::fs::write(folder.join("login"), words.join(" ")).unwrap();
    println!("First copy your one-time code: ABCD-1234");
    while folder.join("login-waits").exists() {
        std::thread::sleep(Duration::from_millis(20));
    }
    let ends = std::fs::read_to_string(folder.join("login-ends"));
    let ends = ends.map_or(0, |ends| ends.parse().unwrap());
    if ends == 0 {
        let _ = std::fs::remove_file(folder.join("signed-out"));
    }
    std::process::exit(ends);
}

/// The folder of the answers of this test, which has one of a pull request with a check that runs.
fn answers() -> PathBuf {
    let folder = PathBuf::from(std::env::var_os(ANSWERS).unwrap());
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let node = |number: u64, running: usize| {
        let mut node = pull_request(number, "review-keys");
        node["commits"] = checks("QUEUED", running);
        node
    };
    let answer = |running: usize| {
        let own = [node(12, running), node(11, 0)];
        answer(&json!({ "own": { "nodes": own } }))
    };
    std::fs::write(folder.join("answer"), answer(1)).unwrap();
    std::fs::write(folder.join("done"), answer(0)).unwrap();
    folder
}

pub fn answer(lists: &Value) -> String {
    let mut data = json!({
        "viewer": {"login": "me"},
        "repository": {
            "defaultBranchRef": {"name": "main"},
            "parent": null,
            "open": {"totalCount": 7},
        },
    });
    let lists = lists.as_object().unwrap().clone();
    data.as_object_mut().unwrap().extend(lists);
    json!({ "data": data }).to_string()
}

/// One of `me`, which is open and has changed long ago.
pub fn pull_request(number: u64, head: &str) -> Value {
    json!({
        "number": number,
        "url": format!("https://github.com/lapce/lapce/pull/{number}"),
        "title": format!("The title of {number}"),
        "state": "OPEN", "isDraft": false,
        "author": {"login": "me"},
        "headRefName": head, "headRefOid": "1",
        "headRepository": {"nameWithOwner": "lapce/lapce"},
        "headRepositoryOwner": {"login": "lapce"},
        "baseRefName": "main", "baseRefOid": "2",
        "isCrossRepository": false, "additions": 1, "deletions": 2,
        "updatedAt": "2020-01-01T00:00:00Z",
        "commits": checks("SUCCESS", 0),
    })
}

fn checks(state: &str, count: usize) -> Value {
    json!({"nodes": [{"commit": {"statusCheckRollup": {"contexts": {
        "checkRunCountsByState": [{"state": state, "count": count}],
    }}}}]})
}

fn at(seconds_ago: i64) -> String {
    let time = chrono::Utc::now() - chrono::Duration::seconds(seconds_ago);
    time.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// As pushed without `-u`. Its commit.
pub fn push(fixture: &Fixture, name: &str, commit: &str) -> String {
    let folder = fixture.workspace();
    let to = format!("refs/remotes/origin/{name}");
    git_in(folder, &["update-ref", &to, commit]);
    let output = std::process::Command::new("git")
        .args(["rev-parse", &to])
        .current_dir(folder)
        .start_for_output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

/// One in each state: with two commits that are not pushed and a check that failed, a draft whose
/// checks run, one that was squashed, one without a branch here, and those of somebody else.
pub fn of_each_state() -> (Fixture, PathBuf) {
    let folder = PathBuf::from(std::env::var_os(ANSWERS).unwrap());
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let fixture = of_lapce();
    let repository = fixture.workspace().to_path_buf();
    git_in(&repository, &["branch", "squashed", "main"]);
    git_in(&repository, &["checkout", "-q", "squashed"]);
    commit(&repository, "d.txt", "Squashed", 40 * 3600);
    git_in(&repository, &["checkout", "-q", "work"]);

    let mut keys = pull_request(12, "review-keys");
    keys["headRefOid"] = push(&fixture, "review-keys", "review-keys~1").into();
    keys["commits"] = checks("FAILURE", 1);
    keys["baseRefName"] = "review-panel".into();
    let mut panel = pull_request(13, "review-panel");
    panel["headRefOid"] = push(&fixture, "review-panel", "review-panel").into();
    panel["commits"] = checks("QUEUED", 1);
    panel["isDraft"] = true.into();
    let mut squashed = pull_request(14, "squashed");
    squashed["headRefOid"] = push(&fixture, "squashed", "squashed").into();
    squashed["state"] = "MERGED".into();
    let heads = json!({
        "review-keys": keys, "review-panel": panel, "squashed": squashed,
    });
    std::fs::write(folder.join("heads"), heads.to_string()).unwrap();

    let mut elsewhere = pull_request(21, "elsewhere");
    elsewhere["updatedAt"] = at(30 * 60 + 20).into();
    elsewhere["baseRefName"] = "a-base".into();
    elsewhere["commits"] = checks("SUCCESS", 4);
    let mut theirs = pull_request(22, "theirs");
    theirs["updatedAt"] = at(5 * 60 + 20).into();
    theirs["author"]["login"] = "ann".into();
    theirs["headRepository"]["nameWithOwner"] = "ann/lapce".into();
    theirs["headRepositoryOwner"]["login"] = "ann".into();
    theirs["isCrossRepository"] = true.into();
    let lists = json!({
        "own": {"nodes": [keys, panel, elsewhere]},
        "asked": {"nodes": [theirs]},
    });
    std::fs::write(folder.join("answer"), answer(&lists)).unwrap();
    (fixture, folder)
}

const THEIRS: &str = "Pull request 22, The title of 22: by ann, theirs, \
                      pull request only, 1 added, 2 removed, 5 minutes ago";
const ELSEWHERE: &str = "Pull request 21, The title of 21: Checks passed, elsewhere, \
                         on a-base, pull request only, 1 added, 2 removed, 30 minutes ago";
const KEYS_12: &str = "Pull request 12, The title of 12: Checks failed, \
                       1 commit not pushed, review-keys, on review-panel, \
                       1 added, 0 removed, 12 minutes ago";
const PANEL_13: &str = "Pull request 13, The title of 13: draft, Checks running, \
                        review-panel, 1 added, 0 removed, 3 hours ago";
const SQUASHED_14: &str = "Pull request 14, The title of 14: merged, squashed, \
                           1 added, 0 removed, 1 day ago";
pub const OF_ALL: [&str; 6] = [LOOSE, THEIRS, KEYS_12, ELSEWHERE, PANEL_13, WORK];

pub fn a_pull_request_is_in_the_row_of_its_branch() {
    let (fixture, _) = of_each_state();
    let mut lapce = start(fixture);
    set_panel_width(&mut lapce, 460.0);
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &OF_ALL);
    let o = lapce.snapshot();
    for text in [
        "#12",
        "#21",
        "The title of 13",
        "draft",
        "by ann",
        "on a-base",
    ] {
        assert!(
            has_node(&o, &format!("Label value=\"{text}\"")),
            "{text}: {o}"
        );
    }
    lapce.click_node("ListBoxOption \"2 merged\"");
    let done = |row: &String| row == SQUASHED_14;
    let o = lapce.wait_for("what is merged", |o| rows(o).iter().any(done));
    let of_all = rows(&o);
    assert_eq!(of_all.len(), 8, "{of_all:?}");
    assert!(of_all[6].starts_with("went-in: What went in, merged"));
    assert!(!has_node(&o, "Label value=\"merged\""), "{o}");
    // One commit more, and it goes on. The order stands still under the pointer.
    move_pointer(&lapce, 700.0, 600.0);
    let folder = lapce.fixture.workspace().to_path_buf();
    git_in(&folder, &["checkout", "-q", "squashed"]);
    commit(&folder, "d.txt", "More", 60);
    git_in(&folder, &["checkout", "-q", "work"]);
    lapce.wait_for("only one", |o| {
        has_node(o, "ListBoxOption \"1 merged\"")
            && rows(o)[1].starts_with("Pull request 14,")
    });
}

pub fn a_branch_stands_on_the_base_of_its_pull_request() {
    let (fixture, folder) = of_each_state();
    std::fs::write(folder.join("waits"), "").unwrap();
    for name in ["heads", "answer"] {
        let path = folder.join(name);
        let text = std::fs::read_to_string(&path).unwrap();
        let [is, was] = ["main", "review-panel"]
            .map(|base| format!("\"baseRefName\":\"{base}\""));
        assert!(text.contains(&was));
        std::fs::write(&path, text.replace(&was, &is)).unwrap();
    }
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    move_pointer(&lapce, 700.0, 600.0);
    lapce.wait_for("what git's logs say", |o| {
        rows(o).iter().any(|row| row == KEYS)
    });
    std::fs::remove_file(folder.join("waits")).unwrap();
    let on_main = "1 commit not pushed, review-keys, 2 added, 0 removed";
    lapce.wait_for("what GitHub says", |o| {
        rows(o).iter().any(|row| row.contains(on_main))
    });
}

pub fn the_number_of_a_pull_request_is_never_cut() {
    let (fixture, _) = of_each_state();
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &OF_ALL);
    let mut taken_by_number = Vec::new();
    for width in [180.0, 250.0, 460.0] {
        set_panel_width(&mut lapce, width);
        let o = lapce.snapshot();
        let of_list = subtree(&o, "ListBox ").unwrap();
        let labels = of_list
            .into_iter()
            .filter(|node| node.starts_with("Label "));
        let labels: Vec<_> = labels.collect();
        for label in &labels {
            let (x, _, taken, _) = bounds(label).unwrap();
            assert!(x + taken <= width - 10.0, "{width}: {label}");
        }
        let of = |text: &str| {
            let is_it = |node: &&&str| node.contains(&format!("value=\"{text}\""));
            let (x, _, taken, _) = bounds(labels.iter().find(is_it)?).unwrap();
            Some((x, taken))
        };
        // After the sign of the checks and its own.
        let (x, taken) = of("#12").unwrap();
        assert_eq!(x, 38.0, "{width}");
        taken_by_number.push(taken);
        let (title, _) = of("The title of 12").unwrap();
        assert!(
            title >= x + taken && title < x + taken + 8.0,
            "{width}: {title}"
        );
        assert_eq!(of("on a-base").is_some(), width > 200.0, "{width}");
        assert!(of("draft").is_some(), "{width}");
    }
    taken_by_number.dedup();
    assert_eq!(taken_by_number.len(), 1, "{taken_by_number:?}");
}

pub fn the_menu_of_a_pull_request_has_its_page() {
    let (fixture, _) = of_each_state();
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &OF_ALL);
    let of = |lapce: &mut Lapce, title: &str| menu_of(lapce, title).join(" | ");
    let theirs = "Pull request 22, The title of 22";
    assert_eq!(
        of(&mut lapce, theirs),
        "Open | (Open in New Window) | - | View on GitHub"
    );
    let keys = "Pull request 12, The title of 12";
    assert_eq!(
        of(&mut lapce, keys),
        "Open | (Open in New Window) | - | View on GitHub"
    );
    assert_eq!(of(&mut lapce, "work"), "Open | (Open in New Window)");
}

pub fn calls(folder: &Path, of: &str) -> usize {
    let calls = std::fs::read_to_string(folder.join("calls")).unwrap_or_default();
    calls.lines().filter(|call| *call == of).count()
}

pub fn of_lapce() -> Fixture {
    let fixture = work_of_each_kind();
    let url = "https://github.com/lapce/lapce";
    git_in(fixture.workspace(), &["remote", "add", "origin", url]);
    // No test asks the real one.
    let never = ["config", "protocol.https.allow", "never"];
    git_in(fixture.workspace(), &never);
    fixture
}

fn numbers(lapce: &Lapce) -> Vec<u64> {
    read_first_tab(lapce, |tab| {
        let numbers = |rows: &Vec<WorkRow>| {
            let pull_requests =
                rows.iter().filter_map(|row| row.pull_request.as_ref());
            pull_requests.map(|pr| pr.of.number).collect()
        };
        tab.all_work.rows.with_untracked(numbers)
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
            let running = |rows: &Vec<WorkRow>| {
                let mut all =
                    rows.iter().filter_map(|row| row.pull_request.as_ref());
                all.any(|pr| pr.of.checks.running > 0)
            };
            !tab.all_work.rows.with_untracked(running)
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
