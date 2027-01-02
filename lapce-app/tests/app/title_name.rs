//! The folder, the branch and the pull request in the box of the title.

use crate::{
    branches_panel::{open_panel, wait_for_rows},
    driver::{Fixture, Lapce, bounds, has_node, nodes},
    github::{OF_ALL, calls, of_each_state},
    review_on::send,
    review_panel::start,
    tests::{
        git_in, move_pointer, pass_time, read_first_tab, resized_window_layout,
        restart,
    },
};
use floem::reactive::SignalGet;
use lapce_app::{
    command::LapceWorkbenchCommand, panel::review_view::text_width,
    workspace::LapceWorkspace,
};

fn wait_for_name(lapce: &mut Lapce, rest: &str) {
    let folder = lapce.fixture.workspace().file_name().unwrap();
    let name = format!("Button \"{}{rest}\"", folder.to_str().unwrap());
    lapce.wait_for(&name, |o| has_node(o, &name));
}

/// How many icons the box has.
fn icons(outline: &str) -> usize {
    let nodes = nodes(outline).skip_while(|node| !node.starts_with("Button \".tmp"));
    let mut nodes = nodes.skip(1);
    let within = nodes
        .by_ref()
        .take_while(|node| node.starts_with("Image") || node.starts_with("Label"));
    within.filter(|node| node.starts_with("Image")).count()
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
    let o = lapce.snapshot();
    assert!(has_node(&o, "Label value=\"#13\""));
    let of_one = icons(&o);
    git_in(&folder, &["checkout", "-q", "squashed"]);
    wait_for_name(&mut lapce, ", squashed, #14, merged: The title of 14");
    git_in(&folder, &["checkout", "-q", "work"]);
    wait_for_name(&mut lapce, ", work");
    let o = lapce.snapshot();
    assert!(!o.contains("Label value=\"#1"), "it has none");
    assert_eq!(icons(&o) + 1, of_one, "nor its sign: {o}");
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
        let wide = inside(words);
        let of_words = {
            let said = said.to_string();
            read_first_tab(&lapce, move |tab| {
                text_width(&said, &tab.common.config.get_untracked())
            })
        };
        assert!(wide + 2.0 >= of_words, "{said} is cut: {wide} {of_words}");
        let number = in_the_box.next().unwrap();
        assert!(number.starts_with("Label value=\"#13\""), "{number}");
        widths.push(inside(number));
    }
    assert!(widths.iter().all(|wide| *wide == widths[0]), "{widths:?}");
}

/// In the title and in the window tab.
pub fn the_whole_name_is_under_the_pointer() {
    let (fixture, _) = of_each_state();
    let folder = fixture.workspace().to_path_buf();
    let beside = fixture.profile().join("beside");
    std::fs::create_dir(&beside).unwrap();
    git_in(&folder, &["checkout", "-q", "review-panel"]);
    let mut lapce = start(fixture);
    open_panel(&mut lapce);
    wait_for_name(&mut lapce, ", review-panel, #13, draft: The title of 13");
    let told = format!(
        "review-panel\n#13, draft: The title of 13\n{}",
        folder.display()
    );
    // The path can end with a slash.
    let told = format!("Label value={told:?}");
    let told = told.trim_end_matches('"').to_string();
    let name = folder.file_name().unwrap().to_str().unwrap();
    let label = format!("Label value=\"{name} (review-panel)\"");
    let hover = |lapce: &mut Lapce, node: &str| {
        let (x, y, width, height) = lapce.node_bounds(node);
        move_pointer(lapce, x + width / 2.0, y + height / 2.0);
        pass_time(lapce, 1000);
        lapce.wait_for(&told, |o| has_node(o, &told));
        move_pointer(lapce, 700.0, 600.0);
        lapce.wait_for("it goes", |o| !has_node(o, &told));
    };
    hover(&mut lapce, &label);
    let other = LapceWorkspace {
        path: Some(beside),
        ..Default::default()
    };
    crate::tab_names::open(&lapce, other);
    let tab = format!("Tab \"{name}\"");
    lapce.wait_for("two tabs", |o| has_node(o, &tab));
    hover(&mut lapce, &tab);
}

pub fn a_folder_without_a_repository_stands_alone_in_the_title() {
    let mut lapce = start(Fixture::new().file("a.txt", "a\n"));
    wait_for_name(&mut lapce, "");
}
