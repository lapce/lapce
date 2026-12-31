//! The folder, the branch and the pull request in the box of the title.

use crate::{
    branches_panel::{open_panel, wait_for_rows},
    driver::{Fixture, Lapce, bounds, has_node, nodes},
    github::{OF_ALL, calls, of_each_state},
    review_on::send,
    review_panel::start,
    tests::{git_in, resized_window_layout, restart},
};
use lapce_app::command::LapceWorkbenchCommand;

fn wait_for_name(lapce: &mut Lapce, rest: &str) {
    let folder = lapce.fixture.workspace().file_name().unwrap();
    let name = format!("Button \"{}{rest}\"", folder.to_str().unwrap());
    lapce.wait_for(&name, |o| has_node(o, &name));
}

/// GitHub is not asked for it: what it said last is kept.
pub fn the_title_has_the_pull_request_of_the_branch_with_the_panel_closed() {
    let (fixture, answers) = of_each_state();
    let folder = fixture.workspace().to_path_buf();
    let mut lapce = start(fixture);
    wait_for_name(&mut lapce, ", work");
    open_panel(&mut lapce);
    wait_for_rows(&mut lapce, "all", &OF_ALL);
    send(&mut lapce, LapceWorkbenchCommand::ToggleBranchesVisual);
    lapce.settle();
    git_in(&folder, &["checkout", "-q", "review-panel"]);
    let panel = ", review-panel, #13, draft: The title of 13";
    wait_for_name(&mut lapce, panel);

    let of_gh = ["auth", "api", "--version"];
    let asked = |answers: &std::path::Path| of_gh.map(|of| calls(answers, of));
    let before = asked(&answers);
    assert!(before[1] > 0, "{before:?}");
    let mut lapce = restart(lapce);
    wait_for_name(&mut lapce, panel);
    assert!(has_node(&lapce.snapshot(), "Label value=\"#13\""));
    git_in(&folder, &["checkout", "-q", "squashed"]);
    wait_for_name(&mut lapce, ", squashed, #14, merged: The title of 14");
    git_in(&folder, &["checkout", "-q", "work"]);
    wait_for_name(&mut lapce, ", work");
    assert!(
        !lapce.snapshot().contains("Label value=\"#1"),
        "it has none"
    );
    git_in(&folder, &["checkout", "-q", "--detach"]);
    wait_for_name(&mut lapce, "");
    assert_eq!(asked(&answers), before, "gh was not started");
}

/// The number stays whole, and all of it in the box.
pub fn the_title_has_room_for_the_number_at_each_width() {
    let (fixture, answers) = of_each_state();
    let folder = fixture.workspace().to_path_buf();
    let long = "feature/a-name-that-is-longer-than-the-box-of-the-title-is-wide-at-any-width";
    git_in(&folder, &["branch", "-m", "review-panel", long]);
    git_in(&folder, &["checkout", "-q", long]);
    let at_origin = format!("refs/remotes/origin/{long}");
    git_in(&folder, &["update-ref", &at_origin, long]);
    for file in ["heads", "answer"] {
        let of = std::fs::read_to_string(answers.join(file)).unwrap();
        std::fs::write(answers.join(file), of.replace("review-panel", long))
            .unwrap();
    }
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    wait_for_name(
        &mut lapce,
        &format!(", {long}, #13, draft: The title of 13"),
    );
    let name = folder.file_name().unwrap().to_str().unwrap().to_string();
    let mut widths = Vec::new();
    for width in [1400, 1000, 800, 700] {
        resized_window_layout(&mut lapce, width, 700);
        lapce.settle();
        let o = lapce.snapshot();
        let of_box = format!("Button \"{name}, {long}, #13");
        let (x, _, w, _) =
            bounds(nodes(&o).find(|n| n.starts_with(&of_box)).expect(&o)).unwrap();
        let inside = |node: &str| {
            let (left, _, wide, _) = bounds(node).unwrap();
            assert!(
                left >= x && left + wide <= x + w,
                "at {width}: {node} in {o}"
            );
            wide
        };
        let mut in_the_box = nodes(&o).filter(|node| {
            let at = bounds(node);
            let is_text = node.starts_with("Label value=\"");
            is_text
                && at.is_some_and(|(left, top, ..)| {
                    top < 30.0 && left >= x && left < x + w
                })
        });
        let words = in_the_box.next().unwrap();
        assert!(
            words.starts_with(&format!("Label value=\"{name}")),
            "{words}"
        );
        let said = words.split('"').nth(1).unwrap();
        // The branch is cut, and at last not there at all.
        assert!(said.ends_with("…)") || said == name, "{said}");
        inside(words);
        let number = in_the_box.next().unwrap();
        assert!(number.starts_with("Label value=\"#13\""), "{number}");
        widths.push(inside(number));
    }
    assert!(widths.iter().all(|wide| *wide == widths[0]), "{widths:?}");
}

pub fn a_folder_without_a_repository_stands_alone_in_the_title() {
    let mut lapce = start(Fixture::new().file("a.txt", "a\n"));
    wait_for_name(&mut lapce, "");
}
