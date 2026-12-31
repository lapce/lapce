//! The dot of work that has changed since one looked at it, and the box of work that is reviewed.

use std::{
    cell::Cell,
    path::{Path, PathBuf},
};

use floem::reactive::{Effect, SignalGet, SignalUpdate, SignalWith};
use lapce_app::{
    app::AppCommand,
    command::LapceWorkbenchCommand,
    db::LapceDb,
    panel::kind::PanelKind,
    review::{
        kept_work::{AllKeptWork, Content, FilesThen},
        mark::Reviewed,
        reviewed::Whole,
    },
};
use lapce_rpc::{
    proxy::ProxyResponse,
    source_control::{ReviewBase, WorkFiles, WorkId, WorkName},
};

use crate::{
    branches_panel::{
        at, beside, commit, folders, give_keys_to_the_panel, open_panel,
        work_of_each_kind,
    },
    driver::{Fixture, Lapce, bounds, find_node, has_node, subtree},
    github::{OF_ALL, of_each_state},
    review_panel::{rows, set_panel_width, start},
    tests::{git_in, move_pointer, pass_time, read_first_tab, restart},
};

/// That of a branch that has several files.
const TICKED: &str = ", reviewed, ";
thread_local! {
    static DONE: Cell<bool> = const { Cell::new(false) };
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
            wait_for_words(&mut lapce, "loose", &words);
            let what = format!("review {shows_review}, window {by_window}");
            wait_for_dots(&mut lapce, &what, &[]);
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
    for (file, title) in [("a.txt", "two"), ("b.txt", "new"), ("c.txt", "newer")] {
        commit(&tree, file, title, 60);
    }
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
    // Its lines can be told before its worktree, and a click would ask to make one then.
    lapce.wait_until_app("its worktree", |lapce| {
        lapce.with_app(|app| {
            let rows = app.active_window_tab().unwrap().all_work.rows;
            let rows = rows.get_untracked();
            let mut works = rows.iter().filter_map(|row| row.git.as_ref());
            works.any(|work| work.short == "agent" && work.worktree.is_some())
        })
    });
    lapce.click_node("ListBoxOption \"agent\"");
    lapce.wait_until_app("its tab", move |lapce| {
        let all = folders(lapce);
        all[0].len() == tabs && all[0].iter().any(|of| of == "*tree")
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
    // Of the commit that has gone no text can be had, and nothing is guessed.
    wait_for_files(&mut lapce, "nothing to go by", &[]);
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
        let all = AllKeptWork::new(LapceDb::global().comments_folder());
        let theirs = all.open_repository(machine, work.repository.clone());
        let id = WorkId::Branch("refs/heads/agent".to_string());
        let send = tab.scope.create_sender(move |files: WorkFiles| {
            let content = Content::from(&files.content);
            let files = FilesThen::from_work(files);
            let theirs = theirs.clone();
            theirs.all().patch(Some(Vec::new()));
            theirs.review(&work.name, Some(content), Some(files));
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
        let name = WorkName::Branch("refs/heads/other".to_string());
        kept.review(&name, None, None);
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
    let [time, ..] = within(&o, keys, "Label value=\"1m\"").unwrap();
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
