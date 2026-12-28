//! What is kept of a review's comments, before any view shows them.

use std::path::PathBuf;

use floem::reactive::{SignalGet, SignalWith};
use lapce_app::{
    review::{
        comment::{About, Comment, CommentSide, now},
        comment_store::WorkComments,
    },
    window_tab::WindowTabData,
};
use lapce_rpc::source_control::WorkName;

use crate::{
    driver::{Fixture, Lapce},
    review_on::{start, turn_on},
    tests::{git_in, read_first_tab, restart},
};

const TEXT: &str = "alpha\nbeta\n";

fn repository() -> Fixture {
    Fixture::new()
        .file("a.txt", TEXT)
        .file("b.txt", TEXT)
        .git("main", &[("a.txt", "alpha\nchanged\n")])
}

fn comments(tab: &WindowTabData) -> Option<WorkComments> {
    let comments = tab.review.comments()?;
    comments
        .all()
        .with_untracked(Option::is_some)
        .then_some(comments)
}

fn work(lapce: &Lapce) -> Option<String> {
    read_first_tab(lapce, |tab| match tab.review.work()??.name {
        WorkName::Branch(name) => Some(name),
        WorkName::Commit(id) => Some(id),
    })
}

fn wait_for_work(lapce: &mut Lapce, name: &'static str) {
    lapce.wait_until_app(name, move |lapce| {
        work(lapce).as_deref() == Some(name)
            && read_first_tab(lapce, |tab| comments(tab).is_some())
    });
}

/// The number and the text of each that is not deleted.
fn told(lapce: &Lapce) -> Vec<(Option<u32>, String)> {
    read_first_tab(lapce, |tab| {
        let all = comments(tab).unwrap().all().get_untracked().unwrap();
        let shown = all.into_iter().filter(|comment| !comment.is_deleted);
        shown
            .map(|comment| (comment.number, comment.text))
            .collect()
    })
}

fn wait_for(lapce: &mut Lapce, wanted: &[(u32, &str)]) {
    let wanted: Vec<_> = wanted
        .iter()
        .map(|(number, text)| (Some(*number), text.to_string()))
        .collect();
    lapce.wait_until_app(&format!("{wanted:?}"), move |lapce| told(lapce) == wanted);
}

fn write(lapce: &Lapce, text: &str, path: &str) {
    let [text, path] = [text, path].map(str::to_string);
    read_first_tab(lapce, move |tab| {
        let comments = comments(tab).unwrap();
        let about = About {
            side: CommentSide::New,
            lines: 1..2,
            base_path: Some(path.clone()),
            path,
            text: comments.keep_text(TEXT),
        };
        let comment = Comment::new(text, vec![about], true);
        comments.change(|all| all.push(comment));
    });
}

pub fn a_comment_is_kept_over_a_restart_with_its_text() {
    let mut lapce = start(repository());
    turn_on(&mut lapce);
    wait_for_work(&mut lapce, "refs/heads/main");
    assert_eq!(told(&lapce), []);
    write(&lapce, "why?", "a.txt");
    // The disk is not waited for.
    assert_eq!(told(&lapce), [(None, "why?".to_string())]);
    let mut lapce = restart(lapce);
    wait_for_work(&mut lapce, "refs/heads/main");
    wait_for(&mut lapce, &[(1, "why?")]);
    let text = read_first_tab(&lapce, |tab| {
        let comments = comments(tab).unwrap();
        let all = comments.all().get_untracked().unwrap();
        comments.text(&all[0].about[0].text).unwrap().to_string()
    });
    assert_eq!(text, TEXT);
}

pub fn a_comment_goes_along_from_the_base_to_the_branch_made_of_it() {
    let mut lapce = start(repository());
    turn_on(&mut lapce);
    wait_for_work(&mut lapce, "refs/heads/main");
    write(&lapce, "why?", "a.txt");
    // It is not on disk as the branch is made.
    let folder = lapce.fixture.workspace().to_path_buf();
    git_in(&folder, &["switch", "-q", "-c", "work"]);
    wait_for_work(&mut lapce, "refs/heads/work");
    wait_for(&mut lapce, &[(1, "why?")]);
    write(&lapce, "more", "a.txt");
    wait_for(&mut lapce, &[(1, "why?"), (2, "more")]);
    git_in(&folder, &["switch", "-q", "main"]);
    wait_for_work(&mut lapce, "refs/heads/main");
    wait_for(&mut lapce, &[(1, "why?")]);
    // The clock of a branch has whole seconds.
    let begun = now();
    lapce.wait_until_app("the next second", move |_| now() > begun + 1100);
    git_in(&folder, &["switch", "-q", "-c", "second"]);
    wait_for_work(&mut lapce, "refs/heads/second");
    assert_eq!(told(&lapce), []);
}

fn text_of(lapce: &Lapce, path: PathBuf) -> Option<String> {
    read_first_tab(lapce, move |tab| tab.review.text_of(&path))
}

pub fn the_text_of_a_file_with_a_comment_is_told_of() {
    let mut lapce = start(repository());
    turn_on(&mut lapce);
    wait_for_work(&mut lapce, "refs/heads/main");
    let [a, b, c] =
        ["a.txt", "b.txt", "c.txt"].map(|name| lapce.fixture.workspace().join(name));
    lapce.settle();
    assert_eq!(text_of(&lapce, a.clone()), None, "nobody asks for it");
    write(&lapce, "one", "a.txt");
    // Without a change, so that it is in no list.
    write(&lapce, "two", "b.txt");
    let wait = |lapce: &mut Lapce, path: &PathBuf, before: Option<String>| {
        let path = path.clone();
        lapce.wait_until_app("another text", move |lapce| {
            let now = text_of(lapce, path.clone());
            now.is_some() && now != before
        });
    };
    wait(&mut lapce, &a, None);
    wait(&mut lapce, &b, None);
    // As many lines are added and removed as before.
    let before = text_of(&lapce, a.clone());
    std::fs::write(&a, "alpha\nagain\n").unwrap();
    wait(&mut lapce, &a, before);

    std::fs::rename(&b, &c).unwrap();
    wait(&mut lapce, &c, None);
    let file = read_first_tab(&lapce, |tab| {
        let all = comments(tab).unwrap().all().get_untracked().unwrap();
        tab.review.file_of(&all[1].about[0])
    });
    assert_eq!(file, Some(c));
}

pub fn windows_on_one_piece_of_work_have_one_state() {
    let mut lapce = start(repository());
    turn_on(&mut lapce);
    wait_for_work(&mut lapce, "refs/heads/main");
    let is_one = lapce.with_app(|app| {
        let window = app.windows.get_untracked().values().next().cloned();
        let (_, tab) = window.unwrap().window_tabs.get_untracked()[0].clone();
        let work = tab.review.work().flatten().unwrap();
        let ours = tab.review.comments().unwrap().all();
        let other = app.comments.open("Local".to_string(), &work, 0);
        let remote = app.comments.open("ssh://there".to_string(), &work, 0);
        (other.all() == ours, remote.all() == ours)
    });
    assert_eq!(is_one, (true, false));
}
