//! Clean Up in the panel of the branches: what goes, from the box to the trash, on real clones.

use std::{
    path::{Path, PathBuf},
    process::{Child, Command},
    time::{Duration, SystemTime},
};

use anyhow::{Result, bail};
use floem::reactive::{SignalGet, SignalUpdate};
use lapce_app::{
    command::{InternalCommand, LapceWorkbenchCommand, WindowCommand},
    panel::review_view::text_width,
    workspace::LapceWorkspace,
};
use lapce_core::process::Start as _;
use lapce_rpc::{
    clean_up::{CleanedUp, How, Piece, ToGo, Walked, Why},
    source_control::WorkId,
};
use serde_json::{Value, json};

use crate::{
    branches_panel::{beside, commit, folders, open_panel},
    driver::{Fixture, Lapce, bounds, find_node, has_node, subtree},
    github::{ANSWERS, answer, pull_request, push},
    review_panel::{rows, start},
    tests::{git_in, move_pointer, pass_time, read_first_tab, restart},
};

const UNDO: &str = "Button \"Undo. Brings the branches and worktrees back, \
                    without build files.\"";

const DAY: i64 = 24 * 60 * 60;

/// The folder that is the trash of a test. Nothing goes there while it is not there.
const TRASH: &str = "LAPCE_TEST_TRASH";

fn trash_of_the_test(folder: &Path) -> Result<()> {
    let trash = PathBuf::from(std::env::var_os(TRASH).unwrap());
    if !trash.is_dir() {
        bail!("There is no trash");
    }
    std::fs::rename(folder, trash.join(folder.file_name().unwrap()))?;
    Ok(())
}

/// A clone with merged and closed pull requests.
pub struct Merged {
    pub fixture: Fixture,
    folder: PathBuf,
    heads: serde_json::Map<String, Value>,
    number: u64,
}

impl Merged {
    pub fn new() -> Self {
        lapce_proxy::clean_up::set_trash(trash_of_the_test);
        let folder = PathBuf::from(std::env::var_os(ANSWERS).unwrap());
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let fixture = Fixture::new()
            .file("kept.txt", "kept\n")
            .file(".gitignore", ".env\ntarget\n")
            .git("main", &[]);
        let trash = fixture.profile().join("trash");
        std::fs::create_dir(&trash).unwrap();
        let fixture = fixture.env(TRASH, trash.to_str().unwrap());
        let repo = fixture.workspace().to_path_buf();
        let url = "https://github.com/lapce/lapce";
        git_in(&repo, &["remote", "add", "origin", url]);
        // No test asks the real one.
        git_in(&repo, &["config", "protocol.https.allow", "never"]);
        git_in(&repo, &["checkout", "-q", "-b", "work", "main"]);
        commit(&repo, "work.txt", "Work of the window", 60);
        let mut this = Self {
            fixture,
            folder,
            heads: serde_json::Map::new(),
            number: 0,
        };
        this.tell();
        this
    }

    pub fn repo(&self) -> PathBuf {
        self.fixture.workspace().to_path_buf()
    }

    pub fn trash(fixture: &Fixture) -> PathBuf {
        fixture.profile().join("trash")
    }

    /// What GitHub answers from now on.
    fn tell(&mut self) {
        let heads = Value::Object(self.heads.clone()).to_string();
        std::fs::write(self.folder.join("heads"), heads).unwrap();
        let none = json!({ "own": { "nodes": [] } });
        std::fs::write(self.folder.join("answer"), answer(&none)).unwrap();
    }

    /// A branch with a commit, `days` old, whose pull request is merged with it.
    pub fn branch(&mut self, name: &str, title: &str, days: i64) -> &mut Self {
        self.branch_as(name, title, days, "MERGED")
    }

    pub fn branch_as(
        &mut self,
        name: &str,
        title: &str,
        days: i64,
        state: &str,
    ) -> &mut Self {
        let repo = self.repo();
        git_in(&repo, &["checkout", "-q", "-b", name, "main"]);
        commit(&repo, &format!("{name}.txt"), title, days * DAY + 60);
        git_in(&repo, &["checkout", "-q", "work"]);
        self.number += 1;
        let mut of = pull_request(4100 + self.number, name);
        of["headRefOid"] = push(&self.fixture, name, name).into();
        of["title"] = title.into();
        of["state"] = state.into();
        self.heads.insert(name.to_string(), of);
        self.tell();
        self
    }

    /// Its worktree, which nobody has changed for days.
    pub fn worktree(&mut self, name: &str) -> PathBuf {
        let place = beside(&self.fixture, name);
        let to = place.to_str().unwrap();
        git_in(&self.repo(), &["worktree", "add", "-q", to, name]);
        std::fs::create_dir(place.join("target")).unwrap();
        let tag = "Signature: 8a477f597d28d172789f06886806bc55\n";
        std::fs::write(place.join("target/CACHEDIR.TAG"), tag).unwrap();
        std::fs::write(place.join("target/built"), vec![7; 3_000_000]).unwrap();
        age(&place);
        place
    }
}

/// Has the files right in `folder` be some days old.
pub fn age(folder: &Path) {
    let then = SystemTime::now() - Duration::from_secs(3 * DAY as u64);
    for entry in std::fs::read_dir(folder).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            let file = std::fs::File::options().write(true).open(entry.path());
            file.unwrap().set_modified(then).unwrap();
        }
    }
}

/// A program that runs in a folder, as long as this lives.
pub struct Runs(Child);

impl Runs {
    pub fn within(folder: &Path) -> Self {
        let mut program = Command::new("sleep");
        Self(program.arg("300").current_dir(folder).start().unwrap())
    }
}

impl Drop for Runs {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The rows of Clean Up: "[x] name: what is told of it".
pub fn boxes(outline: &str) -> Vec<String> {
    let of = |node: &&str| {
        let rest = node.strip_prefix("ListBoxOption \"")?;
        let (name, rest) = rest.split_once('"')?;
        let (told, rest) = rest.strip_prefix(" description=\"")?.split_once('"')?;
        let is = if rest.contains(" checked ") {
            "[x]"
        } else {
            "[ ]"
        };
        Some(format!("{is} {name}: {told}"))
    };
    let list = subtree(outline, "ListBox \"Delete merged or closed branches\"");
    list.unwrap_or_default().iter().filter_map(of).collect()
}

pub fn open_clean_up(lapce: &mut Lapce, head: &str) {
    open_panel(lapce);
    let head = format!("ListBoxOption \"{head}\"");
    lapce.wait_for("what is merged", |o| has_node(o, &head));
    lapce.click_node(&head);
    lapce.click_node("Button \"Clean Up...\"");
}

/// The text a node shows. The outline has it escaped, a path's `\` too.
fn value_of(line: &str) -> String {
    let (_, value) = line.split_once(" value=").unwrap();
    let mut values = serde_json::Deserializer::from_str(value).into_iter();
    values.next().unwrap().unwrap()
}

/// Refs, but for those that Lapce keeps for its undo, and the worktrees.
fn state(repo: &Path) -> (String, String) {
    let refs = ["for-each-ref", "--format=%(refname) %(objectname)"];
    let refs = git_in(repo, &refs);
    let refs = refs.lines().filter(|name| !name.starts_with("refs/lapce/"));
    let refs = refs.collect::<Vec<_>>().join("\n");
    (refs, git_in(repo, &["worktree", "list", "--porcelain"]))
}

#[track_caller]
fn wait_for_boxes(lapce: &mut Lapce, what: &str, expected: &[&str]) {
    let is_so = |o: &str| boxes(o) == expected;
    lapce.wait_for(&format!("{what}: {expected:?}"), is_so);
}

/// Two branches, of which one has a worktree with a file that git leaves out.
pub fn two() -> (Merged, PathBuf) {
    let mut merged = Merged::new();
    merged.branch("bare", "Without a folder", 3);
    merged.branch("in", "With a folder", 2);
    let place = merged.worktree("in");
    std::fs::write(place.join(".env"), "KEY=1\n").unwrap();
    age(&place);
    (merged, place)
}

const BARE: &str = "Pull request 4101, Without a folder: bare.";

/// What each row with a worktree has too where Lapce cannot see in which folder a program runs. None
/// of these is ticked at first.
const NOT_SEEN: &str = if SEES_PROGRAMS {
    ""
} else {
    "Lapce can't see whether a program runs in its folder. "
};
const SEES_PROGRAMS: bool = !cfg!(windows);

fn in_with_env() -> String {
    format!(
        "Pull request 4102, With a folder: in. {NOT_SEEN}\
         .env is not in git and would go to the trash. 3 MB."
    )
}

fn with_box(is: &str, row: &str) -> String {
    format!("{is} {row}")
}

fn left_out(place: &Path) -> Vec<PathBuf> {
    let above = place.parent().unwrap();
    let all = std::fs::read_dir(above)
        .unwrap()
        .map(|of| of.unwrap().path());
    let of_lapce = all.filter(|path| {
        let name = path.file_name().unwrap().to_str().unwrap();
        name.starts_with(".lapce-")
    });
    of_lapce.collect()
}

pub fn clean_up_deletes_by_keys_and_undo_brings_back() {
    let (merged, place) = two();
    let repo = merged.repo();
    let before = state(&repo);
    let mut lapce = start(merged.fixture);
    open_clean_up(&mut lapce, "2 merged");
    let [on, off] = [with_box("[x]", BARE), with_box("[ ]", &in_with_env())];
    wait_for_boxes(&mut lapce, "what goes", &[&off, &on]);
    let o = lapce.snapshot();
    assert!(has_node(&o, "Label value=\"1 branch.\""), "{o}");

    // The keys are in the list at once. Enter does nothing there, and Space ticks.
    lapce.press_key("Enter", &[]);
    lapce.settle();
    assert_eq!(state(&repo), before);
    lapce.press_key("Space", &[]);
    let ticked = with_box("[x]", &in_with_env());
    wait_for_boxes(&mut lapce, "both", &[&ticked, &on]);
    lapce.press_key("j", &[]);
    lapce.press_key("Space", &[]);
    wait_for_boxes(&mut lapce, "the first", &[&ticked, &with_box("[ ]", BARE)]);
    lapce.press_key("Space", &[]);
    let o = lapce.wait_for("both again", |o| boxes(o) == [ticked.as_str(), &on]);
    let delete = "Button \"Delete 2 branches and 1 worktree, 3\u{a0}MB. \
                  .env goes to the trash.\"";
    assert!(has_node(&o, delete), "{o}");
    lapce.press_key("Tab", &[]);
    lapce.wait_for("the keys at Delete", |o| {
        find_node(o, delete).is_some_and(|node| node.contains(" focused"))
    });
    assert_eq!(state(&repo), before);
    lapce.press_key("Enter", &[]);

    let undo = UNDO;
    let o = lapce.wait_for("the end", |o| has_node(o, undo));
    let done = "Label value=\"Deleted 2 branches and 1 worktree, 3\u{a0}MB.\"";
    assert!(has_node(&o, done), "{o}");
    assert!(!place.exists());
    let branches = git_in(&repo, &["branch", "--format=%(refname:short)"]);
    assert_eq!(branches, "main\nwork\n");
    // It waits beside, and the trash is empty.
    assert_eq!(left_out(&place).len(), 1);
    let trash = Merged::trash(&lapce.fixture);
    assert_eq!(std::fs::read_dir(&trash).unwrap().count(), 0);
    lapce.wait_for("a list without them", |o| {
        !o.contains("ListBoxOption \"2 merged")
    });

    // It is there after a restart too.
    // The panel is open still.
    let mut lapce = restart(lapce);
    lapce.wait_for("the line", |o| has_node(o, done));
    lapce.click_node(undo);
    lapce.wait_for("undone", |o| {
        has_node(o, "Label value=\"2 branches and 1 worktree are back.\"")
    });
    assert_eq!(state(&repo), before);
    let env = std::fs::read_to_string(place.join(".env")).unwrap();
    assert_eq!(env, "KEY=1\n");
    assert_eq!(left_out(&place), [] as [PathBuf; 0]);
    lapce.click_node("Button \"Close\"");
    lapce.wait_for("no line", |o| !o.contains("are back"));
    assert_eq!(std::fs::read_dir(&trash).unwrap().count(), 0);
}

/// Deletes all of [`two`].
fn delete_both(lapce: &mut Lapce) {
    open_clean_up(lapce, "2 merged");
    let on = with_box("[x]", BARE);
    wait_for_boxes(lapce, "what goes", &[&with_box("[ ]", &in_with_env()), &on]);
    lapce.press_key("Space", &[]);
    wait_for_boxes(lapce, "both", &[&with_box("[x]", &in_with_env()), &on]);
    lapce.press_key("Tab", &[]);
    lapce.press_key("Enter", &[]);
    lapce.wait_for("the end", |o| has_node(o, UNDO));
}

/// What is written down of the one Clean Up.
fn note_of(lapce: &Lapce) -> PathBuf {
    let has_note = |path: &PathBuf| path.extension() == Some("json".as_ref());
    let notes = lapce.fixture.profile().join("data/clean-up");
    let within = |folder: PathBuf| {
        let all = std::fs::read_dir(folder).unwrap();
        all.map(|of| of.unwrap().path()).collect::<Vec<_>>()
    };
    let mut all = within(notes).into_iter().flat_map(within);
    all.find(has_note).unwrap()
}

pub fn a_start_goes_on_with_what_was_left_halfway() {
    let (merged, _) = two();
    let repo = merged.repo();
    let commit = git_in(&repo, &["rev-parse", "bare"]).trim().to_string();
    let mut lapce = start(merged.fixture);
    delete_both(&mut lapce);
    // Nobody looks at the panel at the next start.
    lapce.click_panel_switcher("File Explorer");
    let note = note_of(&lapce);
    let fixture = lapce.fixture.clone();
    drop(lapce);
    // As if it had been killed right before the branch went.
    let text = std::fs::read_to_string(&note).unwrap();
    let mut json: Value = serde_json::from_str(&text).unwrap();
    let pieces = json["pieces"].as_array_mut().unwrap();
    let is_bare = |of: &&mut Value| of["branch"] == "refs/heads/bare";
    let bare = pieces.iter_mut().find(is_bare).unwrap();
    bare["step"] = "IsRemoved".into();
    bare["piece"]["how"] = "IsGoing".into();
    std::fs::write(&note, json.to_string()).unwrap();
    git_in(&repo, &["branch", "bare", &commit]);

    let mut lapce = Lapce::start(fixture);
    lapce.wait_until("the branch goes", || {
        git_in(&repo, &["branch", "--list", "bare"]).is_empty()
    });
    open_panel(&mut lapce);
    lapce.wait_for("the line", |o| o.contains("Deleted 2 branches"));
}

/// A cross would end the one line that tells where the worktree is.
pub fn a_line_of_a_worktree_that_waits_has_try_again_and_no_cross() {
    let (merged, place) = two();
    let repo = merged.repo();
    let commit = git_in(&repo, &["rev-parse", "in"]).trim().to_string();
    let mut lapce = start(merged.fixture);
    delete_both(&mut lapce);
    let note = note_of(&lapce);
    let fixture = lapce.fixture.clone();
    drop(lapce);
    // As if it had been killed when it had just moved the worktree, and git has forgotten that since.
    let text = std::fs::read_to_string(&note).unwrap();
    let mut json: Value = serde_json::from_str(&text).unwrap();
    let pieces = json["pieces"].as_array_mut().unwrap();
    let is_in = |of: &&mut Value| of["branch"] == "refs/heads/in";
    let piece = pieces.iter_mut().find(is_in).unwrap();
    piece["step"] = "Moves".into();
    piece["piece"]["how"] = "IsGoing".into();
    let aside = PathBuf::from(piece["tree"]["aside"].as_str().unwrap());
    std::fs::write(&note, json.to_string()).unwrap();
    git_in(&repo, &["branch", "in", &commit]);
    let to = aside.to_str().unwrap();
    git_in(&repo, &["worktree", "add", "-q", to, "in"]);
    let name = aside.file_name().unwrap();
    std::fs::remove_dir_all(repo.join(".git/worktrees").join(name)).unwrap();
    std::fs::create_dir(&place).unwrap();

    // The panel is open still.
    let mut lapce = Lapce::start(fixture);
    let first = "in can't come back yet: ";
    let again = "Button \"Try Again\"";
    let o = lapce.wait_for("why", |o| o.contains(first));
    let line = o.lines().find(|line| line.contains(first)).unwrap();
    let said = value_of(line);
    let said = said.strip_prefix(first).and_then(|of| of.strip_suffix('.'));
    let paths = said.unwrap().split_once(" is there again. It waits in ");
    let (stands, waits) = paths.unwrap_or_else(|| panic!("{line}"));
    let beside = aside.parent().unwrap().file_name().unwrap();
    assert!(Path::new(stands).ends_with("worktrees/in"), "{line}");
    assert!(
        Path::new(waits).ends_with(Path::new(beside).join(name)),
        "{line}"
    );
    let undo = "Button \"Undo. ";
    let has = |o: &str| {
        // The tab of the terminal has a cross too.
        let crosses = o.matches("Button \"Close\" ").count();
        [crosses == 2, has_node(o, again), has_node(o, undo)]
    };
    assert_eq!(has(&o), [false, true, true], "{o}");

    lapce.click_node(again);
    lapce.settle();
    let o = lapce.wait_for("why again", |o| o.contains(first));
    assert_eq!(has(&o), [false, true, true], "{o}");
    std::fs::remove_dir(&place).unwrap();
    lapce.click_node(again);
    let is_back = "Label value=\"in is back.\"";
    let o = lapce.wait_for("it is back", |o| has_node(o, is_back));
    assert_eq!(has(&o), [true, false, true], "{o}");
    let env = std::fs::read_to_string(place.join(".env")).unwrap();
    assert_eq!(env, "KEY=1\n");
    assert_eq!(git_in(&place, &["status", "--porcelain"]), "");
}

/// What the button says is what goes.
pub fn no_tick_comes_by_itself_while_delete_has_the_keys() {
    let (merged, _) = two();
    let repo = merged.repo();
    let mut lapce = start(merged.fixture);
    open_clean_up(&mut lapce, "2 merged");
    let bare = with_box("[x]", BARE);
    let with_env = with_box("[ ]", &in_with_env());
    wait_for_boxes(&mut lapce, "what can go", &[&with_env, &bare]);
    lapce.press_key("Tab", &[]);
    lapce.settle();
    let git = |args: &[&str]| git_in(&repo, args).trim().to_string();
    let of_main = ["commit-tree", "main^{tree}", "-p", "main"];
    let late = git(&[&of_main[..], &["-m", "Late"]].concat());
    git(&["branch", "late", &late]);
    let merge = git(&[&of_main[..], &["-p", &late, "-m", "Merge"]].concat());
    git(&["update-ref", "refs/heads/main", &merge]);
    // It has nothing told of it, so it is none of `boxes`.
    let late = "ListBoxOption \"late\"";
    let is_ticked = |o: &str| {
        let row = o.lines().find(|line| line.contains(late));
        row.map(|row| row.contains(" checked "))
    };
    let o = lapce.wait_for("one more", |o| is_ticked(o).is_some());
    assert_eq!(is_ticked(&o), Some(false), "{o}");
    assert!(has_node(&o, "Label value=\"Delete 1\""), "{o}");
    // One that a person has pressed keeps what they left there.
    let own = git(&[&of_main[..], &["-m", "Own"]].concat());
    git(&["branch", "own", &own]);
    let merge = git(&[&of_main[..], &["-p", &own, "-m", "Merge"]].concat());
    git(&["update-ref", "refs/heads/main", &merge]);
    lapce.wait_for("their own", |o| o.contains("ListBoxOption \"own\""));
    read_first_tab(&lapce, |tab| {
        let own = WorkId::Branch("refs/heads/own".to_string());
        for is_ticked in [true, false] {
            tab.clean_up.toggle(&own);
            let row = tab.clean_up.rows.by_key(own.clone());
            assert_eq!(row.is_ticked().get_untracked(), is_ticked);
        }
    });
    lapce.press_key("Tab", &[]);
    let o = lapce.wait_for("its tick", |o| is_ticked(o) == Some(true));
    assert!(has_node(&o, "Label value=\"Delete 2\""), "{o}");
}

/// It rests on the button, whatever comes into the list and the head meanwhile.
pub fn a_click_on_delete_deletes_what_it_said_as_the_pointer_came() {
    let (mut merged, _) = two();
    let repo = merged.repo();
    let git = |args: &[&str]| git_in(&repo, args).trim().to_string();
    let late = ["first", "second", "third"].map(|name| {
        let of_main = ["commit-tree", "main^{tree}", "-p", "main", "-m", name];
        let commit = git(&of_main);
        git(&["branch", name, &commit]);
        merged.worktree(name);
        commit
    });
    let mut lapce = start(merged.fixture);
    open_clean_up(&mut lapce, "2 merged");
    let bare = with_box("[x]", BARE);
    let with_env = with_box("[ ]", &in_with_env());
    wait_for_boxes(&mut lapce, "what can go", &[&with_env, &bare]);
    let button = |o: &str, words: &str| {
        find_node(o, &format!("Label value=\"{words}\"")).and_then(bounds)
    };
    let at = button(&lapce.snapshot(), "Delete 1");
    let (x, y, width, height) = at.unwrap();
    let on_it = (x + width / 2.0, y + height / 2.0);
    let merge = |commit: &str| {
        let of_main = ["commit-tree", "main^{tree}", "-p", "main"];
        let merge = [&of_main[..], &["-p", commit, "-m", "Merge"]].concat();
        let merge = git(&merge);
        git(&["update-ref", "refs/heads/main", &merge]);
    };
    let is_there = |o: &str, name: &str| {
        let row = format!("ListBoxOption \"{name}\"");
        let row = o.lines().find(|line| line.contains(&row));
        row.filter(|row| row.contains("3 MB"))
            .map(|row| row.contains(" checked "))
    };

    move_pointer(&lapce, on_it.0, on_it.1);
    lapce.settle();
    merge(&late[0]);
    let o = lapce.wait_for("one more", |o| is_there(o, "first").is_some());
    assert_eq!(is_there(&o, "first"), Some(false), "{o}");
    assert_eq!(button(&o, "Delete 1"), at, "{o}");
    // Its tick comes once the pointer has gone off, within the panel here.
    move_pointer(&lapce, on_it.0, 600.0);
    move_pointer(&lapce, on_it.0, 602.0);
    if !SEES_PROGRAMS {
        lapce.click_node("ListBoxOption \"first\"");
    }
    let o = lapce.wait_for("its tick", |o| is_there(o, "first") == Some(true));
    assert!(button(&o, "Delete 2").is_some(), "{o}");

    // It ends too as the pointer goes out of the panel at once.
    move_pointer(&lapce, on_it.0, on_it.1);
    lapce.settle();
    merge(&late[1]);
    let o = lapce.wait_for("another", |o| is_there(o, "second").is_some());
    assert_eq!(is_there(&o, "second"), Some(false), "{o}");
    assert_eq!(button(&o, "Delete 2"), at, "{o}");
    move_pointer(&lapce, 700.0, 500.0);
    if !SEES_PROGRAMS {
        lapce.click_node("ListBoxOption \"second\"");
    }
    let o = lapce.wait_for("its tick", |o| is_there(o, "second") == Some(true));
    assert!(button(&o, "Delete 3").is_some(), "{o}");

    move_pointer(&lapce, on_it.0, on_it.1);
    lapce.settle();
    merge(&late[2]);
    let o = lapce.wait_for("the last", |o| is_there(o, "third").is_some());
    assert_eq!(button(&o, "Delete 3"), at, "{o}");
    lapce.pointer_down("primary", on_it.0, on_it.1);
    lapce.pointer_up("primary", on_it.0, on_it.1);
    let done = "Deleted 3 branches and 2 worktrees, 6";
    lapce.wait_for("what went", |o| o.contains(done));
    let left = git(&["branch", "--format=%(refname:short)"]);
    assert_eq!(left, "in\nmain\nthird\nwork");
}

pub fn what_git_left_out_goes_to_the_trash_as_the_line_is_closed() {
    let (merged, place) = two();
    let mut lapce = start(merged.fixture);
    delete_both(&mut lapce);
    let trash = Merged::trash(&lapce.fixture);
    lapce.click_node("Button \"Close\"");
    lapce.wait_for("no line", |o| !o.contains("Deleted 2 branches"));
    let env = trash.join("2-in/.env");
    let env = [env, trash.join("1-in/.env")]
        .into_iter()
        .find(|env| env.exists());
    assert_eq!(std::fs::read_to_string(env.unwrap()).unwrap(), "KEY=1\n");
    assert_eq!(left_out(&place), [] as [PathBuf; 0]);
    // The panel is open still.
    let mut lapce = restart(lapce);
    let o = lapce.wait_for("the list", |o| !rows(o).is_empty());
    assert!(!o.contains("Deleted"), "{o}");
}

pub fn a_trash_that_fails_leaves_it_and_says_where_it_is() {
    let (merged, place) = two();
    let mut lapce = start(merged.fixture);
    delete_both(&mut lapce);
    std::fs::remove_dir(Merged::trash(&lapce.fixture)).unwrap();
    lapce.click_node("Button \"Close\"");
    let title = "Label value=\".env could not go to the trash\"";
    let o = lapce.wait_for("why", |o| has_node(o, title));
    assert!(!o.contains("Deleted 2 branches"), "the line is closed: {o}");
    let kept = left_out(&place);
    assert_eq!(kept.len(), 1);
    let env = std::fs::read_dir(&kept[0]).unwrap();
    let env = env.map(|of| of.unwrap().path().join(".env"));
    let env = env.into_iter().find(|env| env.exists()).unwrap();
    assert_eq!(std::fs::read_to_string(&env).unwrap(), "KEY=1\n");
    let folder = env.parent().unwrap().file_name().unwrap().to_str().unwrap();
    assert!(o.contains(&format!("{folder}.\"")), "{o}");
}

pub fn one_that_cannot_come_back_yet_does_once_there_is_room() {
    let (merged, place) = two();
    let before = state(&merged.repo());
    let repo = merged.repo();
    let mut lapce = start(merged.fixture);
    delete_both(&mut lapce);
    std::fs::create_dir(&place).unwrap();
    std::fs::write(place.join("theirs"), "x").unwrap();
    lapce.click_node(UNDO);
    let first = "in can't come back yet: ";
    let o = lapce.wait_for("why", |o| o.contains(first));
    assert!(has_node(&o, "Label value=\"1 branch is back.\""), "{o}");
    // Only a reader and who points at it get where the rest is.
    let line = o.lines().find(|line| line.contains(first)).unwrap();
    let said = value_of(line);
    let stands = said.strip_prefix(first);
    let stands = stands.and_then(|of| of.strip_suffix(" is there again."));
    let stands = Path::new(stands.unwrap_or_else(|| panic!("{line}")));
    assert!(stands.ends_with("worktrees/in"), "{line}");
    let waits = left_out(&place).remove(0);
    let waits = waits.file_name().unwrap().to_str().unwrap();
    assert!(line.contains(waits) && !said.contains(waits), "{line}");

    std::fs::remove_dir_all(&place).unwrap();
    lapce.click_node(UNDO);
    lapce.wait_for("undone", |o| {
        has_node(o, "Label value=\"2 branches and 1 worktree are back.\"")
    });
    assert_eq!(state(&repo), before);
    assert_eq!(left_out(&place), [] as [PathBuf; 0]);
}

/// As if by a disk that fails, or by a later Lapce.
pub fn a_note_that_cannot_be_read_is_told_of_until_nobody_wants_it() {
    let (merged, place) = two();
    let mut lapce = start(merged.fixture);
    delete_both(&mut lapce);
    let note = note_of(&lapce);
    let fixture = lapce.fixture.clone();
    drop(lapce);
    std::fs::write(&note, "{").unwrap();
    let title = "Label value=\"Clean Up can't go on\"";
    let mut lapce = Lapce::start(fixture);
    let o = lapce.wait_for("why", |o| has_node(o, title));
    let folder = left_out(&place).remove(0);
    let folder = folder.file_name().unwrap().to_str().unwrap();
    let words = o
        .lines()
        .find(|line| line.contains("Its record can't be read: "));
    let words = words.unwrap();
    for part in ["Nothing more is deleted. The commits are in refs/", folder] {
        assert!(words.contains(part), "{words}");
    }
    let file = note.file_name().unwrap().to_str().unwrap();
    assert!(words.contains(&format!("{file}.\"")), "{words}");
    lapce.click_node("Button \"Don't Show Again\"");
    lapce.wait_until("the note is put away", || !note.exists());
    let mut lapce = restart(lapce);
    lapce.settle();
    assert!(!has_node(&lapce.snapshot(), title));
    assert!(left_out(&place)[0].exists());
}

pub fn a_row_that_changes_loses_its_tick_and_says_why() {
    let mut merged = Merged::new();
    merged.branch("in", "With a folder", 2);
    let place = merged.worktree("in");
    let mut lapce = start(merged.fixture);
    open_clean_up(&mut lapce, "1 merged");
    let row = "Pull request 4101, With a folder: in.";
    let ticked = format!("[x] {row} {NOT_SEEN}3 MB.");
    if !SEES_PROGRAMS {
        wait_for_boxes(&mut lapce, "what can go", &[&ticked.replace("[x]", "[ ]")]);
        lapce.press_key("Space", &[]);
    }
    wait_for_boxes(&mut lapce, "what goes", &[&ticked]);
    std::fs::write(place.join("kept.txt"), "another\n").unwrap();
    let is_so = |o: &str| {
        let all = boxes(o);
        let why = "1 file is changed or new and not committed.";
        all.len() == 1 && all[0].starts_with(&format!("[ ] {row} {why}"))
    };
    let o = lapce.wait_for("why it stays", is_so);
    assert!(has_node(&o, "Label value=\"1 file not committed\""), "{o}");
    assert!(has_node(&o, "Label value=\"Nothing is ticked.\""), "{o}");
    // It cannot be ticked, and gets no tick by itself once it can.
    lapce.press_key("Space", &[]);
    lapce.settle();
    let o = lapce.snapshot();
    assert!(is_so(&o), "{o}");
    std::fs::write(place.join("kept.txt"), "kept\n").unwrap();
    age(&place);
    lapce.wait_for("a box without a tick", |o| {
        boxes(o) == [format!("[ ] {row} {NOT_SEEN}3 MB.")]
    });
}

/// Also where a change comes just as the test asks what the window shows.
pub fn a_snapshot_has_the_whole_of_a_change() {
    if !SEES_PROGRAMS {
        return;
    }
    let mut merged = Merged::new();
    merged.branch("bare", "Without a folder", 3);
    let mut lapce = start(merged.fixture);
    open_clean_up(&mut lapce, "1 merged");
    wait_for_boxes(&mut lapce, "what goes", &[&with_box("[x]", BARE)]);
    for n in 0..100 {
        let toggle = read_first_tab(&lapce, |tab| {
            let data = tab.clean_up.clone();
            let id = data.rows.keys().remove(0);
            tab.common.scope.create_sender(move |()| {
                // The question comes meanwhile.
                std::thread::sleep(Duration::from_millis(5));
                data.toggle(&id);
            })
        });
        let toggles = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_micros(n * 137 % 8_000));
            toggle(());
        });
        let o = lapce.snapshot();
        let is_ticked = boxes(&o) == [with_box("[x]", BARE)];
        let head = if is_ticked {
            "1 branch."
        } else {
            "Nothing is ticked."
        };
        assert!(has_node(&o, &format!("Label value=\"{head}\"")), "{n}: {o}");
        toggles.join().unwrap();
        lapce.settle();
    }
}

/// It runs still as the window tab is closed, and has ended a moment later.
pub fn a_shell_that_ends_with_its_tab_takes_no_tick() {
    if !SEES_PROGRAMS {
        return;
    }
    let mut merged = Merged::new();
    merged.branch("bare", "Without a folder", 3);
    merged.branch("in", "With a folder", 2);
    let place = merged.worktree("in");
    let mut lapce = start(merged.fixture);
    open_clean_up(&mut lapce, "2 merged");
    let row = format!("[x] Pull request 4102, With a folder: in. {NOT_SEEN}3 MB.");
    let bare = with_box("[x]", BARE);
    wait_for_boxes(&mut lapce, "ticks", &[&row, &bare]);
    turn_tab_of(&mut lapce, Some(&place));
    wait_for_boxes(&mut lapce, "a window tab has it", &[&bare]);
    let shell = Runs::within(&place);
    turn_tab_of(&mut lapce, None);
    let o = lapce.snapshot();
    assert!(!o.contains("runs in its folder"), "{o}");
    drop(shell);
    pass_time(&mut lapce, 1_000);
    wait_for_boxes(&mut lapce, "as it was", &[&row, &bare]);
}

/// Of two presses, and of one on a box while the answer is on its way.
pub fn only_the_first_press_of_delete_counts() {
    let (merged, _) = two();
    let mut lapce = start(merged.fixture);
    open_clean_up(&mut lapce, "2 merged");
    let bare = with_box("[x]", BARE);
    let with_env = with_box("[ ]", &in_with_env());
    wait_for_boxes(&mut lapce, "what can go", &[&with_env, &bare]);
    read_first_tab(&lapce, |tab| {
        let of = &tab.clean_up;
        let rows = of.rows.get_untracked();
        let to_go = rows.iter().filter(|row| row.goes()).map(|row| ToGo {
            can_go: row.can_go.clone(),
            walked: row.walked.clone(),
        });
        let to_go: Vec<_> = to_go.collect();
        of.delete(to_go.clone());
        of.delete(to_go);
        for row in &rows {
            of.toggle(&row.id);
        }
        assert!(of.rows.get_untracked() == rows, "no box has changed");
    });
    let done = "Label value=\"Deleted 1 branch.\"";
    lapce.wait_for("what went", |o| has_node(o, done));
    lapce.settle();
    let lines = read_first_tab(&lapce, |tab| {
        assert_eq!(tab.clean_up.failed.get_untracked(), None);
        tab.clean_up.lines().len()
    });
    assert_eq!(lines, 1);
}

pub fn a_folder_that_another_lapce_deletes_opens_in_no_window_tab() {
    let (merged, place) = two();
    let mut lapce = start(merged.fixture);
    delete_both(&mut lapce);
    // Of this one the line says that all has ended.
    let note = note_of(&lapce);
    let text = std::fs::read_to_string(&note).unwrap();
    let mut json: Value = serde_json::from_str(&text).unwrap();
    for piece in json["pieces"].as_array_mut().unwrap() {
        piece["step"] = "Moves".into();
    }
    std::fs::write(&note, json.to_string()).unwrap();
    std::fs::create_dir(&place).unwrap();
    // The other one has it for as long as it is at work.
    let _lock = lock_notes(&lapce);
    let tabs = folders(&lapce);
    lapce.with_app(move |app| {
        let windows = app.windows.get_untracked();
        let window = windows.values().next().unwrap();
        window.run_window_command(WindowCommand::GoToWorkspace {
            workspace: LapceWorkspace {
                path: Some(place),
                ..Default::default()
            },
            in_new_window: false,
            message: None,
        });
    });
    lapce.wait_for("why not", |o| o.contains("is being deleted by Clean Up."));
    assert_eq!(folders(&lapce), tabs);
}

/// Opens `place` in a window tab of its own, or closes that one again.
fn turn_tab_of(lapce: &mut Lapce, place: Option<&Path>) {
    let path = place.map(Path::to_path_buf);
    lapce.with_app(move |app| {
        let windows = app.windows.get_untracked();
        let window = windows.values().next().unwrap();
        window.run_window_command(match path {
            Some(path) => WindowCommand::NewWorkspaceTab {
                workspace: LapceWorkspace {
                    path: Some(path),
                    ..Default::default()
                },
                end: true,
            },
            None => WindowCommand::CloseWorkspaceTab { index: Some(1) },
        });
    });
    lapce.settle();
    lapce.with_app(|app| {
        for window in app.windows.get_untracked().values() {
            window.active.set(0);
        }
    });
}

/// One whose worktree a person opens to look at is out of the list for a while.
pub fn a_tick_that_was_taken_does_not_come_back() {
    let mut merged = Merged::new();
    merged.branch("bare", "Without a folder", 3);
    merged.branch("in", "With a folder", 2);
    let place = merged.worktree("in");
    let mut lapce = start(merged.fixture);
    open_clean_up(&mut lapce, "2 merged");
    let row = format!("Pull request 4102, With a folder: in. {NOT_SEEN}3 MB.");
    let bare = with_box("[x]", BARE);
    if SEES_PROGRAMS {
        wait_for_boxes(&mut lapce, "a tick", &[&with_box("[x]", &row), &bare]);
        lapce.press_key("Space", &[]);
    }
    let [taken, given] = ["[ ]", "[x]"].map(|is| with_box(is, &row));
    wait_for_boxes(&mut lapce, "none", &[&taken, &bare]);
    for is_ticked in [false, true] {
        if is_ticked {
            lapce.press_key("Space", &[]);
            wait_for_boxes(&mut lapce, "one that is given", &[&given, &bare]);
        }
        turn_tab_of(&mut lapce, Some(&place));
        wait_for_boxes(&mut lapce, "a window tab has it", &[&bare]);
        turn_tab_of(&mut lapce, None);
        pass_time(&mut lapce, 1_000);
        let row = if is_ticked { &given } else { &taken };
        wait_for_boxes(&mut lapce, "as it was", &[row, &bare]);
        lapce.click_node("ListBoxOption \"Pull request 4102, With a folder\"");
        let row = if is_ticked { &taken } else { &given };
        wait_for_boxes(&mut lapce, "a click", &[row, &bare]);
        lapce.press_key("Space", &[]);
    }
}

pub fn text_that_lapce_alone_has_keeps_its_worktree() {
    let mut merged = Merged::new();
    merged.branch("in", "With a folder", 2);
    let place = merged.worktree("in");
    let mut lapce = start(merged.fixture);
    let file = place.join("kept.txt");
    read_first_tab(&lapce, {
        let path = file.clone();
        move |tab| {
            let command = InternalCommand::OpenFile { path };
            tab.common.internal_command.send(command);
        }
    });
    lapce.settle();
    lapce.type_text("x");
    lapce.settle();
    open_clean_up(&mut lapce, "1 merged");
    let row = "Pull request 4101, With a folder: in.";
    let not_saved = format!(
        "[ ] {row} Lapce has text that is not saved in 1 file. {NOT_SEEN}3 MB."
    );
    wait_for_boxes(&mut lapce, "a text in a tab", &[&not_saved]);

    // In a window tab of its own it is no merged work that could go, and what that leaves is kept.
    let go = |lapce: &mut Lapce, place: &Path| {
        let path = Some(place.to_path_buf());
        lapce.with_app(move |app| {
            let workspace = LapceWorkspace {
                path,
                ..Default::default()
            };
            let windows = app.windows.get_untracked();
            let end = true;
            windows.values().next().unwrap().run_window_command(
                WindowCommand::NewWorkspaceTab { workspace, end },
            );
        });
        lapce.settle();
    };
    go(&mut lapce, &place);
    lapce.with_app(|app| {
        let tabs = app.window_tabs();
        tabs[1].source_control.message.set("Begun".to_string());
        for window in app.windows.get_untracked().values() {
            window.active.set(0);
        }
    });
    wait_for_boxes(&mut lapce, "a window tab", &[]);
    lapce.with_app(|app| {
        for window in app.windows.get_untracked().values() {
            let index = Some(1);
            window.run_window_command(WindowCommand::CloseWorkspaceTab { index });
        }
    });
    pass_time(&mut lapce, 1_000);
    let both = format!(
        "[ ] {row} Lapce has text that is not saved in 1 file. \
         A commit message is begun in it. {NOT_SEEN}3 MB."
    );
    wait_for_boxes(&mut lapce, "a message that is kept", &[&both]);
}

pub fn a_folder_that_is_deleted_opens_in_no_window_tab() {
    let mut merged = Merged::new();
    merged.branch("in", "With a folder", 2);
    let place = merged.worktree("in");
    let mut lapce = start(merged.fixture);
    open_panel(&mut lapce);
    lapce.settle();
    let of = CleanedUp {
        number: 1,
        changes: 1,
        unread: None,
        pieces: vec![Piece {
            id: WorkId::Branch("refs/heads/in".to_string()),
            worktree: Some(place.clone()),
            size: 0,
            how: How::IsGoing,
            left_out: None,
            left_out_names: Vec::new(),
            waits_in: None,
            left_over: None,
        }],
    };
    let tell = |lapce: &Lapce, of: &CleanedUp| {
        let of = of.clone();
        read_first_tab(lapce, move |tab| tab.clean_up.receive_line(of));
    };
    tell(&lapce, &of);
    let open = |lapce: &Lapce, in_new_window: bool| {
        let path = Some(place.join("target"));
        lapce.with_app(move |app| {
            let workspace = LapceWorkspace {
                path,
                ..Default::default()
            };
            let windows = app.windows.get_untracked();
            let window = windows.values().next().unwrap();
            window.run_window_command(WindowCommand::GoToWorkspace {
                workspace: workspace.clone(),
                in_new_window,
                message: None,
            });
            let set = WindowCommand::SetWorkspace { workspace };
            window.run_window_command(set);
        });
    };
    let tabs = folders(&lapce);
    for in_new_window in [false, true] {
        open(&lapce, in_new_window);
        lapce.wait_for("why not", |o| o.contains("is being deleted by Clean Up."));
        assert_eq!(folders(&lapce), tabs);
    }
    // As a folder that `lapce <folder>` names comes.
    let named = place.clone();
    lapce.with_app(move |app| app.new_window(Some(named)));
    lapce.settle();
    assert_eq!(folders(&lapce), tabs);
    let mut later = of.clone();
    later.changes = 2;
    later.pieces[0].how = How::Stays(Why::ChangedSince);
    tell(&lapce, &later);
    // An answer that comes after that says no more how it is.
    tell(&lapce, &of);
    open(&lapce, false);
    assert_ne!(folders(&lapce), tabs);
}

pub fn each_window_tab_of_the_repository_shows_the_same_line() {
    let (merged, place) = two();
    let mut lapce = start(merged.fixture);
    delete_both(&mut lapce);
    let repo = lapce.fixture.workspace().to_path_buf();
    let other = beside(&lapce.fixture, "other");
    let to = other.to_str().unwrap();
    git_in(&repo, &["worktree", "add", "-q", "--detach", to, "main"]);
    lapce.with_app(move |app| {
        let workspace = LapceWorkspace {
            path: Some(other),
            ..Default::default()
        };
        let windows = app.windows.get_untracked();
        let end = true;
        windows
            .values()
            .next()
            .unwrap()
            .run_window_command(WindowCommand::NewWorkspaceTab { workspace, end });
    });
    lapce.settle();
    open_panel(&mut lapce);
    let undo = UNDO;
    lapce.wait_for("the line", |o| has_node(o, undo));
    lapce.click_node(undo);
    lapce.wait_for("undone", |o| o.contains("are back."));
    assert!(place.join(".env").exists());
    lapce.with_app(|app| {
        for window in app.windows.get_untracked().values() {
            window.active.set(0);
        }
    });
    lapce.wait_for("undone there too", |o| o.contains("are back."));
}

/// Has the notes of the one Clean Up to itself, as a Lapce does that works on them.
fn lock_notes(lapce: &Lapce) -> std::fs::File {
    let lock = note_of(lapce).with_file_name("lock");
    let mut options = std::fs::File::options();
    options.write(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
    let lock = options.open(lock).unwrap();
    #[cfg(unix)]
    lock.lock().unwrap();
    lock
}

/// The window tab that asked for it gets no answer more.
pub fn an_undo_goes_on_in_another_window_tab_as_its_own_closes() {
    let (merged, place) = two();
    let mut lapce = start(merged.fixture);
    delete_both(&mut lapce);
    let repo = lapce.fixture.workspace().to_path_buf();
    let other = beside(&lapce.fixture, "other");
    let to = other.to_str().unwrap();
    git_in(&repo, &["worktree", "add", "-q", "--detach", to, "main"]);
    turn_tab_of(&mut lapce, Some(&other));
    // Its list is seen, by which it knows its repository.
    let go_to = |lapce: &Lapce, tab: usize| {
        lapce.with_app(move |app| {
            for window in app.windows.get_untracked().values() {
                window.active.set(tab);
            }
        });
    };
    go_to(&lapce, 1);
    open_panel(&mut lapce);
    lapce.wait_for("the line there", |o| has_node(o, UNDO));
    go_to(&lapce, 0);
    let lock = lock_notes(&lapce);
    read_first_tab(&lapce, |tab| {
        let id = tab.clean_up.lines().remove(0);
        tab.clean_up.undo(&id);
    });
    let asks = |lapce: &Lapce| {
        lapce.with_app(|app| {
            let tab = app.window_tabs().pop().unwrap();
            let id = tab.clean_up.lines().remove(0);
            tab.clean_up.all.lines.by_key(id).asked().get_untracked()
        })
    };
    assert!(asks(&lapce).is_some());
    lapce.with_app(|app| {
        for window in app.windows.get_untracked().values() {
            let index = Some(0);
            window.run_window_command(WindowCommand::CloseWorkspaceTab { index });
        }
    });
    drop(lock);
    pass_time(&mut lapce, 1);
    lapce.wait_for("undone", |o| {
        has_node(o, "Label value=\"2 branches and 1 worktree are back.\"")
    });
    assert!(place.join(".env").exists());
    lapce.click_node("Button \"Close\"");
    lapce.wait_for("no line", |o| !o.contains("are back"));
}

/// It is asked for once a window tab of its own repository is there.
pub fn an_undo_waits_for_a_window_tab_of_its_repository() {
    let (merged, place) = two();
    let repo = merged.repo();
    let mut lapce = start(merged.fixture);
    delete_both(&mut lapce);
    let [other, foreign] =
        ["other", "foreign"].map(|name| beside(&lapce.fixture, name));
    let to = other.to_str().unwrap();
    git_in(&repo, &["worktree", "add", "-q", "--detach", to, "main"]);
    std::fs::create_dir(&foreign).unwrap();
    git_in(&foreign, &["init", "-q", "-b", "main"]);
    commit(&foreign, "a.txt", "First", 60);
    turn_tab_of(&mut lapce, Some(&foreign));
    let go_to = |lapce: &Lapce, tab: usize| {
        lapce.with_app(move |app| {
            for window in app.windows.get_untracked().values() {
                window.active.set(tab);
            }
        });
    };
    go_to(&lapce, 1);
    open_panel(&mut lapce);
    lapce.settle();
    let is_known = lapce.with_app(|app| {
        let tab = app.window_tabs().pop().unwrap();
        let repository = tab.all_work.repository.get_untracked();
        repository.is_some_and(|found| found.is_ok())
    });
    assert!(is_known, "{}", lapce.snapshot());
    go_to(&lapce, 0);
    let lock = lock_notes(&lapce);
    read_first_tab(&lapce, |tab| {
        let id = tab.clean_up.lines().remove(0);
        tab.clean_up.undo(&id);
    });
    lapce.with_app(|app| {
        for window in app.windows.get_untracked().values() {
            let index = Some(0);
            window.run_window_command(WindowCommand::CloseWorkspaceTab { index });
        }
    });
    drop(lock);
    pass_time(&mut lapce, 1);
    let of_line = lapce.with_app(|app| {
        let all = app.window_tabs().pop().unwrap().clean_up.all.clone();
        let line = all.lines.by_key(all.lines.keys().remove(0));
        (line.asked().get_untracked(), line.failed().get_untracked())
    });
    assert_eq!(of_line, (None, None), "nobody else has asked");
    turn_tab_of(&mut lapce, Some(&other));
    go_to(&lapce, 1);
    open_panel(&mut lapce);
    lapce.wait_for("undone", |o| {
        has_node(o, "Label value=\"2 branches and 1 worktree are back.\"")
    });
    assert!(place.join(".env").exists());
}

/// Another Lapce can close it, or let go of it after its time.
pub fn a_line_that_nobody_knows_any_more_goes() {
    let (merged, _) = two();
    let mut lapce = start(merged.fixture);
    delete_both(&mut lapce);
    std::fs::remove_file(note_of(&lapce)).unwrap();
    lapce.click_node(UNDO);
    let title = "Label value=\"Clean Up can't be undone\"";
    lapce.wait_for("why", |o| has_node(o, title));
    assert!(!lapce.snapshot().contains("Deleted 2 branches"));

    // One that another one was at.
    let of = CleanedUp {
        number: 1,
        changes: 1,
        unread: None,
        pieces: vec![Piece {
            id: WorkId::Branch("refs/heads/in".to_string()),
            worktree: None,
            size: 0,
            how: How::IsGoing,
            left_out: None,
            left_out_names: Vec::new(),
            waits_in: None,
            left_over: None,
        }],
    };
    read_first_tab(&lapce, move |tab| tab.clean_up.receive_line(of));
    let going = "Label value=\"Deleting 1 of 1...\"";
    lapce.wait_for("a line", |o| has_node(o, going));
    pass_time(&mut lapce, 10_000);
    lapce.wait_for("no line", |o| !has_node(o, going));
}

pub fn escape_and_cancel_leave_all_as_it_is() {
    let (merged, _) = two();
    let repo = merged.repo();
    let before = state(&repo);
    let mut lapce = start(merged.fixture);
    let is_out = |o: &str| {
        boxes(o).is_empty() && !o.contains("Delete merged or closed branches")
    };
    let open = |lapce: &mut Lapce| {
        read_first_tab(lapce, |tab| {
            tab.run_workbench_command(LapceWorkbenchCommand::CleanUp, None);
        });
        lapce.wait_for("the rows", |o| boxes(o).len() == 2);
    };
    open(&mut lapce);
    lapce.press_key("Escape", &[]);
    lapce.wait_for("the list", is_out);
    // The keys are in the list of all work.
    let list = "ListBox \"Branches and Pull Requests\"";
    let has_keys =
        |o: &str| find_node(o, list).is_some_and(|node| node.contains(" focused"));
    lapce.wait_for("its keys", has_keys);
    open(&mut lapce);
    lapce.press_key("Tab", &[]);
    lapce.press_key("Escape", &[]);
    lapce.wait_for("the list again", |o| is_out(o) && has_keys(o));
    open(&mut lapce);
    // It is too late for them once Delete is pressed.
    let press = |lapce: &Lapce, is_asked: bool| {
        read_first_tab(lapce, move |tab| tab.clean_up.is_asked.set(is_asked));
    };
    press(&lapce, true);
    lapce.wait_for("a dim button", |o| {
        find_node(o, "Button \"Cancel\"").is_some_and(|of| of.contains(" disabled"))
    });
    lapce.press_key("Escape", &[]);
    lapce.settle();
    assert_eq!(boxes(&lapce.snapshot()).len(), 2);
    press(&lapce, false);
    lapce.click_node("Button \"Cancel\"");
    lapce.wait_for("the list at last", |o| is_out(o) && has_keys(o));
    assert_eq!(state(&repo), before);
}

/// A tick that a person took is not known any more as it is opened anew.
pub fn an_untouched_list_opens_after_escape() {
    let mut merged = Merged::new();
    merged.branch("bare", "Without a folder", 3);
    let repo = merged.repo();
    let mut lapce = start(merged.fixture);
    let [taken, first] = ["[ ]", "[x]"].map(|is| with_box(is, BARE));
    let open = |lapce: &mut Lapce| {
        read_first_tab(lapce, |tab| {
            tab.run_workbench_command(LapceWorkbenchCommand::CleanUp, None);
        });
        wait_for_boxes(lapce, "at first", &[&first]);
    };
    open(&mut lapce);
    lapce.press_key("Space", &[]);
    wait_for_boxes(&mut lapce, "none", &[&taken]);
    // It is looked at once more, with the tick as it is now.
    let git = |args: &[&str]| git_in(&repo, args).trim().to_string();
    let of_main = ["commit-tree", "main^{tree}", "-p", "main"];
    let late = git(&[&of_main[..], &["-m", "Late"]].concat());
    git(&["branch", "late", &late]);
    let merge = git(&[&of_main[..], &["-p", &late, "-m", "Merge"]].concat());
    git(&["update-ref", "refs/heads/main", &merge]);
    // It has nothing told of it, so it is none of `boxes`.
    lapce.wait_for("another", |o| o.contains("ListBoxOption \"late\""));
    wait_for_boxes(&mut lapce, "none still", &[&taken]);
    lapce.press_key("Escape", &[]);
    lapce.wait_for("the list of all work", |o| boxes(o).is_empty());
    open(&mut lapce);
}

pub fn a_worktree_whose_folder_is_gone_has_no_size() {
    let mut merged = Merged::new();
    merged.branch("in", "With a folder", 2);
    let place = merged.worktree("in");
    std::fs::remove_dir_all(&place).unwrap();
    let mut lapce = start(merged.fixture);
    open_clean_up(&mut lapce, "1 merged");
    let row = "[ ] Pull request 4101, With a folder: in. Its folder is not there.";
    wait_for_boxes(&mut lapce, "what it says", &[row]);
    let o = lapce.wait_for("its folder", |o| !o.contains("Looking"));
    assert_eq!(boxes(&o), [row]);
    assert!(has_node(&o, "Button \"Delete\""), "{o}");
    // As wide as with three figures, so that Cancel stays where it is.
    let delete = find_node(&o, "Label value=\"Delete\"").and_then(bounds);
    let widest = lapce.with_app(|app| {
        let config = app.window_tabs()[0].common.config.get_untracked();
        text_width("Delete 100", &config)
    });
    let width = delete.unwrap().2;
    assert!((width - widest).abs() < 1.0, "{width} for {widest}");
}

/// The name in the first is cut for it, and none of the words.
pub fn what_a_row_has_no_room_for_is_counted() {
    let mut merged = Merged::new();
    let repo = merged.repo();
    merged.branch("under", "Stood on", 8);
    let above = "a-branch-with-a-name-for-which-no-panel-has-the-room";
    git_in(&repo, &["checkout", "-q", "-b", above, "under"]);
    commit(&repo, "on.txt", "On it", 60);
    git_in(&repo, &["checkout", "-q", "work"]);
    let place = merged.worktree("under");
    std::fs::write(place.join(".env"), "KEY=1\n").unwrap();
    age(&place);
    let mut lapce = start(merged.fixture);
    open_clean_up(&mut lapce, "1 merged");
    let ends = "\u{2026} stands on it\"";
    let more = match SEES_PROGRAMS {
        true => "Label value=\"+1\"",
        false => "Label value=\"+2\"",
    };
    let o = lapce.wait_for("why", |o| o.contains(ends) && has_node(o, more));
    let line = o.lines().find(|line| line.contains(ends)).unwrap();
    let words = value_of(line);
    let (x, _, width, _) = bounds(line).unwrap();
    let needs = lapce.with_app(move |app| {
        let config = app.window_tabs()[0].common.config.get_untracked();
        text_width(&words, &config)
    });
    assert!(needs <= width + 1.0, "{needs} in {width}: {line}");
    let more = find_node(&o, more).and_then(bounds).unwrap();
    assert!(more.0 >= x + width, "{o}");
}

pub fn much_room_is_said_while_the_row_is_closed() {
    let mut merged = Merged::new();
    merged.branch("a", "One", 2);
    merged.branch("b", "Two", 3);
    // As git writes it, which goes by no link.
    let folders = [merged.worktree("a"), merged.worktree("b")].map(|place| {
        let folder = git_in(&place, &["rev-parse", "--show-toplevel"]);
        PathBuf::from(folder.trim_end())
    });
    let mut lapce = start(merged.fixture);
    open_panel(&mut lapce);
    lapce.wait_for("the row", |o| has_node(o, "ListBoxOption \"2 merged\""));
    lapce.settle();
    let tell = |lapce: &mut Lapce, folder: &Path, size: u64| {
        let walked = Walked {
            folder: folder.to_path_buf(),
            size,
            reasons: Vec::new(),
        };
        read_first_tab(lapce, move |tab| tab.clean_up.receive_walked(&walked));
        lapce.settle();
    };
    tell(&mut lapce, &folders[0], 2_000_000_000);
    assert!(has_node(&lapce.snapshot(), "ListBoxOption \"2 merged\""));
    tell(&mut lapce, &folders[1], 93_000_000_000);
    lapce.wait_for("their size", |o| {
        has_node(o, "ListBoxOption \"2 merged, 95 GB\"")
    });
    lapce.click_node("ListBoxOption \"2 merged, 95 GB\"");
    lapce.wait_for("none of it once it is open", |o| {
        has_node(o, "ListBoxOption \"2 merged\"")
    });
}

pub fn a_branch_that_runs_or_goes_on_cannot_go() {
    let mut merged = Merged::new();
    let repo = merged.repo();
    merged.branch_as("closed", "Closed", 9, "CLOSED");
    merged.branch("under", "Stood on", 8);
    git_in(&repo, &["checkout", "-q", "-b", "on-it", "under"]);
    commit(&repo, "on.txt", "On it", 60);
    git_in(&repo, &["checkout", "-q", "work"]);
    merged.branch("more", "Goes on", 7);
    git_in(&repo, &["checkout", "-q", "more"]);
    commit(&repo, "more.txt", "More", 6 * DAY);
    git_in(&repo, &["checkout", "-q", "work"]);
    merged.branch("runs", "Runs", 5);
    let place = merged.worktree("runs");
    let _program = cfg!(target_os = "linux").then(|| Runs::within(&place));
    let mut lapce = start(merged.fixture);
    read_first_tab(&lapce, |tab| {
        tab.run_workbench_command(LapceWorkbenchCommand::CleanUp, None);
    });
    let is_so = |o: &str| {
        let all = boxes(o);
        all.len() == 4 && !o.contains("Looking")
    };
    let o = lapce.wait_for("all", is_so);
    let mut expected = vec![
        "[ ] Pull request 4103, Goes on: more. 1 commit is not in pull request #4103.",
        "[ ] Pull request 4102, Stood on: under. The branch on-it stands on it.",
        "[ ] Pull request 4101, Closed: closed. \
         Its pull request was closed without a merge.",
    ];
    if cfg!(target_os = "linux") {
        expected.insert(
            0,
            "[ ] Pull request 4104, Runs: runs. sleep runs in its folder. 3 MB.",
        );
        assert!(has_node(&o, "Label value=\"sleep runs in it\""), "{o}");
    }
    let all = boxes(&o);
    let skipped = all.len() - expected.len();
    let all: Vec<_> = all.iter().skip(skipped).collect();
    assert_eq!(all, expected.iter().collect::<Vec<_>>());
    assert!(has_node(&o, "Label value=\"on-it stands on it\""), "{o}");
}
