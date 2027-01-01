//! The dot of work that has changed since one looked at it, and the box of work that is reviewed.

use std::{
    cell::Cell,
    path::{Path, PathBuf},
    time::Duration,
};

use floem::reactive::{Effect, SignalGet, SignalUpdate, SignalWith};
use lapce_app::{
    all_work::WorkRow,
    app::AppCommand,
    command::{InternalCommand, LapceWorkbenchCommand, WindowCommand},
    db::LapceDb,
    panel::kind::PanelKind,
    review::{
        all_marks::WayBack,
        kept_work::{AllKeptWork, Content, FilesThen, PullRequestThen, Seen},
        mark::Reviewed,
        reviewed::{ReviewedFiles, Whole},
    },
    window::WindowData,
    window_tab::WindowTabData,
};
use lapce_rpc::{
    github::PullRequestState,
    proxy::ProxyResponse,
    source_control::{ReadAt, ReviewBase, WorkFiles, WorkId, WorkName},
};

use winit::{
    event::ElementState,
    keyboard::{Key, KeyCode},
};

use crate::{
    branches_panel::{
        at, beside, commit, folders, give_keys_to_the_panel, open_panel,
        work_of_each_kind,
    },
    driver::{Fixture, Lapce, bounds, find_node, has_node, subtree},
    github::{OF_ALL, of_each_state},
    new_worktree::key,
    review_panel::{rows, set_panel_width, start},
    tests::{git_in, move_pointer, pass_time, read_first_tab, restart},
};

/// That of a branch that has several files.
const TICKED: &str = ", reviewed, ";
const REVIEWED: &str = "reviewed, ";
thread_local! {
    static DONE: Cell<bool> = const { Cell::new(false) };
    static WAY_BACK: Cell<Option<(ReviewedFiles, WayBack)>> =
        const { Cell::new(None) };
}

const DOT: &str = ", Changed since you looked";

/// Commits on a branch that has no worktree, as somebody else does.
fn commit_on(folder: &Path, profile: &Path, branch: &str, file: &str, title: &str) {
    let tree = profile.join("elsewhere").join(title);
    let path = tree.to_str().unwrap();
    git_in(folder, &["worktree", "add", "-q", path, branch]);
    commit(&tree, file, title, 60);
    git_in(folder, &["worktree", "remove", "--force", path]);
}

/// The names of the rows that have a dot.
fn dots(outline: &str) -> Vec<String> {
    let rows = rows(outline).into_iter();
    let with = rows.filter(|row| row.ends_with(DOT));
    let name = |row: String| {
        row.trim_start_matches('*')
            .split(':')
            .next()
            .map(Into::into)
    };
    with.filter_map(name).collect()
}

#[track_caller]
fn wait_for_dots(lapce: &mut Lapce, what: &str, expected: &[&str]) {
    lapce.wait_for(&format!("{what}: {expected:?}"), |o| dots(o) == expected);
    lapce.settle();
    let o = lapce.snapshot();
    assert_eq!(dots(&o), expected, "{what} stays: {o}");
}

/// Waits till the list has the lines of all work.
fn wait_for_contents(lapce: &mut Lapce) {
    lapce.wait_until_app("the contents", |lapce| {
        read_first_tab(lapce, |tab| {
            tab.all_work.rows.with_untracked(|rows| {
                let mut listed = rows.iter().filter_map(|row| row.git.as_ref());
                !rows.is_empty()
                    && listed.all(|git| git.content.is_some() || git.is_merged)
            })
        })
    });
    lapce.settle();
}

/// Waits till the row that begins with `name` says `words`.
#[track_caller]
fn wait_for_words(lapce: &mut Lapce, name: &str, words: &str) {
    lapce.wait_for(&format!("{name}: {words}"), |o| {
        let is_it = |row: &String| {
            row.trim_start_matches('*').starts_with(name) && row.contains(words)
        };
        rows(o).iter().any(is_it)
    });
}

fn started(fixture: Fixture) -> Lapce {
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    lapce.wait_for("the rows", |o| rows(o).len() == 4);
    wait_for_contents(&mut lapce);
    lapce
}

fn go_to_tab(lapce: &mut Lapce, at: usize) {
    lapce.with_app(move |app| {
        let windows = app.windows.get_untracked();
        windows.values().next().unwrap().active.set(at);
    });
    lapce.settle();
}

/// The files that are reviewed in the Review of the second tab, also with another in front.
fn reviewed_in_the_second_tab(lapce: &Lapce) -> usize {
    lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        let window = windows.values().next().unwrap();
        let (_, tab) = window.window_tabs.get_untracked()[1].clone();
        Effect::untrack(|| {
            let files = tab.common.marking.files.get().unwrap();
            let is_it = |name: &String| files.reviewed(name) == Some(Reviewed::All);
            files.names().iter().filter(|name| is_it(name)).count()
        })
    })
}

fn write(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
}

pub fn a_dot_tells_of_lines_that_came_since_one_looked() {
    let fixture = work_of_each_kind();
    let folder = fixture.workspace().to_path_buf();
    let (loose, profile) =
        (beside(&fixture, "loose"), fixture.profile().to_path_buf());
    let mut lapce = started(fixture);
    wait_for_dots(&mut lapce, "what is there at first", &[]);

    // That of the window is in front.
    write(&folder.join("c.txt"), "one\ntwo\nthree\n");
    wait_for_words(&mut lapce, "work", "3 added");
    wait_for_dots(&mut lapce, "one's own", &[]);
    write(&loose.join("kept.txt"), "kept\nand more\nand more\n");
    commit_on(&folder, &profile, "review-panel", "a.txt", "more");
    commit_on(&folder, &profile, "main", "new.txt", "main goes on");
    git_in(&folder, &["branch", "later", "review-panel"]);
    commit_on(&folder, &profile, "later", "later.txt", "later");
    let all = ["later", "loose", "review-panel"];
    let sorted = |o: &str| {
        let mut dots = dots(o);
        dots.sort();
        dots
    };
    lapce.wait_for("three", |o| sorted(o) == all);
    lapce.settle();

    // Nobody has looked by going through the rows.
    give_keys_to_the_panel(&mut lapce);
    lapce.press_key("Home", &[]);
    for _ in 0..5 {
        lapce.press_key("ArrowDown", &[]);
    }
    let (x, y, w, h) = lapce.node_bounds("ListBoxOption \"review-panel\"");
    move_pointer(&lapce, x + w / 2.0, y + h / 2.0);
    lapce.settle();
    lapce.click_at(x + w / 2.0, y + h / 2.0);
    let question = "Label value=\"Make a worktree for review-panel?\"";
    lapce.wait_for("the question", |o| has_node(o, question));
    lapce.click_node("Label value=\"Cancel\"");
    lapce.settle();
    assert_eq!(sorted(&lapce.snapshot()), all);

    lapce.click_node("ListBoxOption \"loose\"");
    lapce.wait_until_app("a tab", |lapce| folders(lapce)[0].len() == 2);
    lapce.settle();
    go_to_tab(&mut lapce, 0);
    lapce.wait_for("without loose", |o| sorted(o) == ["later", "review-panel"]);

    let mut lapce = restart(lapce);
    lapce.wait_for("after a restart", |o| {
        sorted(o) == ["later", "review-panel"]
    });
}

/// From now on till the row of "loose" says `words`.
fn assert_no_dot_till(lapce: &mut Lapce, what: &str, words: &str) {
    let has_dot = Cell::new(false);
    lapce.wait_for(what, |o| {
        has_dot.set(has_dot.get() || !dots(o).is_empty());
        let rows = rows(o);
        rows.iter()
            .any(|row| row.contains("loose:") && row.contains(words))
    });
    assert!(!has_dot.get(), "{what}: before the list has heard");
    wait_for_dots(lapce, what, &[]);
}

/// Review is off in the tab and no list is shown there, so nothing has told it of what it has.
pub fn what_is_there_as_a_tab_is_left_was_looked_at() {
    let fixture = work_of_each_kind();
    let loose = beside(&fixture, "loose");
    let mut lapce = started(fixture);
    lapce.click_node("ListBoxOption \"loose\"");
    lapce.wait_until_app("a tab", |lapce| folders(lapce)[0].len() == 2);
    lapce.settle();
    let mut lines = 1;
    for shows_review in [true, false] {
        if !shows_review {
            lapce.with_app(|app| {
                let tab = app.active_window_tab().unwrap();
                tab.turn_review_off(false);
                tab.panel.hide_panel(&PanelKind::Review);
            });
            lapce.settle();
        }
        let is_asked = lapce.with_app(|app| {
            let tab = app.active_window_tab().unwrap();
            Effect::untrack(|| tab.review.base()).is_some()
        });
        assert_eq!(is_asked, shows_review);
        for by_window in [false, true] {
            lines += 1;
            let text = format!("kept\n{}", "and more\n".repeat(lines));
            write(&loose.join("kept.txt"), &text);
            if shows_review {
                wait_for_lines_in_review(&mut lapce, lines as u32);
            }
            lapce.settle();
            let words = format!("{lines} added");
            let window_is_in_front = |lapce: &Lapce, is: bool| {
                lapce.with_app(move |app| {
                    let tab = app.active_window_tab().unwrap();
                    tab.common.window_common.is_in_front.set(is);
                });
            };
            if by_window {
                window_is_in_front(&lapce, false);
                lapce.settle();
            }
            go_to_tab(&mut lapce, 0);
            if by_window {
                window_is_in_front(&lapce, true);
            }
            let what = format!("review {shows_review}, window {by_window}");
            assert_no_dot_till(&mut lapce, &what, &words);
            go_to_tab(&mut lapce, 1);
        }
        go_to_tab(&mut lapce, 0);
        lines += 1;
        let text = format!("kept\n{}", "and more\n".repeat(lines));
        write(&loose.join("kept.txt"), &text);
        wait_for_dots(&mut lapce, "written to behind", &["loose"]);
        go_to_tab(&mut lapce, 1);
        go_to_tab(&mut lapce, 0);
        wait_for_dots(&mut lapce, "seen", &[]);
        go_to_tab(&mut lapce, 1);
    }
}

/// The Review in front has heard of it, and the list behind need not have.
fn wait_for_lines_in_review(lapce: &mut Lapce, lines: u32) {
    lapce.wait_until_app("in Review", move |lapce| {
        lapce.with_app(move |app| {
            let tab = app.active_window_tab().unwrap();
            let review = Effect::untrack(|| tab.review.review());
            let review = review.unwrap().unwrap();
            let added = review.files.iter().filter_map(|file| file.lines);
            added.map(|lines| lines.added as u32).sum::<u32>() == lines
        })
    });
}

fn commit_three_files(folder: &Path, ago: i64) {
    for (file, title) in [("a.txt", "two"), ("b.txt", "new"), ("c.txt", "newer")] {
        commit(folder, file, title, ago);
    }
}

/// A branch of three files with a worktree beside the window's, or without one.
fn three_files(has_worktree: bool) -> (Fixture, PathBuf) {
    let fixture = Fixture::new().file("a.txt", "one\n").git("main", &[]);
    let folder = fixture.workspace().to_path_buf();
    let tree = beside(&fixture, "tree");
    let path = tree.to_str().unwrap();
    git_in(
        &folder,
        &["worktree", "add", "-q", "-b", "agent", path, "main"],
    );
    commit_three_files(&tree, 60);
    if !has_worktree {
        git_in(&folder, &["worktree", "remove", "--force", path]);
    }
    (fixture, tree)
}

fn listed(fixture: Fixture) -> Lapce {
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    lapce.wait_for("the row", |o| !rows(o).is_empty());
    wait_for_contents(&mut lapce);
    give_keys_to_the_panel(&mut lapce);
    go_to(&mut lapce, "agent");
    lapce
}

/// The keys at the row of `name`.
fn go_to(lapce: &mut Lapce, name: &str) {
    give_keys_to_the_panel(lapce);
    lapce.press_key("Home", &[]);
    for _ in 0..10 {
        lapce.settle();
        if at(lapce).as_deref() == Some(name) {
            return;
        }
        lapce.press_key("ArrowDown", &[]);
    }
    panic!("no row {name}: {}", lapce.snapshot());
}

#[track_caller]
fn wait_for_box(lapce: &mut Lapce, what: &str, is_there: bool) {
    let has = |o: &str| {
        let rows = rows(o);
        let row = rows.iter().find(|row| row.contains("agent:"));
        row.map(|row| row.contains(TICKED))
    };
    lapce.wait_for(what, |o| has(o) == Some(is_there));
    lapce.settle();
    let o = lapce.snapshot();
    assert_eq!(has(&o), Some(is_there), "{what} stays: {o}");
}

/// How far each file is reviewed in the tab in front.
fn files_there(lapce: &Lapce) -> Vec<String> {
    lapce.with_app(|app| {
        let tab = app.active_window_tab().unwrap();
        Effect::untrack(|| {
            let files = tab.common.marking.files.get().unwrap();
            let mut all = files.names();
            all.sort();
            all.retain(|name| files.reviewed(name) == Some(Reviewed::All));
            all
        })
    })
}

#[track_caller]
fn wait_for_files(lapce: &mut Lapce, what: &str, expected: &'static [&'static str]) {
    lapce.wait_until_app(&format!("{what}: {expected:?}"), move |lapce| {
        files_there(lapce) == expected
    });
    lapce.settle();
    assert_eq!(files_there(lapce), expected, "{what} stays");
}

fn open_agent(lapce: &mut Lapce, tabs: usize, count: usize) {
    open_agent_in(lapce, "*tree", tabs, count);
}

fn open_agent_in(
    lapce: &mut Lapce,
    folder: &'static str,
    tabs: usize,
    count: usize,
) {
    // Its lines can be told before its worktree, and a click would ask to make one then. The window
    // can have been at it before.
    lapce.wait_until_app("its worktree", |lapce| {
        lapce.with_app(|app| {
            let rows = app.active_window_tab().unwrap().all_work.rows;
            let rows = rows.get_untracked();
            let mut works = rows.iter().filter_map(|row| row.git.as_ref());
            works.any(|work| {
                let is_beside = work.worktree.is_some() && !work.is_this_windows;
                work.short == "agent" && is_beside
            })
        })
    });
    lapce.click_node("ListBoxOption \"agent\"");
    lapce.wait_until_app("its tab", move |lapce| {
        let all = folders(lapce);
        all[0].len() == tabs && all[0].iter().any(|of| of == folder)
    });
    lapce.wait_until_app("the list", move |lapce| {
        lapce.with_app(move |app| {
            let tab = app.active_window_tab().unwrap();
            let files = tab.common.marking.files.get_untracked().unwrap();
            files.names().len() >= count
        })
    });
    lapce.settle();
}

/// The marks are made as Review opens, and hold for the lines of then alone.
pub fn space_reviews_work_that_is_not_open() {
    let (fixture, tree) = three_files(true);
    let mut lapce = listed(fixture);
    write(&tree.join("b.txt"), "new\nnot committed\n");
    wait_for_words(&mut lapce, "agent", "4 added");
    wait_for_box(&mut lapce, "at first", false);
    lapce.press_key(" ", &[]);
    wait_for_box(&mut lapce, "after Space", true);
    assert_eq!(at(&mut lapce).as_deref(), Some("agent"));

    write(&tree.join("c.txt"), "newer\nand more\n");
    wait_for_box(&mut lapce, "with another line", false);
    write(&tree.join("c.txt"), "newer\n");
    wait_for_box(&mut lapce, "as it was", true);
    write(&tree.join("c.txt"), "newer\nand more\n");
    commit(&tree, "d.txt", "it goes on", 30);
    let mut lapce = restart(lapce);
    wait_for_box(&mut lapce, "after a restart", false);

    let tabs = folders(&lapce)[0].len();
    open_agent(&mut lapce, tabs + 1, 3);
    wait_for_files(&mut lapce, "what is the same", &["a.txt", "b.txt"]);
    let in_part = lapce.with_app(|app| {
        let tab = app.active_window_tab().unwrap();
        let files = tab.common.marking.files.get_untracked().unwrap();
        Effect::untrack(|| ["c.txt", "d.txt"].map(|name| files.reviewed(name)))
    });
    assert_eq!(in_part, [Some(Reviewed::Part), Some(Reviewed::None)]);
}

pub fn space_takes_a_box_off_and_u_takes_that_back() {
    let (fixture, _) = three_files(true);
    let mut lapce = listed(fixture);
    // Of work that is closed.
    lapce.press_key(" ", &[]);
    wait_for_box(&mut lapce, "set", true);
    lapce.press_key(" ", &[]);
    wait_for_box(&mut lapce, "taken off", false);
    lapce.press_key("u", &[]);
    wait_for_box(&mut lapce, "back", true);
    lapce.press_key("u", &[]);
    wait_for_box(&mut lapce, "as at first", false);
    lapce.press_key("u", &[]);
    wait_for_box(&mut lapce, "nothing is left", false);

    // Its Review is opened in between, which has marks of a person too.
    open_agent(&mut lapce, 2, 3);
    wait_for_files(&mut lapce, "none", &[]);
    act(&lapce, &["a.txt"], Whole::Mark);
    wait_for_files(&mut lapce, "one", &["a.txt"]);
    lapce.with_app(|app| {
        let tab = app.active_window_tab().unwrap();
        tab.turn_review_off(false);
        tab.panel.hide_panel(&PanelKind::Review);
    });
    go_to_tab(&mut lapce, 0);
    go_to(&mut lapce, "agent");
    lapce.press_key(" ", &[]);
    wait_for_box(&mut lapce, "with Review off", true);
    go_to_tab(&mut lapce, 1);
    turn_review_on(&mut lapce);
    wait_for_files(&mut lapce, "all", &["a.txt", "b.txt", "c.txt"]);
    go_to_tab(&mut lapce, 0);
    go_to(&mut lapce, "agent");
    lapce.press_key("Home", &[]);
    lapce.press_key("u", &[]);
    wait_for_box(&mut lapce, "without the box", false);
    assert_eq!(at(&mut lapce).as_deref(), Some("agent"));
    go_to_tab(&mut lapce, 1);
    wait_for_files(&mut lapce, "that of the person stays", &["a.txt"]);

    // With its Review open there.
    go_to_tab(&mut lapce, 0);
    go_to(&mut lapce, "agent");
    lapce.press_key(" ", &[]);
    wait_for_box(&mut lapce, "with Review open", true);
    go_to_tab(&mut lapce, 1);
    wait_for_files(&mut lapce, "all again", &["a.txt", "b.txt", "c.txt"]);
    go_to_tab(&mut lapce, 0);
    go_to(&mut lapce, "agent");
    lapce.press_key(" ", &[]);
    wait_for_box(&mut lapce, "off there", false);
    go_to_tab(&mut lapce, 1);
    wait_for_files(&mut lapce, "none of them", &[]);
    go_to_tab(&mut lapce, 0);
    go_to(&mut lapce, "agent");
    lapce.press_key("u", &[]);
    wait_for_box(&mut lapce, "on again", true);
    lapce.press_key("u", &[]);
    wait_for_box(&mut lapce, "and as before", false);
    go_to_tab(&mut lapce, 1);
    wait_for_files(&mut lapce, "still that of the person", &["a.txt"]);
}

fn turn_review_on(lapce: &mut Lapce) {
    lapce.with_app(|app| {
        let tab = app.active_window_tab().unwrap();
        if tab.common.reviewing.get_untracked().is_none() {
            let toggle = LapceWorkbenchCommand::ToggleReview;
            tab.run_workbench_command(toggle, None);
        }
    });
    lapce.settle();
}

/// Marks files in the tab in front as a person does.
fn act(lapce: &Lapce, names: &[&str], what: Whole) {
    let names: Vec<_> = names.iter().map(|name| name.to_string()).collect();
    lapce.with_app(move |app| {
        let tab = app.active_window_tab().unwrap();
        let files = tab.common.marking.files.get_untracked().unwrap();
        files.act_on_files(&names, what, |_| {});
    });
}

pub fn the_last_file_of_a_review_sets_the_box() {
    let (fixture, tree) = three_files(true);
    let mut lapce = listed(fixture);
    open_agent(&mut lapce, 2, 3);
    let all = ["a.txt", "b.txt", "c.txt"];
    act(&lapce, &all[..2], Whole::Mark);
    wait_for_files(&mut lapce, "two", &["a.txt", "b.txt"]);
    let has_box = |lapce: &mut Lapce, what: &str, is: bool| {
        go_to_tab(lapce, 0);
        wait_for_box(lapce, what, is);
        go_to_tab(lapce, 1);
    };
    has_box(&mut lapce, "two", false);
    act(&lapce, &all[2..], Whole::Mark);
    has_box(&mut lapce, "the last", true);
    act(&lapce, &all[..1], Whole::TakeOff);
    has_box(&mut lapce, "one less", false);
    act(&lapce, &all[..1], Whole::Mark);
    has_box(&mut lapce, "again", true);

    // The marks of all stay as the base is another, and as a line comes that nobody has seen.
    let choose = |lapce: &mut Lapce, base: ReviewBase| {
        lapce.with_app(move |app| {
            app.active_window_tab().unwrap().review.choose(base);
        });
        lapce.settle();
    };
    write(&tree.join("a.txt"), "one\ntwo\nthree\n");
    has_box(&mut lapce, "a line that came", false);
    choose(&mut lapce, ReviewBase::Named("HEAD".to_string()));
    wait_for_files(&mut lapce, "what is not committed", &[]);
    act(&lapce, &all[..1], Whole::Mark);
    wait_for_files(&mut lapce, "it is all there is", &["a.txt"]);
    has_box(&mut lapce, "against another base", false);
    // Beside it Space keeps the files, whose marks are made against its own base.
    go_to_tab(&mut lapce, 0);
    go_to(&mut lapce, "agent");
    lapce.press_key(" ", &[]);
    wait_for_box(&mut lapce, "beside it", true);
    go_to_tab(&mut lapce, 1);
    act(&lapce, &all[..1], Whole::TakeOff);
    wait_for_files(&mut lapce, "taken off there", &[]);
    has_box(&mut lapce, "it stays", true);
    choose(&mut lapce, ReviewBase::Automatic);
    wait_for_files(&mut lapce, "all are made", &["a.txt", "b.txt", "c.txt"]);
}

pub fn a_box_without_a_worktree_outlives_what_git_forgets() {
    let (fixture, tree) = three_files(false);
    let folder = fixture.workspace().to_path_buf();
    let mut lapce = listed(fixture);
    lapce.press_key(" ", &[]);
    wait_for_box(&mut lapce, "of a branch alone", true);
    // One commit is all that is left of three.
    git_in(&folder, &["checkout", "-q", "agent"]);
    git_in(&folder, &["reset", "-q", "--soft", "main"]);
    commit(&folder, "a.txt", "more", 10);
    git_in(&folder, &["checkout", "-q", "main"]);
    git_in(&folder, &["reflog", "expire", "--expire=now", "--all"]);
    git_in(&folder, &["gc", "-q", "--prune=now"]);
    let path = tree.to_str().unwrap();
    git_in(&folder, &["worktree", "add", "-q", path, "agent"]);
    wait_for_box(&mut lapce, "other lines", false);
    open_agent(&mut lapce, 2, 1);
    // Of the commit that has gone no text can be had. What has the same id is the same.
    wait_for_files(&mut lapce, "what is as it was", &["b.txt", "c.txt"]);
}

/// As Git for Windows is set up: git has other ends of lines than the disk.
pub fn a_box_without_a_worktree_holds_where_git_converts_ends() {
    let (fixture, tree) = three_files(false);
    let folder = fixture.workspace().to_path_buf();
    git_in(&folder, &["config", "core.autocrlf", "true"]);
    let mut lapce = listed(fixture);
    lapce.press_key(" ", &[]);
    wait_for_box(&mut lapce, "of a branch alone", true);
    let path = tree.to_str().unwrap();
    git_in(&folder, &["worktree", "add", "-q", path, "agent"]);
    assert_eq!(std::fs::read(tree.join("b.txt")).unwrap(), b"new\r\n");
    // One goes on, which has the rest of its lines marked.
    write(&tree.join("a.txt"), "one\r\ntwo\r\nthree\r\n");
    wait_for_box(&mut lapce, "a line more", false);
    open_agent(&mut lapce, 2, 3);
    wait_for_files(&mut lapce, "what is as it was", &["b.txt", "c.txt"]);
    let in_part = lapce.with_app(|app| {
        let tab = app.active_window_tab().unwrap();
        let files = tab.common.marking.files.get_untracked().unwrap();
        Effect::untrack(|| files.reviewed("a.txt"))
    });
    assert_eq!(in_part, Some(Reviewed::Part));
    write(&tree.join("a.txt"), "one\r\ntwo\r\n");
    wait_for_files(&mut lapce, "all", &["a.txt", "b.txt", "c.txt"]);
    go_to_tab(&mut lapce, 0);
    wait_for_box(&mut lapce, "it stays", true);
}

pub fn space_in_a_row_without_lines_says_so_or_does_nothing() {
    let (fixture, _) = of_each_state();
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    lapce.wait_for("all", |o| rows(o).len() == OF_ALL.len());
    lapce.settle();
    let note = "Label value=\"Its lines are not here yet. Open it first.\"";
    let before = rows(&lapce.snapshot());
    go_to(&mut lapce, "Pull request 22, The title of 22");
    lapce.press_key(" ", &[]);
    lapce.settle();
    let o = lapce.snapshot();
    assert!(has_node(&o, note), "{o}");
    assert_eq!(rows(&o), before);
    lapce.press_key("ArrowDown", &[]);
    lapce.settle();
    assert!(!has_node(&lapce.snapshot(), note), "till the next key");
    // The heads, and what is merged.
    lapce.press_key("End", &[]);
    lapce.settle();
    let head = at(&mut lapce);
    lapce.press_key(" ", &[]);
    lapce.settle();
    let o = lapce.snapshot();
    assert!(!has_node(&o, note) && rows(&o) == before, "{head:?}: {o}");
    lapce.press_key("Enter", &[]);
    lapce.wait_for("what is merged", |o| rows(o).len() > before.len());
    let before = rows(&lapce.snapshot());
    lapce.press_key("End", &[]);
    lapce.press_key(" ", &[]);
    lapce.settle();
    let o = lapce.snapshot();
    assert!(!has_node(&o, note) && rows(&o) == before, "{o}");
}

/// No mark is left of the first one, though a Review has made them of it.
pub fn a_box_that_is_taken_off_takes_its_marks_along() {
    let (fixture, _) = three_files(true);
    let mut lapce = listed(fixture);
    lapce.press_key(" ", &[]);
    wait_for_box(&mut lapce, "set", true);
    open_agent(&mut lapce, 2, 3);
    wait_for_files(&mut lapce, "all", &["a.txt", "b.txt", "c.txt"]);
    lapce.with_app(|app| {
        let tab = app.active_window_tab().unwrap();
        tab.turn_review_off(false);
        tab.panel.hide_panel(&PanelKind::Review);
    });
    go_to_tab(&mut lapce, 0);
    go_to(&mut lapce, "agent");
    lapce.press_key(" ", &[]);
    wait_for_box(&mut lapce, "taken off", false);
    go_to_tab(&mut lapce, 1);
    turn_review_on(&mut lapce);
    wait_for_files(&mut lapce, "none", &[]);
    go_to_tab(&mut lapce, 0);
    wait_for_box(&mut lapce, "still none", false);
    // The marks come back with the box.
    go_to(&mut lapce, "agent");
    lapce.press_key("u", &[]);
    wait_for_box(&mut lapce, "back", true);
    go_to_tab(&mut lapce, 1);
    wait_for_files(&mut lapce, "all again", &["a.txt", "b.txt", "c.txt"]);
}

/// It is no text.
const PICTURE: &[u8] = b"\x89PNG\0\xff";

/// They have no text, and are known by their ids.
pub fn space_marks_pictures_that_are_not_committed() {
    let (fixture, tree) = three_files(true);
    std::fs::write(tree.join("q.png"), b"\x89PNG\0\xfe").unwrap();
    commit(&tree, "more.txt", "a picture", 30);
    let mut lapce = listed(fixture);
    let was = lines_of(&lapce);
    std::fs::write(tree.join("p.png"), PICTURE).unwrap();
    wait_for_other_lines(&mut lapce, was);
    let was = lines_of(&lapce);
    std::fs::write(tree.join("q.png"), PICTURE).unwrap();
    wait_for_other_lines(&mut lapce, was);
    lapce.press_key(" ", &[]);
    wait_for_box(&mut lapce, "set", true);
    open_agent(&mut lapce, 2, 6);
    const ALL: &[&str] = &["a.txt", "b.txt", "c.txt", "more.txt", "p.png", "q.png"];
    wait_for_files(&mut lapce, "all", ALL);
    go_to_tab(&mut lapce, 0);
    wait_for_box(&mut lapce, "it stays", true);
}

#[cfg(unix)]
fn may_be_read(path: &Path, is: bool) {
    use std::{fs::Permissions, os::unix::fs::PermissionsExt};
    let mode = if is { 0o644 } else { 0 };
    std::fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
}

/// Root reads all files.
#[cfg(unix)]
fn is_root() -> bool {
    // SAFETY: it has no conditions.
    unsafe { libc::getuid() == 0 }
}

#[cfg(unix)]
const CANNOT_BE_READ: &str =
    "Label value=\"Its changes can't be read, so nothing is marked.\"";

/// Git compares nothing of the work then, where it has to read it as the size is the same.
#[cfg(unix)]
pub fn space_says_that_a_file_of_git_cannot_be_read() {
    if is_root() {
        return;
    }
    let (fixture, tree) = three_files(true);
    let closed = tree.join("b.txt");
    let mut lapce = listed(fixture);
    write(&closed, "wen\n");
    may_be_read(&closed, false);
    lapce.press_key(" ", &[]);
    lapce.wait_for("it says so", |o| has_node(o, CANNOT_BE_READ));
    wait_for_box(&mut lapce, "nothing is kept", false);
    may_be_read(&closed, true);
    write(&closed, "new\nand\nmore\n");
    wait_for_words(&mut lapce, "agent", "5 added");
    wait_for_contents(&mut lapce);
    lapce.press_key(" ", &[]);
    wait_for_box(&mut lapce, "with all files", true);
}

#[cfg(unix)]
pub fn space_says_that_what_was_never_counted_cannot_be_read() {
    if is_root() {
        return;
    }
    let (fixture, tree) = three_files(true);
    let closed = tree.join("b.txt");
    write(&closed, "wen\n");
    may_be_read(&closed, false);
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    lapce.wait_for("the row", |o| !rows(o).is_empty());
    go_to(&mut lapce, "agent");
    assert!(row_of(&lapce, "agent").git.unwrap().lines.is_none());
    lapce.press_key(" ", &[]);
    lapce.wait_for("it says so", |o| has_node(o, CANNOT_BE_READ));
    wait_for_box(&mut lapce, "nothing is kept", false);
}

/// No row is reviewed with it.
#[cfg(unix)]
pub fn space_says_which_file_cannot_be_read() {
    if is_root() {
        return;
    }
    let (fixture, tree) = three_files(true);
    let closed = tree.join("closed.rs");
    write(&closed, "nobody may read this\n");
    may_be_read(&closed, false);
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    let is_counted = |row: &String| row.contains("agent") && row.contains("added");
    lapce.wait_for("its lines", |o| rows(o).iter().any(is_counted));
    go_to(&mut lapce, "agent");
    lapce.press_key(" ", &[]);
    let note = "Label value=\"closed.rs can't be read. Open the branch to review \
                its other files.\"";
    lapce.wait_for("it says so", |o| has_node(o, note));
    wait_for_box(&mut lapce, "nothing is kept", false);
    may_be_read(&closed, true);
    write(&closed, "all may\nread this\n");
    wait_for_words(&mut lapce, "agent", "5 added");
    wait_for_contents(&mut lapce);
    lapce.press_key(" ", &[]);
    wait_for_box(&mut lapce, "with all files", true);
}

pub fn a_wait_that_fails_tells_how_the_list_was_read() {
    let (fixture, _) = three_files(true);
    let mut lapce = listed(fixture);
    let wait = std::panic::AssertUnwindSafe(|| {
        lapce.wait_for_within(Duration::from_secs(5), "nothing", |_| false);
    });
    let told = std::panic::catch_unwind(wait).unwrap_err();
    let told = told.downcast_ref::<String>().unwrap();
    for part in ["the list is asked for: true", "added: 3", "and rests for"] {
        assert!(told.contains(part), "{part}: {told}");
    }
}

/// What is committed is another picture than the one that was reviewed.
pub fn a_picture_that_was_changed_back_since_is_open() {
    let (fixture, tree) = three_files(true);
    std::fs::write(tree.join("q.png"), b"\x89PNG\0\xfe").unwrap();
    commit(&tree, "more.txt", "a picture", 30);
    let mut lapce = listed(fixture);
    let was = lines_of(&lapce);
    std::fs::write(tree.join("q.png"), PICTURE).unwrap();
    wait_for_other_lines(&mut lapce, was);
    lapce.press_key(" ", &[]);
    wait_for_box(&mut lapce, "set", true);
    git_in(&tree, &["checkout", "-q", "q.png"]);
    wait_for_box(&mut lapce, "another picture", false);
    open_agent(&mut lapce, 2, 5);
    let rest = &["a.txt", "b.txt", "c.txt", "more.txt"];
    wait_for_files(&mut lapce, "the rest", rest);
}

/// The changed lines are the same on another base, but the text that they were reviewed in has gone.
pub fn a_box_goes_where_a_file_can_have_no_mark() {
    let (fixture, tree) = three_files(true);
    let folder = fixture.workspace().to_path_buf();
    let lines = |first: &str| {
        let lines = (0..40).map(|n| format!("line {n}\n"));
        format!("{first}\n{}", lines.collect::<String>())
    };
    write(&folder.join("long.txt"), &lines("first"));
    commit(&folder, "long.txt", "the last line", 90);
    let rebase = ["rebase", "-q", "main"];
    let name = ["-c", "user.name=Fixture"];
    let email = ["-c", "user.email=fixture@example.invalid"];
    let rebase = [&name[..], &email[..], &rebase[..]].concat();
    git_in(&tree, &rebase);
    commit(&tree, "long.txt", "one more", 50);
    let path = tree.to_str().unwrap();
    git_in(&folder, &["worktree", "remove", "--force", path]);
    let mut lapce = listed(fixture);
    lapce.press_key(" ", &[]);
    wait_for_box(&mut lapce, "set", true);

    let text = std::fs::read_to_string(folder.join("long.txt")).unwrap();
    write(
        &folder.join("long.txt"),
        &text.replace("first\n", "other\n"),
    );
    commit(&folder, "z.txt", "main goes on", 40);
    git_in(&folder, &["worktree", "add", "-q", path, "agent"]);
    git_in(&tree, &rebase);
    git_in(&folder, &["reflog", "expire", "--expire=now", "--all"]);
    git_in(&tree, &["reflog", "expire", "--expire=now", "--all"]);
    for of in ["ORIG_HEAD", "REBASE_HEAD"] {
        let _ = std::fs::remove_file(folder.join(".git/worktrees/tree").join(of));
    }
    git_in(&folder, &["gc", "-q", "--prune=now"]);
    pass_time(&mut lapce, 1000);
    wait_for_box(&mut lapce, "the same lines", true);
    open_agent(&mut lapce, 2, 4);
    wait_for_files(&mut lapce, "but one", &["a.txt", "b.txt", "c.txt"]);
    go_to_tab(&mut lapce, 0);
    wait_for_box(&mut lapce, "not all has a mark", false);
}

fn lines_of(lapce: &Lapce) -> String {
    row_of(lapce, "agent").git.unwrap().content.unwrap().lines
}

fn wait_for_other_lines(lapce: &mut Lapce, was: String) {
    lapce.wait_until_app("other lines", move |lapce| lines_of(lapce) != was);
    lapce.settle();
}

/// Another list has told of others that one looked at, and this one has heard nothing of them.
pub fn lines_that_came_back_since_one_looked_have_a_dot() {
    let (fixture, tree) = three_files(true);
    let mut lapce = listed(fixture);
    write(&tree.join("b.txt"), "new\nand back\n");
    wait_for_dots(&mut lapce, "written to", &["agent"]);
    let id = row_of(&lapce, "agent").git.unwrap().id;
    lapce.with_app(move |app| {
        let tab = app.active_window_tab().unwrap();
        let kept = tab.review.kept_work().get_untracked().unwrap();
        let read_at = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as i64;
        let of = |text: &str| text.to_string();
        let (lines, state) = (of("others"), of("others"));
        kept.look([Seen {
            id,
            content: Some(Content { lines, state }),
            read_at,
            pull_request: PullRequestThen::NotTold,
        }]);
    });
    pass_time(&mut lapce, 1000);
    wait_for_dots(&mut lapce, "nobody has seen them", &["agent"]);
}

/// The list can hear of a line before the Review does, which has those that one looked at last.
pub fn space_in_a_newer_row_marks_no_lines_of_before() {
    let (fixture, _) = three_files(true);
    let mut lapce = listed(fixture);
    open_agent(&mut lapce, 2, 3);
    go_to_tab(&mut lapce, 0);
    let mut row = row_of(&lapce, "agent");
    let git = row.git.as_mut().unwrap();
    git.content.as_mut().unwrap().lines = "newer".to_string();
    let (began, ended) = (i64::MAX, i64::MAX);
    git.read = ReadAt { began, ended };
    lapce.with_app(move |app| {
        app.active_window_tab().unwrap().turn_box(&row);
    });
    lapce.wait_for("it says so", |o| has_node(o, HAS_CHANGED));
    wait_for_box(&mut lapce, "nothing is kept", false);
    go_to_tab(&mut lapce, 1);
    wait_for_files(&mut lapce, "nor marked", &[]);
}

/// Review has not told of the last write as the tab is left. An agent's nobody has seen.
pub fn what_one_saves_and_leaves_at_once_has_no_dot() {
    let (fixture, tree) = three_files(true);
    let mut lapce = listed(fixture);
    open_agent(&mut lapce, 2, 3);
    let path = tree.join("b.txt");
    let of = path.clone();
    lapce.with_app(move |app| {
        let tab = app.active_window_tab().unwrap();
        tab.turn_review_off(false);
        let command = InternalCommand::OpenFile { path: of };
        tab.common.internal_command.send(command);
    });
    lapce.settle();
    lapce.focus_editor();
    lapce.type_text("own\n");
    lapce.settle();
    let leave = |lapce: &Lapce, write: Box<dyn FnOnce(&WindowTabData) + Send>| {
        lapce.with_app(move |app| {
            write(&app.active_window_tab().unwrap());
            let windows = app.windows.get_untracked();
            windows.values().next().unwrap().active.set(0);
        });
    };
    let save = |tab: &WindowTabData| {
        assert!(Effect::untrack(|| tab.review.content()).is_some());
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor.save(false, || {});
    };
    leave(&lapce, Box::new(save));
    wait_for_words(&mut lapce, "agent", "4 added");
    assert!(std::fs::read_to_string(&path).unwrap().contains("own"));
    pass_time(&mut lapce, 1000);
    wait_for_dots(&mut lapce, "one's own", &[]);

    go_to_tab(&mut lapce, 1);
    wait_for_lines_in_review(&mut lapce, 4);
    lapce.settle();
    let text = "own\nnew\nof an agent\n";
    leave(&lapce, Box::new(move |_| write(&path, text)));
    wait_for_words(&mut lapce, "agent", "5 added");
    pass_time(&mut lapce, 1000);
    wait_for_dots(&mut lapce, "of an agent", &["agent"]);
}

/// They are gone again before the list has heard of them.
pub fn lines_that_only_a_space_has_met_leave_no_dot() {
    let (fixture, tree) = three_files(true);
    let mut lapce = listed(fixture);
    let row = row_of(&lapce, "agent");
    write(&tree.join("b.txt"), "new\nnobody has seen this\n");
    lapce.with_app(move |app| {
        app.active_window_tab().unwrap().turn_box(&row);
    });
    lapce.wait_for("it says so", |o| has_node(o, HAS_CHANGED));
    write(&tree.join("b.txt"), "new\n");
    pass_time(&mut lapce, 1000);
    wait_for_dots(&mut lapce, "as it was", &[]);
    wait_for_words(&mut lapce, "agent", "3 added");
}

/// The tab of the Review that makes them is closed meanwhile.
pub fn a_space_whose_marks_are_never_made_leaves_the_next_one() {
    let (fixture, tree) = three_files(true);
    for n in 0..150 {
        write(&tree.join(format!("f{n:03}.txt")), &format!("text {n}\n"));
    }
    let mut lapce = listed(fixture);
    for is_ended in [false, true] {
        open_agent(&mut lapce, 2, 153);
        go_to_tab(&mut lapce, 0);
        go_to(&mut lapce, "agent");
        let row = row_of(&lapce, "agent");
        lapce.with_app(move |app| {
            let tab = app.active_window_tab().unwrap();
            tab.turn_box(&row);
            if is_ended {
                tab.turn_box(&row);
            }
            let close = WindowCommand::CloseWorkspaceTab { index: Some(1) };
            tab.common.window_common.window_command.send(close);
        });
        lapce.wait_until_app("closed", |lapce| folders(lapce)[0].len() == 1);
        lapce.settle();
        wait_for_box(&mut lapce, "no mark was made", false);
        go_to(&mut lapce, "agent");
        lapce.press_key(" ", &[]);
        wait_for_box(&mut lapce, "by the next one", true);
        lapce.press_key("u", &[]);
        wait_for_box(&mut lapce, "and taken back", false);
        // Else the next click is the second one of a double click.
        pass_time(&mut lapce, 1000);
    }
}

/// The marks of the first take longer, and are not wanted any more.
pub fn marks_are_made_of_what_is_kept_last() {
    let (fixture, tree) = three_files(true);
    for n in 0..150 {
        write(&tree.join(format!("f{n:03}.txt")), &format!("text {n}\n"));
    }
    let mut lapce = listed(fixture);
    let id = row_of(&lapce, "agent").git.unwrap().id;
    open_agent(&mut lapce, 2, 153);
    lapce.with_app(move |app| {
        let tab = app.active_window_tab().unwrap();
        let kept = tab.review.kept_work().get_untracked().unwrap();
        // In the turn after the first, long before all of its texts are read.
        let second = tab.scope.create_sender({
            let (kept, id) = (kept.clone(), id.clone());
            move |()| {
                let none = FilesThen {
                    commit: None,
                    head: None,
                    files: Vec::new(),
                };
                kept.review(&id, None, Some((none, Default::default())));
                DONE.set(true);
            }
        });
        let send = tab.scope.create_sender({
            let id = id.clone();
            move |files: WorkFiles| {
                let content = Content::from(files.content.as_ref().unwrap());
                let (files, texts) = FilesThen::from_work(files);
                kept.review(&id, Some(content), Some((files, texts)));
                second(());
            }
        });
        tab.common.proxy.work_files(id, true, move |answer| {
            if let Ok(ProxyResponse::WorkFiles { work: Some(work) }) = answer {
                send(work);
            }
        });
    });
    while !lapce.with_app(|_| DONE.get()) {
        std::thread::sleep(Duration::from_millis(1));
    }
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(100));
        lapce.settle();
        assert_eq!(files_there(&lapce), [""; 0]);
    }
}

/// As with `u` there, after the box for all files.
pub fn a_mark_that_is_taken_back_in_a_review_takes_the_box_off() {
    let (fixture, _) = three_files(true);
    let mut lapce = listed(fixture);
    open_agent(&mut lapce, 2, 3);
    lapce.with_app(|app| {
        let tab = app.active_window_tab().unwrap();
        let files = tab.common.marking.files.get_untracked().unwrap();
        let its_files = files.clone();
        files.act_on_files(&files.names(), Whole::Mark, move |came| {
            WAY_BACK.set(Some((its_files, came.way_back)));
        });
    });
    wait_for_files(&mut lapce, "all", &["a.txt", "b.txt", "c.txt"]);
    go_to_tab(&mut lapce, 0);
    wait_for_box(&mut lapce, "all", true);
    lapce.with_app(|_| {
        let (files, way_back) = WAY_BACK.take().unwrap();
        files.take_back(way_back, |_| {});
    });
    wait_for_box(&mut lapce, "taken back", false);
    go_to_tab(&mut lapce, 1);
    wait_for_files(&mut lapce, "none", &[]);
}

/// The marks of another Lapce can come later than its box.
pub fn a_file_that_is_marked_takes_no_box_off() {
    let (fixture, _) = three_files(true);
    let mut lapce = listed(fixture);
    let git = row_of(&lapce, "agent").git.unwrap();
    open_agent(&mut lapce, 2, 3);
    lapce.with_app(move |app| {
        let tab = app.active_window_tab().unwrap();
        let kept = tab.review.kept_work().get_untracked().unwrap();
        let content = git.content.as_ref().map(Content::from);
        kept.review(&git.id, content, None);
    });
    go_to_tab(&mut lapce, 0);
    wait_for_box(&mut lapce, "its box", true);
    go_to_tab(&mut lapce, 1);
    act(&lapce, &["a.txt"], Whole::Mark);
    wait_for_files(&mut lapce, "one", &["a.txt"]);
    go_to_tab(&mut lapce, 0);
    wait_for_box(&mut lapce, "it stays", true);
}

pub fn a_space_that_is_held_turns_a_box_once() {
    let (fixture, _) = three_files(true);
    let mut lapce = listed(fixture);
    for repeat in [false, true, true] {
        lapce.with_headless(move |lapce| {
            let window = lapce.app.windows()[0];
            let space = Key::Character(" ".into());
            let event = key(KeyCode::Space, space, ElementState::Pressed, repeat);
            lapce.app.send_window_event(window, event);
        });
        wait_for_box(&mut lapce, "set", true);
    }
}

/// Another Lapce has set it, whose words are on the disk alone.
pub fn a_review_that_is_open_marks_what_another_lapce_has_reviewed() {
    let (fixture, _) = three_files(true);
    let mut lapce = listed(fixture);
    open_agent(&mut lapce, 2, 3);
    wait_for_files(&mut lapce, "none", &[]);
    lapce.with_app(|app| {
        let tab = app.active_window_tab().unwrap();
        let work = Effect::untrack(|| tab.review.work()).flatten().unwrap();
        let machine = tab.workspace.kind.to_string();
        // A write of its own would bring what the other one has.
        app.kept_work.flush();
        let all = AllKeptWork::new(LapceDb::global().comments_folder());
        let theirs = all.open_repository(machine, work.repository.clone());
        let id = WorkId::Branch("refs/heads/agent".to_string());
        let send = tab.scope.create_sender(move |files: WorkFiles| {
            let content = Content::from(files.content.as_ref().unwrap());
            let files = FilesThen::from_work(files);
            let theirs = theirs.clone();
            theirs.all().patch(Some(Vec::new()));
            theirs.review(&WorkId::from(&work), Some(content), Some(files));
            all.flush();
            DONE.set(true);
        });
        tab.common.proxy.work_files(id, true, move |answer| {
            if let Ok(ProxyResponse::WorkFiles { work: Some(work) }) = answer {
                send(work);
            }
        });
    });
    lapce.wait_until_app("theirs", |lapce| lapce.with_app(|_| DONE.get()));
    wait_for_files(&mut lapce, "it has not heard of it", &[]);
    // What this Lapce writes brings what is on the disk.
    lapce.with_app(|app| {
        let tab = app.active_window_tab().unwrap();
        let kept = tab.review.kept_work().get_untracked().unwrap();
        let id = WorkId::Branch("refs/heads/other".to_string());
        kept.review(&id, None, None);
    });
    pass_time(&mut lapce, 1000);
    wait_for_files(&mut lapce, "all", &["a.txt", "b.txt", "c.txt"]);
    go_to_tab(&mut lapce, 0);
    wait_for_box(&mut lapce, "its box too", true);
}

pub fn a_branch_that_is_renamed_keeps_its_box() {
    let (fixture, tree) = three_files(true);
    let mut lapce = listed(fixture);
    open_agent(&mut lapce, 2, 3);
    act(&lapce, &["a.txt", "b.txt", "c.txt"], Whole::Mark);
    wait_for_files(&mut lapce, "all", &["a.txt", "b.txt", "c.txt"]);
    git_in(&tree, &["branch", "-m", "agent", "robot"]);
    lapce.wait_until_app("its name", |lapce| {
        lapce.with_app(|app| {
            let tab = app.active_window_tab().unwrap();
            let work = Effect::untrack(|| tab.review.work()).flatten();
            let name = WorkName::Branch("refs/heads/robot".to_string());
            work.is_some_and(|work| work.name == name)
        })
    });
    go_to_tab(&mut lapce, 0);
    lapce.wait_for("the new name with the box", |o| {
        let rows = rows(o);
        rows.iter()
            .any(|row| row.contains("robot:") && row.contains(TICKED))
    });
    lapce.settle();
    let o = lapce.snapshot();
    assert!(dots(&o).is_empty() && !o.contains("\"agent\""), "{o}");
}

/// The list of one window, and the work in front of another one.
pub fn what_the_other_window_shows_has_no_dot() {
    let fixture = work_of_each_kind();
    let loose = beside(&fixture, "loose");
    let mut lapce = started(fixture);
    let first = lapce.windows()[0];
    let of_window = loose.clone();
    lapce.with_app(move |app| {
        for window in app.windows.get_untracked().values() {
            window.common.size.set((800.0, 600.0).into());
        }
        let folder = Some(of_window);
        app.run_app_command(AppCommand::NewWindow { folder });
    });
    lapce.wait_until_app("the window", |lapce| folders(lapce).len() == 2);
    lapce.settle();
    lapce.switch_to_window(first);
    let front = |lapce: &mut Lapce, is_other: bool| {
        lapce.with_app(move |app| {
            for window in app.windows.get_untracked().values() {
                let tab = window.active_window_tab().unwrap();
                let folder = tab.workspace.path.as_ref().unwrap();
                let is_it = folder.ends_with("loose") == is_other;
                window.common.is_in_front.set(is_it);
            }
        });
        lapce.settle();
    };
    front(&mut lapce, true);
    let text = |lines: usize| format!("kept\n{}", "and more\n".repeat(lines));
    write(&loose.join("kept.txt"), &text(2));
    // What is behind is looked for more seldom.
    wait_for_words(&mut lapce, "loose", "2 added");
    wait_for_dots(&mut lapce, "it is in front there", &[]);
    front(&mut lapce, false);
    write(&loose.join("kept.txt"), &text(3));
    wait_for_dots(&mut lapce, "it is behind now", &["loose"]);
    front(&mut lapce, true);
    wait_for_dots(&mut lapce, "and in front again", &[]);
}

/// Where the signs stand in the rows, and what goes for them.
pub fn the_signs_stay_whole_at_their_places() {
    let (fixture, _) = of_each_state();
    let theme = std::env::var("PIC").unwrap_or("Lapce Dark".into());
    let fixture = fixture.settings(&format!("[core]\ncolor-theme = \"{theme}\"\n"));
    let folder = fixture.workspace().to_path_buf();
    let profile = fixture.profile().to_path_buf();
    let mut lapce = start(fixture);
    set_panel_width(&mut lapce, 460.0);
    open_panel(&mut lapce);
    lapce.wait_for("all", |o| rows(o).len() == OF_ALL.len());
    wait_for_contents(&mut lapce);
    commit_on(&folder, &profile, "review-panel", "a.txt", "more");
    let title = "Pull request 13, The title of 13";
    lapce.wait_for("a dot", |o| {
        let mut rows = rows(o).into_iter();
        rows.any(|row| row.starts_with(title) && row.ends_with(DOT))
    });
    go_to(&mut lapce, title);
    lapce.press_key(" ", &[]);
    let row = format!("ListBoxOption \"{title}\"");
    lapce.wait_for("the box", |o| {
        find_node(o, &row).is_some_and(|row| row.contains(TICKED))
    });
    // One that is looked at has no dot, so that the row has both but once.
    commit_on(&folder, &profile, "review-keys", "b.txt", "more too");
    let [dot, tick] = ["Changed since you looked", "Reviewed"];
    let of_dot = format!("Image \"{dot}\"");
    let of_box = format!("Image \"{tick}\"");
    lapce.wait_for("the other dot", |o| {
        let title = "ListBoxOption \"Pull request 12, The title of 12\"";
        find_node(o, title).is_some_and(|row| row.contains(dot))
    });
    lapce.settle();
    let o = lapce.snapshot();
    let within = |o: &str, row: &str, of: &str| -> Option<[f64; 4]> {
        let node = subtree(o, row)?
            .into_iter()
            .find(|node| node.starts_with(of))?
            .to_string();
        let (x, y, w, h) = bounds(&node)?;
        Some([x, y, w, h])
    };
    let [x, _, w, h] = within(&o, &row, &of_box).unwrap();
    assert_eq!((w, h), (13.0, 13.0));
    let [counts, ..] = within(&o, &row, "Label value=\"+2\"").unwrap();
    assert!((counts - (x + w) - 8.0).abs() < 0.1, "{o}");
    let [draft, _, wide, _] = within(&o, &row, "Label value=\"draft\"").unwrap();
    // A label is one wider than its text.
    assert!((x - (draft + wide) - 7.0).abs() < 0.1, "{o}");
    let keys = "ListBoxOption \"Pull request 12, The title of 12\"";
    let [x, y, w, h] = within(&o, keys, &of_dot).unwrap();
    assert_eq!((w, h), (8.0, 8.0));
    let [_, top, _, height] = within(&o, keys, "Label value=\"The title").unwrap();
    assert!((y + h / 2.0 - (top + height / 2.0)).abs() <= 1.0, "{o}");
    // It was a minute ago as it was made, and the list has the time from right before.
    let times =
        ["now", "1m", "2m", "3m"].map(|time| format!("Label value=\"{time}\""));
    let time = times.iter().find_map(|time| within(&o, keys, time));
    let [time, ..] = time.unwrap();
    assert!((time - (x + w) - 4.0).abs() < 0.1, "{o}");

    for width in [250.0, 200.0, 180.0] {
        set_panel_width(&mut lapce, width);
        lapce.settle();
        let o = lapce.snapshot();
        let [x, _, w, _] = within(&o, &row, &of_box).unwrap();
        assert_eq!(w, 13.0);
        let has_counts = within(&o, &row, "Label value=\"+2\"").is_some();
        assert_eq!(has_counts, width == 250.0);
        let [dot, _, of_dot, _] = within(&o, keys, &of_dot).unwrap();
        assert_eq!(of_dot, 8.0);
        if !has_counts {
            for end in [x + w, dot + of_dot] {
                assert!((width - 10.0 - end).abs() < 1.1, "{end}: {o}");
            }
        }
        if let Ok(out) = std::env::var("OUT") {
            let theme = std::env::var("PIC").unwrap();
            lapce.save_screenshot(
                &Path::new(&out).join(format!("signs-{theme}-{width}.png")),
            );
        }
    }
}

/// Nobody has looked at what is written after the window has gone.
pub fn a_window_that_is_closed_has_nothing_in_front() {
    let fixture = work_of_each_kind();
    let loose = beside(&fixture, "loose");
    let mut lapce = started(fixture);
    let first = lapce.windows()[0];
    let folder = Some(loose.clone());
    lapce.with_app(move |app| {
        app.run_app_command(AppCommand::NewWindow { folder });
    });
    lapce.wait_until_app("the window", |lapce| folders(lapce).len() == 2);
    lapce.settle();
    lapce.with_app(|app| {
        for window in app.windows.get_untracked().values() {
            let tab = window.active_window_tab().unwrap();
            let folder = tab.workspace.path.as_ref().unwrap();
            let is_it = folder.ends_with("loose");
            window.common.is_in_front.set(is_it);
        }
    });
    lapce.settle();
    lapce.with_app(|app| {
        let windows = app.windows.get_untracked();
        let mut windows = windows.iter();
        let is_it = |window: &WindowData| {
            let tab = window.active_window_tab().unwrap();
            tab.workspace.path.as_ref().unwrap().ends_with("loose")
        };
        let (id, _) = windows.find(|(_, window)| is_it(window)).unwrap();
        app.run_app_command(AppCommand::CloseWindow(*id));
    });
    lapce.wait_until_app("it is gone", |lapce| folders(lapce).len() == 1);
    lapce.switch_to_window(first);
    lapce.settle();
    write(&loose.join("kept.txt"), "kept\nand more\nand more\n");
    wait_for_dots(&mut lapce, "written to", &["loose"]);
}

/// A row that has no dot has one, and one with a dot goes on without.
pub fn space_takes_the_dot_and_u_brings_it_back() {
    let (fixture, tree) = three_files(true);
    let mut lapce = listed(fixture);
    write(&tree.join("b.txt"), "new\nand more\n");
    wait_for_dots(&mut lapce, "written to", &["agent"]);
    lapce.press_key(" ", &[]);
    wait_for_box(&mut lapce, "set", true);
    wait_for_dots(&mut lapce, "by Space", &[]);
    lapce.press_key(" ", &[]);
    wait_for_box(&mut lapce, "taken off", false);
    lapce.press_key("u", &[]);
    wait_for_box(&mut lapce, "back", true);
    wait_for_dots(&mut lapce, "still none", &[]);
    lapce.press_key("u", &[]);
    wait_for_box(&mut lapce, "as at first", false);
    wait_for_dots(&mut lapce, "it too", &["agent"]);
    // Space twice at once, and Space and u.
    for is_u in [false, true] {
        let row = row_of(&lapce, "agent");
        lapce.with_app(move |app| {
            let tab = app.active_window_tab().unwrap();
            tab.turn_box(&row);
            match is_u {
                true => assert!(tab.turn_box_back().is_some()),
                false => tab.turn_box(&row),
            }
        });
        pass_time(&mut lapce, 1000);
        wait_for_box(&mut lapce, "as if nothing was pressed", false);
        wait_for_dots(&mut lapce, "and the dot", &["agent"]);
    }
}

const HAS_CHANGED: &str =
    "Label value=\"It has changed. Press Space again to mark it as reviewed.\"";

pub fn space_marks_no_lines_that_nobody_has_seen() {
    a_line_comes_before_space(false);
}

pub fn space_marks_no_lines_that_an_open_review_alone_has() {
    a_line_comes_before_space(true);
}

fn a_line_comes_before_space(is_open: bool) {
    let (fixture, tree) = three_files(true);
    let mut lapce = listed(fixture);
    if is_open {
        open_agent(&mut lapce, 2, 3);
        go_to_tab(&mut lapce, 0);
        go_to(&mut lapce, "agent");
    }
    // As it stays till the list hears of it.
    let row = row_of(&lapce, "agent");
    let then = row.git.as_ref().unwrap().content.clone().unwrap().lines;
    write(&tree.join("b.txt"), "new\nnobody has seen this\n");
    if is_open {
        lapce.wait_until_app("in its Review", move |lapce| {
            let then = then.clone();
            lapce.with_app(move |app| {
                let window = app.windows.get_untracked();
                let window = window.values().next().unwrap().clone();
                let (_, tab) = window.window_tabs.get_untracked()[1].clone();
                let files = tab.common.marking.files.get_untracked();
                let now = files.unwrap().content().map(|(now, _)| now.lines);
                now.is_some_and(|now| now != then)
            })
        });
    }
    lapce.with_app(move |app| {
        app.active_window_tab().unwrap().turn_box(&row);
    });
    lapce.wait_for("it says so", |o| has_node(o, HAS_CHANGED));
    wait_for_words(&mut lapce, "agent", "4 added");
    wait_for_box(&mut lapce, "nothing is kept", false);
    wait_for_dots(&mut lapce, "nor looked at", &["agent"]);
    lapce.press_key(" ", &[]);
    wait_for_box(&mut lapce, "again", true);
    wait_for_dots(&mut lapce, "seen now", &[]);
    assert!(!has_node(&lapce.snapshot(), HAS_CHANGED));
    if is_open {
        go_to_tab(&mut lapce, 1);
    } else {
        open_agent(&mut lapce, 2, 3);
    }
    wait_for_files(&mut lapce, "all", &["a.txt", "b.txt", "c.txt"]);
}

/// One is just back from the tab, and the row still says what was there before.
pub fn space_marks_what_was_read_in_the_tab() {
    let (fixture, tree) = three_files(true);
    let mut lapce = listed(fixture);
    let row = row_of(&lapce, "agent");
    open_agent(&mut lapce, 2, 3);
    write(&tree.join("b.txt"), "new\nread in the tab\n");
    wait_for_lines_in_review(&mut lapce, 4);
    lapce.settle();
    go_to_tab(&mut lapce, 0);
    lapce.with_app(move |app| {
        app.active_window_tab().unwrap().turn_box(&row);
    });
    wait_for_box(&mut lapce, "what one has read", true);
    assert!(!has_node(&lapce.snapshot(), HAS_CHANGED));
}

/// A person sets a mark in the Review after Space, and another box is below.
pub fn u_leaves_a_box_whose_marks_were_changed_since() {
    let (fixture, _) = three_files(true);
    let folder = fixture.workspace().to_path_buf();
    let profile = fixture.profile().to_path_buf();
    git_in(&folder, &["branch", "other", "main"]);
    commit_on(&folder, &profile, "other", "o.txt", "other");
    let mut lapce = listed(fixture);
    go_to(&mut lapce, "other");
    lapce.press_key(" ", &[]);
    let has_other = |o: &str| {
        let rows = rows(o);
        rows.iter()
            .any(|row| row.contains("other:") && row.contains(REVIEWED))
    };
    lapce.wait_for("the other one", has_other);
    go_to(&mut lapce, "agent");
    lapce.press_key(" ", &[]);
    wait_for_box(&mut lapce, "set", true);
    open_agent(&mut lapce, 2, 3);
    wait_for_files(&mut lapce, "all", &["a.txt", "b.txt", "c.txt"]);
    act(&lapce, &["a.txt"], Whole::TakeOff);
    wait_for_files(&mut lapce, "one less", &["b.txt", "c.txt"]);
    go_to_tab(&mut lapce, 0);
    go_to(&mut lapce, "agent");
    for _ in 0..2 {
        lapce.press_key("u", &[]);
        pass_time(&mut lapce, 500);
        lapce.settle();
        assert!(has_other(&lapce.snapshot()));
        assert_eq!(at(&mut lapce).as_deref(), Some("agent"));
    }
    go_to_tab(&mut lapce, 1);
    wait_for_files(&mut lapce, "as they were", &["b.txt", "c.txt"]);
}

/// With so many files the marks take a while, and another box is below.
pub fn u_ends_a_space_whose_marks_are_still_made() {
    let (fixture, tree) = three_files(true);
    let folder = fixture.workspace().to_path_buf();
    let profile = fixture.profile().to_path_buf();
    for n in 0..150 {
        write(&tree.join(format!("f{n:03}.txt")), &format!("text {n}\n"));
    }
    git_in(&folder, &["branch", "other", "main"]);
    commit_on(&folder, &profile, "other", "o.txt", "other");
    let mut lapce = listed(fixture);
    go_to(&mut lapce, "other");
    lapce.press_key(" ", &[]);
    let has_other = |o: &str| {
        let rows = rows(o);
        rows.iter()
            .any(|row| row.contains("other:") && row.contains(REVIEWED))
    };
    lapce.wait_for("the other one", has_other);
    open_agent(&mut lapce, 2, 153);
    go_to_tab(&mut lapce, 0);
    go_to(&mut lapce, "agent");
    let press = |lapce: &Lapce, keys: &'static str| {
        let row = row_of(lapce, "agent");
        lapce.with_app(move |app| {
            let tab = app.active_window_tab().unwrap();
            for key in keys.chars() {
                match key {
                    'u' => assert!(tab.turn_box_back().is_some()),
                    _ => tab.turn_box(&row),
                }
            }
        });
    };
    // The third Space comes while the marks of the first are still made, and does nothing.
    for keys in [" u", "  ", "   "] {
        press(&lapce, keys);
        pass_time(&mut lapce, 1000);
        wait_for_box(&mut lapce, "as if nothing was pressed", false);
        assert!(has_other(&lapce.snapshot()), "the one below stays");
        go_to_tab(&mut lapce, 1);
        wait_for_files(&mut lapce, "nor any mark", &[]);
        go_to_tab(&mut lapce, 0);
        go_to(&mut lapce, "agent");
    }
    lapce.press_key(" ", &[]);
    wait_for_box(&mut lapce, "and it can be set", true);
    let has_all = |lapce: &Lapce| reviewed_in_the_second_tab(lapce) == 153;
    lapce.wait_until_app("all marks", has_all);
    lapce.settle();
    for keys in [" u", "  "] {
        press(&lapce, keys);
        pass_time(&mut lapce, 1000);
        wait_for_box(&mut lapce, "it is not taken off", true);
        lapce.wait_until_app("nor a mark", has_all);
    }
}

/// The same lines are committed there, which gives it another name.
pub fn a_worktree_on_no_branch_keeps_its_signs() {
    let fixture = Fixture::new().file("a.txt", "one\n").git("main", &[]);
    let folder = fixture.workspace().to_path_buf();
    let tree = beside(&fixture, "agent");
    let path = tree.to_str().unwrap();
    git_in(
        &folder,
        &["worktree", "add", "-q", "--detach", path, "main"],
    );
    commit(&tree, "a.txt", "two", 60);
    write(&tree.join("b.txt"), "new\n");
    let mut lapce = listed(fixture);
    lapce.press_key(" ", &[]);
    let has_box = |o: &str| rows(o).iter().any(|row| row.contains(REVIEWED));
    lapce.wait_for("set", has_box);
    git_in(&tree, &["add", "-A"]);
    git_in(&tree, &["commit", "-q", "-m", "the same lines"]);
    lapce.wait_for("the commit", |o| {
        rows(o).iter().any(|row| row.contains("the same lines"))
    });
    lapce.settle();
    let o = lapce.snapshot();
    assert!(has_box(&o) && dots(&o).is_empty(), "{o}");
    open_agent_in(&mut lapce, "*agent", 2, 2);
    wait_for_files(&mut lapce, "its marks", &["a.txt", "b.txt"]);
    go_to_tab(&mut lapce, 0);
    write(&tree.join("b.txt"), "new\nand more\n");
    wait_for_dots(&mut lapce, "it goes on", &["agent"]);
    assert!(!has_box(&lapce.snapshot()));
}

/// Without an address, as it would open in the browser.
pub fn a_look_at_the_page_of_a_pull_request_takes_its_dot() {
    let (fixture, _) = of_each_state();
    let folder = fixture.workspace().to_path_buf();
    let profile = fixture.profile().to_path_buf();
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    lapce.wait_for("all", |o| rows(o).len() == OF_ALL.len());
    wait_for_contents(&mut lapce);
    commit_on(&folder, &profile, "review-panel", "a.txt", "more");
    lapce.wait_for("a dot", |o| dots(o).len() == 1);
    lapce.settle();
    let mut row = row_of(&lapce, "review-panel");
    row.pull_request.as_mut().unwrap().of.url.clear();
    lapce.with_app(move |app| {
        app.active_window_tab().unwrap().view_on_github(&row);
    });
    wait_for_dots(&mut lapce, "seen there", &[]);
}

/// As the list has it now.
fn row_of(lapce: &Lapce, short: &'static str) -> WorkRow {
    lapce.with_app(move |app| {
        let tab = app.active_window_tab().unwrap();
        let rows = tab.all_work.rows.get_untracked();
        let is_it = |row: &WorkRow| {
            let git = row.git.as_ref();
            git.is_some_and(|git| git.short == short)
        };
        rows.into_iter().find(is_it).unwrap()
    })
}

/// The Review of another branch with the same lines is open.
pub fn space_marks_nothing_of_other_work() {
    let (fixture, _) = three_files(true);
    // With the same lines in commits of its own.
    let folder = beside(&fixture, "other");
    let path = folder.to_str().unwrap();
    let add = ["worktree", "add", "-q", "-b", "other", path, "main"];
    git_in(fixture.workspace(), &add);
    commit_three_files(&folder, 50);
    let mut lapce = listed(fixture);
    let lines = |of| row_of(&lapce, of).git.unwrap().content.unwrap().lines;
    assert_eq!(lines("other"), lines("agent"));
    open_agent(&mut lapce, 2, 3);
    go_to_tab(&mut lapce, 0);
    go_to(&mut lapce, "other");
    lapce.press_key(" ", &[]);
    lapce.wait_for("its box", |o| {
        let rows = rows(o);
        rows.iter()
            .any(|row| row.contains("other:") && row.contains(REVIEWED))
    });
    wait_for_box(&mut lapce, "not that one", false);
    go_to_tab(&mut lapce, 1);
    wait_for_files(&mut lapce, "nor its files", &[]);
}

/// GitHub alone knows that it is merged, and git still counts its lines.
pub fn space_does_nothing_in_a_merged_row_with_lines() {
    let (fixture, _) = of_each_state();
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    lapce.wait_for("all", |o| rows(o).len() == OF_ALL.len());
    wait_for_contents(&mut lapce);
    let both = lapce.with_app(|app| {
        let tab = app.active_window_tab().unwrap();
        let rows = tab.all_work.rows.get_untracked();
        let has_lines = |row: &WorkRow| {
            let git = row.git.as_ref();
            row.is_done() && git.is_some_and(|git| git.content.is_some())
        };
        let merged = rows.iter().find(|row| has_lines(row)).cloned();
        // One of another person that was closed, and is not here.
        let closed = rows.into_iter().find_map(|mut row| {
            let pull_request = row.pull_request.as_mut()?;
            pull_request.of.state = PullRequestState::Closed;
            row.git.is_none().then_some(row)
        });
        [merged, closed].map(|row| row.expect("one of each"))
    });
    lapce.with_app(move |app| {
        let tab = app.active_window_tab().unwrap();
        for row in both {
            assert!(row.is_done());
            tab.turn_box(&row);
        }
        assert!(tab.turn_box_back().is_none());
        assert!(tab.all_work.note.get_untracked().is_none());
    });
}
