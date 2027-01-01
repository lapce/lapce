//! A worktree for a pull request whose branch is not here, by git over an ssh that this has.

use std::{
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use crate::{
    branch_search::FIELD,
    branches_panel::{
        at, beside, commit, folders, give_keys_to_the_panel, open_panel,
        wait_for_rows,
    },
    driver::{Fixture, Lapce, has_node},
    github::{OF_ALL, of_each_state, pull_request, push},
    new_worktree::{hold_git_till, settle_but_for_git},
    review_on::send,
    review_panel::{rows, start},
    tests::{Screenshot, git_in, move_pointer, read_first_tab, with_first_tab},
};
use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
use lapce_app::{
    alert::AlertButton, all_work::WorkRow, command::LapceWorkbenchCommand,
    config::color::LapceColor,
};
use serde_json::json;

fn path(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

/// What is at GitHub: 22 by its own ref, and 21 by its branch.
fn at_github(fixture: &Fixture) -> [String; 2] {
    let folder = beside(fixture, "github");
    let clone = path(&folder);
    git_in(fixture.workspace(), &["clone", "-q", ".", &clone]);
    let mut commits = [
        ("theirs", "refs/pull/22/head"),
        ("ours", "refs/heads/elsewhere"),
    ]
    .map(|(name, of)| {
        git_in(&folder, &["checkout", "-q", "--detach", "origin/main"]);
        commit(&folder, &format!("{name}.txt"), name, 60);
        git_in(&folder, &["update-ref", of, "HEAD"]);
        git_in(&folder, &["rev-parse", "HEAD"])
    });
    commits
        .iter_mut()
        .for_each(|it| *it = it.trim().to_string());
    commits
}

/// Has git start `command` in the place of ssh.
fn set_ssh(fixture: &Fixture, command: &str) {
    for [name, value] in [
        ["remote.origin.url", "git@github.com:lapce/lapce.git"],
        ["ssh.variant", "simple"],
        ["core.sshCommand", command],
    ] {
        git_in(fixture.workspace(), &["config", name, value]);
    }
}

fn with_folder_for_worktrees(fixture: Fixture) -> Fixture {
    let folder = path(&beside(&fixture, "made"));
    fixture.settings(&format!("[core]\nworktrees-folder = \"{folder}\"\n"))
}

/// Whether the button of an answer is filled as that which Enter gives is.
fn is_filled(lapce: &mut Lapce, answer: &str) -> bool {
    let color = read_first_tab(lapce, |tab| {
        let config = tab.common.config.get_untracked();
        let color = config.color(LapceColor::LAPCE_BUTTON_PRIMARY_BACKGROUND);
        let color = color.to_rgba8();
        [color.r, color.g, color.b]
    });
    let label = format!("Label value=\"{answer}\"");
    let (x, y, _, h) = lapce.node_bounds(&label);
    Screenshot::take(lapce).at(x + 5.0, y + h / 2.0) == Some(color)
}

pub fn a_question_that_enter_does_not_answer_has_no_filled_button() {
    let mut lapce = start(Fixture::new().file("a.txt", "a\n"));
    for enter_answers in [false, true] {
        with_first_tab(&mut lapce, move |tab| {
            let button = |text: &str| AlertButton {
                text: text.to_string(),
                action: Rc::new(|| {}),
            };
            let buttons = vec![button("First"), button("Second")];
            tab.show_alert("Which?".into(), String::new(), buttons, false);
            tab.alert_data.enter_answers.set(enter_answers);
        });
        lapce.settle();
        let are = ["First", "Second", "Cancel"].map(|of| is_filled(&mut lapce, of));
        assert_eq!(are, [enter_answers, false, false]);
        let (x, y, w, h) = lapce.node_bounds("Label value=\"First\"");
        move_pointer(&lapce, x + w / 2.0, y + h / 2.0);
        lapce.settle();
        let is_it = is_filled(&mut lapce, "First");
        assert_eq!(is_it, enter_answers, "its words are read under the pointer");
    }
}

/// The keys at the row that begins with `name`.
fn go_to(lapce: &mut Lapce, name: &str) {
    let is_it = |row: &String| row.starts_with(name);
    let at = rows(&lapce.snapshot()).iter().position(is_it).unwrap();
    give_keys_to_the_panel(lapce);
    lapce.press_key("Home", &[]);
    for _ in 0..at {
        lapce.press_key("ArrowDown", &[]);
    }
    lapce.settle();
}

fn made(lapce: &Lapce, name: &str) -> PathBuf {
    beside(&lapce.fixture, "made").join(name)
}

pub fn a_pull_request_gets_a_worktree_once_a_person_says_yes() {
    let (fixture, _) = of_each_state();
    let [theirs, ours] = at_github(&fixture);
    let github = path(&beside(&fixture, "github"));
    let go_on = beside(&fixture, "go-on");
    // Git outlives a test that fails.
    let waits = format!(
        "while [ -d '{}' ] && [ ! -e '{}' ]; do sleep 0.02; done",
        path(go_on.parent().unwrap()),
        path(&go_on)
    );
    set_ssh(
        &fixture,
        &format!("f() {{ {waits}; git-upload-pack '{github}'; }}; f"),
    );
    let write_files = beside(&fixture, "write-files");
    hold_git_till(&fixture, &write_files);
    let mut lapce = start(with_folder_for_worktrees(fixture));
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &OF_ALL);
    move_pointer(&lapce, 700.0, 600.0);

    let row = read_first_tab(&lapce, |tab| {
        let is_it = |row: &WorkRow| {
            row.pull_request
                .as_ref()
                .is_some_and(|pr| pr.of.number == 22)
        };
        let rows = tab.all_work.rows.get_untracked();
        rows.into_iter().find(is_it).unwrap()
    });
    // Each time that the rows change, whether the branch stood there without its pull request.
    let stood_alone = Arc::new(AtomicBool::new(false));
    let told = stood_alone.clone();
    with_first_tab(&mut lapce, move |tab| {
        let rows = tab.all_work.rows;
        tab.scope.create_effect(move |_| {
            rows.with(|rows| {
                let is_alone = |row: &WorkRow| {
                    row.git.as_ref().is_some_and(|git| git.short == "theirs")
                        && row.pull_request.is_none()
                };
                if rows.iter().any(is_alone) {
                    told.store(true, Ordering::Relaxed);
                }
            });
        });
    });

    go_to(&mut lapce, "Pull request 22,");
    lapce.press_key("Enter", &[]);
    let asked = "Label value=\"Make a worktree for #22 by ann?\"";
    let o = lapce.wait_for("the question", |o| has_node(o, asked));
    assert!(is_filled(&mut lapce, "Make a Worktree"));
    let words = "Its branch is fetched from GitHub and gets a folder of its own, ";
    assert!(
        o.contains(words) && o.contains("theirs, which opens in a"),
        "{o}"
    );
    lapce.press_key("Escape", &[]);
    lapce.settle();
    let folder = lapce.fixture.workspace().to_path_buf();
    let branch = ["branch", "--list", "theirs"];
    assert_eq!(git_in(&folder, &branch), "", "no is no");
    assert!(!made(&lapce, "theirs").exists());

    lapce.press_key("Enter", &[]);
    lapce.wait_for("the question", |o| has_node(o, asked));
    lapce.press_key("Enter", &[]);
    settle_but_for_git(&mut lapce);
    let making = "Pull request 22, The title of 22: by ann, theirs, \
                  Making a worktree..., pull request only, ";
    let its = rows(&lapce.snapshot())[1].clone();
    assert!(its.starts_with(making), "{its}");
    lapce.press_key("Enter", &[]);
    settle_but_for_git(&mut lapce);
    assert!(!has_node(&lapce.snapshot(), asked), "it is being made");
    std::fs::write(go_on, "").unwrap();
    // The branch is here by now, and its worktree is not whole.
    let begun = Instant::now();
    let its = loop {
        settle_but_for_git(&mut lapce);
        let rows = rows(&lapce.snapshot());
        if let Some(its) = rows.iter().find(|row| {
            let its = row.starts_with("Pull request 22,");
            its && !row.contains("pull request only")
        }) {
            break its.clone();
        }
        assert!(begun.elapsed() < Duration::from_secs(60), "{rows:?}");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(its.contains("Making a worktree..."), "{its}");
    assert!(!stood_alone.load(Ordering::Relaxed), "{its}");
    std::fs::write(write_files, "").unwrap();
    let tabs = |lapce: &Lapce| folders(lapce)[0].len();
    lapce.wait_until_app("a new tab", |lapce| tabs(lapce) == 2);
    lapce.settle();
    assert_eq!(folders(&lapce)[0][1], "*theirs");
    let place = made(&lapce, "theirs");
    assert_eq!(git_in(&place, &["rev-parse", "HEAD"]).trim(), theirs);
    let follows = git_in(&folder, &["config", "branch.theirs.merge"]);
    assert_eq!(follows.trim(), "refs/pull/22/head");

    // Enter at a row of before goes there.
    send(&mut lapce, LapceWorkbenchCommand::PreviousWindowTab);
    lapce.settle();
    assert_eq!(folders(&lapce)[0][1..], ["theirs"]);
    with_first_tab(&mut lapce, move |tab| tab.ask_for_pull_request(row));
    lapce.settle();
    assert!(!has_node(&lapce.snapshot(), asked));
    assert_eq!(folders(&lapce)[0][1..], ["*theirs"]);

    // The row is that of a branch now, in the first tab too.
    let is_here = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            tab.all_work.rows.with_untracked(|rows| {
                let its = rows.iter().filter(|row| {
                    row.pull_request
                        .as_ref()
                        .is_some_and(|pr| pr.of.number == 22)
                });
                let git: Vec<_> = its.map(|row| row.git.is_some()).collect();
                git == [true]
            })
        })
    };
    lapce.wait_until_app("one row for both", is_here);
    assert!(!stood_alone.load(Ordering::Relaxed));

    // One's own, from the tab that is there now.
    open_panel(&mut lapce);
    lapce.wait_for("21", |o| rows(o).iter().any(|row| row.contains(" 21,")));
    lapce.click_node(FIELD);
    lapce.type_text("title");
    lapce.settle();
    let is_21 = |name: &str| name.starts_with("Pull request 21,");
    for _ in 0..5 {
        if at(&mut lapce).is_some_and(|name| is_21(&name)) {
            break;
        }
        lapce.press_key("ArrowDown", &[]);
        lapce.settle();
    }
    lapce.press_key("Enter", &[]);
    let asked = "Label value=\"Make a worktree for #21?\"";
    lapce.wait_for("the question", |o| has_node(o, asked));
    lapce.press_key("Enter", &[]);
    lapce.wait_until_app("a new tab", |lapce| tabs(lapce) == 3);
    let place = made(&lapce, "elsewhere");
    assert_eq!(git_in(&place, &["rev-parse", "HEAD"]).trim(), ours);
    let follows = git_in(&folder, &["config", "branch.elsewhere.merge"]);
    assert_eq!(follows.trim(), "refs/heads/elsewhere");

    // The keys of that tab are at the same work still.
    send(&mut lapce, LapceWorkbenchCommand::PreviousWindowTab);
    lapce.wait_for("the row of its branch", |o| {
        let rows = rows(o);
        let its = rows.iter().find(|row| is_21(row));
        its.is_some_and(|its| !its.contains("pull request only"))
    });
    lapce.click_node(FIELD);
    lapce.press_key("Escape", &[]);
    lapce.settle();
    let at = at(&mut lapce).unwrap();
    assert!(is_21(&at), "{at}");
}

pub fn a_pull_request_whose_branch_is_here_gets_a_worktree_of_that() {
    let (fixture, answers) = of_each_state();
    let folder = fixture.workspace().to_path_buf();
    git_in(&folder, &["branch", "elsewhere", "main"]);
    push(&fixture, "elsewhere", "main");
    let heads = json!({ "elsewhere": pull_request(21, "elsewhere") });
    std::fs::write(answers.join("heads"), heads.to_string()).unwrap();
    let main = git_in(&folder, &["rev-parse", "main"]);
    // Whatever would be fetched would fail.
    set_ssh(&fixture, "exit 255 #");
    let mut lapce = start(with_folder_for_worktrees(fixture));
    open_panel(&mut lapce);
    lapce.wait_for("21", |o| rows(o).iter().any(|row| row.contains(" 21,")));
    move_pointer(&lapce, 700.0, 600.0);
    go_to(&mut lapce, "Pull request 21,");
    lapce.press_key("Enter", &[]);
    let asked = "Label value=\"Make a worktree for elsewhere?\"";
    let o = lapce.wait_for("the question", |o| has_node(o, asked));
    assert!(o.contains("The branch gets a folder of its own, "), "{o}");
    lapce.press_key("Enter", &[]);
    let tabs = |lapce: &Lapce| folders(lapce)[0].len();
    lapce.wait_until_app("a new tab", |lapce| tabs(lapce) == 2);
    let place = made(&lapce, "elsewhere");
    assert_eq!(git_in(&place, &["rev-parse", "HEAD"]), main);
    let at = git_in(&place, &["symbolic-ref", "HEAD"]);
    assert_eq!(at.trim(), "refs/heads/elsewhere");
}

pub fn a_fetch_that_fails_is_told_with_a_way_to_sign_in() {
    let (fixture, answers) = of_each_state();
    let words = "Permission denied (publickey).";
    set_ssh(
        &fixture,
        &format!("f() {{ echo '{words}' >&2; exit 255; }}; f"),
    );
    let mut lapce = start(with_folder_for_worktrees(fixture));
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &OF_ALL);
    move_pointer(&lapce, 700.0, 600.0);
    std::fs::write(answers.join("signed-out"), "").unwrap();
    std::fs::write(answers.join("login-waits"), "").unwrap();
    go_to(&mut lapce, "Pull request 22,");
    lapce.press_key("Enter", &[]);
    let asked = "Label value=\"Make a worktree for #22 by ann?\"";
    lapce.wait_for("the question", |o| has_node(o, asked));
    lapce.press_key("Enter", &[]);
    let title = "Label value=\"Can't make a worktree for #22 by ann\"";
    let o = lapce.wait_for("why", |o| has_node(o, title));
    assert!(o.contains(words), "{o}");
    let told = read_first_tab(&lapce, |tab| tab.messages.get_untracked().len());
    assert_eq!(told, 1);
    assert_eq!(rows(&o), OF_ALL, "the row is as before");
    let folder = lapce.fixture.workspace().to_path_buf();
    assert_eq!(git_in(&folder, &["branch", "--list", "theirs"]), "");
    assert!(!made(&lapce, "theirs").exists());

    let button = "Button \"Sign In to GitHub\"";
    lapce.click_node(button);
    lapce.wait_until("gh", || answers.join("login").exists());
    lapce.settle();
    let o = lapce.snapshot();
    assert!(!has_node(&o, title), "the message has done its work: {o}");
    std::fs::remove_file(answers.join("login-waits")).unwrap();
}
