//! The diffs that Source Control opens, and the commits after that.

use floem::reactive::{SignalGet, SignalWith};
use lapce_app::doc::DocContent;
use lapce_core::buffer::diff::DiffLines;
use lapce_rpc::source_control::HEAD;

use crate::{
    driver::{Fixture, Lapce, has_node},
    tests::{
        commit_message, git_in, open_a_diff_editor, open_confirmed, read_first_tab,
        repository_to_commit_in,
    },
};

/// The path and the text of the diff's old side, which is the last commit's.
fn old_side(lapce: &Lapce) -> (String, String) {
    read_first_tab(lapce, |tab| {
        let diffs = tab.main_split.diff_editors.get_untracked();
        assert_eq!(diffs.len(), 1);
        let old = diffs.values().next().unwrap().left.doc();
        let DocContent::History(history) = old.content.get_untracked() else {
            panic!("no old text");
        };
        assert_eq!(history.version, HEAD);
        let name = history.path.file_name().unwrap().to_str().unwrap();
        let text = old.buffer.with_untracked(|buffer| buffer.to_string());
        (name.to_string(), text)
    })
}

#[track_caller]
fn wait_for_old_side(lapce: &mut Lapce, when: &str, name: &str, text: &str) {
    let expected = (name.to_string(), text.to_string());
    lapce.wait_until_app(when, |lapce| old_side(lapce) == expected);
}

pub fn an_open_diff_follows_a_commit_made_in_lapce() {
    let mut lapce = Lapce::start(repository_to_commit_in());
    open_a_diff_editor(&mut lapce);
    wait_for_old_side(&mut lapce, "the first commit", "changed.txt", "before\n");
    let the_box = lapce.node_bounds("MultilineTextInput \"Commit Message\"");
    lapce.click_at(the_box.0 + 20.0, the_box.1 + 14.0);
    lapce.type_text("Mine");
    lapce.settle();
    lapce.click_node("Button \"Commit\" value=\"Commit\"");
    lapce.wait_until_app("the commit", |lapce| commit_message(lapce).is_empty());
    wait_for_old_side(&mut lapce, "the second commit", "changed.txt", "after\n");
}

/// Whether changed.txt's marks beside its text tell of lines that the last commit has.
fn takes_lines_out(lapce: &Lapce) -> bool {
    read_first_tab(lapce, |tab| {
        let docs = tab.main_split.docs.get_untracked();
        let doc = docs.iter().find(|(path, _)| path.ends_with("changed.txt"));
        let changes = doc.expect("the file is open").1.head_changes();
        changes.with_untracked(|changes| {
            changes.iter().any(|c| matches!(c, DiffLines::Left(_)))
        })
    })
}

/// The list of changed files is the same after one that is staged and made in one go.
pub fn an_open_diff_and_the_change_marks_follow_a_commit_of_a_part() {
    let mut lapce = Lapce::start(repository_to_commit_in());
    let folder = lapce.fixture.workspace().to_path_buf();
    let write = |text: &str| std::fs::write(folder.join("changed.txt"), text);
    write("first\nsecond\n").unwrap();
    open_confirmed(&mut lapce, "changed.txt");
    open_a_diff_editor(&mut lapce);
    wait_for_old_side(&mut lapce, "the first commit", "changed.txt", "before\n");
    lapce.wait_until_app("the marks of the first", takes_lines_out);
    // In one go, so that no look at git falls between: the list would be another then.
    let part = lapce.fixture.profile().join("part.txt");
    std::fs::write(&part, "first\n").unwrap();
    let part = git_in(&folder, &["hash-object", "-w", part.to_str().unwrap()]);
    let part = format!("100644,{},changed.txt", part.trim());
    git_in(&folder, &["update-index", "--cacheinfo", &part]);
    git_in(&folder, &["commit", "-m", "a part"]);
    wait_for_old_side(&mut lapce, "the second commit", "changed.txt", "first\n");
    lapce.wait_until_app("the marks of the second", |lapce| !takes_lines_out(lapce));
}

pub fn an_open_diff_of_a_renamed_file_follows_its_commit() {
    let fixture = Fixture::new().file("old.txt", "text\n").git("main", &[]);
    git_in(fixture.workspace(), &["mv", "old.txt", "new.txt"]);
    let mut lapce = Lapce::start(fixture);
    lapce.open_source_control();
    lapce.wait_for("Source Control lists it", |o| {
        has_node(o, "ListBoxOption \"new.txt\"")
    });
    lapce.click_node("ListBoxOption \"new.txt\"");
    lapce.settle();
    wait_for_old_side(&mut lapce, "the old name", "old.txt", "text\n");
    git_in(lapce.fixture.workspace(), &["commit", "-m", "renamed"]);
    wait_for_old_side(&mut lapce, "the new name", "new.txt", "text\n");
}
