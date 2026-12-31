//! The changes of a file since a commit that is not the last one.

use floem::reactive::{SignalGet, SignalWith};
use lapce_app::{
    command::InternalCommand,
    editor::diff::{DiffEditorData, DiffEditorInfo},
    id::EditorTabId,
    review::ReviewAnswer,
};
use lapce_core::buffer::rope_text::RopeText;
use lapce_rpc::source_control::{HEAD, Review, ReviewBase, ReviewError};

use crate::{
    driver::{Fixture, Lapce, has_node},
    tests::{git_in, read_first_tab, resized_window_layout, turn_wheel},
};

/// a.txt as three commits had it, one after the other, and as it is on disk.
const TEXTS: [&str; 4] = ["first\n", "second\n", "third\n", "on disk\n"];

const GONE: &str = "1234567890123456789012345678901234567890";

/// Starts Lapce on a repository with the texts of a.txt, and gives the ids of its commits.
fn with_commits(texts: [&str; 4]) -> (Lapce, Vec<String>) {
    let fixture = Fixture::new().file("a.txt", texts[0]).git("main", &[]);
    let folder = fixture.workspace().to_path_buf();
    let id = || git_in(&folder, &["rev-parse", "HEAD"]).trim().to_string();
    let mut ids = vec![id()];
    for text in &texts[1..3] {
        std::fs::write(folder.join("a.txt"), text).unwrap();
        git_in(&folder, &["commit", "-q", "-a", "-m", "next"]);
        ids.push(id());
    }
    std::fs::write(folder.join("a.txt"), texts[3]).unwrap();
    let mut lapce = Lapce::start(fixture);
    resized_window_layout(&mut lapce, 1200, 900);
    lapce.settle();
    (lapce, ids)
}

fn open_since(lapce: &mut Lapce, version: &str) {
    let path = lapce.fixture.workspace().join("a.txt");
    let version = version.to_string();
    read_first_tab(lapce, move |tab| {
        let old = path.clone();
        let command = InternalCommand::OpenFileChanges {
            old,
            version,
            path,
            is_left_out: false,
        };
        tab.common.internal_command.send(command);
    });
    lapce.wait_until_app("both texts", |lapce| {
        the_diff(lapce, |diff| {
            diff.left.doc().loaded() && diff.right.doc().loaded()
        })
    });
    lapce.settle();
}

fn the_diff<T: Send + 'static>(
    lapce: &Lapce,
    read: impl FnOnce(&DiffEditorData) -> T + Send + 'static,
) -> T {
    read_first_tab(lapce, |tab| {
        let diffs = tab.main_split.diff_editors.get_untracked();
        assert_eq!(diffs.len(), 1);
        read(diffs.values().next().unwrap())
    })
}

fn texts_of(diff: &DiffEditorData) -> [String; 2] {
    [&diff.left, &diff.right]
        .map(|side| side.doc().buffer.with_untracked(|b| b.text().to_string()))
}

fn is_shown_as_a_diff(lapce: &Lapce) -> [bool; 2] {
    the_diff(lapce, |diff| {
        [&diff.left, &diff.right]
            .map(|side| !side.kind.with_untracked(|kind| kind.is_normal()))
    })
}

pub fn the_changes_since_a_commit_have_its_text_and_the_live_file() {
    let (mut lapce, ids) = with_commits(TEXTS);
    for (version, name, text) in [
        (&ids[0][..], &ids[0][..7], TEXTS[0]),
        (&ids[1], &ids[1][..7], TEXTS[1]),
        (HEAD, HEAD, TEXTS[2]),
    ] {
        open_since(&mut lapce, version);
        assert_eq!(the_diff(&lapce, texts_of), [text, TEXTS[3]]);
        assert_eq!(is_shown_as_a_diff(&lapce), [true; 2]);
        let label = format!("Label value=\"({name})\"");
        let outline = lapce.snapshot();
        assert!(has_node(&outline, &label), "{label}: {outline}");
    }
    let file = lapce.fixture.workspace().join("a.txt");
    std::fs::write(file, "written\n").unwrap();
    lapce.wait_until_app("what was written", |lapce| {
        the_diff(lapce, texts_of) == [TEXTS[2], "written\n"]
    });
}

pub fn a_saved_diff_opens_at_its_commit() {
    let (lapce, ids) = with_commits(TEXTS);
    let path = lapce.fixture.workspace().join("a.txt");
    for (version, text) in [
        (HEAD, TEXTS[2]),
        (&ids[0], TEXTS[0]),
        (GONE, "Can't read this version: "),
    ] {
        let saved = serde_json::json!({
            "left_content": { "History": { "path": path, "version": version } },
            "right_content": { "File": { "path": path, "read_only": false } },
        });
        let lapce_of_diff = |read: fn(&DiffEditorData) -> bool| {
            read_first_tab(&lapce, move |tab| {
                let diffs = tab.main_split.diff_editors.get_untracked();
                diffs.values().all(read)
            })
        };
        let saved_again = saved.clone();
        let id = read_first_tab(&lapce, move |tab| {
            let info: DiffEditorInfo = serde_json::from_value(saved).unwrap();
            let diff = info.to_data(tab.main_split.clone(), EditorTabId::next());
            let mut info = serde_json::to_value(diff.diff_editor_info()).unwrap();
            info.as_object_mut()
                .unwrap()
                .remove("file")
                .expect("its place");
            assert_eq!(info, saved_again);
            diff.id
        });
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !lapce_of_diff(|diff| diff.left.doc().loaded()) {
            assert!(std::time::Instant::now() < end, "{version}: no text");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let old = read_first_tab(&lapce, move |tab| {
            let diffs = tab.main_split.diff_editors.get_untracked();
            texts_of(&diffs[&id])[0].clone()
        });
        assert!(old.starts_with(text), "{version}: {old}");
    }
}

/// It says why there is no text, and nothing is marked as changed.
pub fn an_old_text_that_cannot_be_read_is_told() {
    let long: String = (0..200).map(|n| format!("line {n}\n")).collect();
    let (mut lapce, ids) = with_commits([TEXTS[0], TEXTS[1], TEXTS[2], &long]);
    open_since(&mut lapce, &ids[0]);
    assert_eq!(is_shown_as_a_diff(&lapce), [true; 2]);
    open_since(&mut lapce, GONE);
    let [old, new] = the_diff(&lapce, texts_of);
    assert!(old.starts_with("Can't read this version: "), "{old}");
    assert!(old.contains(GONE) && new == long, "{old}");
    assert_eq!(is_shown_as_a_diff(&lapce), [false; 2]);

    // The file scrolls by itself, and stays where it was scrolled.
    let places = |lapce: &Lapce| {
        the_diff(lapce, |diff| {
            [&diff.left, &diff.right].map(|side| side.viewport().get_untracked().y0)
        })
    };
    let at = the_diff(&lapce, |diff| diff.right.window_origin().get_untracked());
    turn_wheel(&lapce, at.x + 50.0, at.y + 60.0, 0.0, -1000.0);
    lapce.settle();
    let [old, new] = places(&lapce);
    assert!(old == 0.0 && new > 1000.0, "{old}, {new}");
    let file = lapce.fixture.workspace().join("a.txt");
    std::fs::write(file, long.replace("line 7\n", "written\n")).unwrap();
    lapce.wait_until_app("what was written", |lapce| {
        the_diff(lapce, texts_of)[1].contains("written\n")
    });
    lapce.settle();
    assert_eq!(is_shown_as_a_diff(&lapce), [false; 2], "after a change");

    open_since(&mut lapce, &ids[1]);
    assert_eq!(the_diff(&lapce, texts_of)[0], TEXTS[1]);
    assert_eq!(
        is_shown_as_a_diff(&lapce),
        [true; 2],
        "one that can be read"
    );
}

/// The branch has no upstream.
pub fn the_remote_url_of_an_old_text_has_its_commit() {
    let (mut lapce, ids) = with_commits(TEXTS);
    let folder = lapce.fixture.workspace().to_path_buf();
    let remote = "https://example.invalid/someone/project.git";
    git_in(&folder, &["remote", "add", "origin", remote]);
    open_since(&mut lapce, &ids[0]);
    for (is_right, commit) in [(false, &ids[0]), (true, &ids[2])] {
        let at = the_diff(&lapce, move |diff| {
            let side = if is_right { &diff.right } else { &diff.left };
            side.window_origin().get_untracked()
        });
        lapce.click_at(at.x + 10.0, at.y + 5.0);
        lapce.settle();
        lapce.run_command("Copy Remote File Url");
        let url = format!(
            "https://example.invalid/someone/project/blob/{commit}/a.txt#L1"
        );
        lapce.wait_until_app(&url.clone(), move |lapce| {
            let copied = read_first_tab(lapce, |_| floem::Clipboard::get_contents());
            copied.is_ok_and(|copied| copied == url)
        });
    }
}

pub fn a_review_takes_the_answers_to_the_base_it_has() {
    let (mut lapce, ids) = with_commits(TEXTS);
    let set = |lapce: &Lapce, base: Option<ReviewBase>| {
        read_first_tab(lapce, |tab| tab.review.set_base(base))
    };
    let review = |lapce: &Lapce| read_first_tab(lapce, |tab| tab.review.review());
    let named = |name: &str| ReviewBase::Named(name.to_string());
    let commit_of = |answer: Option<ReviewAnswer>| {
        answer.and_then(|answer| answer.ok()?.commit.clone())
    };
    assert_eq!(review(&lapce), None);
    set(&lapce, Some(named(&ids[0])));
    let first = ids[0].clone();
    lapce.wait_until_app("the review of the first", move |lapce| {
        commit_of(review(lapce)).as_ref() == Some(&first)
    });
    let late = review(&lapce).unwrap().map(|review| Review::clone(&review));
    assert_eq!(late.as_ref().unwrap().files.len(), 1);

    set(&lapce, Some(ReviewBase::Automatic));
    let (base, answer) = (named(&ids[0]), late.clone());
    let kept = read_first_tab(&lapce, move |tab| {
        let before = tab.review.review();
        tab.review.receive(&base, &answer, Default::default(), &[]);
        before == tab.review.review()
    });
    assert!(kept, "an answer to an earlier base");
    let last = ids[2].clone();
    lapce.wait_until_app("the review of the last", move |lapce| {
        commit_of(review(lapce)).as_ref() == Some(&last)
    });

    set(&lapce, Some(named("gone")));
    lapce.wait_until_app("there is no such base", move |lapce| {
        review(lapce) == Some(Err(ReviewError::UnknownBase("gone".into())))
    });
    let last = review(&lapce);
    set(&lapce, None);
    let answers = [ReviewBase::Automatic, named("gone")];
    read_first_tab(&lapce, move |tab| {
        for base in answers {
            tab.review.receive(&base, &late, Default::default(), &[]);
        }
    });
    assert_eq!(review(&lapce), last, "an answer after the end");
}
