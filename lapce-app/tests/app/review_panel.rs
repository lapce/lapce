//! The panel that lists what a branch changes.

use std::{path::Path, time::Duration};

use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
use lapce_app::{
    command::{InternalCommand, LapceWorkbenchCommand},
    doc::DocContent,
    editor::diff::DiffEditorData,
    panel::{kind::PanelKind, position::PanelPosition},
    review::Step,
    window_tab::Focus,
};
use lapce_core::{buffer::rope_text::RopeText, language::LapceLanguage};
use lapce_rpc::source_control::{HEAD, INDEX, ReviewBase};

use crate::{
    driver::{
        Fixture, Lapce, bounds, count_nodes, find_node, has_node, node_id, nodes,
        subtree,
    },
    tests::{
        git_in, move_pointer, read_first_tab, resized_window_layout, restart,
        turn_wheel, with_first_tab,
    },
};

pub fn start(fixture: Fixture) -> Lapce {
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, 1200, 900);
    lapce.settle();
    lapce
}

const NEXT: LapceWorkbenchCommand = LapceWorkbenchCommand::ReviewNextFile;
const PREVIOUS: LapceWorkbenchCommand = LapceWorkbenchCommand::ReviewPreviousFile;

fn send(lapce: &mut Lapce, command: &LapceWorkbenchCommand) {
    let command = command.clone();
    read_first_tab(lapce, |tab| tab.run_workbench_command(command, None));
    lapce.settle();
}

/// The branch `work` with one commit on it since `main`.
pub fn a_branch() -> Fixture {
    let fixture = Fixture::new()
        .file("kept.txt", "kept\n")
        .file("bc.txt", "kept too\n")
        .file("src/a.rs", "one\ntwo\nthree\n")
        .file("src/old.rs", "a long enough text\nto be known again\n")
        .git("main", &[]);
    let folder = fixture.workspace().to_path_buf();
    git_in(&folder, &["checkout", "-q", "-b", "work"]);
    std::fs::write(folder.join("src/a.rs"), "one\n2\nthree\n").unwrap();
    git_in(&folder, &["commit", "-q", "-a", "-m", "work"]);
    fixture
}

fn git(lapce: &Lapce, args: &[&str]) -> String {
    git_in(lapce.fixture.workspace(), args)
}

fn write(lapce: &Lapce, path: &str, text: &str) {
    let path = lapce.fixture.workspace().join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A path of the outline with slashes, on Windows too.
fn slashed(text: &str) -> String {
    text.replace("\\\\", "/")
}

/// The rows by name and by what is said of them, with "*" for the one that is marked.
pub fn rows(outline: &str) -> Vec<String> {
    let of = |node: &str| {
        let rest = node.strip_prefix("ListBoxOption \"")?;
        let (name, rest) = rest.split_once('"')?;
        let (description, rest) =
            rest.strip_prefix(" description=\"")?.split_once('"')?;
        let mark = if rest.contains(" selected ") { "*" } else { "" };
        Some(format!("{mark}{name}: {}", slashed(description)))
    };
    nodes(outline).filter_map(of).collect()
}

#[track_caller]
fn wait_for_rows(lapce: &mut Lapce, what: &str, expected: &[&str]) {
    let is_so = |o: &str| rows(o) == expected;
    lapce.wait_for(&format!("{what}: {expected:?}"), is_so);
}

pub fn open_panel(lapce: &mut Lapce) {
    lapce.click_panel_switcher("Review");
    lapce.wait_for("the panel", |o| has_node(o, "Button \"Base\""));
}

fn choose(lapce: &mut Lapce, base: &str) {
    lapce.click_node("Button \"Base\"");
    lapce.settle();
    lapce.type_keys(base);
    lapce.settle();
    lapce.press_key("Enter", &[]);
    lapce.settle();
}

fn base_in_head(outline: &str) -> &str {
    let button = find_node(outline, "Button \"Base\" value=").unwrap();
    button
        .split("value=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
}

/// The path from the workspace of the file whose diff is the active tab.
fn active(lapce: &Lapce) -> Option<String> {
    let folder = lapce.fixture.workspace().to_path_buf();
    read_first_tab(lapce, move |tab| {
        let path = tab.main_split.active_diff()?.right.doc().content;
        let path = path.get_untracked().path()?.clone();
        let path = path.strip_prefix(folder).unwrap().to_path_buf();
        Some(path.to_str().unwrap().replace('\\', "/"))
    })
}

pub fn wait_for_active(lapce: &mut Lapce, path: &str) {
    lapce.wait_until_app(path, |lapce| active(lapce).as_deref() == Some(path));
    lapce.settle();
}

pub fn the_panel_lists_what_a_branch_changes() {
    let mut lapce = start(a_branch());
    open_panel(&mut lapce);
    let committed = "a.rs: modified, src, 1 added, 1 removed";
    wait_for_rows(&mut lapce, "what is committed", &[committed]);
    let o = lapce.snapshot();
    let commit = git(&lapce, &["rev-parse", "main"]);
    for words in ["1 file".to_string(), format!("since {}", &commit[..7])] {
        assert!(
            has_node(&o, &format!("Label value=\"{words}\"")),
            "{words}: {o}"
        );
    }
    assert_eq!(base_in_head(&o), "main");

    write(&lapce, "src/a.rs", "one\n2\nthree\nfour\n");
    write(&lapce, "new.txt", "new\n");
    let saved = "a.rs: modified, src, 2 added, 1 removed";
    let new = "new.txt: added, 1 added, 0 removed";
    wait_for_rows(&mut lapce, "a save and a new file", &[saved, new]);
    git(&lapce, &["add", "--all"]);
    git(&lapce, &["commit", "-q", "-m", "next"]);
    lapce.settle();
    wait_for_rows(&mut lapce, "after a commit", &[saved, new]);

    let folder = lapce.fixture.workspace().to_path_buf();
    std::fs::remove_file(folder.join("kept.txt")).unwrap();
    std::fs::rename(folder.join("src/old.rs"), folder.join("src/new.rs")).unwrap();
    let deleted = "kept.txt: deleted, 0 added, 1 removed";
    let renamed = "new.rs: renamed from src/old.rs, src, 0 added, 0 removed";
    wait_for_rows(
        &mut lapce,
        "a delete and a rename",
        &[saved, renamed, deleted, new],
    );
    set_panel_width(&mut lapce, 600.0);
    let row = Row::from_outline(&lapce.snapshot(), "new.rs");
    let old = row.labels.first().map(|(text, ..)| text.as_str());
    assert_eq!(old, Some("old.rs"), "without the folder, which is the same");
}

pub fn a_base_is_chosen_and_there_again_after_a_restart() {
    let fixture = a_branch();
    let folder = fixture.workspace().to_path_buf();
    git_in(&folder, &["branch", "side", "main"]);
    git_in(&folder, &["tag", "v1", "main"]);
    git_in(&folder, &["update-ref", "refs/remotes/origin/far", "main"]);
    let head = ["refs/remotes/origin/HEAD", "refs/remotes/origin/far"];
    git_in(&folder, &["symbolic-ref", head[0], head[1]]);
    let mut lapce = start(fixture);
    write(&lapce, "new.txt", "new\n");
    open_panel(&mut lapce);
    let committed = "a.rs: modified, src, 1 added, 1 removed";
    let new = "new.txt: added, 1 added, 0 removed";
    wait_for_rows(&mut lapce, "Automatic", &[committed, new]);
    assert_eq!(base_in_head(&lapce.snapshot()), "main");

    lapce.click_node("Button \"Base\"");
    // A remote's HEAD is not among them.
    let names = |o: &str| -> Vec<String> {
        let rows = nodes(o).skip_while(|node| !node.contains("\"Automatic\""));
        rows.filter_map(|node| node.strip_prefix("ListBoxOption \""))
            .map(|node| node.split('"').next().unwrap().to_string())
            .collect()
    };
    let bases = [
        "Automatic",
        "Uncommitted changes",
        "main",
        "side",
        "work",
        "origin/far",
        "v1",
    ];
    lapce.wait_for("the picker", |o| names(o) == bases);
    let outline = lapce.snapshot();
    let automatic = subtree(&outline, "ListBoxOption \"Automatic\"").unwrap();
    let is_main = |node: &&str| node.starts_with("Label value=\"main\"");
    assert!(automatic.iter().any(is_main), "{automatic:?}");
    lapce.press_key("Escape", &[]);
    lapce.settle();

    for (base, rows) in [
        ("Uncommitted changes", &[new][..]),
        ("v1", &[committed, new]),
        ("origin/far", &[committed, new]),
        ("side", &[committed, new]),
    ] {
        choose(&mut lapce, base);
        wait_for_rows(&mut lapce, base, rows);
        assert_eq!(base_in_head(&lapce.snapshot()), base);
    }
    lapce.click_node("Button \"Base\"");
    lapce.wait_for("the choice of now is the selected one", |o| {
        nodes(o).any(|node| {
            node.starts_with("ListBoxOption \"side\"") && node.contains(" selected ")
        })
    });
    lapce.press_key("Escape", &[]);

    let mut lapce = restart(lapce);
    wait_for_rows(&mut lapce, "after a restart", &[committed, new]);
    assert_eq!(base_in_head(&lapce.snapshot()), "side");

    git(&lapce, &["branch", "-q", "-D", "side"]);
    lapce.wait_for("the base is gone", |o| {
        o.contains("There is no branch or tag") && o.contains("side")
    });
    assert_eq!(rows(&lapce.snapshot()), Vec::<String>::new());
    choose(&mut lapce, "Automatic");
    wait_for_rows(&mut lapce, "another one", &[committed, new]);
}

pub fn a_branch_with_the_name_of_a_tag_can_be_chosen() {
    let fixture = a_branch();
    let folder = fixture.workspace().to_path_buf();
    git_in(&folder, &["branch", "same", "main"]);
    git_in(&folder, &["tag", "same", "work"]);
    let mut lapce = start(fixture);
    // Choosing shows the panel.
    let pick = |lapce: &mut Lapce, keys: &[&str]| {
        lapce.run_command("Review: Choose Base");
        lapce.type_keys("same");
        lapce.wait_for("the two", |o| count_nodes(o, "ListBoxOption \"same\"") == 2);
        lapce.settle();
        keys.iter().for_each(|key| lapce.press_key(key, &[]));
        lapce.settle();
    };
    pick(&mut lapce, &["Enter"]);
    let committed = "a.rs: modified, src, 1 added, 1 removed";
    wait_for_rows(&mut lapce, "the branch", &[committed]);
    assert_eq!(base_in_head(&lapce.snapshot()), "same");
    pick(&mut lapce, &["ArrowDown", "Enter"]);
    lapce.wait_for("the tag", |o| {
        has_node(o, "Label value=\"No changes since same.\"")
    });
    let choice = read_first_tab(&lapce, |tab| tab.review.choice_untracked());
    assert_eq!(choice, ReviewBase::Named("refs/tags/same".to_string()));
}

pub fn a_click_on_a_row_opens_its_diff_and_marks_the_row() {
    let mut lapce = start(a_branch());
    write(&lapce, "new.txt", "new\n");
    write(&lapce, "own/text", "text\n");
    git_in(&lapce.fixture.workspace().join("own"), &["init", "-q"]);
    open_panel(&mut lapce);
    let new = "new.txt: added, 1 added, 0 removed";
    let own = "own: a repository of its own";
    let committed = "a.rs: modified, src, 1 added, 1 removed";
    wait_for_rows(
        &mut lapce,
        "with a repository inside",
        &[committed, new, own],
    );
    lapce.click_node("ListBoxOption \"a.rs\"");
    wait_for_active(&mut lapce, "src/a.rs");
    let marked = format!("*{committed}");
    wait_for_rows(&mut lapce, "a mark", &[&marked, new, own]);
    let old = read_first_tab(&lapce, |tab| {
        text_of(&tab.main_split.active_diff().unwrap(), 0)
    });
    assert_eq!(old, "one\ntwo\nthree\n");
    lapce.click_node("ListBoxOption \"own\"");
    lapce.settle();
    assert_eq!(
        active(&lapce).as_deref(),
        Some("src/a.rs"),
        "it does not open"
    );

    // One since the last commit is no diff of this review.
    open_since_head(&mut lapce, "src/a.rs");
    wait_for_rows(&mut lapce, "no mark", &[committed, new, own]);
}

fn text_of(diff: &DiffEditorData, side: usize) -> String {
    let side = [&diff.left, &diff.right][side];
    side.doc().buffer.with_untracked(|b| b.text().to_string())
}

fn open_since_head(lapce: &mut Lapce, path: &str) {
    let path = lapce.fixture.workspace().join(path);
    read_first_tab(lapce, move |tab| {
        tab.common
            .internal_command
            .send(InternalCommand::OpenFileChanges {
                old: path.clone(),
                version: HEAD.to_string(),
                path,
                is_left_out: false,
            });
    });
    lapce.settle();
}

pub fn the_next_and_the_previous_file_open_from_the_active_one() {
    let keys = "[[keymaps]]\nkey = \"f7\"\ncommand = \"review_next_file\"\n\
        when = \"review_focus\"\n";
    let mut lapce = start(a_branch().keymaps(keys));
    for path in ["b.txt", "c.txt", "z/last.txt"] {
        write(&lapce, path, "new\n");
    }
    write(&lapce, "bb/text", "text\n");
    git_in(&lapce.fixture.workspace().join("bb"), &["init", "-q"]);
    let is_shown = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| tab.panel.is_panel_visible(&PanelKind::Review))
    };
    let focus = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| tab.common.focus.get_untracked())
    };
    let [next, previous] = [&NEXT, &PREVIOUS];
    let step = |lapce: &mut Lapce, command, path| {
        send(lapce, command);
        wait_for_active(lapce, path);
    };
    assert!(!is_shown(&lapce));
    let before = focus(&lapce);
    lapce.run_command("Review: Previous File");
    wait_for_active(&mut lapce, "c.txt");
    assert!(is_shown(&lapce));
    assert!(focus(&lapce) == before && before != Focus::Panel(PanelKind::Review));

    write(&lapce, "cc.txt", "new\n");
    let is_there = |o: &str| rows(o).iter().any(|row| row.contains("cc.txt"));
    lapce.wait_for("another answer", is_there);
    lapce.settle();
    assert_eq!(active(&lapce).as_deref(), Some("c.txt"), "one step alone");
    std::fs::remove_file(lapce.fixture.workspace().join("cc.txt")).unwrap();
    lapce.wait_for("it is gone", |o| !is_there(o));

    step(&mut lapce, next, "c.txt");
    step(&mut lapce, previous, "b.txt");
    step(&mut lapce, previous, "z/last.txt");
    step(&mut lapce, previous, "src/a.rs");
    step(&mut lapce, previous, "src/a.rs");
    step(&mut lapce, next, "z/last.txt");

    // From a file that is open by itself, in the list and not.
    let open = |lapce: &mut Lapce, path: &str| {
        let path = lapce.fixture.workspace().join(path);
        read_first_tab(lapce, move |tab| {
            let command = InternalCommand::OpenFile { path };
            tab.common.internal_command.send(command);
        });
        lapce.settle();
        assert_eq!(active(lapce), None, "no diff");
    };
    open(&mut lapce, "b.txt");
    step(&mut lapce, next, "c.txt");
    open(&mut lapce, "bc.txt");
    step(&mut lapce, previous, "b.txt");
    open(&mut lapce, "bc.txt");
    step(&mut lapce, next, "c.txt");

    // A file from elsewhere has no place in the list.
    let outside = tempfile::tempdir().unwrap();
    let elsewhere = outside.path().join("m.txt");
    std::fs::write(&elsewhere, "not of the workspace\n").unwrap();
    for (command, path) in [(next, "src/a.rs"), (previous, "c.txt")] {
        open(&mut lapce, elsewhere.to_str().unwrap());
        step(&mut lapce, command, path);
    }
    step(&mut lapce, previous, "b.txt");
    step(&mut lapce, previous, "z/last.txt");
    step(&mut lapce, previous, "src/a.rs");

    git(&lapce, &["checkout", "-q", "main", "--", "src/a.rs"]);
    lapce.wait_for("it is gone from the list", |o| {
        let rows = rows(o);
        rows.len() == 4 && rows.iter().all(|row| !row.contains("a.rs"))
    });
    step(&mut lapce, next, "z/last.txt");
    step(&mut lapce, next, "b.txt");

    // A key for the panel is one there alone.
    lapce.press_key("F7", &[]);
    lapce.settle();
    assert_eq!(active(&lapce).as_deref(), Some("b.txt"));
    lapce.click_node("ListBoxOption \"bb\"");
    lapce.settle();
    lapce.press_key("F7", &[]);
    wait_for_active(&mut lapce, "c.txt");
}

pub fn the_steps_go_through_files_beside_the_workspace() {
    let paths = ["top.txt", "in/a.txt", "in/b.txt", "z/c.txt"];
    let fixture = Fixture::new()
        .file("in/kept.txt", "kept\n")
        .git("work", &[]);
    let fixture = paths.iter().fold(fixture, |f, path| f.file(path, "new\n"));
    let mut lapce = start(fixture.opens("in"));
    let mut steps = |command| {
        let mut seen = Vec::new();
        for _ in 0..paths.len() {
            send(&mut lapce, command);
            lapce.wait_until_app("a diff", |lapce| {
                read_first_tab(lapce, |tab| tab.main_split.active_diff().is_some())
            });
            lapce.settle();
            seen.push(read_first_tab(&lapce, |tab| {
                let content = tab.main_split.active_diff().unwrap().right.doc();
                let path = content.content.get_untracked().path().unwrap().clone();
                path.file_name().unwrap().to_str().unwrap().to_string()
            }));
        }
        seen
    };
    let next = ["a.txt", "b.txt", "c.txt", "top.txt"];
    assert_eq!(steps(&NEXT), next);
    let previous = ["c.txt", "b.txt", "a.txt", "a.txt"];
    assert_eq!(steps(&PREVIOUS), previous);
}

pub fn a_step_ends_where_there_is_no_list() {
    let mut lapce = start(Fixture::new().file("a.txt", "a\n"));
    lapce.run_command("Review: Next File");
    lapce.wait_for("why", |o| o.contains("in no git repository"));
    git(&lapce, &["init", "-q", "--initial-branch", "work"]);
    let new = "a.txt: added, 1 added, 0 removed";
    wait_for_rows(&mut lapce, "there is one now", &[new]);
    lapce.settle();
    assert_eq!(active(&lapce), None);
}

pub fn open_diffs_go_along_when_the_commit_moves() {
    let long = |changed: &[(usize, &str)]| -> String {
        let line = |n| match changed.iter().find(|(line, _)| *line == n) {
            Some((_, text)) => format!("{text}\n"),
            None => format!("line {n}\n"),
        };
        (0..300).map(line).collect()
    };
    let fixture = Fixture::new().file("a.txt", &long(&[])).git("main", &[]);
    let folder = fixture.workspace().to_path_buf();
    git_in(&folder, &["checkout", "-q", "-b", "work"]);
    let ours = long(&[(50, "fifty"), (250, "ours")]);
    std::fs::write(folder.join("a.txt"), &ours).unwrap();
    git_in(&folder, &["commit", "-q", "-a", "-m", "work"]);
    let mut lapce = start(fixture);
    open_since_head(&mut lapce, "a.txt");
    // So that the next one gets a tab of its own.
    read_first_tab(&lapce, |tab| {
        tab.main_split.active_diff().unwrap().confirmed.set(true);
    });
    open_panel(&mut lapce);
    lapce.wait_for("the file", |o| rows(o).len() == 1);
    lapce.click_node("ListBoxOption \"a.txt\"");
    let diffs = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let diffs = tab.main_split.diff_editors.get_untracked();
            let mut diffs: Vec<_> = diffs
                .values()
                .map(|diff| {
                    let left = diff.left.doc().content.get_untracked();
                    let DocContent::History(old) = left else {
                        panic!("no old text");
                    };
                    (old.version, text_of(diff, 0))
                })
                .collect();
            diffs.sort_by_key(|(version, _)| version != HEAD);
            diffs
        })
    };
    let before = git(&lapce, &["rev-parse", "main"]).trim().to_string();
    let first = [(HEAD.to_string(), ours.clone()), (before, long(&[]))];
    lapce.wait_until_app("two diffs", |lapce| diffs(lapce) == first);
    lapce.settle();

    let at = read_first_tab(&lapce, |tab| {
        let right = tab.main_split.active_diff().unwrap().right;
        right.window_origin().get_untracked()
    });
    turn_wheel(&lapce, at.x + 50.0, at.y + 60.0, 0.0, -400.0);
    lapce.settle();
    lapce.click_at(at.x + 30.0, at.y + 105.0);
    lapce.settle();
    let live = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let right = tab.main_split.active_diff().unwrap().right;
            let caret = right.cursor().get_untracked().offset();
            let line = right
                .doc()
                .buffer
                .with_untracked(|b| b.line_of_offset(caret));
            (line, right.viewport().get_untracked().y0)
        })
    };
    let place = live(&lapce);
    assert!(place.0 > 0 && place.1 > 0.0, "{place:?}");

    // main gets one of the two changes, so that the merge changes no file on disk. The commit is
    // made elsewhere: a checkout here writes the file, and Lapce can read it half written.
    let elsewhere = tempfile::tempdir().unwrap();
    let from = lapce.fixture.workspace().to_string_lossy().into_owned();
    let there = |args: &[&str]| git_in(elsewhere.path(), args);
    there(&["clone", "-q", "-b", "main", &from, "."]);
    std::fs::write(elsewhere.path().join("a.txt"), long(&[(50, "fifty")])).unwrap();
    there(&["commit", "-q", "-a", "-m", "main"]);
    there(&["push", "-q", "origin", "main"]);
    let after = git(&lapce, &["rev-parse", "main"]).trim().to_string();
    git(&lapce, &["merge", "-q", "main", "-m", "merge"]);
    let moved = [(HEAD.to_string(), ours), (after, long(&[(50, "fifty")]))];
    lapce.wait_until_app("the new commit's text", |lapce| diffs(lapce) == moved);
    lapce.wait_for("one line is another", |o| {
        rows(o) == ["*a.txt: modified, 1 added, 1 removed"]
    });
    lapce.settle();
    assert_eq!(live(&lapce), place, "the live side");
}

pub fn an_open_diff_follows_the_choice_and_a_restart() {
    let text = "a long enough text\nto be known again\n";
    let fixture = Fixture::new().file("first.txt", text).git("main", &[]);
    let folder = fixture.workspace().to_path_buf();
    let commit = |message: &str| {
        git_in(&folder, &["add", "--all"]);
        git_in(&folder, &["commit", "-q", "-m", message]);
        git_in(&folder, &["rev-parse", "HEAD"]).trim().to_string()
    };
    let first = git_in(&folder, &["rev-parse", "HEAD"]).trim().to_string();
    git_in(&folder, &["checkout", "-q", "-b", "work"]);
    git_in(&folder, &["mv", "first.txt", "second.rs"]);
    std::fs::write(folder.join("second.rs"), format!("{text}more\n")).unwrap();
    let second = commit("renamed");
    git_in(&folder, &["branch", "side"]);
    git_in(&folder, &["mv", "second.rs", "third.rs"]);
    commit("renamed again");

    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    // The work stands on "side".
    choose(&mut lapce, "main");
    let since_main = "third.rs: renamed from first.txt, 1 added, 0 removed";
    wait_for_rows(&mut lapce, "since main", &[since_main]);
    lapce.click_node("ListBoxOption \"third.rs\"");
    wait_for_active(&mut lapce, "third.rs");
    let old = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let diffs = tab.main_split.diff_editors.get_untracked();
            assert_eq!(diffs.len(), 1);
            let diff = diffs.values().next().unwrap();
            let old = diff.left.doc().content.get_untracked();
            let DocContent::History(old) = old else {
                panic!("no old text");
            };
            let name = old.path.file_name().unwrap().to_str().unwrap();
            (old.version, name.to_string(), text_of(diff, 0))
        })
    };
    let at_first = (first.clone(), "first.txt".to_string(), text.to_string());
    let more = format!("{text}more\n");
    let at_second = (second.clone(), "second.rs".to_string(), more);
    lapce.wait_until_app("the first", |lapce| old(lapce) == at_first);
    choose(&mut lapce, "side");
    lapce.wait_until_app("the second", |lapce| old(lapce) == at_second);
    wait_for_rows(
        &mut lapce,
        "since side",
        &["*third.rs: renamed from second.rs, 0 added, 0 removed"],
    );

    // The old text is in the language of its name then, whichever name the diff began with.
    let is_in = |lapce: &Lapce, language: LapceLanguage| {
        read_first_tab(lapce, move |tab| {
            let old = tab.main_split.active_diff().unwrap().left.doc();
            old.syntax
                .with_untracked(|syntax| syntax.language == language)
        })
    };
    let [rust, plain] = [LapceLanguage::Rust, LapceLanguage::PlainText];
    lapce.wait_until_app("second.rs in Rust", |lapce| is_in(lapce, rust));
    choose(&mut lapce, "main");
    lapce.wait_until_app("the first once more", |lapce| old(lapce) == at_first);
    lapce.wait_until_app("first.txt as plain text", |lapce| is_in(lapce, plain));
    choose(&mut lapce, "side");
    lapce.wait_until_app("the second once more", |lapce| old(lapce) == at_second);

    // The branch moves while Lapce is closed.
    let folder = lapce.fixture.workspace().to_path_buf();
    let fixture = lapce.fixture.clone();
    drop(lapce);
    git_in(&folder, &["branch", "-f", "side", "main"]);
    let mut lapce = Lapce::start(fixture);
    lapce.wait_until_app("the first again", |lapce| old(lapce) == at_first);

    // One that is as it was at the commit has one text twice.
    choose(&mut lapce, "work");
    lapce.wait_until_app("not in the list", |lapce| {
        let (_, name, text) = old(lapce);
        let new = read_first_tab(lapce, |tab| {
            text_of(
                tab.main_split
                    .diff_editors
                    .get_untracked()
                    .values()
                    .next()
                    .unwrap(),
                1,
            )
        });
        name == "third.rs" && text == new
    });
}

pub fn nothing_is_compared_while_the_panel_is_hidden() {
    let mut lapce = start(a_branch());
    let state = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let review = tab
                .review
                .review()
                .map(|answer| answer.unwrap().files.len());
            (tab.review.base(), review)
        })
    };
    assert_eq!(state(&lapce), (None, None));
    open_panel(&mut lapce);
    let committed = "a.rs: modified, src, 1 added, 1 removed";
    wait_for_rows(&mut lapce, "shown", &[committed]);
    assert_eq!(state(&lapce).0, Some(ReviewBase::Automatic));
    lapce.open_source_control();
    assert_eq!(state(&lapce), (None, Some(1)), "behind another panel");
    write(&lapce, "new.txt", "new\n");
    lapce.wait_for("Source Control has it", |o| {
        has_node(o, "ListBoxOption \"new.txt\"")
    });
    assert_eq!(state(&lapce), (None, Some(1)), "after news");
    open_panel(&mut lapce);
    let new = "new.txt: added, 1 added, 0 removed";
    wait_for_rows(&mut lapce, "shown again", &[committed, new]);
    lapce.click_panel_switcher("Review");
    lapce.settle();
    assert_eq!(state(&lapce), (None, Some(2)), "with the side closed");
}

/// The order and the active panels are those of before there was this one.
pub fn a_saved_order_of_the_panels_gets_the_review() {
    let mut lapce = start(a_branch());
    open_since_head(&mut lapce, "src/a.rs");
    lapce.click_panel_switcher("Debug");
    let fixture = lapce.fixture.clone();
    drop(lapce);
    let db = fixture.profile().join("config").join("db");
    let orders = db.join("panel_orders");
    let is_saved_order = orders.exists();
    let mut found = 0;
    let mut change = |path: &Path| {
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
        let info = json.as_object_mut().unwrap();
        info.remove("review_base").expect("the choice is saved");
        let panels = info["panel"]["panels"]["LeftTop"].as_array_mut().unwrap();
        let review = panels.iter().position(|kind| kind == "Review").unwrap();
        panels.remove(review);
        let active = &mut info["panel"]["styles"]["LeftTop"]["active"];
        *active = (active.as_u64().unwrap() - 1).into();
        std::fs::write(path, json.to_string()).unwrap();
        found += 1;
    };
    for workspace in std::fs::read_dir(db.join("workspaces")).unwrap() {
        change(&workspace.unwrap().path().join("workspace_info"));
    }
    assert!(found == 1 && !is_saved_order, "{found}, {is_saved_order}");
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    let left = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let place = PanelPosition::LeftTop;
            let kinds = tab.panel.panels.get_untracked()[&place].clone();
            let active = tab.panel.active_panel_at_position(&place, false);
            (kinds.into_iter().collect::<Vec<_>>(), active)
        })
    };
    assert_eq!(
        active(&lapce).as_deref(),
        Some("src/a.rs"),
        "its tabs are there"
    );
    use PanelKind::*;
    let expected =
        vec![FileExplorer, Plugin, SourceControl, Branches, Review, Debug];
    assert_eq!(left(&lapce), (expected, Some((Debug, true))));

    let old =
        r#"{"LeftTop": ["Debug", "SourceControl"], "LeftBottom": ["FileExplorer"]}"#;
    let fixture = lapce.fixture.clone();
    with_first_tab(&mut lapce, |tab| {
        tab.panel.show_panel(&PanelKind::SourceControl)
    });
    drop(lapce);
    std::fs::write(&orders, old).unwrap();
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    let expected = vec![Debug, SourceControl, Branches, Review, Plugin];
    assert_eq!(left(&lapce), (expected, Some((SourceControl, true))));
    open_panel(&mut lapce);
}

pub fn the_panel_says_why_there_is_no_list() {
    let mut lapce = start(Fixture::new().file("a.txt", "a\n"));
    open_panel(&mut lapce);
    let says = |lapce: &mut Lapce, text: &str| {
        let label = format!("Label value=\"{text}\"");
        lapce.wait_for(text, |o| has_node(o, &label));
        assert_eq!(rows(&lapce.snapshot()), Vec::<String>::new(), "{text}");
        has_an_icon(lapce, text, false);
        let o = lapce.snapshot();
        for other in ["Label value=\"0 files", "Label value=\"No commit in common"] {
            assert!(!has_node(&o, other), "{other} beside {text}");
        }
    };
    says(&mut lapce, "This folder is in no git repository.");
    git(&lapce, &["init", "-q", "--initial-branch", "work"]);
    let new = "a.txt: added, 1 added, 0 removed";
    wait_for_rows(&mut lapce, "a repository without a commit", &[new]);
    git(&lapce, &["add", "--all"]);
    git(&lapce, &["commit", "-q", "-m", "first"]);
    says(&mut lapce, "There are no uncommitted changes.");
    git(&lapce, &["branch", "main"]);
    says(&mut lapce, "No changes since main.");

    git(&lapce, &["checkout", "-q", "--orphan", "other"]);
    write(&lapce, "b.txt", "b\n");
    git(&lapce, &["add", "--all"]);
    git(&lapce, &["commit", "-q", "-m", "of its own"]);
    choose(&mut lapce, "main");
    let new = "b.txt: added, 1 added, 0 removed";
    wait_for_rows(&mut lapce, "a branch of its own", &[new]);
    has_an_icon(&mut lapce, "No commit in common with ", true);
    assert_whole(&mut lapce, "No commit in common with ");

    let long = "a-name-without-a-space-".repeat(5);
    git(&lapce, &["branch", &long]);
    choose(&mut lapce, &long);
    git(&lapce, &["branch", "-D", &long]);
    let gone = "There is no branch or tag ";
    lapce.wait_for(gone, |o| o.contains(gone));
    has_an_icon(&mut lapce, gone, true);
    assert_whole(&mut lapce, gone);

    choose(&mut lapce, "main");
    lapce.wait_for("the list", |o| rows(o).len() == 1);
    let index = lapce.fixture.workspace().join(".git/index");
    let whole = std::fs::read(&index).unwrap();
    std::fs::write(&index, "broken").unwrap();
    let failed = "git can't compare.";
    lapce.wait_for(failed, |o| {
        has_node(o, &format!("Label value=\"{failed}\""))
    });
    lapce.settle();
    has_an_icon(&mut lapce, failed, true);
    let o = lapce.snapshot();
    let mut after = nodes(&o).skip_while(|node| !node.contains(failed));
    let [text, why] = [after.next().unwrap(), after.next().unwrap()];
    assert!(
        why.starts_with("Label value=\"") && !why.contains("=\"\""),
        "{why}"
    );
    assert_eq!(
        bounds(text).unwrap().0,
        bounds(why).unwrap().0,
        "{text}, {why}"
    );
    // The last list stays under it.
    let (_, y, _, height) = bounds(why).unwrap();
    assert_eq!(rows(&o), [new], "{o}");
    let row = lapce.node_bounds("ListBoxOption \"b.txt\"");
    assert!(row.1 >= y + height, "{o}");
    write(&lapce, "b.txt", "b\nc\n");
    std::fs::write(&index, whole).unwrap();
    let new = "b.txt: added, 2 added, 0 removed";
    wait_for_rows(&mut lapce, "git reads it again", &[new]);
    assert!(!lapce.snapshot().contains(failed));

    // What it said of one base is not said of another.
    std::fs::write(&index, "broken").unwrap();
    lapce.wait_for(failed, |o| o.contains(failed));
    lapce.settle();
    read_first_tab(&lapce, |tab| {
        let review = &tab.review;
        assert!(review.failed().get_untracked().is_some());
        review.choose(ReviewBase::Automatic);
        assert_eq!(review.failed().get_untracked(), None);
    });
}

/// Holds whether the icon of a warning or an error stands before the text that begins with `text`,
/// beside it.
#[track_caller]
fn has_an_icon(lapce: &mut Lapce, text: &str, expected: bool) {
    let label = format!("Label value=\"{text}");
    let o = lapce.snapshot();
    let all: Vec<_> = nodes(&o).collect();
    let at = all
        .iter()
        .position(|node| node.starts_with(&label))
        .unwrap();
    let (x, y, ..) = bounds(all[at]).unwrap();
    let is_beside = |node: &str| {
        let (icon_x, icon_y, width, height) = bounds(node).unwrap();
        icon_x + width < x && icon_y + height > y && icon_y - y < height
    };
    let before = all[at - 1];
    let has = before.starts_with("Image ") && is_beside(before);
    assert_eq!(has, expected, "{text}: {before}");
}

/// Holds that the text that begins with `text` takes more than one line and stays in the panel.
#[track_caller]
fn assert_whole(lapce: &mut Lapce, text: &str) {
    // Where the list is shown the button for the tree is beside that of the base.
    let o = lapce.snapshot();
    let last = ["Button \"Show as Tree\"", "Button \"Base\""];
    let last = last.iter().find_map(|name| find_node(&o, name));
    let (last, _, last_width, _) = bounds(last.unwrap()).unwrap();
    let (x, _, width, height) = lapce.node_bounds(&format!("Label value=\"{text}"));
    assert!(x + width <= last + last_width, "{text}: {x} {width}");
    assert!(height > 30.0, "{text}: {height}");
}

pub fn only_the_rows_in_view_are_made() {
    let fixture = (0..10_000).fold(a_branch(), |fixture, n| {
        fixture.file(&format!("many/{n:05}.txt"), "new\n")
    });
    // Source Control makes a row for each that is not committed.
    git_in(fixture.workspace(), &["add", "--all"]);
    git_in(fixture.workspace(), &["commit", "-q", "-m", "many"]);
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    let summary = "10001 files\"";
    lapce.wait_for("all of them", |o| o.contains(summary));
    lapce.settle();
    let ids = |outline: &str| -> Vec<(String, u64)> {
        let rows = nodes(outline).filter(|n| n.starts_with("ListBoxOption \""));
        let name = |row: &str| row.split('"').nth(1).unwrap().to_string();
        rows.map(|row| (name(row), node_id(row).unwrap())).collect()
    };
    let before = ids(&lapce.snapshot());
    assert!((20..60).contains(&before.len()), "{}", before.len());

    write(&lapce, "many/00003.txt", "new\nlines\n");
    lapce.wait_for("a new count", |o| {
        rows(o)[3] == "00003.txt: added, many, 2 added, 0 removed"
    });
    lapce.settle();
    let after = ids(&lapce.snapshot());
    assert_eq!(before.len(), after.len());
    let new: Vec<_> = after.iter().filter(|row| !before.contains(row)).collect();
    assert!(new.len() == 1 && new[0].0 == "00003.txt", "{new:?}");

    // The row of the active file is in view.
    let path = lapce.fixture.workspace().join("many/07000.txt");
    let commit = git(&lapce, &["rev-parse", "main"]).trim().to_string();
    read_first_tab(&lapce, move |tab| {
        tab.common
            .internal_command
            .send(InternalCommand::OpenFileChanges {
                old: path.clone(),
                version: commit,
                path,
                is_left_out: false,
            });
    });
    lapce.wait_for("the active one", |o| {
        rows(o).iter().any(|row| row.starts_with("*07000.txt"))
    });
}

/// The files change while someone reads the list.
pub fn the_list_stays_where_it_was_scrolled_to() {
    let fixture = (0..300).fold(a_branch(), |fixture, n| {
        fixture.file(&format!("many/{n:03}.txt"), "new\n")
    });
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    lapce.wait_for("all of them", |o| o.contains("301 files\""));
    lapce.settle();
    lapce.click_node("ListBoxOption \"003.txt\"");
    wait_for_active(&mut lapce, "many/003.txt");
    let (x, y, ..) = lapce.node_bounds("ListBoxOption \"003.txt\"");
    let names = |lapce: &mut Lapce| -> Vec<String> {
        let rows = rows(&lapce.snapshot());
        let name = |row: &String| row.split(':').next().unwrap().to_string();
        rows.iter().map(name).collect()
    };
    turn_wheel(&lapce, x + 20.0, y + 5.0, 0.0, -20.0);
    lapce.settle();
    let before = names(&mut lapce);
    assert!(!before.contains(&"*003.txt".to_string()), "{before:?}");

    let place = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let answer = tab.review.review().unwrap().unwrap();
            let is_it = |path: &Path| path.ends_with("200.txt");
            let file = answer.files.iter().find(|f| is_it(f.diff.path()));
            file.unwrap().lines.unwrap().added
        })
    };
    write(&lapce, "many/200.txt", "new\nlines\n");
    lapce.wait_until_app("a new count", |lapce| place(lapce) == 2);
    lapce.settle();
    assert_eq!(names(&mut lapce), before, "after a save");

    // Another base moves the commit that all is since.
    git(&lapce, &["commit", "-q", "--allow-empty", "-m", "next"]);
    let same = git(
        &lapce,
        &["commit-tree", "main^{tree}", "-p", "main", "-m", "m"],
    );
    git(&lapce, &["merge", "-q", same.trim(), "-m", "merge"]);
    git(&lapce, &["branch", "-f", "main", same.trim()]);
    let same = same.trim().to_string();
    lapce.wait_until_app("since the new commit", |lapce| {
        let same = same.clone();
        read_first_tab(lapce, move |tab| {
            tab.review.review().unwrap().unwrap().commit == Some(same)
        })
    });
    lapce.settle();
    assert_eq!(names(&mut lapce), before, "after the commit moved");

    lapce.run_command("Review: Next File");
    wait_for_active(&mut lapce, "many/004.txt");
    let now = names(&mut lapce);
    assert!(now.contains(&"*004.txt".to_string()), "{now:?}");
}

pub fn the_folders_of_a_folder_come_before_its_files() {
    let paths = ["a/z.txt", "b10.txt", "b9.txt", "a/b/c.txt", "a-b/a.txt"];
    let mut lapce = start(Fixture::new().file("kept.txt", "").git("work", &[]));
    paths.iter().for_each(|path| write(&lapce, path, "new\n"));
    open_panel(&mut lapce);
    lapce.wait_for("all of them", |o| rows(o).len() == paths.len());
    let order = ["a/b/c.txt", "a/z.txt", "a-b/a.txt", "b9.txt", "b10.txt"];
    let listed = lapce.snapshot();
    let listed = rows(&listed).into_iter().map(|row| {
        let (name, rest) = row.split_once(": added, ").unwrap();
        let folder = rest.split(", ").next().unwrap();
        match folder.contains(" added") {
            true => name.to_string(),
            false => format!("{folder}/{name}").replace('\\', "/"),
        }
    });
    assert_eq!(listed.collect::<Vec<_>>(), order);
    for path in order {
        send(&mut lapce, &NEXT);
        wait_for_active(&mut lapce, path);
    }
    for path in order.iter().rev().skip(1) {
        send(&mut lapce, &PREVIOUS);
        wait_for_active(&mut lapce, path);
    }
}

pub fn the_list_goes_with_the_base_it_is_of() {
    let mut lapce = start(a_branch());
    open_panel(&mut lapce);
    lapce.wait_for("the list", |o| rows(o).len() == 1);
    let left = read_first_tab(&lapce, |tab| {
        tab.review
            .choose(ReviewBase::Named("refs/heads/work".into()));
        tab.review.review()
    });
    assert_eq!(left, None);
}

pub fn a_step_waits_for_the_list_and_ends_with_the_review() {
    let mut lapce = start(a_branch());
    open_panel(&mut lapce);
    let committed = "a.rs: modified, src, 1 added, 1 removed";
    wait_for_rows(&mut lapce, "shown", &[committed]);
    lapce.open_source_control();
    write(&lapce, "first/first.txt", "new\n");
    lapce.wait_for("Source Control has it", |o| {
        has_node(o, "ListBoxOption \"first.txt\"")
    });
    // The list from before it was hidden lacks the file.
    lapce.run_command("Review: Next File");
    wait_for_active(&mut lapce, "first/first.txt");

    lapce.open_source_control();
    lapce.settle();
    read_first_tab(&lapce, |tab| {
        tab.review.set_base(Some(ReviewBase::Automatic));
        tab.review.step(Step::Next);
        tab.review.set_base(None);
    });
    write(&lapce, "second.txt", "new\n");
    open_panel(&mut lapce);
    lapce.wait_for("another answer", |o| rows(o).len() == 3);
    lapce.settle();
    assert_eq!(active(&lapce).as_deref(), Some("first/first.txt"));
}

pub fn a_key_takes_the_focus_to_the_panel_and_then_hides_it() {
    let keys = "[[keymaps]]\nkey = \"f7\"\ncommand = \"toggle_review_focus\"\n";
    let mut lapce = start(a_branch().keymaps(keys));
    open_panel(&mut lapce);
    open_since_head(&mut lapce, "src/a.rs");
    lapce.focus_editor();
    let state = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let has_focus =
                tab.common.focus.get_untracked() == Focus::Panel(PanelKind::Review);
            (tab.panel.is_panel_visible(&PanelKind::Review), has_focus)
        })
    };
    assert_eq!(state(&lapce), (true, false));
    for expected in [(true, true), (false, false), (true, true)] {
        lapce.press_key("F7", &[]);
        lapce.settle();
        assert_eq!(state(&lapce), expected);
    }
}

pub fn an_old_text_goes_from_one_that_cannot_be_read_to_one_that_can() {
    let fixture = Fixture::new().file("a.rs", "");
    let folder = fixture.workspace().to_path_buf();
    std::fs::write(folder.join("a.rs"), b"caff\xe8\n").unwrap();
    let fixture = fixture.git("main", &[]);
    let commit = |text: &str| {
        std::fs::write(folder.join("a.rs"), text).unwrap();
        git_in(&folder, &["commit", "-q", "-a", "-m", text.trim()]);
    };
    git_in(&folder, &["checkout", "-q", "-b", "side"]);
    commit("side\n");
    git_in(&folder, &["checkout", "-q", "-b", "work"]);
    commit("work\n");

    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    choose(&mut lapce, "main");
    lapce.wait_for("the file", |o| rows(o).len() == 1);
    lapce.click_node("ListBoxOption \"a.rs\"");
    wait_for_active(&mut lapce, "a.rs");
    for (base, text, language) in [
        (
            "main",
            "Can't read this version: ",
            LapceLanguage::PlainText,
        ),
        ("side", "side\n", LapceLanguage::Rust),
        (
            "main",
            "Can't read this version: ",
            LapceLanguage::PlainText,
        ),
        ("side", "side\n", LapceLanguage::Rust),
    ] {
        choose(&mut lapce, base);
        lapce.wait_until_app(&format!("{base}, {text}"), |lapce| {
            read_first_tab(lapce, move |tab| {
                let diff = tab.main_split.active_diff().unwrap();
                text_of(&diff, 0).starts_with(text)
            })
        });
        lapce.settle();
        let (is_in, is_a_diff) = read_first_tab(&lapce, |tab| {
            let diff = tab.main_split.active_diff().unwrap();
            let syntax = diff.left.doc().syntax;
            let is_a_diff = !diff.left.kind.with_untracked(|kind| kind.is_normal());
            (syntax.with_untracked(|s| s.language), is_a_diff)
        });
        assert_eq!(is_in, language, "{base}");
        assert_eq!(is_a_diff, base == "side", "{base}");
    }
}

/// Of a file that git has and the disk does not, the text is the one in git's index.
pub fn a_file_that_a_sparse_checkout_leaves_out_shows_its_text() {
    let old = "a long enough text\nto be known again\n";
    let fixture = Fixture::new()
        .file("in/kept.txt", "kept\n")
        .file("out/a.rs", "one\ntwo\n")
        .file("out/old.txt", old)
        .git("main", &[]);
    let folder = fixture.workspace().to_path_buf();
    git_in(&folder, &["checkout", "-q", "-b", "work"]);
    std::fs::write(folder.join("out/a.rs"), "one\nII\n").unwrap();
    git_in(&folder, &["commit", "-q", "-a", "-m", "middle"]);
    git_in(&folder, &["tag", "middle"]);
    std::fs::write(folder.join("out/a.rs"), "one\n2\n").unwrap();
    git_in(&folder, &["mv", "out/old.txt", "out/new.txt"]);
    git_in(&folder, &["commit", "-q", "-a", "-m", "work"]);
    git_in(&folder, &["sparse-checkout", "set", "in"]);
    assert!(!folder.join("out/a.rs").exists());

    /// The new side: the name, the version if it is not the file on disk, and the text.
    fn new(lapce: &Lapce) -> Option<(String, Option<String>, String)> {
        read_first_tab(lapce, |tab| {
            let diff = tab.main_split.active_diff()?;
            let (path, version) = match diff.right.doc().content.get_untracked() {
                DocContent::File { path, .. } => (path, None),
                DocContent::History(of) => (of.path, Some(of.version)),
                _ => return None,
            };
            let name = path.file_name()?.to_str()?.to_string();
            Some((name, version, text_of(&diff, 1)))
        })
    }
    let of_index = |name: &str, text: &str| {
        Some((name.to_string(), Some(INDEX.to_string()), text.to_string()))
    };
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    let [edited, renamed] = [
        "a.rs: modified, out, 1 added, 1 removed",
        "new.txt: renamed from out/old.txt, out, 0 added, 0 removed",
    ];
    wait_for_rows(&mut lapce, "both", &[edited, renamed]);
    lapce.click_node("ListBoxOption \"a.rs\"");
    let first = of_index("a.rs", "one\n2\n");
    lapce.wait_until_app("the index's text", |lapce| new(lapce) == first);
    let marked = format!("*{edited}");
    wait_for_rows(&mut lapce, "marked", &[&marked, renamed]);
    let o = lapce.snapshot();
    assert!(has_node(&o, "Label value=\"(index)\""), "{o}");
    assert!(o.contains("\"a.rs (Diff)\""), "{o}");
    let left = read_first_tab(&lapce, |tab| {
        text_of(&tab.main_split.active_diff().unwrap(), 0)
    });
    assert_eq!(left, "one\ntwo\n");
    let at = read_first_tab(&lapce, |tab| {
        let right = tab.main_split.active_diff().unwrap().right;
        right.window_origin().get_untracked()
    });
    lapce.click_at(at.x + 10.0, at.y + 5.0);
    lapce.settle();
    lapce.type_text("x");
    lapce.settle();
    assert_eq!(new(&lapce), first, "it is read only");

    let remote = "https://example.invalid/someone/project.git";
    git(&lapce, &["remote", "add", "origin", remote]);
    lapce.run_command("Copy Remote File Url");
    let head = git(&lapce, &["rev-parse", "HEAD"]);
    let link = format!(
        "https://example.invalid/someone/project/blob/{}/out/a.rs#L1",
        head.trim()
    );
    lapce.wait_until_app(&link, |lapce| {
        let copied = read_first_tab(lapce, |_| floem::Clipboard::get_contents());
        copied.is_ok_and(|copied| copied == link)
    });

    // An answer that leaves the text as it was leaves the document alone.
    let stays = |lapce: &mut Lapce| {
        let rev = |lapce: &Lapce| {
            read_first_tab(lapce, |tab| {
                tab.main_split.active_diff().unwrap().right.doc().rev()
            })
        };
        let before = rev(lapce);
        write(lapce, "in/new.txt", "new\n");
        lapce.wait_for("a new file", |o| rows(o).len() == 3);
        lapce.settle();
        assert_eq!(rev(lapce), before);
        std::fs::remove_file(folder.join("in/new.txt")).unwrap();
        lapce.wait_for("it is gone", |o| rows(o).len() == 2);
    };
    stays(&mut lapce);

    // It is the active file of the list, and goes on with another base.
    send(&mut lapce, &NEXT);
    let second = of_index("new.txt", old);
    lapce.wait_until_app("the next file", |lapce| new(lapce) == second);
    send(&mut lapce, &PREVIOUS);
    lapce.wait_until_app("the one before", |lapce| new(lapce) == first);
    let left_is = |lapce: &mut Lapce, text: &'static str| {
        lapce.wait_until_app(text, move |lapce| {
            read_first_tab(lapce, move |tab| {
                text_of(&tab.main_split.active_diff().unwrap(), 0) == text
            })
        });
    };
    let choose = |lapce: &Lapce, base: ReviewBase| {
        read_first_tab(lapce, move |tab| tab.review.choose(base));
    };
    choose(&lapce, ReviewBase::Named("refs/tags/middle".into()));
    left_is(&mut lapce, "one\nII\n");
    assert_eq!(new(&lapce), first);
    choose(&lapce, ReviewBase::Automatic);
    left_is(&mut lapce, "one\ntwo\n");

    // The diffs go along with the index, to a text with as many lines, and to one with line endings
    // of two kinds.
    let stage = |lapce: &Lapce, text: &str| {
        std::fs::write(folder.join("in/other"), text).unwrap();
        let id = git(lapce, &["hash-object", "-w", "in/other"]);
        std::fs::remove_file(folder.join("in/other")).unwrap();
        let info = format!("100644,{},out/a.rs", id.trim());
        git(lapce, &["update-index", "--cacheinfo", &info]);
        git(lapce, &["update-index", "--skip-worktree", "out/a.rs"]);
    };
    stage(&lapce, "one\n5\n");
    let staged = of_index("a.rs", "one\n5\n");
    lapce.wait_until_app("as many lines", |lapce| new(lapce) == staged);
    stage(&lapce, "one\r2\n3\n");
    let staged = of_index("a.rs", "one\n2\n3\n");
    lapce.wait_until_app("what is staged", |lapce| new(lapce) == staged);
    lapce.settle();
    stays(&mut lapce);

    let fixture = lapce.fixture.clone();
    drop(lapce);
    let mut lapce = Lapce::start(fixture);
    lapce.wait_until_app("after a restart", |lapce| new(lapce) == staged);
    git(&lapce, &["commit", "-q", "-m", "staged"]);
    git(&lapce, &["sparse-checkout", "disable"]);
    lapce.wait_until_app("an answer to that", |lapce| {
        read_first_tab(lapce, |tab| match tab.review.review() {
            Some(Ok(review)) => {
                review.files.iter().all(|file| file.left_out.is_none())
            }
            _ => false,
        })
    });
    let edited = "a.rs: modified, out, 2 added, 2 removed";
    wait_for_rows(
        &mut lapce,
        "on disk again",
        &[&format!("*{edited}"), renamed],
    );
    lapce.click_node("ListBoxOption \"a.rs\"");
    let text = "one\n2\n3\n".to_string();
    let on_disk = Some(("a.rs".to_string(), None, text));
    lapce.wait_until_app("the file on disk", |lapce| new(lapce) == on_disk);
}

/// What shows of a row: its labels by text with their places, and the sign at its end.
struct Row {
    labels: Vec<(String, f64, f64)>,
    sign: (f64, f64),
    end: f64,
}

impl Row {
    fn from_outline(outline: &str, name: &str) -> Row {
        let node = format!("ListBoxOption \"{name}\"");
        let (x, _, width, _) = bounds(find_node(outline, &node).unwrap()).unwrap();
        let parts = subtree(outline, &node).unwrap();
        let place = |node: &str| bounds(node).map(|(x, _, w, _)| (x, w)).unwrap();
        let labels = parts.iter().filter_map(|node| {
            let text = node.strip_prefix("Label value=\"")?.split('"').next()?;
            let (x, width) = place(node);
            Some((slashed(text), x, width))
        });
        let sign = parts.last().unwrap();
        assert!(sign.starts_with("Image "), "{parts:?}");
        assert!(parts[0].starts_with("Image "), "{parts:?}");
        Row {
            labels: labels.collect(),
            sign: place(sign),
            end: x + width,
        }
    }

    fn width(&self, text: &str) -> Option<f64> {
        let label = self.labels.iter().find(|(of, ..)| of == text);
        label.map(|(.., width)| *width)
    }
}

pub fn set_panel_width(lapce: &mut Lapce, width: f64) {
    read_first_tab(lapce, move |tab| {
        tab.panel.size.update(|size| size.left = width)
    });
    lapce.settle();
}

/// The widths of letters are those of the system's font, so what fits is told by what each part
/// takes where there is room.
pub fn a_row_and_the_head_give_way_in_order_in_a_narrow_panel() {
    let long = "a_long_name_that_is_not_whole_in_a_narrow_panel_at_all.rs";
    let text = "a long enough text\nto be known again\n";
    let fixture = Fixture::new()
        .file("some/folder/a.rs", "one\n")
        .file("some/folder/source_control_view.rs", "one\n")
        .file(&format!("some/folder/{long}"), "one\n")
        .file("logging/before.rs", text)
        .git("main", &[]);
    let folder = fixture.workspace().to_path_buf();
    for name in ["a.rs", "source_control_view.rs", long] {
        let file = folder.join("some/folder").join(name);
        std::fs::write(file, "two\nand three\n").unwrap();
    }
    let renamed = "some/folder/after_it.rs";
    std::fs::rename(folder.join("logging/before.rs"), folder.join(renamed)).unwrap();
    std::fs::write(folder.join(renamed), format!("{text}more\n")).unwrap();
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    lapce.wait_for("all four", |o| rows(o).len() == 4);

    // By name, with the old name, the folder and the counts.
    let files = [
        ("a.rs", None, &["+2", "-1"][..]),
        ("source_control_view.rs", None, &["+2", "-1"]),
        (long, None, &["+2", "-1"]),
        ("after_it.rs", Some("logging/before.rs"), &["+1"]),
    ];
    let folder = "some/folder";
    set_panel_width(&mut lapce, 900.0);
    let wide = lapce.snapshot();
    let head = |o: &str, text: &str| {
        let label = find_node(o, &format!("Label value=\"{text}"))?;
        bounds(label).map(|(.., width, _)| width)
    };
    let icon = 13.0;
    for width in [180.0, 229.0, 230.0, 250.0, 420.0, 900.0] {
        set_panel_width(&mut lapce, width);
        let o = lapce.snapshot();
        assert_eq!(head(&o, "4 files\""), head(&wide, "4 files\""), "{width}");
        let since = head(&o, "since ");
        assert!(since.is_none() || since == head(&wide, "since "), "{width}");
        assert!(since.is_some() || width < 420.0);
        let removed = find_node(&o, "Label value=\"-3\"").unwrap();
        let (x, _, taken, _) = bounds(removed).unwrap();
        assert!(x + taken <= width - 9.0, "{width}: {removed}");

        for (name, old, counts) in files {
            let (row, whole) =
                (Row::from_outline(&o, name), Row::from_outline(&wide, name));
            let what = format!("{name} at {width}: {:?}", row.labels);
            let is_whole = |text: &str| {
                let widths = [&row, &whole].map(|row| row.width(text).unwrap());
                (widths[0] - widths[1]).abs() < 1.0
            };
            // The panel begins at 0, and its edge takes a point.
            assert_eq!(row.end, width - 1.0, "{what}");
            assert_eq!(row.sign, (width - 11.0 - icon, icon), "{what}");
            let mut last = 10.0 + icon;
            for (text, x, width) in &row.labels {
                assert!(*x >= last + 4.9, "{what}: {text} at {x}, {last}");
                // A label is a point wider than its text.
                last = x + width - 1.0;
            }
            assert!(last <= row.sign.0 - 6.9, "{what}: {last}");

            let shown = counts.iter().filter(|text| row.width(text).is_some());
            let has_counts = shown.count() > 0;
            assert!(
                counts
                    .iter()
                    .all(|text| row.width(text).is_some() == has_counts)
            );
            let has_folder = row.width(folder).is_some();
            let has_old = old.is_some_and(|old| row.width(old).is_some());
            if width < 230.0 {
                assert!(!has_counts, "{what}");
            } else {
                let counts =
                    counts.iter().map(|text| 5.0 + whole.width(text).unwrap());
                let taken = 21.0 + 2.0 * icon + 12.0 + counts.sum::<f64>();
                let room = width - taken;
                assert_eq!(
                    has_counts,
                    whole.width(name).unwrap() - room < 1.0,
                    "{what}"
                );
            }
            if has_counts || has_old || has_folder {
                assert!(is_whole(name), "{what}");
            }
            if let Some(old) = old.filter(|_| has_old) {
                assert!(row.width(old).unwrap() >= 40.0, "{what}");
                assert!(!has_folder || is_whole(old), "{what}");
            }
            assert!(!has_folder || has_counts || width < 230.0, "{what}");
            assert_eq!(row.width("\u{2192}").is_some(), has_old, "{what}");
        }
        let parts = |name| {
            let row = Row::from_outline(&o, name);
            row.labels
                .into_iter()
                .map(|(text, ..)| text)
                .collect::<Vec<_>>()
        };
        if width == 900.0 {
            assert_eq!(parts("a.rs"), ["a.rs", folder, "+2", "-1"]);
            let old = "logging/before.rs";
            let expected = [old, "\u{2192}", "after_it.rs", folder, "+1"];
            assert_eq!(parts("after_it.rs"), expected);
        } else if width < 420.0 {
            assert_eq!(parts(long), [long], "{width}");
        }
    }
}

pub fn the_hover_on_a_name_tells_its_path_and_the_counts_left_out() {
    let mut lapce = start(a_branch());
    open_panel(&mut lapce);
    lapce.wait_for("the file", |o| rows(o).len() == 1);
    let commit = git(&lapce, &["rev-parse", "main"]);
    let since = format!("1 file since {}", &commit[..7]);
    let path = Path::new("src").join("a.rs").display().to_string();
    for (width, label, told) in [
        (300.0, "a.rs", path.clone()),
        (200.0, "a.rs", format!("{path}, 1 added, 1 removed")),
        (150.0, "1 file", since),
    ] {
        set_panel_width(&mut lapce, width);
        let o = lapce.snapshot();
        let label = find_node(&o, &format!("Label value=\"{label}\"")).unwrap();
        let (x, y, ..) = bounds(label).unwrap();
        move_pointer(&lapce, x + 5.0, y + 5.0);
        lapce.with_headless(|lapce| lapce.app.advance_clock(Duration::from_secs(1)));
        lapce.settle();
        let told = format!("Label value=\"{told}\"");
        lapce.wait_for(&told, |o| has_node(o, &told.replace('\\', "\\\\")));
        move_pointer(&lapce, 700.0, 300.0);
        lapce.settle();
    }
}
